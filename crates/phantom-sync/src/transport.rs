use std::net::SocketAddr;
use std::sync::{Arc, Once};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use phantom_config::SyncConfig;
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use quinn::rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime,
};
use quinn::rustls::{DigitallySignedStruct, SignatureScheme};
use quinn::{ClientConfig, Endpoint, RecvStream, SendStream, ServerConfig};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::crypto::{
    CryptoError, DeviceIdentity, HandshakePayload, OpenHalf, PeerTrust, PendingHandshake, SealHalf,
};
use crate::protocol::{ProtocolError, SyncMessage, decode_message, encode_message};

const MAX_WIRE_CIPHERTEXT: usize = 33 * 1024 * 1024;

static INIT_RUSTLS: Once = Once::new();

#[allow(deprecated)]
pub fn ensure_rustls_ring_provider() {
    INIT_RUSTLS.call_once(|| {
        let _ = quinn::rustls::crypto::ring::default_provider().install_default();
    });
}

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("QUIC error: {0}")]
    Quic(String),
    #[error("WebSocket error: {0}")]
    WebSocket(String),
    #[error("E2EE crypto error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("no sync endpoint reachable")]
    Unreachable,
    #[error("connection closed")]
    Closed,
}

/// TLS verifier that delegates peer identity authentication to our inner Ed25519+X25519 E2EE handshake,
/// allowing self-signed certs on LAN/relay servers while still checking TLS 1.3 handshake signatures.
#[derive(Debug)]
struct InnerE2eeTlsVerifier(quinn::rustls::crypto::WebPkiSupportedAlgorithms);

impl ServerCertVerifier for InnerE2eeTlsVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, quinn::rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, quinn::rustls::Error> {
        quinn::rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, quinn::rustls::Error> {
        quinn::rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// Handle for an established, mutually-authenticated E2EE sync connection (QUIC or WebSocket).
#[derive(Clone)]
pub struct SyncClientConn {
    tx: mpsc::UnboundedSender<SyncMessage>,
    pub peer_pubkey: [u8; 32],
}

impl SyncClientConn {
    pub fn send(&self, msg: SyncMessage) -> Result<(), TransportError> {
        self.tx.send(msg).map_err(|_| TransportError::Closed)
    }
}

pub struct SyncSession {
    pub conn: SyncClientConn,
    pub rx: mpsc::UnboundedReceiver<SyncMessage>,
}

/// QUIC listener accepting E2EE sync clients on a bound UDP address.
pub struct QuicServer {
    endpoint: Endpoint,
}

impl QuicServer {
    #[allow(deprecated)]
    pub fn bind(addr: SocketAddr) -> Result<Self, TransportError> {
        ensure_rustls_ring_provider();
        let cert =
            rcgen::generate_simple_self_signed(vec!["localhost".into(), "phantomd.local".into()])
                .map_err(|e| TransportError::Quic(e.to_string()))?;
        let cert_der: CertificateDer<'static> = cert.cert.der().clone();
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()));

        let mut tls_cfg = quinn::rustls::ServerConfig::builder_with_provider(Arc::new(
            quinn::rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&quinn::rustls::version::TLS13])
        .map_err(|e| TransportError::Quic(e.to_string()))?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)
        .map_err(|e| TransportError::Quic(e.to_string()))?;
        tls_cfg.max_early_data_size = u32::MAX;

        let quic_crypto =
            QuicServerConfig::try_from(tls_cfg).map_err(|e| TransportError::Quic(e.to_string()))?;
        let server_cfg = ServerConfig::with_crypto(Arc::new(quic_crypto));
        let endpoint = Endpoint::server(server_cfg, addr)?;
        Ok(Self { endpoint })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, TransportError> {
        Ok(self.endpoint.local_addr()?)
    }

    pub async fn accept(
        &self,
        identity: Arc<DeviceIdentity>,
        trust: PeerTrust,
    ) -> Result<SyncSession, TransportError> {
        let incoming = self.endpoint.accept().await.ok_or(TransportError::Closed)?;
        let connection = incoming
            .await
            .map_err(|e| TransportError::Quic(e.to_string()))?;
        let (send, recv) = connection
            .accept_bi()
            .await
            .map_err(|e| TransportError::Quic(e.to_string()))?;
        run_quic_e2ee_handshake(send, recv, &identity, &trust, false).await
    }
}

#[allow(deprecated)]
pub async fn connect_quic(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    trust: &PeerTrust,
) -> Result<SyncSession, TransportError> {
    ensure_rustls_ring_provider();
    let provider = Arc::new(quinn::rustls::crypto::ring::default_provider());
    let verifier = Arc::new(InnerE2eeTlsVerifier(
        provider.signature_verification_algorithms,
    ));
    let tls_cfg = quinn::rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&quinn::rustls::version::TLS13])
        .map_err(|e| TransportError::Quic(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let quic_crypto =
        QuicClientConfig::try_from(tls_cfg).map_err(|e| TransportError::Quic(e.to_string()))?;
    let mut endpoint = Endpoint::client("0.0.0.0:0".parse().unwrap())?;
    endpoint.set_default_client_config(ClientConfig::new(Arc::new(quic_crypto)));

    let conn = endpoint
        .connect(addr, "localhost")
        .map_err(|e| TransportError::Quic(e.to_string()))?
        .await
        .map_err(|e| TransportError::Quic(e.to_string()))?;
    let (send, recv) = conn
        .open_bi()
        .await
        .map_err(|e| TransportError::Quic(e.to_string()))?;

    // Keep endpoint alive in a detached task until session closes.
    let session = run_quic_e2ee_handshake(send, recv, identity, trust, true).await?;
    tokio::spawn(async move {
        let _keep_ep = endpoint;
        let _keep_conn = conn.closed().await;
    });
    Ok(session)
}

async fn run_quic_e2ee_handshake(
    mut send: SendStream,
    mut recv: RecvStream,
    identity: &DeviceIdentity,
    trust: &PeerTrust,
    is_initiator: bool,
) -> Result<SyncSession, TransportError> {
    let pending = PendingHandshake::start(identity, is_initiator);
    let hs_bytes =
        postcard::to_allocvec(&pending.payload).map_err(|_| CryptoError::MalformedHandshake)?;

    if is_initiator {
        write_len_frame(&mut send, &hs_bytes).await?;
        let peer_bytes = read_len_frame(&mut recv).await?;
        let peer_hs: HandshakePayload =
            postcard::from_bytes(&peer_bytes).map_err(|_| CryptoError::MalformedHandshake)?;
        let (cipher, peer_pubkey) = pending.finish(&peer_hs, trust)?;
        return Ok(spawn_quic_pumps(
            send,
            recv,
            cipher.into_halves(),
            peer_pubkey,
        ));
    }

    let peer_bytes = read_len_frame(&mut recv).await?;
    let peer_hs: HandshakePayload =
        postcard::from_bytes(&peer_bytes).map_err(|_| CryptoError::MalformedHandshake)?;
    write_len_frame(&mut send, &hs_bytes).await?;
    let (cipher, peer_pubkey) = pending.finish(&peer_hs, trust)?;
    Ok(spawn_quic_pumps(
        send,
        recv,
        cipher.into_halves(),
        peer_pubkey,
    ))
}

fn spawn_quic_pumps(
    mut send: SendStream,
    mut recv: RecvStream,
    (mut seal, mut open): (SealHalf, OpenHalf),
    peer_pubkey: [u8; 32],
) -> SyncSession {
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<SyncMessage>();
    let (in_tx, in_rx) = mpsc::unbounded_channel::<SyncMessage>();

    tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let Ok(plain) = encode_message(&msg) else {
                break;
            };
            let Ok(ct) = seal.seal(&plain) else {
                break;
            };
            if write_len_frame(&mut send, &ct).await.is_err() {
                break;
            }
        }
        let _ = send.finish();
    });

    tokio::spawn(async move {
        while let Ok(ct) = read_len_frame(&mut recv).await {
            let Ok(plain) = open.open(&ct) else {
                break;
            };
            let Ok(msg) = decode_message(&plain) else {
                break;
            };
            if in_tx.send(msg).is_err() {
                break;
            }
        }
    });

    SyncSession {
        conn: SyncClientConn {
            tx: out_tx,
            peer_pubkey,
        },
        rx: in_rx,
    }
}

/// WebSocket fallback listener speaking the exact same E2EE binary protocol.
pub struct WsServer {
    listener: TcpListener,
}

impl WsServer {
    pub async fn bind(addr: SocketAddr) -> Result<Self, TransportError> {
        let listener = TcpListener::bind(addr).await?;
        Ok(Self { listener })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, TransportError> {
        Ok(self.listener.local_addr()?)
    }

    pub async fn accept(
        &self,
        identity: Arc<DeviceIdentity>,
        trust: PeerTrust,
    ) -> Result<SyncSession, TransportError> {
        let (stream, _) = self.listener.accept().await?;
        let ws = tokio_tungstenite::accept_async(stream)
            .await
            .map_err(|e| TransportError::WebSocket(e.to_string()))?;
        run_ws_e2ee_handshake(ws, &identity, &trust, false).await
    }
}

pub async fn connect_ws(
    url: &str,
    identity: &DeviceIdentity,
    trust: &PeerTrust,
) -> Result<SyncSession, TransportError> {
    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| TransportError::WebSocket(e.to_string()))?;
    run_ws_e2ee_handshake(ws, identity, trust, true).await
}

async fn run_ws_e2ee_handshake<S>(
    ws: tokio_tungstenite::WebSocketStream<S>,
    identity: &DeviceIdentity,
    trust: &PeerTrust,
    is_initiator: bool,
) -> Result<SyncSession, TransportError>
where
    S: AsyncReadExt + AsyncWriteExt + Unpin + Send + 'static,
{
    let (mut sink, mut stream) = ws.split();
    let pending = PendingHandshake::start(identity, is_initiator);
    let hs_bytes =
        postcard::to_allocvec(&pending.payload).map_err(|_| CryptoError::MalformedHandshake)?;

    let peer_bytes = if is_initiator {
        sink.send(Message::Binary(hs_bytes.into()))
            .await
            .map_err(|e| TransportError::WebSocket(e.to_string()))?;
        read_ws_bin(&mut stream).await?
    } else {
        let pb = read_ws_bin(&mut stream).await?;
        sink.send(Message::Binary(hs_bytes.into()))
            .await
            .map_err(|e| TransportError::WebSocket(e.to_string()))?;
        pb
    };

    let peer_hs: HandshakePayload =
        postcard::from_bytes(&peer_bytes).map_err(|_| CryptoError::MalformedHandshake)?;
    let (cipher, peer_pubkey) = pending.finish(&peer_hs, trust)?;
    let (mut seal, mut open) = cipher.into_halves();

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<SyncMessage>();
    let (in_tx, in_rx) = mpsc::unbounded_channel::<SyncMessage>();

    tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let Ok(plain) = encode_message(&msg) else {
                break;
            };
            let Ok(ct) = seal.seal(&plain) else {
                break;
            };
            if sink.send(Message::Binary(ct.into())).await.is_err() {
                break;
            }
        }
    });

    tokio::spawn(async move {
        while let Ok(ct) = read_ws_bin(&mut stream).await {
            let Ok(plain) = open.open(&ct) else {
                break;
            };
            let Ok(msg) = decode_message(&plain) else {
                break;
            };
            if in_tx.send(msg).is_err() {
                break;
            }
        }
    });

    Ok(SyncSession {
        conn: SyncClientConn {
            tx: out_tx,
            peer_pubkey,
        },
        rx: in_rx,
    })
}

async fn read_ws_bin<S>(
    stream: &mut futures_util::stream::SplitStream<tokio_tungstenite::WebSocketStream<S>>,
) -> Result<Vec<u8>, TransportError>
where
    S: AsyncReadExt + AsyncWriteExt + Unpin + Send + 'static,
{
    while let Some(item) = stream.next().await {
        match item.map_err(|e| TransportError::WebSocket(e.to_string()))? {
            Message::Binary(bytes) => return Ok(bytes.to_vec()),
            Message::Close(_) => return Err(TransportError::Closed),
            _ => {}
        }
    }
    Err(TransportError::Closed)
}

async fn write_len_frame(send: &mut SendStream, bytes: &[u8]) -> Result<(), TransportError> {
    let len = u32::try_from(bytes.len()).map_err(|_| ProtocolError::TooLarge)?;
    send.write_all(&len.to_le_bytes())
        .await
        .map_err(|e| TransportError::Quic(e.to_string()))?;
    send.write_all(bytes)
        .await
        .map_err(|e| TransportError::Quic(e.to_string()))?;
    Ok(())
}

async fn read_len_frame(recv: &mut RecvStream) -> Result<Vec<u8>, TransportError> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| TransportError::Quic(e.to_string()))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_WIRE_CIPHERTEXT {
        return Err(TransportError::Protocol(ProtocolError::TooLarge));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .map_err(|e| TransportError::Quic(e.to_string()))?;
    Ok(buf)
}

/// Connects to the best available sync endpoint: LAN QUIC -> Remote QUIC -> WebSocket fallback.
pub async fn smart_connect(
    cfg: &SyncConfig,
    identity: &DeviceIdentity,
    trust: &PeerTrust,
) -> Result<SyncSession, TransportError> {
    if let Some(lan) = &cfg.lan_addr
        && let Ok(addr) = lan.parse::<SocketAddr>()
        && let Ok(Ok(sess)) = tokio::time::timeout(
            Duration::from_millis(300),
            connect_quic(addr, identity, trust),
        )
        .await
    {
        return Ok(sess);
    }

    if let Some(remote) = &cfg.remote_addr
        && let Ok(addr) = remote.parse::<SocketAddr>()
        && let Ok(Ok(sess)) = tokio::time::timeout(
            Duration::from_millis(2000),
            connect_quic(addr, identity, trust),
        )
        .await
    {
        return Ok(sess);
    }

    if let Some(ws_url) = &cfg.ws_fallback_url
        && let Ok(Ok(sess)) = tokio::time::timeout(
            Duration::from_millis(2000),
            connect_ws(ws_url, identity, trust),
        )
        .await
    {
        return Ok(sess);
    }

    Err(TransportError::Unreachable)
}

/// Unused-import guard for `TcpStream` when only `TcpListener` is used in WS server.
#[allow(dead_code)]
type _TcpStreamAlias = TcpStream;
