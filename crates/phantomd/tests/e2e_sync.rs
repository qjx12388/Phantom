use std::time::Duration;

use phantom_sync::{
    DeviceIdentity, Namespace, PeerTrust, SessionKind, StateStore, SyncMessage, connect_quic,
    connect_ws,
};
use phantom_vt::Terminal;
use phantomd::{DaemonConfig, start_daemon};

#[tokio::test]
async fn e2e_daemon_syncs_live_pty_and_crdt_between_quic_and_ws_clients() {
    let dir = std::env::temp_dir().join(format!("phantomd-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let handle = start_daemon(DaemonConfig {
        quic_addr: "127.0.0.1:0".parse().unwrap(),
        ws_addr: "127.0.0.1:0".parse().unwrap(),
        data_dir: dir.clone(),
        trust: PeerTrust::AcceptAnySigned,
    })
    .await
    .unwrap();

    let id_a = DeviceIdentity::generate();
    let id_b = DeviceIdentity::generate();

    // Client A connects over QUIC; Client B connects over WebSocket fallback.
    let mut client_a = connect_quic(handle.quic_addr, &id_a, &PeerTrust::AcceptAnySigned)
        .await
        .unwrap();
    let mut client_b = connect_ws(
        &format!("ws://{}", handle.ws_addr),
        &id_b,
        &PeerTrust::AcceptAnySigned,
    )
    .await
    .unwrap();

    // 1. Client A creates a live PTY shell session
    client_a
        .conn
        .send(SyncMessage::CreateSession {
            name: "shared-shell".into(),
            kind: SessionKind::LocalShell,
            cols: 80,
            rows: 24,
        })
        .unwrap();

    let session_id = loop {
        match tokio::time::timeout(Duration::from_secs(5), client_a.rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            SyncMessage::CreateSessionResp { session_id } => break session_id,
            SyncMessage::StateSync { .. } => continue,
            other => panic!("unexpected msg from A: {other:?}"),
        }
    };

    // Client A attaches and executes a command
    client_a
        .conn
        .send(SyncMessage::AttachSession {
            session_id,
            cols: 80,
            rows: 24,
        })
        .unwrap();
    #[cfg(windows)]
    let eol = "\r\n";
    #[cfg(not(windows))]
    let eol = "\n";

    client_a
        .conn
        .send(SyncMessage::PtyInput {
            session_id,
            bytes: format!("echo PHANTOM_E2E_OK{eol}").into_bytes(),
        })
        .unwrap();

    let mut term_a = Terminal::new(80, 24);
    let mut saw_a = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(msg)) =
            tokio::time::timeout(Duration::from_millis(300), client_a.rx.recv()).await
        {
            match msg {
                SyncMessage::SessionSnapshot {
                    lz4_vt_snapshot, ..
                } => {
                    term_a.apply_snapshot(&lz4_vt_snapshot).unwrap();
                }
                SyncMessage::PtyOutput { bytes, .. } => {
                    term_a.feed(&bytes);
                }
                _ => {}
            }
            if !term_a
                .search("PHANTOM_E2E_OK", false, false, 4)
                .unwrap()
                .is_empty()
            {
                saw_a = true;
                break;
            }
        }
    }
    assert!(saw_a, "Client A should observe PHANTOM_E2E_OK in terminal");

    // 2. Client B attaches over WebSocket and receives LZ4 viewport snapshot containing PHANTOM_E2E_OK
    client_b
        .conn
        .send(SyncMessage::AttachSession {
            session_id,
            cols: 80,
            rows: 24,
        })
        .unwrap();

    let mut term_b = Terminal::new(80, 24);
    let mut saw_snap_b = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(msg)) =
            tokio::time::timeout(Duration::from_millis(300), client_b.rx.recv()).await
        {
            match msg {
                SyncMessage::SessionSnapshot {
                    lz4_vt_snapshot, ..
                } => {
                    term_b.apply_snapshot(&lz4_vt_snapshot).unwrap();
                }
                SyncMessage::PtyOutput { bytes, .. } => {
                    term_b.feed(&bytes);
                }
                _ => {}
            }
            if !term_b
                .search("PHANTOM_E2E_OK", false, false, 4)
                .unwrap()
                .is_empty()
            {
                saw_snap_b = true;
                break;
            }
        }
    }
    assert!(
        saw_snap_b,
        "Client B should receive PHANTOM_E2E_OK via snapshot/live output"
    );

    // 3. Bidirectional live sync: Client B types -> Client A sees output
    client_b
        .conn
        .send(SyncMessage::PtyInput {
            session_id,
            bytes: format!("echo FROM_CLIENT_B{eol}").into_bytes(),
        })
        .unwrap();

    let mut saw_from_b_on_a = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(SyncMessage::PtyOutput { bytes, .. })) =
            tokio::time::timeout(Duration::from_millis(300), client_a.rx.recv()).await
        {
            term_a.feed(&bytes);
            if !term_a
                .search("FROM_CLIENT_B", false, false, 4)
                .unwrap()
                .is_empty()
            {
                saw_from_b_on_a = true;
                break;
            }
        }
    }
    assert!(
        saw_from_b_on_a,
        "Client A should see live output triggered by Client B"
    );

    // 4. CRDT state sync: Client A sets a theme -> Client B converges
    let mut store_a = StateStore::new(id_a.device_id());
    let entry = store_a.set(Namespace::Theme, "active", b"rose-pine".to_vec());
    client_a
        .conn
        .send(SyncMessage::StateSync {
            entries: vec![entry],
        })
        .unwrap();

    let mut store_b = StateStore::new(id_b.device_id());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(SyncMessage::StateSync { entries })) =
            tokio::time::timeout(Duration::from_millis(250), client_b.rx.recv()).await
        {
            store_b.merge(entries);
            if store_b.get(Namespace::Theme, "active") == Some(&b"rose-pine"[..]) {
                break;
            }
        }
    }
    assert_eq!(
        store_b.get(Namespace::Theme, "active"),
        Some(&b"rose-pine"[..])
    );

    let _ = client_a.conn.send(SyncMessage::PtyInput {
        session_id,
        bytes: format!("exit{eol}").into_bytes(),
    });
    let _ = std::fs::remove_dir_all(&dir);
}
