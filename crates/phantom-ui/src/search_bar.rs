use phantom_vt::SearchMatch;

use crate::palette::delete_last_word;

#[derive(Clone, Debug, Default)]
pub struct SearchBar {
    pub open: bool,
    pub query: String,
    pub query_selected_all: bool,
    pub use_regex: bool,
    pub case_insensitive: bool,
    pub matches: Vec<SearchMatch>,
    pub selected: usize,
    pub error: Option<String>,
}

impl SearchBar {
    pub fn open_bar(&mut self) {
        self.open = true;
        self.query_selected_all = false;
        self.error = None;
    }

    pub fn close_bar(&mut self) {
        self.open = false;
        self.query_selected_all = false;
    }

    pub fn push_query(&mut self, s: &str) {
        if self.query_selected_all {
            self.query.clear();
            self.query_selected_all = false;
        }
        self.query.push_str(s);
    }

    pub fn pop_query(&mut self) {
        if self.query_selected_all {
            self.query.clear();
            self.query_selected_all = false;
        } else {
            self.query.pop();
        }
    }

    pub fn pop_query_word(&mut self) {
        if self.query_selected_all {
            self.query.clear();
            self.query_selected_all = false;
        } else {
            delete_last_word(&mut self.query);
        }
    }

    pub fn clear_query(&mut self) {
        self.query.clear();
        self.query_selected_all = false;
    }

    pub fn select_all_query(&mut self) {
        self.query_selected_all = !self.query.is_empty();
    }

    pub fn set_matches(&mut self, res: Result<Vec<SearchMatch>, String>) {
        match res {
            Ok(m) => {
                self.matches = m;
                self.error = None;
                self.selected = self.matches.len().saturating_sub(1);
            }
            Err(e) => {
                self.matches.clear();
                self.selected = 0;
                self.error = Some(e);
            }
        }
    }

    pub fn current_match(&self) -> Option<&SearchMatch> {
        self.matches.get(self.selected)
    }

    pub fn step_prev(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }
        self.selected = (self.selected + self.matches.len() - 1) % self.matches.len();
        self.matches.get(self.selected)
    }

    pub fn step_next(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }
        self.selected = (self.selected + 1) % self.matches.len();
        self.matches.get(self.selected)
    }

    pub fn toggle_regex(&mut self) {
        self.use_regex = !self.use_regex;
    }

    pub fn toggle_case_sensitive(&mut self) {
        self.case_insensitive = !self.case_insensitive;
    }
}
