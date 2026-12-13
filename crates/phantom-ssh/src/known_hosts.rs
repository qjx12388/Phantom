use std::borrow::Cow;
use std::path::{Path, PathBuf};

use russh::keys::{
    PublicKey, PublicKeyOrCertificate, check_known_hosts_path, known_hosts::learn_known_hosts_path,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostKeyDecision {
    Accepted,
    RejectedMismatch,
    RejectedUnknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKeyPolicy {
    /// Rejects any server not already recorded in `known_hosts`.
    Strict,
    /// Records an unseen host key on first contact, while ALWAYS rejecting changed keys.
    TrustOnFirstUse,
}

pub fn default_known_hosts_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".ssh")
        .join("known_hosts")
}

/// Validates a server host key or certificate against `known_hosts`.
pub fn verify_server_key_with_path(
    host: &str,
    port: u16,
    server_key: &PublicKeyOrCertificate,
    policy: HostKeyPolicy,
    known_hosts_path: &Path,
) -> HostKeyDecision {
    let pubkey: Cow<'_, PublicKey> = match server_key {
        PublicKeyOrCertificate::PublicKey { key, .. } => Cow::Borrowed(key),
        PublicKeyOrCertificate::Certificate(cert) => {
            Cow::Owned(PublicKey::new(cert.public_key().clone(), String::new()))
        }
    };

    match check_known_hosts_path(host, port, pubkey.as_ref(), known_hosts_path) {
        Ok(true) => HostKeyDecision::Accepted,
        Ok(false) => match policy {
            HostKeyPolicy::Strict => HostKeyDecision::RejectedUnknown,
            HostKeyPolicy::TrustOnFirstUse => {
                if let Some(parent) = known_hosts_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if learn_known_hosts_path(host, port, pubkey.as_ref(), known_hosts_path).is_ok() {
                    HostKeyDecision::Accepted
                } else {
                    HostKeyDecision::RejectedUnknown
                }
            }
        },
        Err(_) => HostKeyDecision::RejectedMismatch,
    }
}
