use phantom_config::SshProfile;
use phantom_sync::SessionSummary;

use crate::layout::PaneId;
use crate::palette::{delete_last_word, fuzzy_score};

#[derive(Clone, Debug)]
pub enum SwitcherTarget {
    LocalPane(PaneId),
    RemoteSession(SessionSummary),
    SshHost(SshProfile),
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
    pub query: String,
    pub query_selected_all: bool,
    pub selected: usize,
    pub scroll_offset: usize,
    pub entries: Vec<SwitcherEntry>,
}

impl SessionSwitcher {
    pub fn open_with(&mut self, entries: Vec<SwitcherEntry>) {
        self.open = true;
        self.query.clear();
        self.query_selected_all = false;
        self.selected = 0;
        self.scroll_offset = 0;
        self.entries = entries;
    }

    pub fn push_query(&mut self, s: &str) {
        if self.query_selected_all {
            self.query.clear();
            self.query_selected_all = false;
        }
        self.query.push_str(s);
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
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn clear_query(&mut self) {
        self.query.clear();
        self.query_selected_all = false;
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn select_all_query(&mut self) {
        self.query_selected_all = !self.query.is_empty();
    }

    pub fn filtered(&self) -> Vec<&SwitcherEntry> {
        let mut scored: Vec<(i32, &SwitcherEntry)> = self
            .entries
            .iter()
            .filter_map(|e| fuzzy_score(&self.query, &e.label).map(|s| (s, e)))
            .collect();
        scored.sort_by_key(|b| std::cmp::Reverse(b.0));
        scored.into_iter().map(|(_, e)| e).collect()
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
