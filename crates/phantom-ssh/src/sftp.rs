use russh_sftp::client::SftpSession;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::SshError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

pub struct SftpClient {
    inner: SftpSession,
}

impl SftpClient {
    pub(crate) fn from_session(inner: SftpSession) -> Self {
        Self { inner }
    }

    pub async fn list_dir(&self, path: &str) -> Result<Vec<RemoteEntry>, SshError> {
        let entries = self
            .inner
            .read_dir(path)
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        let mut out = Vec::new();
        for entry in entries {
            let meta = entry.metadata();
            out.push(RemoteEntry {
                name: entry.file_name(),
                is_dir: meta.is_dir(),
                size: meta.size.unwrap_or(0),
            });
        }
        Ok(out)
    }

    pub async fn read_file(&self, path: &str, max_bytes: usize) -> Result<Vec<u8>, SshError> {
        let mut file = self
            .inner
            .open(path)
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        let mut buf = Vec::new();
        let mut chunk = vec![0u8; 32 * 1024];
        loop {
            let n = file.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            if buf.len() + n > max_bytes {
                return Err(SshError::Sftp(format!(
                    "remote file exceeds {max_bytes} byte limit"
                )));
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        Ok(buf)
    }

    pub async fn write_file(&self, path: &str, data: &[u8]) -> Result<(), SshError> {
        let mut file = self
            .inner
            .create(path)
            .await
            .map_err(|e| SshError::Sftp(e.to_string()))?;
        file.write_all(data).await?;
        file.flush().await?;
        Ok(())
    }
}
