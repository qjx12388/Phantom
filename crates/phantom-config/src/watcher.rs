#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod desktop_watcher {
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

    use crate::Config;

    /// Watches `config.toml` and emits updated `Config` snapshots with zero-restart hot-reload.
    pub struct ConfigWatcher {
        _watcher: RecommendedWatcher,
    }

    impl ConfigWatcher {
        pub fn start<F>(path: PathBuf, mut on_reload: F) -> Result<Self, notify::Error>
        where
            F: FnMut(Config) + Send + 'static,
        {
            let watch_dir = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let target_file = path.clone();

            let (tx, rx) = mpsc::channel::<()>();
            let initial_cfg = Config::load_from_path(&path).ok();
            let mut watcher =
                notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
                    if let Ok(ev) = res {
                        if matches!(ev.kind, notify::EventKind::Access(_)) {
                            return;
                        }
                        let touches_target = ev.paths.iter().any(|p| {
                            p == &target_file
                                || target_file
                                    .file_name()
                                    .is_some_and(|name| p.file_name() == Some(name))
                        });
                        if touches_target {
                            let _ = tx.send(());
                        }
                    }
                })?;

            if watch_dir.exists() {
                watcher.watch(&watch_dir, RecursiveMode::NonRecursive)?;
            }

            std::thread::Builder::new()
                .name("phantom-cfg-watch".into())
                .spawn(move || {
                    let mut last_fire = Instant::now() - Duration::from_secs(10);
                    let mut last_cfg = initial_cfg;
                    while rx.recv().is_ok() {
                        // Coalesce rapid editor write-rename bursts.
                        std::thread::sleep(Duration::from_millis(40));
                        while rx.try_recv().is_ok() {}
                        if last_fire.elapsed() >= Duration::from_millis(50)
                            && let Ok(cfg) = Config::load_from_path(&path)
                            && last_cfg.as_ref() != Some(&cfg)
                        {
                            last_cfg = Some(cfg.clone());
                            on_reload(cfg);
                            last_fire = Instant::now();
                        }
                    }
                })
                .ok();

            Ok(Self { _watcher: watcher })
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub use desktop_watcher::ConfigWatcher;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub struct ConfigWatcher;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
impl ConfigWatcher {
    pub fn start<F>(_path: std::path::PathBuf, _on_reload: F) -> Result<Self, std::io::Error>
    where
        F: FnMut(crate::Config) + Send + 'static,
    {
        Ok(Self)
    }
}
