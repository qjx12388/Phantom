use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HlcTimestamp {
    pub physical_ms: u64,
    pub logical: u16,
    pub device_id: [u8; 8],
}

impl HlcTimestamp {
    pub fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    pub fn tick(&mut self) -> Self {
        let wall = Self::now_ms();
        if wall > self.physical_ms {
            self.physical_ms = wall;
            self.logical = 0;
        } else {
            self.logical = self.logical.saturating_add(1);
        }
        *self
    }

    pub fn observe(&mut self, remote: Self) {
        let wall = Self::now_ms();
        if wall > self.physical_ms && wall > remote.physical_ms {
            self.physical_ms = wall;
            self.logical = 0;
        } else if self.physical_ms == remote.physical_ms {
            self.logical = self.logical.max(remote.logical).saturating_add(1);
        } else if remote.physical_ms > self.physical_ms {
            self.physical_ms = remote.physical_ms;
            self.logical = remote.logical.saturating_add(1);
        } else {
            self.logical = self.logical.saturating_add(1);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Namespace {
    Config,
    Theme,
    Workspace,
    SshProfile,
    Snippet,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrdtEntry {
    pub namespace: Namespace,
    pub key: String,
    pub value: Option<Vec<u8>>,
    pub ts: HlcTimestamp,
}

/// Convergent Last-Write-Wins (LWW) CRDT store backed by Hybrid Logical Clocks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StateStore {
    entries: BTreeMap<(Namespace, String), CrdtEntry>,
    clock: HlcTimestamp,
}

impl StateStore {
    pub fn new(device_id: [u8; 8]) -> Self {
        Self {
            entries: BTreeMap::new(),
            clock: HlcTimestamp {
                physical_ms: HlcTimestamp::now_ms(),
                logical: 0,
                device_id,
            },
        }
    }

    pub fn set(
        &mut self,
        namespace: Namespace,
        key: impl Into<String>,
        value: Vec<u8>,
    ) -> CrdtEntry {
        let ts = self.clock.tick();
        let key_s = key.into();
        let entry = CrdtEntry {
            namespace,
            key: key_s.clone(),
            value: Some(value),
            ts,
        };
        self.entries.insert((namespace, key_s), entry.clone());
        entry
    }

    pub fn delete(&mut self, namespace: Namespace, key: impl Into<String>) -> CrdtEntry {
        let ts = self.clock.tick();
        let key_s = key.into();
        let entry = CrdtEntry {
            namespace,
            key: key_s.clone(),
            value: None,
            ts,
        };
        self.entries.insert((namespace, key_s), entry.clone());
        entry
    }

    pub fn get(&self, namespace: Namespace, key: &str) -> Option<&[u8]> {
        self.entries
            .get(&(namespace, key.to_owned()))
            .and_then(|e| e.value.as_deref())
    }

    pub fn list_namespace(&self, namespace: Namespace) -> Vec<(&str, &[u8])> {
        self.entries
            .iter()
            .filter(|((ns, _), e)| *ns == namespace && e.value.is_some())
            .filter_map(|((_, k), e)| e.value.as_deref().map(|v| (k.as_str(), v)))
            .collect()
    }

    pub fn all_entries(&self) -> Vec<CrdtEntry> {
        self.entries.values().cloned().collect()
    }

    /// Commutative, associative, idempotent merge returning entries that actually updated local state.
    pub fn merge(&mut self, incoming: Vec<CrdtEntry>) -> Vec<CrdtEntry> {
        let mut applied = Vec::new();
        for entry in incoming {
            self.clock.observe(entry.ts);
            let k = (entry.namespace, entry.key.clone());
            let should_apply = match self.entries.get(&k) {
                Some(existing) => entry.ts > existing.ts,
                None => true,
            };
            if should_apply {
                self.entries.insert(k, entry.clone());
                applied.push(entry);
            }
        }
        applied
    }

    pub fn save_atomic(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let raw = postcard::to_allocvec(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("bin.tmp");
        std::fs::write(&tmp, raw)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn load_or_new(path: &Path, device_id: [u8; 8]) -> Self {
        if let Ok(bytes) = std::fs::read(path)
            && let Ok(mut store) = postcard::from_bytes::<Self>(&bytes)
        {
            store.clock.device_id = device_id;
            return store;
        }
        Self::new(device_id)
    }
}
