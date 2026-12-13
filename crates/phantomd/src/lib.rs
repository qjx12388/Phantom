use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use phantom_mux::{MuxEngine, MuxEvent};
use phantom_sync::{
    CrdtEntry, DeviceIdentity, PeerTrust, QuicServer, SessionKind, StateStore, SyncClientConn,
    SyncMessage, SyncSession, WsServer,
};
use tokio::sync::{RwLock, mpsc};
use tracing::{info, warn};

pub struct DaemonConfig {
    pub quic_addr: SocketAddr,
    pub ws_addr: SocketAddr,
    pub data_dir: PathBuf,
    pub trust: PeerTrust,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        let data_dir = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("phantomd");
        Self {
            quic_addr: "127.0.0.1:7420".parse().unwrap(),
            ws_addr: "127.0.0.1:7421".parse().unwrap(),
            data_dir,
            trust: PeerTrust::AcceptAnySigned,
        }
    }
}

pub struct DaemonHandle {
    pub quic_addr: SocketAddr,
    pub ws_addr: SocketAddr,
    pub identity: Arc<DeviceIdentity>,
    pub mux: Arc<MuxEngine>,
    pub state: Arc<Mutex<StateStore>>,
}

struct DaemonCtx {
    mux: Arc<MuxEngine>,
    state: Arc<Mutex<StateStore>>,
    state_path: PathBuf,
    next_client_id: AtomicU64,
    peers: RwLock<HashMap<u64, SyncClientConn>>,
}

pub async fn start_daemon(
    cfg: DaemonConfig,
) -> Result<DaemonHandle, Box<dyn std::error::Error + Send + Sync>> {
    std::fs::create_dir_all(&cfg.data_dir)?;
    let id_path = cfg.data_dir.join("identity.key");
    let state_path = cfg.data_dir.join("state.bin");
    let identity = Arc::new(DeviceIdentity::load_or_generate(&id_path)?);
    let state = Arc::new(Mutex::new(StateStore::load_or_new(
        &state_path,
        identity.device_id(),
    )));
    let mux = Arc::new(MuxEngine::new());

    let quic = QuicServer::bind(cfg.quic_addr)?;
    let quic_addr = quic.local_addr()?;
    let ws = WsServer::bind(cfg.ws_addr).await?;
    let ws_addr = ws.local_addr()?;

    let ctx = Arc::new(DaemonCtx {
        mux: mux.clone(),
        state: state.clone(),
        state_path,
        next_client_id: AtomicU64::new(1),
        peers: RwLock::new(HashMap::new()),
    });

    let trust_q = cfg.trust.clone();
    let id_q = identity.clone();
    let ctx_q = ctx.clone();
    tokio::spawn(async move {
        loop {
            match quic.accept(id_q.clone(), trust_q.clone()).await {
                Ok(sess) => {
                    let c = ctx_q.clone();
                    tokio::spawn(async move { handle_client(c, sess).await });
                }
                Err(e) => {
                    warn!("QUIC accept error: {e}");
                    break;
                }
            }
        }
    });

    let trust_w = cfg.trust;
    let id_w = identity.clone();
    let ctx_w = ctx.clone();
    tokio::spawn(async move {
        loop {
            match ws.accept(id_w.clone(), trust_w.clone()).await {
                Ok(sess) => {
                    let c = ctx_w.clone();
                    tokio::spawn(async move { handle_client(c, sess).await });
                }
                Err(e) => {
                    warn!("WS accept error: {e}");
                    break;
                }
            }
        }
    });

    info!(
        "phantomd listening on QUIC {quic_addr} and WebSocket {ws_addr} (fingerprint {})",
        identity.fingerprint()
    );

    Ok(DaemonHandle {
        quic_addr,
        ws_addr,
        identity,
        mux,
        state,
    })
}

async fn handle_client(ctx: Arc<DaemonCtx>, mut sess: SyncSession) {
    let client_id = ctx.next_client_id.fetch_add(1, Ordering::Relaxed);
    ctx.peers.write().await.insert(client_id, sess.conn.clone());

    // Push current CRDT snapshot immediately upon E2EE connect.
    let initial_entries = ctx.state.lock().unwrap().all_entries();
    if !initial_entries.is_empty() {
        let _ = sess.conn.send(SyncMessage::StateSync {
            entries: initial_entries,
        });
    }

    let mut attached_tasks: HashMap<u64, tokio::task::JoinHandle<()>> = HashMap::new();
    let (close_notify_tx, mut close_notify_rx) = mpsc::unbounded_channel::<u64>();

    loop {
        tokio::select! {
            Some(closed_sid) = close_notify_rx.recv() => {
                attached_tasks.remove(&closed_sid);
            }
            maybe_msg = sess.rx.recv() => {
                let Some(msg) = maybe_msg else { break; };
                match msg {
                    SyncMessage::StateSync { entries } => {
                        let applied: Vec<CrdtEntry> = {
                            let mut st = ctx.state.lock().unwrap();
                            let diff = st.merge(entries);
                            if !diff.is_empty() {
                                let _ = st.save_atomic(&ctx.state_path);
                            }
                            diff
                        };
                        if !applied.is_empty() {
                            let peers = ctx.peers.read().await;
                            for (&pid, peer) in peers.iter() {
                                if pid != client_id {
                                    let _ = peer.send(SyncMessage::StateSync {
                                        entries: applied.clone(),
                                    });
                                }
                            }
                        }
                    }
                    SyncMessage::ListSessionsReq => {
                        let sessions = ctx.mux.list_sessions();
                        let _ = sess.conn.send(SyncMessage::ListSessionsResp { sessions });
                    }
                    SyncMessage::CreateSession { name, kind, cols, rows } => {
                        match kind {
                            SessionKind::LocalShell => {
                                match ctx.mux.create_local_session(name, None, &[], cols, rows, true) {
                                    Ok(session_id) => {
                                        let _ = sess.conn.send(SyncMessage::CreateSessionResp { session_id });
                                    }
                                    Err(e) => {
                                        let _ = sess.conn.send(SyncMessage::Error(e.to_string()));
                                    }
                                }
                            }
                            SessionKind::Ssh { host, port, user } => {
                                let _ = sess.conn.send(SyncMessage::Error(format!(
                                    "remote daemon SSH creation requires profile auth ({user}@{host}:{port})"
                                )));
                            }
                        }
                    }
                    SyncMessage::AttachSession { session_id, cols, rows } => {
                        if let Some(prev) = attached_tasks.remove(&session_id) {
                            prev.abort();
                        }
                        match ctx.mux.attach(session_id, client_id, cols, rows) {
                            Ok((snap, mut ev_rx)) => {
                                let _ = sess.conn.send(SyncMessage::SessionSnapshot {
                                    session_id,
                                    lz4_vt_snapshot: snap,
                                });
                                let conn_fwd = sess.conn.clone();
                                let done_tx = close_notify_tx.clone();
                                let handle = tokio::spawn(async move {
                                    loop {
                                        match ev_rx.recv().await {
                                            Ok(MuxEvent::Output { seq, bytes }) => {
                                                if conn_fwd.send(SyncMessage::PtyOutput { session_id, seq, bytes }).is_err() {
                                                    break;
                                                }
                                            }
                                            Ok(MuxEvent::Closed { exit_code }) => {
                                                let _ = conn_fwd.send(SyncMessage::SessionClosed { session_id, exit_code });
                                                let _ = done_tx.send(session_id);
                                                break;
                                            }
                                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                                        }
                                    }
                                });
                                attached_tasks.insert(session_id, handle);
                            }
                            Err(e) => {
                                let _ = sess.conn.send(SyncMessage::Error(e.to_string()));
                            }
                        }
                    }
                    SyncMessage::DetachSession { session_id } => {
                        if let Some(h) = attached_tasks.remove(&session_id) {
                            h.abort();
                        }
                        ctx.mux.detach(session_id, client_id);
                    }
                    SyncMessage::PtyInput { session_id, bytes } => {
                        if let Err(e) = ctx.mux.send_input(session_id, &bytes) {
                            let _ = sess.conn.send(SyncMessage::Error(e.to_string()));
                        }
                    }
                    SyncMessage::Resize { session_id, cols, rows } => {
                        let _ = ctx.mux.resize_client(session_id, client_id, cols, rows);
                    }
                    SyncMessage::Heartbeat(n) => {
                        let _ = sess.conn.send(SyncMessage::Heartbeat(n));
                    }
                    _ => {}
                }
            }
        }
    }

    for (_, h) in attached_tasks {
        h.abort();
    }
    ctx.mux.detach_client_all(client_id);
    ctx.peers.write().await.remove(&client_id);
}

pub fn print_pairing_info(data_dir: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let id = DeviceIdentity::load_or_generate(&data_dir.join("identity.key"))?;
    let hex_pub: String = id
        .verifying_key_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!(
        "Device Fingerprint: {}\nPublic Key (Ed25519): {hex_pub}",
        id.fingerprint()
    ))
}
