#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    NewTab,
    ClosePane,
    SplitHorizontal,
    SplitVertical,
    NextTheme,
    ReloadConfig,
    SearchScrollback,
    SessionSwitcher,
    ClearScreen,
    ToggleCustomShader,
    ToggleMobileBar,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    JumpPrevPrompt,
    JumpNextPrompt,
}

#[derive(Clone, Debug)]
pub struct PaletteEntry {
    pub action: PaletteAction,
    pub label: &'static str,
    pub shortcut: &'static str,
}

pub const PALETTE_ENTRIES: &[PaletteEntry] = &[
    PaletteEntry {
        action: PaletteAction::NewTab,
        label: "New Tab",
        shortcut: "Cmd+T",
    },
    PaletteEntry {
        action: PaletteAction::ClosePane,
        label: "Close Active Pane",
        shortcut: "Cmd+W",
    },
    PaletteEntry {
        action: PaletteAction::SplitHorizontal,
        label: "Split Right (Horizontal)",
        shortcut: "Cmd+D",
    },
    PaletteEntry {
        action: PaletteAction::SplitVertical,
        label: "Split Down (Vertical)",
        shortcut: "Cmd+Shift+D",
    },
    PaletteEntry {
        action: PaletteAction::SessionSwitcher,
        label: "Session & SSH Host Switcher",
        shortcut: "Cmd+Shift+K",
    },
    PaletteEntry {
        action: PaletteAction::ClearScreen,
        label: "Clear Screen",
        shortcut: "Cmd+K",
    },
    PaletteEntry {
        action: PaletteAction::SearchScrollback,
        label: "Search Scrollback (Regex/Literal)",
        shortcut: "Cmd+F",
    },
    PaletteEntry {
        action: PaletteAction::NextTheme,
        label: "Cycle Color Theme",
        shortcut: "",
    },
    PaletteEntry {
        action: PaletteAction::ReloadConfig,
        label: "Reload Configuration",
        shortcut: "Cmd+Shift+,",
    },
    PaletteEntry {
        action: PaletteAction::ToggleCustomShader,
        label: "Toggle Post-Process WGSL Shader",
        shortcut: "",
    },
    PaletteEntry {
        action: PaletteAction::ToggleMobileBar,
        label: "Toggle Touch Accessory Bar",
        shortcut: "",
    },
    PaletteEntry {
        action: PaletteAction::JumpPrevPrompt,
        label: "Jump to Previous Prompt (OSC 133)",
        shortcut: "Cmd+Up",
    },
    PaletteEntry {
        action: PaletteAction::JumpNextPrompt,
        label: "Jump to Next Prompt (OSC 133)",
        shortcut: "Cmd+Down",
    },
    PaletteEntry {
        action: PaletteAction::ZoomIn,
        label: "Increase Font Size",
        shortcut: "Cmd++",
    },
    PaletteEntry {
        action: PaletteAction::ZoomOut,
        label: "Decrease Font Size",
        shortcut: "Cmd+-",
    },
    PaletteEntry {
        action: PaletteAction::ResetZoom,
        label: "Reset Font Size",
        shortcut: "Cmd+0",
    },
];

#[derive(Clone, Debug, Default)]
pub struct CommandPalette {
    pub open: bool,
    pub query: String,
    pub selected: usize,
}

impl CommandPalette {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.selected = 0;
        }
    }

    pub fn filtered(&self) -> Vec<(i32, &'static PaletteEntry)> {
        if self.query.trim().is_empty() {
            return PALETTE_ENTRIES.iter().map(|e| (100, e)).collect();
        }
        let mut hits: Vec<(i32, &'static PaletteEntry)> = PALETTE_ENTRIES
            .iter()
            .filter_map(|e| fuzzy_score(&self.query, e.label).map(|score| (score, e)))
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(b.1.label)));
        hits
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(len as isize);
        self.selected = next as usize;
    }

    pub fn accept(&mut self) -> Option<PaletteAction> {
        let hits = self.filtered();
        let entry = hits.get(self.selected).or_else(|| hits.first())?;
        self.open = false;
        Some(entry.1.action)
    }
}

pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(100);
    }
    let c_lower = candidate.to_ascii_lowercase();
    let mut score = 0i32;
    let mut c_chars = c_lower.char_indices().peekable();
    let mut prev_match_idx: Option<usize> = None;

    for qc in q.chars() {
        let mut found = None;
        for (idx, cc) in c_chars.by_ref() {
            if cc == qc {
                found = Some(idx);
                break;
            }
        }
        let idx = found?;
        score += 10;
        if idx == 0 {
            score += 20;
        }
        if let Some(prev) = prev_match_idx
            && idx == prev + 1
        {
            score += 15;
        }
        prev_match_idx = Some(idx);
    }
    Some(score - (candidate.len() as i32 / 4))
}
