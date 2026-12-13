use std::collections::HashSet;
use std::sync::Arc;

use phantom_sync::crdt::{Namespace, StateStore};
use phantom_sync::crypto::{CryptoError, DeviceIdentity, PeerTrust, PendingHandshake};
use phantom_sync::protocol::{SyncMessage, decode_message, encode_message};
use phantom_sync::transport::{QuicServer, WsServer, connect_quic, connect_ws};

#[test]
fn e2ee_aead_rejects_tamper_and_replay() {
    let client_id = DeviceIdentity::generate();
    let server_id = DeviceIdentity::generate();

    let mut allow = HashSet::new();
    allow.insert(client_id.verifying_key_bytes());
    let trust = PeerTrust::AllowList(allow);

    let c_hs = PendingHandshake::start(&client_id, true);
    let s_hs = PendingHandshake::start(&server_id, false);
    let c_payload = c_hs.payload.clone();
    let s_payload = s_hs.payload.clone();

    let (mut c_chan, _) = c_hs
        .finish(&s_payload, &PeerTrust::AcceptAnySigned)
        .unwrap();
    let (mut s_chan, _) = s_hs.finish(&c_payload, &trust).unwrap();

    let ct1 = c_chan.seal(b"secret terminal bytes").unwrap();
    let pt1 = s_chan.open(&ct1).unwrap();
    assert_eq!(pt1, b"secret terminal bytes");

    // Replay of frame 1 must fail because recv_seq advanced to 1.
    assert!(matches!(s_chan.open(&ct1), Err(CryptoError::AeadFailed)));

    // Tampered ciphertext must fail AEAD verification.
    let mut ct2 = c_chan.seal(b"second packet").unwrap();
    ct2[0] ^= 0xFF;
    assert!(matches!(s_chan.open(&ct2), Err(CryptoError::AeadFailed)));

    // Untrusted device must be rejected.
    let rogue = DeviceIdentity::generate();
    let r_hs = PendingHandshake::start(&rogue, true);
    let s_hs2 = PendingHandshake::start(&server_id, false);
    let r_payload = r_hs.payload.clone();
    assert!(matches!(
        s_hs2.finish(&r_payload, &trust),
        Err(CryptoError::UntrustedPeer(_))
    ));
}

#[test]
fn crdt_lww_map_is_commutative_associative_and_idempotent() {
    let mut a = StateStore::new([1; 8]);
    let mut b = StateStore::new([2; 8]);

    let e1 = a.set(Namespace::Theme, "active", b"tokyonight-night".to_vec());
    std::thread::sleep(std::time::Duration::from_millis(2));
    let e2 = b.set(Namespace::Theme, "active", b"catppuccin-mocha".to_vec());
    let e3 = a.set(Namespace::SshProfile, "prod", b"root@10.0.0.5".to_vec());

    // Merge in opposite orders into fresh stores
    let mut left = StateStore::new([3; 8]);
    left.merge(vec![e1.clone(), e2.clone(), e3.clone()]);
    left.merge(vec![e1.clone(), e2.clone()]); // idempotent repeat

    let mut right = StateStore::new([4; 8]);
    right.merge(vec![e3, e2, e1]);

    assert_eq!(
        left.get(Namespace::Theme, "active"),
        Some(&b"catppuccin-mocha"[..])
    );
    assert_eq!(left.all_entries(), right.all_entries());
}

#[test]
fn protocol_lz4_framing_roundtrip() {
    let msg = SyncMessage::PtyOutput {
        session_id: 9,
        seq: 42,
        bytes: vec![b'A'; 4096],
    };
    let wire = encode_message(&msg).unwrap();
    assert!(
        wire.len() < 256,
        "expected LZ4 compression, got {}",
        wire.len()
    );
    let decoded = decode_message(&wire).unwrap();
    assert_eq!(decoded, msg);
}

#[tokio::test]
async fn quic_and_ws_e2ee_loopback_roundtrip() {
    let srv_id = Arc::new(DeviceIdentity::generate());
    let cli_id = DeviceIdentity::generate();

    // QUIC loopback
    let qsrv = QuicServer::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let qaddr = qsrv.local_addr().unwrap();
    let srv_id_q = srv_id.clone();
    let q_task = tokio::spawn(async move {
        let mut sess = qsrv
            .accept(srv_id_q, PeerTrust::AcceptAnySigned)
            .await
            .unwrap();
        let msg = sess.rx.recv().await.unwrap();
        assert_eq!(msg, SyncMessage::Heartbeat(777));
        sess.conn.send(SyncMessage::Heartbeat(888)).unwrap();
    });
    let mut q_cli = connect_quic(qaddr, &cli_id, &PeerTrust::AcceptAnySigned)
        .await
        .unwrap();
    q_cli.conn.send(SyncMessage::Heartbeat(777)).unwrap();
    assert_eq!(q_cli.rx.recv().await.unwrap(), SyncMessage::Heartbeat(888));
    q_task.await.unwrap();

    // WebSocket loopback
    let wsrv = WsServer::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let waddr = wsrv.local_addr().unwrap();
    let w_task = tokio::spawn(async move {
        let mut sess = wsrv
            .accept(srv_id, PeerTrust::AcceptAnySigned)
            .await
            .unwrap();
        let msg = sess.rx.recv().await.unwrap();
        assert_eq!(msg, SyncMessage::Heartbeat(111));
        sess.conn.send(SyncMessage::Heartbeat(222)).unwrap();
    });
    let mut w_cli = connect_ws(
        &format!("ws://{waddr}"),
        &cli_id,
        &PeerTrust::AcceptAnySigned,
    )
    .await
    .unwrap();
    w_cli.conn.send(SyncMessage::Heartbeat(111)).unwrap();
    assert_eq!(w_cli.rx.recv().await.unwrap(), SyncMessage::Heartbeat(222));
    w_task.await.unwrap();
}
