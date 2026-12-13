use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use phantom_pty::{LocalPty, PtyError};
use phantom_ssh::{SshClient, SshError, SshShellEvent, SshWriteCmd};
use phantom_sync::{SessionKind, SessionSummary};
use phantom_vt::Terminal;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc};

const MAX_OUTPUT_RING_BYTES: usize = 256 * 1024;

#[derive(Debug, Error)]
pub enum MuxError {
    #[error("session {0} not found")]
    NotFound(u64),
    #[error("PTY error: {0}")]
    Pty(#[from] PtyError),
    #[error("SSH error: {0}")]
    Ssh(#[from] SshError),
}

#[derive(Clone, Debug)]
pub enum MuxEvent {
    Output { seq: u64, bytes: Vec<u8> },
    Closed { exit_code: Option<u32> },
}

enum SessionBackend {
    LocalPty(Arc<LocalPty>),
    Ssh(mpsc::UnboundedSender<SshWriteCmd>),
}

pub struct ManagedSession {
    pub id: u64,
    pub name: String,
    pub kind: SessionKind,
    terminal: Mutex<Terminal>,
    backend: SessionBackend,
    clients: Mutex<HashMap<u64, (u16, u16)>>,
    output_ring: Mutex<OutputRing>,
    seq: AtomicU64,
    events_tx: broadcast::Sender<MuxEvent>,
}

struct OutputRing {
    chunks: VecDeque<(u64, Vec<u8>)>,
    total_bytes: usize,
}

impl OutputRing {
    fn new() -> Self {
        Self {
            chunks: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn push(&mut self, seq: u64, bytes: Vec<u8>) {
        self.total_bytes += bytes.len();
        self.chunks.push_back((seq, bytes));
        while self.total_bytes > MAX_OUTPUT_RING_BYTES {
            if let Some((_, dropped)) = self.chunks.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(dropped.len());
            } else {
                break;
            }
        }
    }
}

impl ManagedSession {
    fn push_output(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let replies = if let Ok(mut term) = self.terminal.lock() {
            term.feed(&bytes);
            std::mem::take(&mut term.pending_replies)
        } else {
            Vec::new()
        };
        for reply in replies {
            let _ = self.send_input(&reply);
        }
        if let Ok(mut ring) = self.output_ring.lock() {
            ring.push(seq, bytes.clone());
        }
        let _ = self.events_tx.send(MuxEvent::Output { seq, bytes });
    }

    fn mark_closed(&self, exit_code: Option<u32>) {
        let _ = self.events_tx.send(MuxEvent::Closed { exit_code });
    }

    pub fn send_input(&self, bytes: &[u8]) -> Result<(), MuxError> {
        match &self.backend {
            SessionBackend::LocalPty(pty) => pty.write_bytes(bytes)?,
            SessionBackend::Ssh(tx) => {
                let _ = tx.send(SshWriteCmd::Input(bytes.to_vec()));
            }
        }
        Ok(())
    }

    fn apply_negotiated_size(&self) -> Result<(), MuxError> {
        let (cols, rows) = {
            let clients = self.clients.lock().unwrap();
            if clients.is_empty() {
                return Ok(());
            }
            let min_c = clients.values().map(|&(c, _)| c).min().unwrap_or(80).max(1);
            let min_r = clients.values().map(|&(_, r)| r).min().unwrap_or(24).max(1);
            (min_c, min_r)
        };

        if let Ok(mut term) = self.terminal.lock()
            && (term.cols() != cols || term.rows() != rows)
        {
            term.resize(cols, rows);
        }
        match &self.backend {
            SessionBackend::LocalPty(pty) => pty.resize(cols, rows)?,
            SessionBackend::Ssh(tx) => {
                let _ = tx.send(SshWriteCmd::Resize { cols, rows });
            }
        }
        Ok(())
    }

    pub fn summary(&self) -> SessionSummary {
        let (cols, rows, title) = {
            let term = self.terminal.lock().unwrap();
            (term.cols(), term.rows(), term.title.clone())
        };
        let attached_clients = self.clients.lock().unwrap().len();
        SessionSummary {
            session_id: self.id,
            name: self.name.clone(),
            kind: self.kind.clone(),
            cols,
            rows,
            attached_clients,
            title,
        }
    }
}

/// Persistent session multiplexer managing local PTYs and SSH backends across multiple synced devices.
pub struct MuxEngine {
    sessions: RwLock<HashMap<u64, Arc<ManagedSession>>>,
    next_session_id: AtomicU64,
}

impl Default for MuxEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MuxEngine {
    pub fn new() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            next_session_id: AtomicU64::new(1),
        }
    }

    pub fn create_local_session(
        &self,
        name: impl Into<String>,
        shell: Option<&str>,
        args: &[String],
        cols: u16,
        rows: u16,
        shell_integration: bool,
    ) -> Result<u64, MuxError> {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let (pty, mut reader) = LocalPty::spawn(shell, args, cols, rows, &[], shell_integration)?;
        let pty = Arc::new(pty);
        let id = self.next_session_id.fetch_add(1, Ordering::Relaxed);
        let (events_tx, _) = broadcast::channel(512);

        let session = Arc::new(ManagedSession {
            id,
            name: name.into(),
            kind: SessionKind::LocalShell,
            terminal: Mutex::new(Terminal::new(cols, rows)),
            backend: SessionBackend::LocalPty(pty.clone()),
            clients: Mutex::new(HashMap::new()),
            output_ring: Mutex::new(OutputRing::new()),
            seq: AtomicU64::new(0),
            events_tx,
        });

        self.sessions.write().unwrap().insert(id, session.clone());

        let sess_clone = session.clone();
        std::thread::Builder::new()
            .name(format!("phantom-mux-pty-{id}"))
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            let code = pty.try_wait();
                            sess_clone.mark_closed(code);
                            break;
                        }
                        Ok(n) => {
                            sess_clone.push_output(buf[..n].to_vec());
                        }
                    }
                }
            })
            .ok();

        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_ssh_session(
        &self,
        name: impl Into<String>,
        host: String,
        port: u16,
        user: String,
        ssh_client: &SshClient,
        cols: u16,
        rows: u16,
    ) -> Result<u64, MuxError> {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let shell = ssh_client.open_shell(cols, rows).await?;
        let (tx, mut rx) = shell.split_io();
        let id = self.next_session_id.fetch_add(1, Ordering::Relaxed);
        let (events_tx, _) = broadcast::channel(512);

        let session = Arc::new(ManagedSession {
            id,
            name: name.into(),
            kind: SessionKind::Ssh { host, port, user },
            terminal: Mutex::new(Terminal::new(cols, rows)),
            backend: SessionBackend::Ssh(tx),
            clients: Mutex::new(HashMap::new()),
            output_ring: Mutex::new(OutputRing::new()),
            seq: AtomicU64::new(0),
            events_tx,
        });

        self.sessions.write().unwrap().insert(id, session.clone());

        tokio::spawn(async move {
            let mut last_exit = None;
            while let Some(ev) = rx.recv().await {
                match ev {
                    SshShellEvent::Data(bytes) => session.push_output(bytes),
                    SshShellEvent::ExitStatus(code) => last_exit = Some(code),
                    SshShellEvent::Closed => {
                        session.mark_closed(last_exit);
                        break;
                    }
                }
            }
        });

        Ok(id)
    }

    pub fn attach(
        &self,
        session_id: u64,
        client_id: u64,
        cols: u16,
        rows: u16,
    ) -> Result<(Vec<u8>, broadcast::Receiver<MuxEvent>), MuxError> {
        let session = self
            .sessions
            .read()
            .unwrap()
            .get(&session_id)
            .cloned()
            .ok_or(MuxError::NotFound(session_id))?;

        session
            .clients
            .lock()
            .unwrap()
            .insert(client_id, (cols.max(1), rows.max(1)));
        let _ = session.apply_negotiated_size();

        let rx = session.events_tx.subscribe();
        let snapshot = session.terminal.lock().unwrap().export_snapshot();
        Ok((snapshot, rx))
    }

    pub fn detach(&self, session_id: u64, client_id: u64) {
        if let Some(session) = self.sessions.read().unwrap().get(&session_id).cloned() {
            session.clients.lock().unwrap().remove(&client_id);
            let _ = session.apply_negotiated_size();
        }
    }

    pub fn detach_client_all(&self, client_id: u64) {
        let sessions: Vec<_> = self.sessions.read().unwrap().values().cloned().collect();
        for s in sessions {
            if s.clients.lock().unwrap().remove(&client_id).is_some() {
                let _ = s.apply_negotiated_size();
            }
        }
    }

    pub fn send_input(&self, session_id: u64, bytes: &[u8]) -> Result<(), MuxError> {
        let session = self
            .sessions
            .read()
            .unwrap()
            .get(&session_id)
            .cloned()
            .ok_or(MuxError::NotFound(session_id))?;
        session.send_input(bytes)
    }

    pub fn resize_client(
        &self,
        session_id: u64,
        client_id: u64,
        cols: u16,
        rows: u16,
    ) -> Result<(), MuxError> {
        let session = self
            .sessions
            .read()
            .unwrap()
            .get(&session_id)
            .cloned()
            .ok_or(MuxError::NotFound(session_id))?;
        session
            .clients
            .lock()
            .unwrap()
            .insert(client_id, (cols.max(1), rows.max(1)));
        session.apply_negotiated_size()
    }

    pub fn list_sessions(&self) -> Vec<SessionSummary> {
        let sessions: Vec<_> = self.sessions.read().unwrap().values().cloned().collect();
        let mut out: Vec<_> = sessions.iter().map(|s| s.summary()).collect();
        out.sort_by_key(|s| s.session_id);
        out
    }

    pub fn get_session(&self, session_id: u64) -> Option<Arc<ManagedSession>> {
        self.sessions.read().unwrap().get(&session_id).cloned()
    }
}
