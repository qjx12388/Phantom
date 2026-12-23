#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod native_pty_tests {
    use std::io::Read;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use phantom_pty::LocalPty;

    fn spawn_with_drain(
        shell: Option<&str>,
        args: &[String],
    ) -> (
        Arc<LocalPty>,
        Arc<AtomicBool>,
        mpsc::Receiver<String>,
        JoinHandle<()>,
    ) {
        let (pty, mut reader) =
            LocalPty::spawn(shell, args, 80, 24, &[], false).expect("spawn shell");
        let pty = Arc::new(pty);
        let pty_weak = Arc::downgrade(&pty);
        let done = Arc::new(AtomicBool::new(false));
        let done_reader = Arc::clone(&done);
        let (tx, rx) = mpsc::channel();

        let drain = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let mut tail = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let chunk = &buf[..n];
                        tail.extend_from_slice(chunk);
                        // Windows ConPTY emits ESC[6n and stalls output until DSR reply ESC[1;1R is sent.
                        if tail.windows(4).any(|w| w == b"\x1b[6n") {
                            if !done_reader.load(Ordering::Acquire)
                                && let Some(p) = pty_weak.upgrade()
                            {
                                let _ = p.write_bytes(b"\x1b[1;1R");
                            }
                            tail.clear();
                        } else if tail.len() > 3 {
                            let keep = tail.len() - 3;
                            tail.drain(..keep);
                        }
                        let _ = tx.send(String::from_utf8_lossy(chunk).into_owned());
                    }
                }
            }
        });

        (pty, done, rx, drain)
    }

    fn shutdown_drain(pty: Arc<LocalPty>, done: &AtomicBool, drain: JoinHandle<()>) {
        done.store(true, Ordering::Release);
        while Arc::strong_count(&pty) > 1 {
            std::thread::yield_now();
        }
        // Drop master on this thread while drain keeps reading until EOF to avoid ConPTY close deadlock.
        drop(pty);
        let _ = drain.join();
    }

    #[test]
    fn local_pty_spawns_and_captures_output() {
        #[cfg(windows)]
        let (shell, args) = (
            Some("cmd.exe"),
            vec![
                "/C".to_owned(),
                "echo".to_owned(),
                "PHANTOM_PTY_OK".to_owned(),
            ],
        );
        #[cfg(not(windows))]
        let (shell, args) = (
            Some("/bin/sh"),
            vec!["-c".to_owned(), "echo PHANTOM_PTY_OK".to_owned()],
        );

        let (pty, done, rx, drain) = spawn_with_drain(shell, &args);
        let mut out = String::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(rem.min(Duration::from_millis(250))) {
                Ok(chunk) => {
                    out.push_str(&chunk);
                    if out.contains("PHANTOM_PTY_OK") {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let _ = pty.kill();
        shutdown_drain(pty, &done, drain);
        assert!(out.contains("PHANTOM_PTY_OK"), "captured: {out:?}");
    }

    #[test]
    fn local_pty_wait_exit_reports_child_exit_cleanly() {
        #[cfg(windows)]
        let (shell, args) = (
            Some("cmd.exe"),
            vec!["/C".to_owned(), "exit".to_owned(), "0".to_owned()],
        );
        #[cfg(not(windows))]
        let (shell, args) = (Some("/bin/sh"), vec!["-c".to_owned(), "exit 0".to_owned()]);

        let (pty, done, _rx, drain) = spawn_with_drain(shell, &args);
        let exit = pty.wait_exit();
        let polled = pty.try_wait();
        shutdown_drain(pty, &done, drain);

        assert_eq!(exit, Some(0));
        assert_eq!(polled, Some(0));
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod shell_integration_tests {
    use std::io::Read;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use phantom_pty::shell_integration::{ShellIntegrationFeatures, prepare_shell_launch};
    use phantom_pty::{FullSpawnOptions, LocalPty};

    fn wait_for_output(rx: &mpsc::Receiver<String>, buf: &mut String, needle: &str, secs: u64) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline && !buf.contains(needle) {
            let rem = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(rem.min(Duration::from_millis(100))) {
                Ok(chunk) => buf.push_str(&chunk),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn spawn_interactive(
        shell: &str,
        features: Option<&str>,
    ) -> (
        LocalPty,
        mpsc::Receiver<String>,
        std::thread::JoinHandle<()>,
        PathBuf,
    ) {
        let fake_home = std::env::temp_dir().join(format!(
            "phantom-pty-test-home-{}-{}",
            std::process::id(),
            shell.replace('/', "_")
        ));
        let _ = std::fs::create_dir_all(&fake_home);
        if shell.ends_with("bash") {
            let _ = std::fs::write(fake_home.join(".bash_profile"), "echo PROFILE_OK\n");
        }
        let opts = FullSpawnOptions {
            working_directory: Some(&fake_home),
            term: Some("xterm-256color"),
            pixel_width: 800,
            pixel_height: 480,
            shell_integration_features: features,
        };
        let extra = vec![
            ("HOME".to_owned(), fake_home.to_string_lossy().into_owned()),
        ];
        let (pty, mut reader) =
            LocalPty::spawn_with_full_options(Some(shell), &[], 80, 24, &extra, true, opts)
                .expect("spawn interactive shell");
        let (tx, rx) = mpsc::channel();
        let drain = std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                    }
                }
            }
        });
        (pty, rx, drain, fake_home)
    }

    #[test]
    fn shell_integration_features_parsing() {
        let def = ShellIntegrationFeatures::default();
        assert!(def.cursor && def.title && def.path && !def.sudo && !def.ssh_env && !def.ssh_terminfo);
        let parsed = ShellIntegrationFeatures::parse(Some("no-cursor,sudo,no-title,ssh-env"));
        assert!(!parsed.cursor);
        assert!(parsed.sudo);
        assert!(!parsed.title);
        assert!(parsed.path);
        assert!(parsed.ssh_env);
        assert!(!parsed.ssh_terminfo);
        assert_eq!(
            parsed.to_feature_string(),
            "no-cursor,sudo,no-title,path,ssh-env,no-ssh-terminfo"
        );
        let steady = ShellIntegrationFeatures::parse(Some("no-cursor,cursor:steady,ssh-terminfo"));
        assert!(steady.cursor);
        assert!(steady.ssh_terminfo);
    }

    #[test]
    fn prepare_shell_launch_generates_bash_zsh_fish_elvish_nushell() {
        let bash = prepare_shell_launch("/bin/bash", Some("cursor:steady,sudo,ssh-env,ssh-terminfo,path"), true);
        assert!(bash.replaces_login_flag);
        assert_eq!(bash.extra_args.first().map(String::as_str), Some("--rcfile"));
        let bash_path = PathBuf::from(&bash.extra_args[1]);
        assert!(bash_path.is_file());
        let bash_script = std::fs::read_to_string(&bash_path).unwrap();
        assert!(bash_script.contains("cursor:steady"));
        assert!(bash_script.contains("--preserve-env=TERMINFO"));
        assert!(bash_script.contains("ssh-cache"));
        assert!(bash_script.contains("TERM=xterm-256color"));
        assert!(bash_script.contains("PHANTOM_BIN_DIR"));
        assert!(bash_script.contains("133;A;redraw=last;cl=line;aid="));
        assert!(bash_script.contains("133;D;%s;aid=%s"));
        assert!(bash.env.iter().any(|(k, v)| k == "PHANTOM_SHELL_FEATURES" && v.contains("cursor:steady")));

        let zsh = prepare_shell_launch("/bin/zsh", Some("cursor,no-title,sudo,ssh-env,ssh-terminfo"), true);
        assert!(!zsh.replaces_login_flag);
        let zdot = zsh
            .env
            .iter()
            .find(|(k, _)| k == "ZDOTDIR")
            .map(|(_, v)| PathBuf::from(v))
            .expect("ZDOTDIR");
        assert!(zdot.join(".zshenv").is_file());
        assert!(zdot.join("phantom-integration").is_file());
        assert!(!zdot.join(".zprofile").exists());
        assert!(!zdot.join(".zshrc").exists());
        assert!(!zdot.join(".zlogin").exists());
        let zshenv = std::fs::read_to_string(zdot.join(".zshenv")).unwrap();
        assert!(zshenv.contains("PHANTOM_ORIG_ZDOTDIR+X"));
        assert!(zshenv.contains("'builtin' 'unset' 'ZDOTDIR'"));
        assert!(zshenv.contains("phantom-integration"));
        let zsh_int = std::fs::read_to_string(zdot.join("phantom-integration")).unwrap();
        assert!(zsh_int.contains("133;A;cl=line;aid="));
        assert!(zsh_int.contains("--preserve-env=TERMINFO"));
        assert!(zsh_int.contains("ssh-cache"));
        assert!(zsh_int.contains("PHANTOM_BIN_DIR"));

        let fish = prepare_shell_launch("/opt/homebrew/bin/fish", None, true);
        let fish_xdg = fish
            .env
            .iter()
            .find(|(k, _)| k == "XDG_DATA_DIRS")
            .map(|(_, v)| v.clone())
            .expect("fish XDG_DATA_DIRS");
        let fish_dir = fish
            .env
            .iter()
            .find(|(k, _)| k == "PHANTOM_SHELL_INTEGRATION_XDG_DIR")
            .map(|(_, v)| v.clone())
            .expect("fish PHANTOM_SHELL_INTEGRATION_XDG_DIR");
        assert!(fish_xdg.starts_with(&fish_dir));
        let fish_base = PathBuf::from(&fish_dir);
        let fish_script = std::fs::read_to_string(
            fish_base.join("fish/vendor_conf.d/phantom-shell-integration.fish"),
        )
        .unwrap();
        assert!(fish_script.contains("click_events=1;aid=$fish_pid"));
        assert!(fish_script.contains("phantom_restore_xdg_data_dir"));
        assert!(fish_script.contains("fish_add_path"));
        assert!(fish_script.contains("--preserve-env=TERMINFO"));
        assert!(fish_script.contains("ssh-cache"));

        let elvish = prepare_shell_launch("/opt/homebrew/bin/elvish", None, false);
        let elvish_xdg = elvish
            .env
            .iter()
            .find(|(k, _)| k == "XDG_DATA_DIRS")
            .map(|(_, v)| v.clone())
            .expect("elvish XDG_DATA_DIRS");
        let elvish_dir = elvish
            .env
            .iter()
            .find(|(k, _)| k == "PHANTOM_SHELL_INTEGRATION_XDG_DIR")
            .map(|(_, v)| v.clone())
            .expect("elvish PHANTOM_SHELL_INTEGRATION_XDG_DIR");
        assert!(elvish_xdg.starts_with(&elvish_dir));
        let elvish_base = PathBuf::from(&elvish_dir);
        let elvish_script = std::fs::read_to_string(
            elvish_base.join("elvish/lib/phantom-shell-integration.elv"),
        )
        .unwrap();
        assert!(elvish_script.contains("133;A;aid="));
        assert!(elvish_script.contains("133;D;\"$exit-status\";aid="));
        assert!(elvish_script.contains("PHANTOM_BIN_DIR"));
        assert!(elvish_script.contains("--preserve-env=TERMINFO"));
        assert!(elvish_script.contains("TERM xterm-256color"));

        let nu = prepare_shell_launch("/opt/homebrew/bin/nu", Some("sudo,ssh-env,path"), false);
        let nu_xdg = nu
            .env
            .iter()
            .find(|(k, _)| k == "XDG_DATA_DIRS")
            .map(|(_, v)| v.clone())
            .expect("nu XDG_DATA_DIRS");
        let nu_dir = nu
            .env
            .iter()
            .find(|(k, _)| k == "PHANTOM_SHELL_INTEGRATION_XDG_DIR")
            .map(|(_, v)| v.clone())
            .expect("nu PHANTOM_SHELL_INTEGRATION_XDG_DIR");
        assert!(nu_xdg.starts_with(&nu_dir));
        let nu_base = PathBuf::from(&nu_dir);
        let nu_script =
            std::fs::read_to_string(nu_base.join("nushell/vendor/autoload/phantom.nu")).unwrap();
        assert!(nu_script.contains("export module phantom"));
        assert!(nu_script.contains("--preserve-env=TERMINFO"));
        assert!(nu_script.contains("TERM: \"xterm-256color\""));
        assert!(nu_script.contains("PHANTOM_BIN_DIR"));
    }

    #[test]
    #[cfg(unix)]
    fn bash_shell_integration_emits_osc133_and_osc7() {
        if !std::path::Path::new("/bin/bash").exists() {
            return;
        }
        let (pty, rx, drain, fake_home) = spawn_interactive("/bin/bash", None);
        let mut out = String::new();
        wait_for_output(&rx, &mut out, "\x1b]133;A;", 5);
        pty.write_bytes(b"echo PHANTOM_BASH_LIVE\n").unwrap();
        wait_for_output(&rx, &mut out, "PHANTOM_BASH_LIVE", 5);
        pty.write_bytes(b"false\n").unwrap();
        wait_for_output(&rx, &mut out, "\x1b]133;D;1;", 5);
        pty.resize_with_pixels(100, 30, 1000, 600).unwrap();
        let _ = pty.write_bytes(b"exit\n");
        let _ = pty.wait_exit();
        drop(pty);
        let _ = drain.join();
        let _ = std::fs::remove_dir_all(&fake_home);

        if cfg!(target_os = "macos") {
            assert!(out.contains("PROFILE_OK"), "missing ~/.bash_profile sourcing in {out:?}");
        }
        assert!(out.contains("\x1b]133;A;"), "missing 133;A;aid= in {out:?}");
        assert!(out.contains(";aid="), "missing aid= in {out:?}");
        assert!(out.contains("\x1b]133;B\x07"), "missing 133;B in {out:?}");
        assert!(out.contains("\x1b]133;C\x07"), "missing 133;C in {out:?}");
        assert!(out.contains("\x1b]133;D;1;aid="), "missing 133;D;1;aid= in {out:?}");
        assert!(out.contains("\x1b]7;file://"), "missing OSC 7 in {out:?}");
    }

    #[test]
    #[cfg(unix)]
    fn zsh_shell_integration_emits_osc133_cursor_and_respects_features() {
        if !std::path::Path::new("/bin/zsh").exists() {
            return;
        }
        let (pty, rx, drain, fake_home) = spawn_interactive("/bin/zsh", Some("cursor,title,path"));
        let mut out = String::new();
        wait_for_output(&rx, &mut out, "\x1b]133;A;", 5);
        pty.write_bytes(b"echo PHANTOM_ZSH_LIVE\n").unwrap();
        wait_for_output(&rx, &mut out, "PHANTOM_ZSH_LIVE", 5);
        pty.write_bytes(b"true\n").unwrap();
        wait_for_output(&rx, &mut out, "\x1b]133;D;0;", 5);
        let _ = pty.write_bytes(b"exit\n");
        let _ = pty.wait_exit();
        drop(pty);
        let _ = drain.join();

        assert!(out.contains("\x1b]133;A;"), "missing 133;A;aid= in {out:?}");
        assert!(out.contains(";aid="), "missing aid= in {out:?}");
        assert!(out.contains("\x1b]133;B\x07"), "missing 133;B in {out:?}");
        assert!(out.contains("\x1b]133;C\x07"), "missing 133;C in {out:?}");
        assert!(out.contains("\x1b]133;D;0;aid="), "missing 133;D;0;aid= in {out:?}");
        assert!(out.contains("\x1b]7;file://"), "missing OSC 7 in {out:?}");
        assert!(out.contains("\x1b[5 q"), "missing bar cursor in {out:?}");
        assert!(out.contains("\x1b[0 q"), "missing cursor restore in {out:?}");

        // With no-cursor,no-title, cursor/title sequences should be omitted
        let (pty2, rx2, drain2, fake_home2) =
            spawn_interactive("/bin/zsh", Some("no-cursor,no-title,path"));
        let mut out2 = String::new();
        wait_for_output(&rx2, &mut out2, "\x1b]133;A;", 5);
        let _ = pty2.write_bytes(b"exit\n");
        let _ = pty2.wait_exit();
        drop(pty2);
        let _ = drain2.join();
        let _ = std::fs::remove_dir_all(&fake_home);
        let _ = std::fs::remove_dir_all(&fake_home2);

        assert!(out2.contains("\x1b]133;A;"), "missing 133;A;aid= in {out2:?}");
        assert!(!out2.contains("\x1b[5 q"), "unexpected cursor seq in {out2:?}");
        assert!(!out2.contains("\x1b]2;"), "unexpected title seq in {out2:?}");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn foreground_cwd_reports_spawned_directory_for_live_pty() {
    let dir = std::env::temp_dir().join(format!("phantom-pty-cwd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let expected = std::fs::canonicalize(&dir).unwrap();

    let (pty, _reader) = phantom_pty::LocalPty::spawn_with_options(
        Some("/bin/sh"),
        &["-c".to_owned(), "sleep 1".to_owned()],
        80,
        24,
        &[],
        false,
        phantom_pty::SpawnOptions {
            working_directory: Some(&expected),
            term: None,
        },
    )
    .expect("spawn pty");

    let mut observed = None;
    for _ in 0..20 {
        if let Some(p) = pty.foreground_cwd() {
            observed = std::fs::canonicalize(p).ok();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let _ = pty.kill();
    let _ = pty.wait_exit();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(observed.as_deref(), Some(expected.as_path()));
}
