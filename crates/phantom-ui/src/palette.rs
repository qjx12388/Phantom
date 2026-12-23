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
    SelectFontFamily,
    SetFontSize,
    SaveWorkspaceBundle,
    RestoreWorkspaceBundle,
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
    PaletteEntry {
        action: PaletteAction::SelectFontFamily,
        label: "Select Font Family…",
        shortcut: "",
    },
    PaletteEntry {
        action: PaletteAction::SetFontSize,
        label: "Set Font Size…",
        shortcut: "",
    },
    PaletteEntry {
        action: PaletteAction::SaveWorkspaceBundle,
        label: "Save Workspace Bundle…",
        shortcut: "",
    },
    PaletteEntry {
        action: PaletteAction::RestoreWorkspaceBundle,
        label: "Restore Workspace Bundle…",
        shortcut: "",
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
    pub query_selected_all: bool,
    pub selected: usize,
    pub scroll_offset: usize,
    pub custom_entries: Vec<CustomPaletteEntry>,
    pub action_shortcuts: std::collections::HashMap<String, String>,
    /// When true (or when `custom_entries` is non-empty), `UiState::build_draw_list`
    /// renders the unified builtin + Ghostty 1.4.0 + custom entry list.
    pub show_all_entries: bool,
}

pub(crate) fn delete_last_word(s: &mut String) {
    while s.chars().last().is_some_and(|c| c.is_whitespace()) {
        s.pop();
    }
    while s.chars().last().is_some_and(|c| !c.is_whitespace()) {
        s.pop();
    }
}

impl CommandPalette {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.query.clear();
            self.query_selected_all = false;
            self.selected = 0;
            self.scroll_offset = 0;
        }
    }

    pub fn set_action_shortcuts(&mut self, shortcuts: std::collections::HashMap<String, String>) {
        self.action_shortcuts = shortcuts;
    }

    pub fn set_custom_entries(&mut self, entries: Vec<CustomPaletteEntry>) {
        self.custom_entries = entries;
        self.selected = 0;
        self.scroll_offset = 0;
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
            .filter_map(|e| palette_match_score(&self.query, e.label, "").map(|score| (score, e)))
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
                    shortcut: self
                        .action_shortcuts
                        .get(entry.action)
                        .cloned()
                        .unwrap_or_default(),
                    command: PaletteCommand::Ghostty {
                        title: entry.title,
                        description: entry.description,
                        action: entry.action,
                    },
                });
            }
        }
        for entry in PALETTE_ENTRIES {
            let (action_key, description) = match entry.action {
                PaletteAction::SessionSwitcher => ("session_switcher", ""),
                PaletteAction::NextTheme => ("next_theme", ""),
                PaletteAction::ToggleCustomShader => ("toggle_custom_shader", ""),
                PaletteAction::ToggleMobileBar => ("toggle_mobile_bar", ""),
                PaletteAction::SelectFontFamily => (
                    "prompt_font_family",
                    "Choose and save the terminal font family.",
                ),
                PaletteAction::SetFontSize => (
                    "prompt_font_size",
                    "Choose or enter and save the default terminal font size.",
                ),
                PaletteAction::SaveWorkspaceBundle => (
                    "save_workspace_bundle",
                    "Save all open windows, tabs, splits, and sessions as a named bundle.",
                ),
                PaletteAction::RestoreWorkspaceBundle => (
                    "restore_workspace_bundle",
                    "Reopen a saved workspace bundle of windows, tabs, splits, and sessions.",
                ),
                _ => continue,
            };
            if seen_titles.insert(entry.label.to_ascii_lowercase()) {
                let shortcut = if let Some(s) = self.action_shortcuts.get(action_key) {
                    s.clone()
                } else if self.action_shortcuts.is_empty() {
                    entry.shortcut.to_owned()
                } else {
                    String::new()
                };
                all.push(PaletteDisplayItem {
                    label: entry.label.to_owned(),
                    description: description.to_owned(),
                    shortcut,
                    command: PaletteCommand::Builtin(entry.action),
                });
            }
        }
        for entry in &self.custom_entries {
            all.push(PaletteDisplayItem {
                label: entry.title.clone(),
                description: entry.description.clone(),
                shortcut: self
                    .action_shortcuts
                    .get(&entry.action)
                    .cloned()
                    .unwrap_or_default(),
                command: PaletteCommand::Custom(entry.clone()),
            });
        }

        if self.query.trim().is_empty() {
            return all.into_iter().map(|item| (100, item)).collect();
        }
        let mut hits: Vec<(i32, PaletteDisplayItem)> = all
            .into_iter()
            .filter_map(|item| {
                let score = palette_match_score(&self.query, &item.label, &item.description)?;
                Some((score, item))
            })
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
        hits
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
        let next = (self.selected as isize + delta).rem_euclid(len as isize);
        self.selected = next as usize;
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(len, self.selected, self.scroll_offset, visible.max(1));
    }

    pub fn move_selection_items(&mut self, delta: isize) {
        self.move_selection_items_in_view(delta, 8);
    }

    pub fn move_selection_items_in_view(&mut self, delta: isize, visible: usize) {
        let len = self.filtered_items().len();
        if len == 0 {
            self.selected = 0;
            self.scroll_offset = 0;
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(len as isize);
        self.selected = next as usize;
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
        let next = (self.selected as isize + delta).clamp(0, (len - 1) as isize);
        self.selected = next as usize;
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(len, self.selected, self.scroll_offset, visible.max(1));
    }

    pub fn page_selection_items_in_view(&mut self, delta: isize, visible: usize) {
        let len = self.filtered_items().len();
        if len == 0 {
            self.selected = 0;
            self.scroll_offset = 0;
            return;
        }
        let next = (self.selected as isize + delta).clamp(0, (len - 1) as isize);
        self.selected = next as usize;
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(len, self.selected, self.scroll_offset, visible.max(1));
    }

    pub fn scroll_by(&mut self, delta: isize, visible: usize) -> bool {
        let len = self.filtered().len();
        self.apply_scroll_by(len, delta, visible)
    }

    pub fn scroll_items_by(&mut self, delta: isize, visible: usize) -> bool {
        let len = self.filtered_items().len();
        self.apply_scroll_by(len, delta, visible)
    }

    pub fn set_scroll_offset(&mut self, offset: usize, unified: bool, visible: usize) {
        let len = if unified {
            self.filtered_items().len()
        } else {
            self.filtered().len()
        };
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

    fn apply_scroll_by(&mut self, len: usize, delta: isize, visible: usize) -> bool {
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

    pub fn jump_to_edge_items_in_view(&mut self, to_end: bool, visible: usize) {
        let len = self.filtered_items().len();
        if len == 0 {
            self.selected = 0;
            self.scroll_offset = 0;
            return;
        }
        self.selected = if to_end { len - 1 } else { 0 };
        self.scroll_offset =
            crate::overlay::clamp_list_scroll(len, self.selected, self.scroll_offset, visible.max(1));
    }

    pub fn accept(&mut self) -> Option<PaletteAction> {
        let hits = self.filtered();
        let entry = hits.get(self.selected).or_else(|| hits.first())?;
        self.open = false;
        self.query_selected_all = false;
        Some(entry.1.action)
    }

    pub fn accept_command(&mut self) -> Option<PaletteCommand> {
        let hits = self.filtered_items();
        let entry = hits.get(self.selected).or_else(|| hits.first())?;
        self.open = false;
        self.query_selected_all = false;
        Some(entry.1.command.clone())
    }
}

/// Splits shortcut strings into individual keycap tokens matching Ghostty's
/// `CommandPalette.swift` `symbols: [String]` representation.
/// Examples: `"⌥⇧⌘W"` -> `["⌥", "⇧", "⌘", "W"]`, `"Ctrl+Shift+P"` -> `["Ctrl", "Shift", "P"]`.
pub fn split_shortcut_symbols(shortcut: &str) -> Vec<String> {
    let s = shortcut.trim();
    if s.is_empty() {
        return Vec::new();
    }
    let mut raw_tokens = Vec::new();
    if s.contains('+') {
        let mut current = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '+' {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    raw_tokens.push(trimmed.to_owned());
                    current.clear();
                    if chars.peek().is_none() {
                        raw_tokens.push("+".to_owned());
                    }
                } else {
                    current.clear();
                    if raw_tokens.last().map(String::as_str) != Some("+") {
                        raw_tokens.push("+".to_owned());
                    }
                }
            } else {
                current.push(c);
            }
        }
        let trimmed = current.trim();
        if !trimmed.is_empty() {
            raw_tokens.push(trimmed.to_owned());
        }
    } else {
        raw_tokens.push(s.to_owned());
    }

    let mut out = Vec::new();
    for tok in raw_tokens {
        let mut chars = tok.chars().peekable();
        let mut has_mod_sym = false;
        while let Some(&c) = chars.peek() {
            if matches!(c, '⌃' | '⌥' | '⇧' | '⌘') {
                has_mod_sym = true;
                out.push(c.to_string());
                chars.next();
            } else {
                break;
            }
        }
        let rest: String = chars.collect();
        if !rest.is_empty() {
            if has_mod_sym {
                out.push(rest);
            } else {
                out.push(tok);
            }
        }
    }
    out
}

/// Scores a palette entry matching Ghostty's `filteredAndSorted` priority:
/// exact title > prefix title > substring title > fuzzy title > description.
fn palette_match_score(query: &str, title: &str, description: &str) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(100);
    }
    let t = title.to_lowercase();
    if t == q {
        return Some(5_000 - (title.chars().count() as i32).min(400));
    }
    if t.starts_with(&q) {
        return Some(4_000 - (title.chars().count() as i32).min(400));
    }
    if let Some(pos) = t.find(&q) {
        let sub = -((pos as i32) * 4) - (title.chars().count() as i32);
        return Some(3_000 + sub.clamp(-400, 400));
    }
    if let Some(s) = fuzzy_score(&q, title) {
        return Some(2_000 + s.clamp(-400, 400));
    }
    if !description.is_empty() {
        let d = description.to_lowercase();
        if let Some(pos) = d.find(&q) {
            let sub = 250 - (pos as i32).min(200) - (description.chars().count() as i32 / 8);
            return Some(1_000 + sub.clamp(-400, 400));
        }
        if let Some(s) = fuzzy_score(&q, description) {
            return Some(1_000 + s.clamp(-400, 199));
        }
    }
    None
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
