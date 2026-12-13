pub mod known_hosts;
pub mod sftp;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use phantom_config::SshProfile;
use russh::client::{self, AuthResult, Handle};
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate, load_secret_key};
use russh::{Channel, ChannelMsg};
use russh_sftp::client::SftpSession;
use thiserror::Error;
use tokio::sync::mpsc;

use known_hosts::{
    HostKeyDecision, HostKeyPolicy, default_known_hosts_path, verify_server_key_with_path,
};
use sftp::SftpClient;

#[derive(Debug, Error)]
pub enum SshError {
    #[error("SSH connection failed: {0}")]
    Connect(String),
    #[error("SSH authentication rejected")]
    AuthRejected,
    #[error("SSH host key verification failed: {0}")]
    HostKeyRejected(String),
    #[error("SSH key load error: {0}")]
    KeyLoad(String),
    #[error("SFTP error: {0}")]
    Sftp(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug)]
pub enum SshAuthMethod {
    KeyFile {
        path: PathBuf,
        passphrase: Option<String>,
    },
    Password(String),
}

#[derive(Clone, Debug)]
pub enum SshShellEvent {
    Data(Vec<u8>),
    ExitStatus(u32),
    Closed,
}

struct ClientHandler {
    host: String,
    port: u16,
    policy: HostKeyPolicy,
    known_hosts_path: PathBuf,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let decision = verify_server_key_with_path(
            &self.host,
            self.port,
            server_public_key,
            self.policy,
            &self.known_hosts_path,
        );
        Ok(decision == HostKeyDecision::Accepted)
    }
}

pub struct SshClient {
    session: Handle<ClientHandler>,
}

pub struct SshShellSession {
    channel: Channel<client::Msg>,
}

impl SshClient {
    pub async fn connect(
        profile: &SshProfile,
        auth: SshAuthMethod,
        policy: HostKeyPolicy,
        known_hosts_override: Option<&Path>,
    ) -> Result<Self, SshError> {
        let config = Arc::new(client::Config {
            inactivity_timeout: Some(Duration::from_secs(600)),
            keepalive_interval: Some(Duration::from_secs(15)),
            ..Default::default()
        });
        let known_hosts_path = known_hosts_override
            .map(Path::to_path_buf)
            .unwrap_or_else(default_known_hosts_path);
        let handler = ClientHandler {
            host: profile.host.clone(),
            port: profile.port,
            policy,
            known_hosts_path,
        };

        let mut session = client::connect(config, (profile.host.as_str(), profile.port), handler)
            .await
            .map_err(|e| SshError::Connect(e.to_string()))?;

        let auth_res = match auth {
            SshAuthMethod::KeyFile { path, passphrase } => {
                let key = load_secret_key(&path, passphrase.as_deref())
                    .map_err(|e| SshError::KeyLoad(e.to_string()))?;
                let hash_alg = session
                    .best_supported_rsa_hash()
                    .await
                    .ok()
                    .flatten()
                    .flatten();
                let pk = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
                session
                    .authenticate_publickey(&profile.user, pk)
                    .await
                    .map_err(|e| SshError::Connect(e.to_string()))?
            }
            SshAuthMethod::Password(pw) => session
                .authenticate_password(&profile.user, pw)
                .await
                .map_err(|e| SshError::Connect(e.to_string()))?,
        };

        if !matches!(auth_res, AuthResult::Success) {
            return Err(SshError::AuthRejected);
        }

        Ok(Self { session })
    }

    pub async fn open_shell(&self, cols: u16, rows: u16) -> Result<SshShellSession, SshError> {
        let channel = self
            .session
            .channel_open_session()
            .await
            .map_err(|e| SshError::Connect(e.to_string()))?;
        channel
            .request_pty(
                false,
                "xterm-256color",
                cols.max(1) as u32,
                rows.max(1) as u32,
                0,
                0,
                &[],
            )
            .await
            .map_err(|e| SshError::Connect(e.to_string()))?;
        channel
            .request_shell(true)
            .await
            .map_err(|e| SshError::Connect(e.to_string()))?;
        Ok(SshShellSession { channel })
    }

    pub async fn open_sftp(&self) -> Result<SftpClient, SshError> {
        let channel = self
            .session
            .channel_open_session()
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        Ok(SftpClient::from_session(sftp))
    }
}

impl SshShellSession {
    pub fn split_io(
        mut self,
    ) -> (
        mpsc::UnboundedSender<SshWriteCmd>,
        mpsc::UnboundedReceiver<SshShellEvent>,
    ) {
        let (tx_in, mut rx_in) = mpsc::unbounded_channel::<SshWriteCmd>();
        let (tx_out, rx_out) = mpsc::unbounded_channel::<SshShellEvent>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(cmd) = rx_in.recv() => {
                        match cmd {
                            SshWriteCmd::Input(bytes) => {
                                if self.channel.data(&bytes[..]).await.is_err() {
                                    break;
                                }
                            }
                            SshWriteCmd::Resize { cols, rows } => {
                                let _ = self.channel.window_change(cols as u32, rows as u32, 0, 0).await;
                            }
                            SshWriteCmd::Close => {
                                let _ = self.channel.eof().await;
                                break;
                            }
                        }
                    }
                    msg = self.channel.wait() => {
                        match msg {
                            Some(ChannelMsg::Data { data }) => {
                                let _ = tx_out.send(SshShellEvent::Data(data.to_vec()));
                            }
                            Some(ChannelMsg::ExtendedData { data, .. }) => {
                                let _ = tx_out.send(SshShellEvent::Data(data.to_vec()));
                            }
                            Some(ChannelMsg::ExitStatus { exit_status }) => {
                                let _ = tx_out.send(SshShellEvent::ExitStatus(exit_status));
                            }
                            Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                                let _ = tx_out.send(SshShellEvent::Closed);
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        });

        (tx_in, rx_out)
    }
}

#[derive(Clone, Debug)]
pub enum SshWriteCmd {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Close,
}
