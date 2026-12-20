use std::collections::VecDeque;

pub const MAX_KEYBOARD_LOG: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectorTab {
    #[default]
    Screen,
    Modes,
    Keyboard,
    TermIo,
}

impl InspectorTab {
    pub const ALL: [Self; 4] = [Self::Screen, Self::Modes, Self::Keyboard, Self::TermIo];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Screen => "Screen",
            Self::Modes => "Modes",
            Self::Keyboard => "Keyboard",
            Self::TermIo => "VT",
        }
    }

    pub(crate) const fn empty_hint(self) -> &'static str {
        match self {
            Self::Screen => "No screen state",
            Self::Modes => "No mode state",
            Self::Keyboard => "Waiting for key events…",
            Self::TermIo => "Waiting for VT events…",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorHit {
    Tab(InspectorTab),
    Close,
    Panel,
    Outside,
}

#[derive(Clone, Debug, Default)]
pub struct TerminalInspectorState {
    pub open: bool,
    pub active_tab: InspectorTab,
    pub scroll_offset: usize,
    pub screen_lines: Vec<String>,
    pub modes_lines: Vec<String>,
    pub keyboard_log: VecDeque<String>,
    pub vt_log: VecDeque<String>,
}

impl TerminalInspectorState {
    pub fn push_keyboard_event(&mut self, line: String) {
        if self.keyboard_log.len() >= MAX_KEYBOARD_LOG {
            self.keyboard_log.pop_front();
        }
        self.keyboard_log.push_back(line);
    }

    pub fn set_vt_log(&mut self, lines: Vec<String>) {
        self.vt_log = VecDeque::from(lines);
    }

    pub fn active_lines(&self) -> Vec<String> {
        match self.active_tab {
            InspectorTab::Screen => self.screen_lines.clone(),
            InspectorTab::Modes => self.modes_lines.clone(),
            InspectorTab::Keyboard => self.keyboard_log.iter().cloned().collect(),
            InspectorTab::TermIo => self.vt_log.iter().cloned().collect(),
        }
    }

    pub fn scroll_by(&mut self, delta: isize, visible: usize) {
        let total = match self.active_tab {
            InspectorTab::Screen => self.screen_lines.len(),
            InspectorTab::Modes => self.modes_lines.len(),
            InspectorTab::Keyboard => self.keyboard_log.len(),
            InspectorTab::TermIo => self.vt_log.len(),
        };
        let max_offset = total.saturating_sub(visible.max(1));
        self.scroll_offset =
            (self.scroll_offset as isize + delta).clamp(0, max_offset as isize) as usize;
    }

    pub fn select_tab(&mut self, tab: InspectorTab) {
        if self.active_tab != tab {
            self.active_tab = tab;
            self.scroll_offset = 0;
        }
    }
}
