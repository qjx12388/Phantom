use phantom_vt::SearchMatch;

#[derive(Clone, Debug, Default)]
pub struct SearchBar {
    pub open: bool,
    pub query: String,
    pub use_regex: bool,
    pub case_insensitive: bool,
    pub matches: Vec<SearchMatch>,
    pub selected: usize,
    pub error: Option<String>,
}

impl SearchBar {
    pub fn open_bar(&mut self) {
        self.open = true;
        self.error = None;
    }

    pub fn close_bar(&mut self) {
        self.open = false;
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
