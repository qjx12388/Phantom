use phantom_ssh::known_hosts::{HostKeyDecision, HostKeyPolicy, verify_server_key_with_path};
use russh::keys::{PublicKey, PublicKeyOrCertificate};

#[test]
fn strict_and_tofu_known_hosts_reject_mitm_mismatch() {
    let dir = std::env::temp_dir().join(format!("phantom-ssh-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let kh_path = dir.join("known_hosts");

    let key1 = PublicKey::from_openssh(
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ",
    )
    .unwrap();
    let key2 = PublicKey::from_openssh(
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF",
    )
    .unwrap();

    let cert_or_key1 = PublicKeyOrCertificate::from(key1);
    let cert_or_key2 = PublicKeyOrCertificate::from(key2);

    // Strict mode rejects unknown host
    assert_eq!(
        verify_server_key_with_path(
            "example.internal",
            2222,
            &cert_or_key1,
            HostKeyPolicy::Strict,
            &kh_path,
        ),
        HostKeyDecision::RejectedUnknown
    );

    // TOFU learns key1 on first contact
    assert_eq!(
        verify_server_key_with_path(
            "example.internal",
            2222,
            &cert_or_key1,
            HostKeyPolicy::TrustOnFirstUse,
            &kh_path,
        ),
        HostKeyDecision::Accepted
    );

    // Matching key accepted even in Strict mode
    assert_eq!(
        verify_server_key_with_path(
            "example.internal",
            2222,
            &cert_or_key1,
            HostKeyPolicy::Strict,
            &kh_path,
        ),
        HostKeyDecision::Accepted
    );

    // Different key for same host ALWAYS rejected even in TOFU mode
    assert_eq!(
        verify_server_key_with_path(
            "example.internal",
            2222,
            &cert_or_key2,
            HostKeyPolicy::TrustOnFirstUse,
            &kh_path,
        ),
        HostKeyDecision::RejectedMismatch
    );

    let _ = std::fs::remove_dir_all(&dir);
}
