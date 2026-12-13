pub mod crdt;
pub mod crypto;
pub mod protocol;
pub mod transport;

pub use crdt::{CrdtEntry, HlcTimestamp, Namespace, StateStore};
pub use crypto::{
    CipherChannel, CryptoError, DeviceIdentity, OpenHalf, PeerTrust, SealHalf,
    device_id_from_pubkey, fingerprint_from_pubkey,
};
pub use protocol::{
    ProtocolError, SessionKind, SessionSummary, SyncMessage, decode_message, encode_message,
};
pub use transport::{
    QuicServer, SyncClientConn, SyncSession, TransportError, WsServer, connect_quic, connect_ws,
    ensure_rustls_ring_provider, smart_connect,
};
