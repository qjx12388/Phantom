#[cfg(not(any(target_os = "ios", target_os = "android")))]
#[test]
fn local_pty_spawns_and_captures_output() {
    use phantom_pty::LocalPty;
    use std::io::Read;

    #[cfg(windows)]
    let (shell, args) = (
        Some("cmd.exe"),
        vec!["/C".to_owned(), "echo PHANTOM_PTY_OK".to_owned()],
    );
    #[cfg(not(windows))]
    let (shell, args) = (
        Some("/bin/sh"),
        vec!["-c".to_owned(), "echo PHANTOM_PTY_OK".to_owned()],
    );

    let (pty, mut reader) = LocalPty::spawn(shell, &args, 80, 24, &[], false).expect("spawn shell");

    let mut out = String::new();
    let mut buf = [0u8; 512];
    for _ in 0..20 {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                out.push_str(&String::from_utf8_lossy(&buf[..n]));
                if out.contains("PHANTOM_PTY_OK") {
                    break;
                }
            }
        }
    }
    let _ = pty.kill();
    assert!(out.contains("PHANTOM_PTY_OK"), "captured: {out:?}");
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
#[test]
fn local_pty_wait_exit_reports_child_exit_cleanly() {
    use phantom_pty::LocalPty;

    #[cfg(windows)]
    let (shell, args) = (Some("cmd.exe"), vec!["/C".to_owned(), "exit 0".to_owned()]);
    #[cfg(not(windows))]
    let (shell, args) = (Some("/bin/sh"), vec!["-c".to_owned(), "exit 0".to_owned()]);

    let (pty, _reader) = LocalPty::spawn(shell, &args, 80, 24, &[], false).expect("spawn shell");

    assert_eq!(pty.wait_exit(), Some(0));
    assert_eq!(pty.try_wait(), Some(0));
}
