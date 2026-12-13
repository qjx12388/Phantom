use phantom_config::SshProfile;
use phantom_sync::SessionSummary;

use crate::layout::PaneId;
use crate::palette::fuzzy_score;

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
    pub selected: usize,
    pub entries: Vec<SwitcherEntry>,
}

impl SessionSwitcher {
    pub fn open_with(&mut self, entries: Vec<SwitcherEntry>) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.entries = entries;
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
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(len as isize) as usize;
    }

    pub fn accept(&mut self) -> Option<SwitcherTarget> {
        let hits = self.filtered();
        let item = hits.get(self.selected).or_else(|| hits.first())?;
        let target = item.target.clone();
        self.open = false;
        Some(target)
    }
}
