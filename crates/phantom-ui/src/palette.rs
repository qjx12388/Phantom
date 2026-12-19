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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhosttyPaletteEntry {
    pub title: &'static str,
    pub description: &'static str,
    pub action: &'static str,
}

/// Complete default Ghostty 1.4.0 command palette entries from
/// `ghostty +show-config --default`.
pub const GHOSTTY_PALETTE_ENTRIES: &[GhosttyPaletteEntry] = &[
    GhosttyPaletteEntry {
        title: "Change Tab Title…",
        description: "Prompt for a new title for the current tab.",
        action: "prompt_tab_title",
    },
    GhosttyPaletteEntry {
        title: "Change Terminal Title…",
        description: "Prompt for a new title for the current terminal.",
        action: "prompt_surface_title",
    },
    GhosttyPaletteEntry {
        title: "Change Window Title…",
        description: "Prompt for a new title for the current window.",
        action: "prompt_window_title",
    },
    GhosttyPaletteEntry {
        title: "Check for Updates",
        description: "Check for updates to the application.",
        action: "check_for_updates",
    },
    GhosttyPaletteEntry {
        title: "Clear Screen",
        description: "Clear the screen and scrollback.",
        action: "clear_screen",
    },
    GhosttyPaletteEntry {
        title: "Close All Windows",
        description: "Close all windows.",
        action: "close_all_windows",
    },
    GhosttyPaletteEntry {
        title: "Close Other Tabs",
        description: "Close all tabs in this window except the current one.",
        action: "close_tab:other",
    },
    GhosttyPaletteEntry {
        title: "Close Tab",
        description: "Close the current tab.",
        action: "close_tab:this",
    },
    GhosttyPaletteEntry {
        title: "Close Tabs to the Right",
        description: "Close all tabs to the right of the current one.",
        action: "close_tab:right",
    },
    GhosttyPaletteEntry {
        title: "Close Terminal",
        description: "Close the current terminal.",
        action: "close_surface",
    },
    GhosttyPaletteEntry {
        title: "Close Window",
        description: "Close the current window.",
        action: "close_window",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen as ANSI Sequences to Temporary File and Copy Path",
        description: "Copy the screen contents as ANSI escape sequences to a temporary file and copy the path to the clipboard.",
        action: "write_screen_file:copy,vt",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen as ANSI Sequences to Temporary File and Open",
        description: "Copy the screen contents as ANSI escape sequences to a temporary file and open it.",
        action: "write_screen_file:open,vt",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen as ANSI Sequences to Temporary File and Paste Path",
        description: "Copy the screen contents as ANSI escape sequences to a temporary file and paste the path to the file.",
        action: "write_screen_file:paste,vt",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen as HTML to Temporary File and Copy Path",
        description: "Copy the screen contents as HTML to a temporary file and copy the path to the clipboard.",
        action: "write_screen_file:copy,html",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen as HTML to Temporary File and Open",
        description: "Copy the screen contents as HTML to a temporary file and open it.",
        action: "write_screen_file:open,html",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen as HTML to Temporary File and Paste Path",
        description: "Copy the screen contents as HTML to a temporary file and paste the path to the file.",
        action: "write_screen_file:paste,html",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen to Temporary File and Copy Path",
        description: "Copy the screen contents to a temporary file and copy the path to the clipboard.",
        action: "write_screen_file:copy,plain",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen to Temporary File and Open",
        description: "Copy the screen contents to a temporary file and open it.",
        action: "write_screen_file:open,plain",
    },
    GhosttyPaletteEntry {
        title: "Copy Screen to Temporary File and Paste Path",
        description: "Copy the screen contents to a temporary file and paste the path to the file.",
        action: "write_screen_file:paste,plain",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as ANSI Sequences to Clipboard",
        description: "Copy the selected text as ANSI escape sequences to the clipboard.",
        action: "copy_to_clipboard:vt",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as ANSI Sequences to Temporary File and Copy Path",
        description: "Copy the selection contents as ANSI escape sequences to a temporary file and copy the path to the clipboard.",
        action: "write_selection_file:copy,vt",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as ANSI Sequences to Temporary File and Open",
        description: "Copy the selection contents as ANSI escape sequences to a temporary file and open it.",
        action: "write_selection_file:open,vt",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as ANSI Sequences to Temporary File and Paste Path",
        description: "Copy the selection contents as ANSI escape sequences to a temporary file and paste the path to the file.",
        action: "write_selection_file:paste,vt",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as HTML to Clipboard",
        description: "Copy the selected text as HTML to the clipboard.",
        action: "copy_to_clipboard:html",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as HTML to Temporary File and Copy Path",
        description: "Copy the selection contents as HTML to a temporary file and copy the path to the clipboard.",
        action: "write_selection_file:copy,html",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as HTML to Temporary File and Open",
        description: "Copy the selection contents as HTML to a temporary file and open it.",
        action: "write_selection_file:open,html",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as HTML to Temporary File and Paste Path",
        description: "Copy the selection contents as HTML to a temporary file and paste the path to the file.",
        action: "write_selection_file:paste,html",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection as Plain Text to Clipboard",
        description: "Copy the selected text as plain text to the clipboard.",
        action: "copy_to_clipboard:plain",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection to Temporary File and Copy Path",
        description: "Copy the selection contents to a temporary file and copy the path to the clipboard.",
        action: "write_selection_file:copy,plain",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection to Temporary File and Open",
        description: "Copy the selection contents to a temporary file and open it.",
        action: "write_selection_file:open,plain",
    },
    GhosttyPaletteEntry {
        title: "Copy Selection to Temporary File and Paste Path",
        description: "Copy the selection contents to a temporary file and paste the path to the file.",
        action: "write_selection_file:paste,plain",
    },
    GhosttyPaletteEntry {
        title: "Copy Terminal Title to Clipboard",
        description: "Copy the terminal title to the clipboard. If the terminal title is not set this has no effect.",
        action: "copy_title_to_clipboard",
    },
    GhosttyPaletteEntry {
        title: "Copy to Clipboard",
        description: "Copy the selected text to the clipboard in both plain and styled formats.",
        action: "copy_to_clipboard:mixed",
    },
    GhosttyPaletteEntry {
        title: "Copy URL to Clipboard",
        description: "Copy the URL under the cursor to the clipboard.",
        action: "copy_url_to_clipboard",
    },
    GhosttyPaletteEntry {
        title: "Decrease Font Size",
        description: "Decrease the font size by 1 point.",
        action: "decrease_font_size:1",
    },
    GhosttyPaletteEntry {
        title: "End Search",
        description: "End the current search if any and hide any GUI elements.",
        action: "end_search",
    },
    GhosttyPaletteEntry {
        title: "Equalize Splits",
        description: "Equalize the size of all splits.",
        action: "equalize_splits",
    },
    GhosttyPaletteEntry {
        title: "Focus Split: Down",
        description: "Focus the split below, if it exists.",
        action: "goto_split:down",
    },
    GhosttyPaletteEntry {
        title: "Focus Split: Left",
        description: "Focus the split to the left, if it exists.",
        action: "goto_split:left",
    },
    GhosttyPaletteEntry {
        title: "Focus Split: Next",
        description: "Focus the next split, if any.",
        action: "goto_split:next",
    },
    GhosttyPaletteEntry {
        title: "Focus Split: Previous",
        description: "Focus the previous split, if any.",
        action: "goto_split:previous",
    },
    GhosttyPaletteEntry {
        title: "Focus Split: Right",
        description: "Focus the split to the right, if it exists.",
        action: "goto_split:right",
    },
    GhosttyPaletteEntry {
        title: "Focus Split: Up",
        description: "Focus the split above, if it exists.",
        action: "goto_split:up",
    },
    GhosttyPaletteEntry {
        title: "Focus Window: Next",
        description: "Focus the next window, if any.",
        action: "goto_window:next",
    },
    GhosttyPaletteEntry {
        title: "Focus Window: Previous",
        description: "Focus the previous window, if any.",
        action: "goto_window:previous",
    },
    GhosttyPaletteEntry {
        title: "Ghostty",
        description: "Put a little Ghostty in your terminal.",
        action: "text:👻",
    },
    GhosttyPaletteEntry {
        title: "Increase Font Size",
        description: "Increase the font size by 1 point.",
        action: "increase_font_size:1",
    },
    GhosttyPaletteEntry {
        title: "Move Tab Left",
        description: "Move the current tab to the left.",
        action: "move_tab:-1",
    },
    GhosttyPaletteEntry {
        title: "Move Tab Right",
        description: "Move the current tab to the right.",
        action: "move_tab:1",
    },
    GhosttyPaletteEntry {
        title: "Move Tab to New Window",
        description: "Move the current tab to a new window.",
        action: "move_tab_to_new_window",
    },
    GhosttyPaletteEntry {
        title: "New Tab",
        description: "Open a new tab.",
        action: "new_tab",
    },
    GhosttyPaletteEntry {
        title: "New Window",
        description: "Open a new window.",
        action: "new_window",
    },
    GhosttyPaletteEntry {
        title: "Next Search Result",
        description: "Navigate to the next search result, if any.",
        action: "navigate_search:next",
    },
    GhosttyPaletteEntry {
        title: "Open Config in New Terminal Window",
        description: "Open the config file in a new window using $EDITOR or $VISUAL.",
        action: "open_config:new_window",
    },
    GhosttyPaletteEntry {
        title: "Open Config Using OS editor",
        description: "Open the config file with the OS's default editor.",
        action: "open_config:os_open",
    },
    GhosttyPaletteEntry {
        title: "Paste from Clipboard",
        description: "Paste the contents of the main clipboard.",
        action: "paste_from_clipboard",
    },
    GhosttyPaletteEntry {
        title: "Paste from Selection",
        description: "Paste the contents of the selection clipboard.",
        action: "paste_from_selection",
    },
    GhosttyPaletteEntry {
        title: "Previous Search Result",
        description: "Navigate to the previous search result, if any.",
        action: "navigate_search:previous",
    },
    GhosttyPaletteEntry {
        title: "Quit",
        description: "Quit the application.",
        action: "quit",
    },
    GhosttyPaletteEntry {
        title: "Redo",
        description: "Redo the last undone action.",
        action: "redo",
    },
    GhosttyPaletteEntry {
        title: "Reload Config",
        description: "Reload the config file.",
        action: "reload_config",
    },
    GhosttyPaletteEntry {
        title: "Reset Font Size",
        description: "Reset the font size to the default.",
        action: "reset_font_size",
    },
    GhosttyPaletteEntry {
        title: "Reset Terminal",
        description: "Reset the terminal to a clean state.",
        action: "reset",
    },
    GhosttyPaletteEntry {
        title: "Reset Window Size",
        description: "Reset the window size to the default.",
        action: "reset_window_size",
    },
    GhosttyPaletteEntry {
        title: "Scroll Page Down",
        description: "Scroll the screen down by a page.",
        action: "scroll_page_down",
    },
    GhosttyPaletteEntry {
        title: "Scroll Page Up",
        description: "Scroll the screen up by a page.",
        action: "scroll_page_up",
    },
    GhosttyPaletteEntry {
        title: "Scroll to Bottom",
        description: "Scroll to the bottom of the screen.",
        action: "scroll_to_bottom",
    },
    GhosttyPaletteEntry {
        title: "Scroll to Selection",
        description: "Scroll to the selected text.",
        action: "scroll_to_selection",
    },
    GhosttyPaletteEntry {
        title: "Scroll to Top",
        description: "Scroll to the top of the screen.",
        action: "scroll_to_top",
    },
    GhosttyPaletteEntry {
        title: "Search Selection",
        description: "Start a search for the current text selection.",
        action: "search_selection",
    },
    GhosttyPaletteEntry {
        title: "Select All",
        description: "Select all text on the screen.",
        action: "select_all",
    },
    GhosttyPaletteEntry {
        title: "Show On-Screen Keyboard",
        description: "Show the on-screen keyboard if present.",
        action: "show_on_screen_keyboard",
    },
    GhosttyPaletteEntry {
        title: "Show the GTK Inspector",
        description: "Show the GTK inspector.",
        action: "show_gtk_inspector",
    },
    GhosttyPaletteEntry {
        title: "Split Down",
        description: "Split the terminal down.",
        action: "new_split:down",
    },
    GhosttyPaletteEntry {
        title: "Split Left",
        description: "Split the terminal to the left.",
        action: "new_split:left",
    },
    GhosttyPaletteEntry {
        title: "Split Right",
        description: "Split the terminal to the right.",
        action: "new_split:right",
    },
    GhosttyPaletteEntry {
        title: "Split Up",
        description: "Split the terminal up.",
        action: "new_split:up",
    },
    GhosttyPaletteEntry {
        title: "Start Search",
        description: "Start a search if one isn't already active.",
        action: "start_search",
    },
    GhosttyPaletteEntry {
        title: "Toggle Background Opacity",
        description: "Toggle the background opacity of a window that started transparent.",
        action: "toggle_background_opacity",
    },
    GhosttyPaletteEntry {
        title: "Toggle Float on Top",
        description: "Toggle the float on top state of the current window.",
        action: "toggle_window_float_on_top",
    },
    GhosttyPaletteEntry {
        title: "Toggle Fullscreen",
        description: "Toggle the fullscreen state of the current window.",
        action: "toggle_fullscreen",
    },
    GhosttyPaletteEntry {
        title: "Toggle Inspector",
        description: "Toggle the inspector.",
        action: "inspector:toggle",
    },
    GhosttyPaletteEntry {
        title: "Toggle Maximize",
        description: "Toggle the maximized state of the current window.",
        action: "toggle_maximize",
    },
    GhosttyPaletteEntry {
        title: "Toggle Mouse Reporting",
        description: "Toggle whether mouse events are reported to terminal applications.",
        action: "toggle_mouse_reporting",
    },
    GhosttyPaletteEntry {
        title: "Toggle Read-Only Mode",
        description: "Toggle read-only mode for the current surface.",
        action: "toggle_readonly",
    },
    GhosttyPaletteEntry {
        title: "Toggle Secure Input",
        description: "Toggle secure input mode.",
        action: "toggle_secure_input",
    },
    GhosttyPaletteEntry {
        title: "Toggle Split Zoom",
        description: "Toggle the zoom state of the current split.",
        action: "toggle_split_zoom",
    },
    GhosttyPaletteEntry {
        title: "Toggle Tab Overview",
        description: "Toggle the tab overview.",
        action: "toggle_tab_overview",
    },
    GhosttyPaletteEntry {
        title: "Toggle Window Decorations",
        description: "Toggle the window decorations.",
        action: "toggle_window_decorations",
    },
    GhosttyPaletteEntry {
        title: "Undo",
        description: "Undo the last action.",
        action: "undo",
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomPaletteEntry {
    pub title: String,
    pub description: String,
    pub action: String,
}

impl CustomPaletteEntry {
    /// Parses a Ghostty `command-palette-entry` value such as:
    /// `title:"Run Tests",description:"Run cargo test",action:"text:cargo test\r"`.
    pub fn parse_ghostty_entry(spec: &str) -> Option<Self> {
        let mut title = None;
        let mut description = String::new();
        let mut action = None;

        let mut chars = spec.chars().peekable();
        while chars.peek().is_some() {
            while chars
                .peek()
                .is_some_and(|c| c.is_whitespace() || *c == ',')
            {
                chars.next();
            }
            if chars.peek().is_none() {
                break;
            }
            let mut key = String::new();
            while let Some(&c) = chars.peek() {
                if c == ':' || c == '=' || c == ',' {
                    break;
                }
                key.push(c);
                chars.next();
            }
            let key = key.trim().to_ascii_lowercase();
            match chars.peek() {
                Some(':') | Some('=') => {
                    chars.next();
                }
                _ => continue,
            }
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            let val = if chars.peek() == Some(&'"') {
                chars.next();
                let mut out = String::new();
                while let Some(c) = chars.next() {
                    if c == '\\' {
                        if let Some(esc) = chars.next() {
                            match esc {
                                'n' => out.push('\n'),
                                'r' => out.push('\r'),
                                't' => out.push('\t'),
                                '"' => out.push('"'),
                                '\\' => out.push('\\'),
                                other => {
                                    out.push('\\');
                                    out.push(other);
                                }
                            }
                        }
                    } else if c == '"' {
                        break;
                    } else {
                        out.push(c);
                    }
                }
                out
            } else {
                let mut out = String::new();
                while let Some(&c) = chars.peek() {
                    if c == ',' {
                        break;
                    }
                    out.push(c);
                    chars.next();
                }
                out.trim().to_owned()
            };

            match key.as_str() {
                "title" => title = Some(val),
                "description" => description = val,
                "action" => action = Some(val),
                _ => {}
            }
        }

        let title = title.filter(|t| !t.trim().is_empty())?;
        let action = action.filter(|a| !a.trim().is_empty())?;
        Some(Self {
            title,
            description,
            action,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteCommand {
    Builtin(PaletteAction),
    Ghostty {
        title: &'static str,
        description: &'static str,
        action: &'static str,
    },
    Custom(CustomPaletteEntry),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteDisplayItem {
    pub label: String,
    pub description: String,
    pub shortcut: String,
    pub command: PaletteCommand,
}

#[derive(Clone, Debug, Default)]
pub struct CommandPalette {
    pub open: bool,
    pub query: String,
    pub selected: usize,
    pub custom_entries: Vec<CustomPaletteEntry>,
    /// When true (or when `custom_entries` is non-empty), `UiState::build_draw_list`
    /// renders the unified builtin + Ghostty 1.4.0 + custom entry list.
    pub show_all_entries: bool,
}

impl CommandPalette {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.selected = 0;
        }
    }

    pub fn set_custom_entries(&mut self, entries: Vec<CustomPaletteEntry>) {
        self.custom_entries = entries;
        self.selected = 0;
    }

    pub fn add_custom_entry_spec(&mut self, spec: &str) -> bool {
        if let Some(entry) = CustomPaletteEntry::parse_ghostty_entry(spec) {
            self.custom_entries.push(entry);
            true
        } else {
            false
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

    /// Returns all matching entries across Phantom builtins, Ghostty 1.4.0
    /// default entries (deduplicating exact title matches), and injected
    /// custom `command-palette-entry` definitions.
    pub fn filtered_items(&self) -> Vec<(i32, PaletteDisplayItem)> {
        let mut all = Vec::with_capacity(
            PALETTE_ENTRIES.len() + GHOSTTY_PALETTE_ENTRIES.len() + self.custom_entries.len(),
        );
        let mut seen_titles = std::collections::HashSet::new();

        for entry in GHOSTTY_PALETTE_ENTRIES {
            if seen_titles.insert(entry.title.to_ascii_lowercase()) {
                all.push(PaletteDisplayItem {
                    label: entry.title.to_owned(),
                    description: entry.description.to_owned(),
                    shortcut: String::new(),
                    command: PaletteCommand::Ghostty {
                        title: entry.title,
                        description: entry.description,
                        action: entry.action,
                    },
                });
            }
        }
        for entry in PALETTE_ENTRIES {
            if !matches!(
                entry.action,
                PaletteAction::SessionSwitcher
                    | PaletteAction::NextTheme
                    | PaletteAction::ToggleCustomShader
                    | PaletteAction::ToggleMobileBar
            ) {
                continue;
            }
            if seen_titles.insert(entry.label.to_ascii_lowercase()) {
                all.push(PaletteDisplayItem {
                    label: entry.label.to_owned(),
                    description: String::new(),
                    shortcut: entry.shortcut.to_owned(),
                    command: PaletteCommand::Builtin(entry.action),
                });
            }
        }
        for entry in &self.custom_entries {
            all.push(PaletteDisplayItem {
                label: entry.title.clone(),
                description: entry.description.clone(),
                shortcut: String::new(),
                command: PaletteCommand::Custom(entry.clone()),
            });
        }

        if self.query.trim().is_empty() {
            return all.into_iter().map(|item| (100, item)).collect();
        }
        let mut hits: Vec<(i32, PaletteDisplayItem)> = all
            .into_iter()
            .filter_map(|item| {
                let label_score = fuzzy_score(&self.query, &item.label);
                let desc_score = if !item.description.is_empty() {
                    fuzzy_score(&self.query, &item.description).map(|s| s - 8)
                } else {
                    None
                };
                let best = match (label_score, desc_score) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }?;
                Some((best, item))
            })
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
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

    pub fn move_selection_items(&mut self, delta: isize) {
        let len = self.filtered_items().len();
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

    pub fn accept_command(&mut self) -> Option<PaletteCommand> {
        let hits = self.filtered_items();
        let entry = hits.get(self.selected).or_else(|| hits.first())?;
        self.open = false;
        Some(entry.1.command.clone())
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
