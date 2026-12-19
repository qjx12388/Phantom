pub mod shell_integration;

use thiserror::Error;

#[derive(Clone, Debug, Default)]
pub struct SpawnOptions<'a> {
    pub working_directory: Option<&'a std::path::Path>,
    pub term: Option<&'a str>,
}

/// Extended spawn options supporting initial PTY pixel dimensions and shell-integration features.
/// Kept separate from `SpawnOptions` so existing struct literals remain source-compatible.
#[derive(Clone, Debug, Default)]
pub struct FullSpawnOptions<'a> {
    pub working_directory: Option<&'a std::path::Path>,
    pub term: Option<&'a str>,
    pub pixel_width: u16,
    pub pixel_height: u16,
    pub shell_integration_features: Option<&'a str>,
}

impl<'a> From<SpawnOptions<'a>> for FullSpawnOptions<'a> {
    fn from(opts: SpawnOptions<'a>) -> Self {
        Self {
            working_directory: opts.working_directory,
            term: opts.term,
            pixel_width: 0,
            pixel_height: 0,
            shell_integration_features: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum PtyError {
    #[error("local PTY is not supported on this platform")]
    UnsupportedPlatform,
    #[error("failed to spawn PTY: {0}")]
    Spawn(String),
    #[error("PTY I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod native {
    use std::io::{Read, Write};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI32, Ordering};

    use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

    use crate::PtyError;
    use crate::shell_integration::prepare_shell_launch;

    pub struct LocalPty {
        master: Mutex<Box<dyn MasterPty + Send>>,
        writer: Mutex<Box<dyn Write + Send>>,
        killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
        child: Mutex<Option<Box<dyn Child + Send + Sync>>>,
        exit_code: AtomicI32,
    }

    impl LocalPty {
        pub fn default_shell() -> String {
            #[cfg(windows)]
            {
                std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".into())
            }
            #[cfg(not(windows))]
            {
                std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
            }
        }

        pub fn spawn(
            shell_override: Option<&str>,
            args: &[String],
            cols: u16,
            rows: u16,
            extra_env: &[(String, String)],
            enable_shell_integration: bool,
        ) -> Result<(Self, Box<dyn Read + Send>), PtyError> {
            Self::spawn_with_options(
                shell_override,
                args,
                cols,
                rows,
                extra_env,
                enable_shell_integration,
                crate::SpawnOptions::default(),
            )
        }

        pub fn spawn_with_options(
            shell_override: Option<&str>,
            args: &[String],
            cols: u16,
            rows: u16,
            extra_env: &[(String, String)],
            enable_shell_integration: bool,
            opts: crate::SpawnOptions<'_>,
        ) -> Result<(Self, Box<dyn Read + Send>), PtyError> {
            Self::spawn_with_full_options(
                shell_override,
                args,
                cols,
                rows,
                extra_env,
                enable_shell_integration,
                crate::FullSpawnOptions::from(opts),
            )
        }

        pub fn spawn_with_full_options(
            shell_override: Option<&str>,
            args: &[String],
            cols: u16,
            rows: u16,
            extra_env: &[(String, String)],
            enable_shell_integration: bool,
            opts: crate::FullSpawnOptions<'_>,
        ) -> Result<(Self, Box<dyn Read + Send>), PtyError> {
            let pty_system = native_pty_system();
            let pair = pty_system
                .openpty(PtySize {
                    rows: rows.max(1),
                    cols: cols.max(1),
                    pixel_width: opts.pixel_width,
                    pixel_height: opts.pixel_height,
                })
                .map_err(|e| PtyError::Spawn(e.to_string()))?;

            let shell = shell_override
                .map(ToOwned::to_owned)
                .unwrap_or_else(Self::default_shell);

            let mut cmd = CommandBuilder::new(&shell);
            if let Some(dir) = opts.working_directory
                && dir.is_dir()
            {
                cmd.cwd(dir);
            } else if args.is_empty()
                && std::env::current_dir().map_or(true, |p| p == std::path::Path::new("/"))
                && let Some(home) = std::env::var_os("HOME")
            {
                cmd.cwd(home);
            }

            let login_shell = cfg!(target_os = "macos")
                && args.is_empty()
                && matches!(
                    std::path::Path::new(&shell)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(""),
                    "zsh" | "bash" | "fish"
                );
            let shell_launch = if enable_shell_integration && args.is_empty() {
                Some(prepare_shell_launch(
                    &shell,
                    opts.shell_integration_features,
                    login_shell,
                ))
            } else {
                None
            };

            if login_shell
                && shell_launch
                    .as_ref()
                    .is_none_or(|launch| !launch.replaces_login_flag)
            {
                cmd.arg("-l");
            }
            if let Some(launch) = &shell_launch {
                for arg in &launch.extra_args {
                    cmd.arg(arg);
                }
            }
            for arg in args {
                cmd.arg(arg);
            }
            cmd.env("TERM", opts.term.unwrap_or("xterm-256color"));

            let is_utf8 = |val: &str| {
                let low = val.to_ascii_lowercase();
                low.contains("utf-8") || low.contains("utf8")
            };
            let has_utf8_locale = ["LC_ALL", "LC_CTYPE", "LANG"]
                .iter()
                .any(|k| std::env::var(k).ok().is_some_and(|v| is_utf8(&v)));
            if !has_utf8_locale {
                cmd.env("LANG", "en_US.UTF-8");
            }
            #[cfg(target_os = "macos")]
            {
                let ctype_utf8 = std::env::var("LC_CTYPE").ok().is_some_and(|v| is_utf8(&v));
                if !ctype_utf8 {
                    cmd.env("LC_CTYPE", "UTF-8");
                }
            }

            if let Some(launch) = shell_launch {
                for (k, v) in launch.env {
                    cmd.env(k, v);
                }
            }
            for (k, v) in extra_env {
                if v.is_empty() {
                    cmd.env_remove(k);
                } else {
                    cmd.env(k, v);
                }
            }

            let child = pair
                .slave
                .spawn_command(cmd)
                .map_err(|e| PtyError::Spawn(e.to_string()))?;
            drop(pair.slave);
            let killer = child.clone_killer();

            let reader = pair
                .master
                .try_clone_reader()
                .map_err(|e| PtyError::Spawn(e.to_string()))?;
            let writer = pair
                .master
                .take_writer()
                .map_err(|e| PtyError::Spawn(e.to_string()))?;

            Ok((
                Self {
                    master: Mutex::new(pair.master),
                    writer: Mutex::new(writer),
                    killer: Mutex::new(killer),
                    child: Mutex::new(Some(child)),
                    exit_code: AtomicI32::new(-1),
                },
                reader,
            ))
        }

        pub fn write_bytes(&self, bytes: &[u8]) -> Result<(), PtyError> {
            let mut w = self
                .writer
                .lock()
                .map_err(|_| PtyError::Spawn("writer mutex poisoned".into()))?;
            w.write_all(bytes)?;
            w.flush()?;
            Ok(())
        }

        pub fn resize(&self, cols: u16, rows: u16) -> Result<(), PtyError> {
            self.resize_with_pixels(cols, rows, 0, 0)
        }

        pub fn resize_with_pixels(
            &self,
            cols: u16,
            rows: u16,
            pixel_width: u16,
            pixel_height: u16,
        ) -> Result<(), PtyError> {
            let m = self
                .master
                .lock()
                .map_err(|_| PtyError::Spawn("master mutex poisoned".into()))?;
            m.resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width,
                pixel_height,
            })
            .map_err(|e| PtyError::Spawn(e.to_string()))
        }

        pub fn try_wait(&self) -> Option<u32> {
            let code = self.exit_code.load(Ordering::Acquire);
            if code >= 0 {
                return Some(code as u32);
            }
            let mut child_opt = self.child.lock().ok()?;
            let child = child_opt.as_mut()?;
            if let Ok(Some(status)) = child.try_wait() {
                let ec = status.exit_code();
                self.exit_code.store(ec as i32, Ordering::Release);
                *child_opt = None;
                return Some(ec);
            }
            None
        }

        pub fn wait_exit(&self) -> Option<u32> {
            let code = self.exit_code.load(Ordering::Acquire);
            if code >= 0 {
                return Some(code as u32);
            }
            let mut child = {
                let mut guard = self.child.lock().ok()?;
                guard.take()
            }?;
            let status = child.wait().ok()?;
            let ec = status.exit_code();
            self.exit_code.store(ec as i32, Ordering::Release);
            Some(ec)
        }

        pub fn kill(&self) -> Result<(), PtyError> {
            let mut killer = self
                .killer
                .lock()
                .map_err(|_| PtyError::Spawn("killer mutex poisoned".into()))?;
            killer.kill().map_err(PtyError::Io)
        }

        pub fn is_password_input_active(&self) -> bool {
            #[cfg(unix)]
            {
                let Ok(m) = self.master.lock() else {
                    return false;
                };
                let Some(fd) = m.as_raw_fd() else {
                    return false;
                };
                let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
                // SAFETY: `fd` is a valid open PTY master owned by `self.master`.
                if unsafe { libc::tcgetattr(fd, termios.as_mut_ptr()) } != 0 {
                    return false;
                }
                let termios = unsafe { termios.assume_init() };
                (termios.c_lflag & libc::ICANON) != 0 && (termios.c_lflag & libc::ECHO) == 0
            }
            #[cfg(not(unix))]
            {
                false
            }
        }
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub use native::LocalPty;

#[cfg(any(target_os = "ios", target_os = "android"))]
pub struct LocalPty;

#[cfg(any(target_os = "ios", target_os = "android"))]
impl LocalPty {
    pub fn default_shell() -> String {
        String::new()
    }

    pub fn spawn(
        _shell_override: Option<&str>,
        _args: &[String],
        _cols: u16,
        _rows: u16,
        _extra_env: &[(String, String)],
        _enable_shell_integration: bool,
    ) -> Result<(Self, Box<dyn std::io::Read + Send>), PtyError> {
        Err(PtyError::UnsupportedPlatform)
    }

    pub fn spawn_with_options(
        _shell_override: Option<&str>,
        _args: &[String],
        _cols: u16,
        _rows: u16,
        _extra_env: &[(String, String)],
        _enable_shell_integration: bool,
        _opts: crate::SpawnOptions<'_>,
    ) -> Result<(Self, Box<dyn std::io::Read + Send>), PtyError> {
        Err(PtyError::UnsupportedPlatform)
    }

    pub fn spawn_with_full_options(
        _shell_override: Option<&str>,
        _args: &[String],
        _cols: u16,
        _rows: u16,
        _extra_env: &[(String, String)],
        _enable_shell_integration: bool,
        _opts: crate::FullSpawnOptions<'_>,
    ) -> Result<(Self, Box<dyn std::io::Read + Send>), PtyError> {
        Err(PtyError::UnsupportedPlatform)
    }

    pub fn write_bytes(&self, _bytes: &[u8]) -> Result<(), PtyError> {
        Err(PtyError::UnsupportedPlatform)
    }

    pub fn resize(&self, _cols: u16, _rows: u16) -> Result<(), PtyError> {
        Err(PtyError::UnsupportedPlatform)
    }

    pub fn resize_with_pixels(
        &self,
        _cols: u16,
        _rows: u16,
        _pixel_width: u16,
        _pixel_height: u16,
    ) -> Result<(), PtyError> {
        Err(PtyError::UnsupportedPlatform)
    }

    pub fn try_wait(&self) -> Option<u32> {
        None
    }

    pub fn wait_exit(&self) -> Option<u32> {
        None
    }

    pub fn kill(&self) -> Result<(), PtyError> {
        Err(PtyError::UnsupportedPlatform)
    }

    pub fn is_password_input_active(&self) -> bool {
        false
    }
}
