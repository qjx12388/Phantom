use phantom_config::{Config, SshProfile};
use phantom_sync::SessionSummary;

use crate::layout::PaneId;
use crate::palette::{delete_last_word, fuzzy_score};

#[derive(Clone, Debug)]
pub enum SwitcherTarget {
    LocalPane(PaneId),
    RemoteSession(SessionSummary),
    SshHost(SshProfile),
    FontFamily(String),
    FontSize(f32),
    RestoreWorkspaceBundle(String),
    RestoreLastSession,
    SaveWorkspaceBundle(String),
    RenameTerminal { pane_id: PaneId, title: String },
    RenameTab { tab_idx: usize, title: String },
    RenameWindow(String),
}

#[derive(Clone, Debug, Default)]
enum CustomInputMode {
    #[default]
    None,
    FontSize,
    WorkspaceBundle {
        default_name: String,
        summary: String,
    },
    RenameTerminal(PaneId),
    RenameTab(usize),
    RenameWindow,
}

#[derive(Clone, Debug)]
pub struct SwitcherEntry {
    pub label: String,
    pub subtitle: String,
    pub target: SwitcherTarget,
}

#[derive(Clone, Debug, Default)]
pub struct SessionSwitcher {
    pub open: bool,
    pub prompt_prefix: String,
    custom_mode: CustomInputMode,
    pub query: String,
    pub query_selected_all: bool,
    pub selected: usize,
    pub scroll_offset: usize,
    pub entries: Vec<SwitcherEntry>,
    custom_entry: Option<SwitcherEntry>,
}

fn parse_custom_font_size(query: &str) -> Option<f32> {
    let trimmed = query.trim();
    let num = trimmed
        .strip_suffix("pt")
        .or_else(|| trimmed.strip_suffix("PT"))
        .unwrap_or(trimmed)
        .trim();
    let val = num.parse::<f32>().ok()?;
    (val.is_finite() && (7.0..=72.0).contains(&val)).then_some(val)
}

impl SessionSwitcher {
    pub fn header_prefix(&self) -> &str {
        if self.prompt_prefix.is_empty() {
            "Switch Session / SSH: "
        } else {
            &self.prompt_prefix
        }
    }

    pub fn open_with(&mut self, entries: Vec<SwitcherEntry>) {
        self.open_with_prompt("Switch Session / SSH: ", entries, 0, false);
    }

    pub fn open_with_prompt(
        &mut self,
        prefix: impl Into<String>,
        entries: Vec<SwitcherEntry>,
        initial_selected: usize,
        allow_custom_font_size: bool,
    ) {
        self.open = true;
        self.prompt_prefix = prefix.into();
        self.custom_mode = if allow_custom_font_size {
            CustomInputMode::FontSize
        } else {
            CustomInputMode::None
        };
        self.query.clear();
        self.query_selected_all = false;
        self.custom_entry = None;
        self.entries = entries;
        self.selected = initial_selected.min(self.entries.len().saturating_sub(1));
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(self.entries.len(), self.selected, 0, 8);
    }

    pub fn open_workspace_save_prompt(
        &mut self,
        existing: Vec<(String, String)>,
        default_name: impl Into<String>,
        summary: impl Into<String>,
    ) {
        let entries = existing
            .into_iter()
            .map(|(name, subtitle)| SwitcherEntry {
                label: name.clone(),
                subtitle,
                target: SwitcherTarget::SaveWorkspaceBundle(name),
            })
            .collect();
        self.open_with_prompt("Save Workspace Name: ", entries, 0, false);
        self.custom_mode = CustomInputMode::WorkspaceBundle {
            default_name: default_name.into(),
            summary: summary.into(),
        };
        self.sync_custom_entry();
    }

    pub fn open_rename_terminal_prompt(&mut self, pane_id: PaneId, current: impl Into<String>) {
        self.open_with_prompt("Terminal Title: ", Vec::new(), 0, false);
        self.query = current.into();
        self.query_selected_all = !self.query.is_empty();
        self.custom_mode = CustomInputMode::RenameTerminal(pane_id);
        self.sync_custom_entry();
    }

    pub fn open_rename_tab_prompt(&mut self, tab_idx: usize, current: impl Into<String>) {
        self.open_with_prompt("Tab Title: ", Vec::new(), 0, false);
        self.query = current.into();
        self.query_selected_all = !self.query.is_empty();
        self.custom_mode = CustomInputMode::RenameTab(tab_idx);
        self.sync_custom_entry();
    }

    pub fn open_rename_window_prompt(&mut self, current: impl Into<String>) {
        self.open_with_prompt("Window Title: ", Vec::new(), 0, false);
        self.query = current.into();
        self.query_selected_all = !self.query.is_empty();
        self.custom_mode = CustomInputMode::RenameWindow;
        self.sync_custom_entry();
    }

    fn sync_custom_entry(&mut self) {
        self.custom_entry = match &self.custom_mode {
            CustomInputMode::None => None,
            CustomInputMode::FontSize => {
                if let Some(sz) = parse_custom_font_size(&self.query)
                    && !self.entries.iter().any(
                        |e| matches!(e.target, SwitcherTarget::FontSize(x) if (x - sz).abs() < 0.01),
                    )
                {
                    Some(SwitcherEntry {
                        label: format!("{} pt", Config::format_font_size(sz)),
                        subtitle: "Custom size".into(),
                        target: SwitcherTarget::FontSize(sz),
                    })
                } else {
                    None
                }
            }
            CustomInputMode::WorkspaceBundle {
                default_name,
                summary,
            } => {
                let trimmed = self.query.trim();
                let candidate = if trimmed.is_empty() {
                    default_name.as_str()
                } else {
                    trimmed
                };
                if !candidate.is_empty()
                    && !self.entries.iter().any(|e| {
                        matches!(
                            &e.target,
                            SwitcherTarget::SaveWorkspaceBundle(name)
                                if name.eq_ignore_ascii_case(candidate)
                        )
                    })
                {
                    Some(SwitcherEntry {
                        label: format!("Save as \"{candidate}\""),
                        subtitle: summary.clone(),
                        target: SwitcherTarget::SaveWorkspaceBundle(candidate.to_owned()),
                    })
                } else {
                    None
                }
            }
            CustomInputMode::RenameTerminal(pane_id) => {
                let trimmed = self.query.trim();
                (!trimmed.is_empty()).then(|| SwitcherEntry {
                    label: format!("Set title to \"{trimmed}\""),
                    subtitle: "Press Enter to apply".into(),
                    target: SwitcherTarget::RenameTerminal {
                        pane_id: *pane_id,
                        title: trimmed.to_owned(),
                    },
                })
            }
            CustomInputMode::RenameTab(tab_idx) => {
                let trimmed = self.query.trim();
                (!trimmed.is_empty()).then(|| SwitcherEntry {
                    label: format!("Set tab title to \"{trimmed}\""),
                    subtitle: "Press Enter to apply".into(),
                    target: SwitcherTarget::RenameTab {
                        tab_idx: *tab_idx,
                        title: trimmed.to_owned(),
                    },
                })
            }
            CustomInputMode::RenameWindow => {
                let trimmed = self.query.trim();
                if trimmed.is_empty() {
                    Some(SwitcherEntry {
                        label: "Reset Window Title (Default)".into(),
                        subtitle: "Press Enter to clear override".into(),
                        target: SwitcherTarget::RenameWindow(String::new()),
                    })
                } else {
                    Some(SwitcherEntry {
                        label: format!("Set window title to \"{trimmed}\""),
                        subtitle: "Press Enter to apply".into(),
                        target: SwitcherTarget::RenameWindow(trimmed.to_owned()),
                    })
                }
            }
        };
    }

    pub fn push_query(&mut self, s: &str) {
        if self.query_selected_all {
            self.query.clear();
            self.query_selected_all = false;
        }
        self.query.push_str(s);
        self.sync_custom_entry();
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn pop_query(&mut self) {
        if self.query_selected_all {
            self.query.clear();
            self.query_selected_all = false;
        } else {
            self.query.pop();
        }
        self.sync_custom_entry();
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn pop_query_word(&mut self) {
        if self.query_selected_all {
            self.query.clear();
            self.query_selected_all = false;
        } else {
            delete_last_word(&mut self.query);
        }
        self.sync_custom_entry();
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn clear_query(&mut self) {
        self.query.clear();
        self.query_selected_all = false;
        self.sync_custom_entry();
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn select_all_query(&mut self) {
        self.query_selected_all = !self.query.is_empty();
    }

    pub fn filtered(&self) -> Vec<&SwitcherEntry> {
        let mut out = Vec::with_capacity(self.entries.len() + usize::from(self.custom_entry.is_some()));
        if let Some(custom) = self.custom_entry.as_ref() {
            out.push(custom);
        }
        if self.query.trim().is_empty() {
            out.extend(self.entries.iter());
            return out;
        }
        let mut scored: Vec<(i32, &SwitcherEntry)> = self
            .entries
            .iter()
            .filter_map(|e| fuzzy_score(&self.query, &e.label).map(|s| (s, e)))
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.label.len().cmp(&b.1.label.len()))
        });
        out.extend(scored.into_iter().map(|(_, e)| e));
        out
    }

    pub fn move_selection(&mut self, delta: isize) {
        self.move_selection_in_view(delta, 8);
    }

    pub fn move_selection_in_view(&mut self, delta: isize, visible: usize) {
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
            self.scroll_offset = 0;
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(len as isize) as usize;
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(len, self.selected, self.scroll_offset, visible.max(1));
    }

    pub fn page_selection_in_view(&mut self, delta: isize, visible: usize) {
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
            self.scroll_offset = 0;
            return;
        }
        self.selected = (self.selected as isize + delta).clamp(0, (len - 1) as isize) as usize;
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(len, self.selected, self.scroll_offset, visible.max(1));
    }

    pub fn scroll_by(&mut self, delta: isize, visible: usize) -> bool {
        let len = self.filtered().len();
        let vis = visible.max(1);
        let max_offset = len.saturating_sub(vis);
        let next = (self.scroll_offset as isize + delta).clamp(0, max_offset as isize) as usize;
        let prev_offset = self.scroll_offset;
        let prev_selected = self.selected;
        self.scroll_offset = next;
        if len > 0 {
            let max_sel = (next + vis).min(len).saturating_sub(1);
            self.selected = self.selected.clamp(next, max_sel);
        } else {
            self.selected = 0;
        }
        self.scroll_offset != prev_offset || self.selected != prev_selected
    }

    pub fn set_scroll_offset(&mut self, offset: usize, visible: usize) {
        let len = self.filtered().len();
        let vis = visible.max(1);
        let max_offset = len.saturating_sub(vis);
        let next = offset.min(max_offset);
        self.scroll_offset = next;
        if len > 0 {
            let max_sel = (next + vis).min(len).saturating_sub(1);
            self.selected = self.selected.clamp(next, max_sel);
        } else {
            self.selected = 0;
        }
    }

    pub fn jump_to_edge_in_view(&mut self, to_end: bool, visible: usize) {
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
            self.scroll_offset = 0;
            return;
        }
        self.selected = if to_end { len - 1 } else { 0 };
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(len, self.selected, self.scroll_offset, visible.max(1));
    }

    pub fn accept(&mut self) -> Option<SwitcherTarget> {
        let hits = self.filtered();
        let item = hits.get(self.selected).or_else(|| hits.first())?;
        let target = item.target.clone();
        self.open = false;
        self.query_selected_all = false;
        Some(target)
    }
}
