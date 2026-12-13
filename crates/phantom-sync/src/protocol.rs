use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::crdt::CrdtEntry;

const FLAG_LZ4: u8 = 1 << 0;
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("frame serialization error: {0}")]
    Encode(String),
    #[error("frame exceeds maximum size")]
    TooLarge,
    #[error("malformed frame")]
    Malformed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionKind {
    LocalShell,
    Ssh {
        host: String,
        port: u16,
        user: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub session_id: u64,
    pub name: String,
    pub kind: SessionKind,
    pub cols: u16,
    pub rows: u16,
    pub attached_clients: usize,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncMessage {
    StateSync {
        entries: Vec<CrdtEntry>,
    },
    ListSessionsReq,
    ListSessionsResp {
        sessions: Vec<SessionSummary>,
    },
    CreateSession {
        name: String,
        kind: SessionKind,
        cols: u16,
        rows: u16,
    },
    CreateSessionResp {
        session_id: u64,
    },
    AttachSession {
        session_id: u64,
        cols: u16,
        rows: u16,
    },
    DetachSession {
        session_id: u64,
    },
    SessionSnapshot {
        session_id: u64,
        lz4_vt_snapshot: Vec<u8>,
    },
    PtyOutput {
        session_id: u64,
        seq: u64,
        bytes: Vec<u8>,
    },
    PtyInput {
        session_id: u64,
        bytes: Vec<u8>,
    },
    Resize {
        session_id: u64,
        cols: u16,
        rows: u16,
    },
    SessionClosed {
        session_id: u64,
        exit_code: Option<u32>,
    },
    Heartbeat(u64),
    Error(String),
}

pub fn encode_message(msg: &SyncMessage) -> Result<Vec<u8>, ProtocolError> {
    let raw = postcard::to_allocvec(msg).map_err(|e| ProtocolError::Encode(e.to_string()))?;
    if raw.len() > 256 {
        let compressed = lz4_flex::compress_prepend_size(&raw);
        if compressed.len() < raw.len() {
            let mut out = Vec::with_capacity(1 + compressed.len());
            out.push(FLAG_LZ4);
            out.extend_from_slice(&compressed);
            return Ok(out);
        }
    }
    let mut out = Vec::with_capacity(1 + raw.len());
    out.push(0);
    out.extend_from_slice(&raw);
    Ok(out)
}

pub fn decode_message(frame: &[u8]) -> Result<SyncMessage, ProtocolError> {
    let (&flags, body) = frame.split_first().ok_or(ProtocolError::Malformed)?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    if (flags & FLAG_LZ4) != 0 {
        let decompressed =
            lz4_flex::decompress_size_prepended(body).map_err(|_| ProtocolError::Malformed)?;
        if decompressed.len() > MAX_FRAME_BYTES {
            return Err(ProtocolError::TooLarge);
        }
        postcard::from_bytes(&decompressed).map_err(|_| ProtocolError::Malformed)
    } else {
        postcard::from_bytes(body).map_err(|_| ProtocolError::Malformed)
    }
}
