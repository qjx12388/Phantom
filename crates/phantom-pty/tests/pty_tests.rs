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
