use std::collections::HashSet;
use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use x25519_dalek::{EphemeralSecret, PublicKey as X25519Public};

const DOMAIN_SEP: &[u8] = b"phantom-e2ee-handshake-v1";

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("invalid peer signature")]
    InvalidSignature,
    #[error("untrusted peer device {0}")]
    UntrustedPeer(String),
    #[error("AEAD encryption/decryption failed")]
    AeadFailed,
    #[error("malformed handshake message")]
    MalformedHandshake,
    #[error("key persistence I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Long-term Ed25519 device identity used for mutual authentication and E2EE key exchange.
#[derive(Clone)]
pub struct DeviceIdentity {
    signing: SigningKey,
}

impl DeviceIdentity {
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        let signing = SigningKey::generate(&mut csprng);
        Self { signing }
    }

    pub fn load_or_generate(path: &Path) -> Result<Self, CryptoError> {
        if path.exists() {
            let bytes = std::fs::read(path)?;
            if bytes.len() == 32 {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&bytes);
                return Ok(Self {
                    signing: SigningKey::from_bytes(&arr),
                });
            }
        }
        let id = Self::generate();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, id.signing.to_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, path)?;
        Ok(id)
    }

    pub fn verifying_key_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn device_id(&self) -> [u8; 8] {
        device_id_from_pubkey(&self.verifying_key_bytes())
    }

    pub fn fingerprint(&self) -> String {
        fingerprint_from_pubkey(&self.verifying_key_bytes())
    }

    pub fn sign_ephemeral(&self, eph_pub: &[u8; 32]) -> Vec<u8> {
        let mut msg = Vec::with_capacity(DOMAIN_SEP.len() + 32);
        msg.extend_from_slice(DOMAIN_SEP);
        msg.extend_from_slice(eph_pub);
        self.signing.sign(&msg).to_bytes().to_vec()
    }
}

pub fn device_id_from_pubkey(pub_bytes: &[u8; 32]) -> [u8; 8] {
    let digest = Sha256::digest(pub_bytes);
    let mut id = [0u8; 8];
    id.copy_from_slice(&digest[..8]);
    id
}

pub fn fingerprint_from_pubkey(pub_bytes: &[u8; 32]) -> String {
    let digest = Sha256::digest(pub_bytes);
    format!(
        "{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7]
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HandshakePayload {
    pub identity_pub: [u8; 32],
    pub ephemeral_pub: [u8; 32],
    pub signature: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub enum PeerTrust {
    /// Trust any paired/verified identity in the explicit allowlist.
    AllowList(HashSet<[u8; 32]>),
    /// Accepts any valid Ed25519 signature (used for explicit pairing / local tests).
    #[default]
    AcceptAnySigned,
}

pub struct PendingHandshake {
    secret: EphemeralSecret,
    pub payload: HandshakePayload,
    is_initiator: bool,
}

impl PendingHandshake {
    pub fn start(identity: &DeviceIdentity, is_initiator: bool) -> Self {
        let secret = EphemeralSecret::random_from_rng(OsRng);
        let eph_pub = X25519Public::from(&secret).to_bytes();
        let signature = identity.sign_ephemeral(&eph_pub);
        let payload = HandshakePayload {
            identity_pub: identity.verifying_key_bytes(),
            ephemeral_pub: eph_pub,
            signature,
        };
        Self {
            secret,
            payload,
            is_initiator,
        }
    }

    pub fn finish(
        self,
        peer: &HandshakePayload,
        trust: &PeerTrust,
    ) -> Result<(CipherChannel, [u8; 32]), CryptoError> {
        let vk = VerifyingKey::from_bytes(&peer.identity_pub)
            .map_err(|_| CryptoError::MalformedHandshake)?;
        let sig_bytes: [u8; 64] = peer
            .signature
            .as_slice()
            .try_into()
            .map_err(|_| CryptoError::MalformedHandshake)?;
        let sig = Signature::from_bytes(&sig_bytes);

        let mut signed_msg = Vec::with_capacity(DOMAIN_SEP.len() + 32);
        signed_msg.extend_from_slice(DOMAIN_SEP);
        signed_msg.extend_from_slice(&peer.ephemeral_pub);
        vk.verify_strict(&signed_msg, &sig)
            .map_err(|_| CryptoError::InvalidSignature)?;

        if let PeerTrust::AllowList(allowed) = trust
            && !allowed.contains(&peer.identity_pub)
        {
            return Err(CryptoError::UntrustedPeer(fingerprint_from_pubkey(
                &peer.identity_pub,
            )));
        }

        let peer_x = X25519Public::from(peer.ephemeral_pub);
        let shared = self.secret.diffie_hellman(&peer_x);
        let hk = Hkdf::<Sha256>::new(Some(DOMAIN_SEP), shared.as_bytes());
        let mut c2s = [0u8; 32];
        let mut s2c = [0u8; 32];
        hk.expand(b"c2s", &mut c2s)
            .map_err(|_| CryptoError::MalformedHandshake)?;
        hk.expand(b"s2c", &mut s2c)
            .map_err(|_| CryptoError::MalformedHandshake)?;

        let (send_key, recv_key, send_dir, recv_dir) = if self.is_initiator {
            (c2s, s2c, *b"C->S", *b"S->C")
        } else {
            (s2c, c2s, *b"S->C", *b"C->S")
        };

        Ok((
            CipherChannel {
                send_cipher: ChaCha20Poly1305::new(Key::from_slice(&send_key)),
                recv_cipher: ChaCha20Poly1305::new(Key::from_slice(&recv_key)),
                send_dir,
                recv_dir,
                send_seq: 0,
                recv_seq: 0,
            },
            peer.identity_pub,
        ))
    }
}

/// Stateful directional ChaCha20-Poly1305 AEAD channel with monotonic sequence nonces.
pub struct CipherChannel {
    send_cipher: ChaCha20Poly1305,
    recv_cipher: ChaCha20Poly1305,
    send_dir: [u8; 4],
    recv_dir: [u8; 4],
    send_seq: u64,
    recv_seq: u64,
}

impl CipherChannel {
    pub fn into_halves(self) -> (SealHalf, OpenHalf) {
        (
            SealHalf {
                cipher: self.send_cipher,
                dir: self.send_dir,
                seq: self.send_seq,
            },
            OpenHalf {
                cipher: self.recv_cipher,
                dir: self.recv_dir,
                seq: self.recv_seq,
            },
        )
    }

    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let seq = self.send_seq;
        self.send_seq = self
            .send_seq
            .checked_add(1)
            .ok_or(CryptoError::AeadFailed)?;
        let nonce_bytes = make_nonce(self.send_dir, seq);
        self.send_cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
            .map_err(|_| CryptoError::AeadFailed)
    }

    pub fn open(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let seq = self.recv_seq;
        let nonce_bytes = make_nonce(self.recv_dir, seq);
        let pt = self
            .recv_cipher
            .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext)
            .map_err(|_| CryptoError::AeadFailed)?;
        self.recv_seq = seq.checked_add(1).ok_or(CryptoError::AeadFailed)?;
        Ok(pt)
    }

    pub fn send_seq(&self) -> u64 {
        self.send_seq
    }

    pub fn recv_seq(&self) -> u64 {
        self.recv_seq
    }
}

#[inline]
fn make_nonce(dir: [u8; 4], seq: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[..4].copy_from_slice(&dir);
    out[4..12].copy_from_slice(&seq.to_le_bytes());
    out
}

pub struct SealHalf {
    cipher: ChaCha20Poly1305,
    dir: [u8; 4],
    seq: u64,
}

impl SealHalf {
    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let seq = self.seq;
        self.seq = self.seq.checked_add(1).ok_or(CryptoError::AeadFailed)?;
        let nonce_bytes = make_nonce(self.dir, seq);
        self.cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
            .map_err(|_| CryptoError::AeadFailed)
    }
}

pub struct OpenHalf {
    cipher: ChaCha20Poly1305,
    dir: [u8; 4],
    seq: u64,
}

impl OpenHalf {
    pub fn open(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let seq = self.seq;
        let nonce_bytes = make_nonce(self.dir, seq);
        let pt = self
            .cipher
            .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext)
            .map_err(|_| CryptoError::AeadFailed)?;
        self.seq = seq.checked_add(1).ok_or(CryptoError::AeadFailed)?;
        Ok(pt)
    }
}
