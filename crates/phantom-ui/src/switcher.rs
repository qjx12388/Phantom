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
    pub allow_custom_font_size: bool,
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
        self.allow_custom_font_size = allow_custom_font_size;
        self.query.clear();
        self.query_selected_all = false;
        self.custom_entry = None;
        self.entries = entries;
        self.selected = initial_selected.min(self.entries.len().saturating_sub(1));
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(self.entries.len(), self.selected, 0, 8);
    }

    fn sync_custom_entry(&mut self) {
        self.custom_entry = if self.allow_custom_font_size
            && let Some(sz) = parse_custom_font_size(&self.query)
            && !self
                .entries
                .iter()
                .any(|e| matches!(e.target, SwitcherTarget::FontSize(x) if (x - sz).abs() < 0.01))
        {
            Some(SwitcherEntry {
                label: format!("{} pt", Config::format_font_size(sz)),
                subtitle: "Custom size".into(),
                target: SwitcherTarget::FontSize(sz),
            })
        } else {
            None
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
