use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use phantom_config::SshProfile;
use phantom_ui::layout::{PaneId, SplitAxis, SplitNode, Tab, TabId, WorkspaceLayout};
use serde::{Deserialize, Serialize};
use tracing::warn;

pub const WORKSPACE_STORE_VERSION: u32 = 1;
pub const MAX_SAVED_SCROLLBACK_LINES: usize = 2000;
pub const MAX_SAVED_VT_BYTES: usize = 256 * 1024;
pub const MAX_SAVED_ALT_BYTES: usize = 64 * 1024;
pub const MAX_DECOMPRESSED_VT_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedSplitAxis {
    Horizontal,
    Vertical,
}

impl From<SplitAxis> for SavedSplitAxis {
    fn from(axis: SplitAxis) -> Self {
        match axis {
            SplitAxis::Horizontal => Self::Horizontal,
            SplitAxis::Vertical => Self::Vertical,
        }
    }
}

impl From<SavedSplitAxis> for SplitAxis {
    fn from(axis: SavedSplitAxis) -> Self {
        match axis {
            SavedSplitAxis::Horizontal => Self::Horizontal,
            SavedSplitAxis::Vertical => Self::Vertical,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedPaneKind {
    Local,
    Ssh,
    Remote,
}

// Keep scalar fields before sub-tables in every struct so TOML serialization never hits ValueAfterTable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedPane {
    pub kind: SavedPaneKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub readonly: bool,
    #[serde(default)]
    pub remote_session_id: Option<u64>,
    #[serde(default)]
    pub foreground_command: Option<String>,
    #[serde(default)]
    pub content_vt_lz4: Option<String>,
    #[serde(default)]
    pub alt_screen_vt_lz4: Option<String>,
    #[serde(default)]
    pub ssh_profile: Option<SshProfile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLayoutNode {
    #[serde(default)]
    pub axis: Option<SavedSplitAxis>,
    #[serde(default)]
    pub ratio: Option<f32>,
    #[serde(default)]
    pub pane: Option<SavedPane>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub title: String,
    #[serde(default)]
    pub custom_title: bool,
    #[serde(default)]
    pub active_pane_index: usize,
    #[serde(default)]
    pub zoomed_pane_index: Option<usize>,
    #[serde(default)]
    pub nodes: Vec<SavedLayoutNode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    pub maximized: bool,
    pub font_size: f32,
    #[serde(default)]
    pub opacity_override: Option<f32>,
    #[serde(default)]
    pub decorations_override: Option<bool>,
    #[serde(default)]
    pub float_on_top: bool,
    #[serde(default)]
    pub title_override: Option<String>,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    #[serde(default)]
    pub saved_at_unix_secs: u64,
    #[serde(default)]
    pub active_window_index: usize,
    #[serde(default)]
    pub windows: Vec<SavedWindow>,
}

impl WorkspaceSnapshot {
    pub fn total_tabs(&self) -> usize {
        self.windows.iter().map(|w| w.tabs.len()).sum()
    }

    pub fn total_panes(&self) -> usize {
        self.windows
            .iter()
            .flat_map(|w| w.tabs.iter())
            .map(|t| t.nodes.iter().filter(|n| n.pane.is_some()).count())
            .sum()
    }

    pub fn summary_label(&self) -> String {
        let win_count = self.windows.len();
        let tab_count = self.total_tabs();
        let pane_count = self.total_panes();
        let w = if win_count == 1 { "window" } else { "windows" };
        let t = if tab_count == 1 { "tab" } else { "tabs" };
        let p = if pane_count == 1 { "pane" } else { "panes" };
        format!("{win_count} {w} · {tab_count} {t} · {pane_count} {p}")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceBundle {
    pub name: String,
    #[serde(default)]
    pub saved_at_unix_secs: u64,
    pub snapshot: WorkspaceSnapshot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceStoreFile {
    #[serde(default = "default_store_version")]
    pub version: u32,
    #[serde(default)]
    pub last_session: Option<WorkspaceSnapshot>,
    #[serde(default)]
    pub bundles: Vec<WorkspaceBundle>,
}

fn default_store_version() -> u32 {
    WORKSPACE_STORE_VERSION
}

impl Default for WorkspaceStoreFile {
    fn default() -> Self {
        Self {
            version: WORKSPACE_STORE_VERSION,
            last_session: None,
            bundles: Vec::new(),
        }
    }
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn default_store_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("phantom")
        .join("workspaces.toml")
}

pub fn should_prompt_restore_for_mode(snap: &WorkspaceSnapshot, mode: &str) -> bool {
    if snap.windows.is_empty() {
        return false;
    }
    if mode.eq_ignore_ascii_case("never") {
        false
    } else if mode.eq_ignore_ascii_case("always") {
        true
    } else {
        snap.windows.len() > 1 || snap.total_tabs() > 1 || snap.total_panes() > 1
    }
}

pub fn encode_split_tree(
    root: &SplitNode,
    active: PaneId,
    zoomed: Option<PaneId>,
    pane_capture: &impl Fn(PaneId) -> SavedPane,
) -> (Vec<SavedLayoutNode>, usize, Option<usize>) {
    struct EncodeState<'a, F> {
        active: PaneId,
        zoomed: Option<PaneId>,
        pane_capture: &'a F,
        out: Vec<SavedLayoutNode>,
        leaf_index: usize,
        active_idx: Option<usize>,
        zoomed_idx: Option<usize>,
    }

    fn visit<F: Fn(PaneId) -> SavedPane>(node: &SplitNode, st: &mut EncodeState<'_, F>) {
        match node {
            SplitNode::Leaf(id) => {
                if *id == st.active {
                    st.active_idx = Some(st.leaf_index);
                }
                if st.zoomed == Some(*id) {
                    st.zoomed_idx = Some(st.leaf_index);
                }
                st.leaf_index += 1;
                st.out.push(SavedLayoutNode {
                    axis: None,
                    ratio: None,
                    pane: Some((st.pane_capture)(*id)),
                });
            }
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                st.out.push(SavedLayoutNode {
                    axis: Some((*axis).into()),
                    ratio: Some(ratio.clamp(0.15, 0.85)),
                    pane: None,
                });
                visit(first, st);
                visit(second, st);
            }
        }
    }

    let mut st = EncodeState {
        active,
        zoomed,
        pane_capture,
        out: Vec::new(),
        leaf_index: 0,
        active_idx: None,
        zoomed_idx: None,
    };
    visit(root, &mut st);
    (st.out, st.active_idx.unwrap_or(0), st.zoomed_idx)
}

fn default_local_saved_pane() -> SavedPane {
    SavedPane {
        kind: SavedPaneKind::Local,
        title: String::new(),
        cwd: None,
        readonly: false,
        remote_session_id: None,
        foreground_command: None,
        content_vt_lz4: None,
        alt_screen_vt_lz4: None,
        ssh_profile: None,
    }
}

pub fn encode_vt_blob(vt: &str) -> Option<String> {
    if vt.is_empty() {
        return None;
    }
    let compressed = lz4_flex::compress_prepend_size(vt.as_bytes());
    Some(crate::util::base64_encode(&compressed))
}

pub fn decode_vt_blob(encoded: &str) -> Option<Vec<u8>> {
    let raw = crate::util::base64_decode(encoded.as_bytes())?;
    if raw.len() < 4 {
        return None;
    }
    let declared_len = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
    if declared_len > MAX_DECOMPRESSED_VT_BYTES {
        warn!(
            "ignoring oversized saved terminal content blob ({declared_len} bytes > {MAX_DECOMPRESSED_VT_BYTES})"
        );
        return None;
    }
    lz4_flex::decompress_size_prepended(&raw).ok()
}

fn format_display_cwd(cwd: &str) -> String {
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
        && let Some(rest) = cwd.strip_prefix(&home)
    {
        if rest.is_empty() {
            return "~".into();
        }
        if rest.starts_with('/') {
            return format!("~{rest}");
        }
    }
    cwd.to_owned()
}

pub fn build_restore_replay_bytes(saved: &SavedPane) -> Option<Vec<u8>> {
    let primary = saved
        .content_vt_lz4
        .as_deref()
        .and_then(decode_vt_blob)
        .filter(|b| !b.is_empty());
    let alt = saved
        .alt_screen_vt_lz4
        .as_deref()
        .and_then(decode_vt_blob)
        .filter(|b| !b.is_empty());
    let fg_cmd = saved
        .foreground_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if primary.is_none() && alt.is_none() && fg_cmd.is_none() {
        return None;
    }

    let mut out = Vec::new();
    if let Some(bytes) = primary {
        out.extend_from_slice(&bytes);
        out.extend_from_slice(b"\x1b[0m\r\n");
    }
    if let Some(bytes) = alt {
        out.extend_from_slice("\x1b[2m── Saved screen snapshot ──\x1b[0m\r\n".as_bytes());
        out.extend_from_slice(&bytes);
        out.extend_from_slice(b"\x1b[0m\r\n");
    }

    let mut details = Vec::new();
    if let Some(cwd) = saved.cwd.as_deref().filter(|s| !s.is_empty()) {
        details.push(format_display_cwd(cwd));
    }
    if let Some(cmd) = fg_cmd {
        details.push(format!("was running: {cmd}"));
    }
    let banner = if details.is_empty() {
        "\x1b[0m\x1b[2m── Restored session ──\x1b[0m\r\n".to_owned()
    } else {
        format!(
            "\x1b[0m\x1b[2m── Restored session ({}) ──\x1b[0m\r\n",
            details.join(" · ")
        )
    };
    out.extend_from_slice(banner.as_bytes());
    Some(out)
}

fn decode_split_subtree(
    nodes: &[SavedLayoutNode],
    cursor: &mut usize,
    alloc_pane: &mut impl FnMut() -> PaneId,
    leaves: &mut Vec<(PaneId, SavedPane)>,
) -> Option<SplitNode> {
    let item = nodes.get(*cursor)?;
    *cursor += 1;
    if let Some(axis) = item.axis {
        let ratio = item.ratio.unwrap_or(0.5).clamp(0.15, 0.85);
        let first = decode_split_subtree(nodes, cursor, alloc_pane, leaves)?;
        let second = decode_split_subtree(nodes, cursor, alloc_pane, leaves)?;
        Some(SplitNode::Split {
            axis: axis.into(),
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        })
    } else if let Some(pane) = &item.pane {
        let pid = alloc_pane();
        leaves.push((pid, pane.clone()));
        Some(SplitNode::Leaf(pid))
    } else {
        None
    }
}

pub fn rebuild_layout_from_saved(
    saved_tabs: &[SavedTab],
    active_tab: usize,
    alloc_pane: &mut impl FnMut() -> PaneId,
) -> (WorkspaceLayout, HashSet<TabId>, Vec<(PaneId, SavedPane)>) {
    let mut tabs = Vec::with_capacity(saved_tabs.len().max(1));
    let mut custom_tab_ids = HashSet::new();
    let mut all_panes = Vec::new();
    let mut next_tab_id = 1u64;

    if saved_tabs.is_empty() {
        let pid = alloc_pane();
        let tab_id = TabId(next_tab_id);
        next_tab_id += 1;
        all_panes.push((pid, default_local_saved_pane()));
        tabs.push(Tab {
            id: tab_id,
            title: "Shell".into(),
            root: SplitNode::Leaf(pid),
            active_pane: pid,
            zoomed_pane: None,
        });
    } else {
        for saved in saved_tabs {
            let mut cursor = 0usize;
            let mut tab_leaves = Vec::new();
            let decoded =
                decode_split_subtree(&saved.nodes, &mut cursor, alloc_pane, &mut tab_leaves);
            let root = match decoded {
                Some(node) if cursor == saved.nodes.len() && !tab_leaves.is_empty() => node,
                _ => {
                    // Discard partially allocated leaves from a truncated/corrupt stream.
                    tab_leaves.clear();
                    let pid = alloc_pane();
                    tab_leaves.push((pid, default_local_saved_pane()));
                    SplitNode::Leaf(pid)
                }
            };
            let tab_id = TabId(next_tab_id);
            next_tab_id += 1;
            if saved.custom_title {
                custom_tab_ids.insert(tab_id);
            }
            let active_idx = saved.active_pane_index.min(tab_leaves.len() - 1);
            let active_pane = tab_leaves[active_idx].0;
            let zoomed_pane = saved
                .zoomed_pane_index
                .and_then(|idx| tab_leaves.get(idx).map(|(pid, _)| *pid));
            all_panes.extend(tab_leaves);
            tabs.push(Tab {
                id: tab_id,
                title: if saved.title.is_empty() {
                    "Shell".into()
                } else {
                    saved.title.clone()
                },
                root,
                active_pane,
                zoomed_pane,
            });
        }
    }

    let next_pane_id = all_panes
        .iter()
        .map(|(pid, _)| pid.0)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let layout = WorkspaceLayout::from_parts(tabs, active_tab, next_pane_id, next_tab_id);
    (layout, custom_tab_ids, all_panes)
}

pub fn load_store(path: &Path) -> WorkspaceStoreFile {
    let contents = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return WorkspaceStoreFile::default();
        }
        Err(e) => {
            warn!("failed to read workspace store {}: {e}", path.display());
            return WorkspaceStoreFile::default();
        }
    };
    match toml::from_str::<WorkspaceStoreFile>(&contents) {
        Ok(store) => store,
        Err(e) => {
            warn!("failed to parse workspace store {}: {e}", path.display());
            WorkspaceStoreFile::default()
        }
    }
}

pub fn save_store_atomic(path: &Path, store: &WorkspaceStoreFile) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let body = toml::to_string_pretty(store)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspaces.toml");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{}", std::process::id()));
    std::fs::write(&tmp_path, body)?;
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

pub fn upsert_bundle(
    store: &mut WorkspaceStoreFile,
    name: &str,
    mut snapshot: WorkspaceSnapshot,
) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let ts = if snapshot.saved_at_unix_secs == 0 {
        now_unix_secs()
    } else {
        snapshot.saved_at_unix_secs
    };
    snapshot.saved_at_unix_secs = ts;
    let canonical = trimmed.to_owned();
    if let Some(existing) = store
        .bundles
        .iter_mut()
        .find(|b| b.name.eq_ignore_ascii_case(trimmed))
    {
        existing.name = canonical.clone();
        existing.saved_at_unix_secs = ts;
        existing.snapshot = snapshot;
    } else {
        store.bundles.push(WorkspaceBundle {
            name: canonical.clone(),
            saved_at_unix_secs: ts,
            snapshot,
        });
    }
    Some(canonical)
}

pub fn find_bundle<'a>(store: &'a WorkspaceStoreFile, name: &str) -> Option<&'a WorkspaceBundle> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    store
        .bundles
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case(trimmed))
}

pub fn bundles_sorted_recent(store: &WorkspaceStoreFile) -> Vec<&WorkspaceBundle> {
    let mut list: Vec<&WorkspaceBundle> = store.bundles.iter().collect();
    list.sort_by(|a, b| {
        b.saved_at_unix_secs
            .cmp(&a.saved_at_unix_secs)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}
