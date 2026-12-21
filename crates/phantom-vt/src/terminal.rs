use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthChar;

use crate::cell::{Cell, Color, GraphemePool, HyperlinkPool, Style, StyleTable};
use crate::page::{
    DEFAULT_HOT_SCROLLBACK_ROWS, DEFAULT_MAX_SCROLLBACK_ROWS, PageMemoryStats, PageRing,
    SemanticZone, detect_right_prompt_split, is_default_blank,
};
use crate::parser::Parser;
use crate::protocols::{
    KITTY_UNICODE_PLACEHOLDER, KittyClipboardEvent, KittyGraphicsStore, KittyKeyboardFlags,
    KittyKeyboardStack, PromptBlockIndex, ResolvedUnicodePlacement, decode_base64,
    kitty_diacritic_index,
};
use crate::search::{SearchEngine, SearchMatch};
use crate::tmux::{TmuxEvent, TmuxParser};

const VT_EVENT_LOG_CAP: usize = 128;
const OSC99_PENDING_CAP: usize = 64;

/// Parsed metadata from Kitty's text sizing protocol (`OSC 66`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KittyTextSizing {
    pub scale: u8,
    pub width: u8,
    pub numerator: u8,
    pub denominator: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Osc99Occasion {
    Always,
    Unfocused,
    Never,
}

#[derive(Clone, Debug)]
struct Osc99Pending {
    title: String,
    body: String,
    #[allow(dead_code)]
    urgency: u8,
    occasion: Osc99Occasion,
}

#[derive(Clone, Copy, Debug)]
struct PendingRightJump {
    abs_row: usize,
    from_col: u16,
    to_col: u16,
}

impl Default for Osc99Pending {
    fn default() -> Self {
        Self {
            title: String::new(),
            body: String::new(),
            urgency: 1,
            occasion: Osc99Occasion::Always,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CursorStyle {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    pub style: CursorStyle,
    pub visible: bool,
    pub pending_wrap: bool,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            col: 0,
            row: 0,
            style: CursorStyle::Block,
            visible: true,
            pending_wrap: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseTrackingMode {
    None,
    X10,
    ButtonEvent,
    AnyEvent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphemeWidthMethod {
    #[default]
    Unicode,
    Legacy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgressReport {
    Hidden,
    Normal(u8),
    Error(u8),
    Indeterminate,
    Paused(u8),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalModes {
    pub auto_wrap: bool,
    pub origin_mode: bool,
    pub insert_mode: bool,
    pub app_cursor_keys: bool,
    pub bracketed_paste: bool,
    pub sync_output: bool,
    pub focus_events: bool,
    pub mouse_mode: MouseTrackingMode,
    pub mouse_sgr: bool,
    pub grapheme_clustering: bool,
    pub left_right_margin_mode: bool,
}

impl Default for TerminalModes {
    fn default() -> Self {
        Self {
            auto_wrap: true,
            origin_mode: false,
            insert_mode: false,
            app_cursor_keys: false,
            bracketed_paste: false,
            sync_output: false,
            focus_events: false,
            mouse_mode: MouseTrackingMode::None,
            mouse_sgr: false,
            grapheme_clustering: true,
            left_right_margin_mode: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub start_abs_row: usize,
    pub start_col: u16,
    pub end_abs_row: usize,
    pub end_col: u16,
}

impl Selection {
    pub fn normalized(self) -> ((usize, u16), (usize, u16)) {
        let a = (self.start_abs_row, self.start_col);
        let b = (self.end_abs_row, self.end_col);
        if a <= b { (a, b) } else { (b, a) }
    }
}

#[derive(Clone, Debug)]
struct SavedCursor {
    cursor: Cursor,
    style: Style,
    origin_mode: bool,
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
    pub ring: PageRing,
    pub cursor: Cursor,
    pub scroll_top: u16,
    pub scroll_bottom: u16,
    pub scroll_left: u16,
    pub scroll_right: u16,
    pub tab_stops: Vec<bool>,
    saved: Option<SavedCursor>,
}

impl Screen {
    pub fn new(cols: u16, rows: u16, hot_rows: usize, max_rows: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let ring = PageRing::new(cols, rows, hot_rows, max_rows);
        let tab_stops = default_tab_stops(cols);
        Self {
            cols,
            rows,
            ring,
            cursor: Cursor::default(),
            scroll_top: 0,
            scroll_bottom: rows - 1,
            scroll_left: 0,
            scroll_right: cols - 1,
            tab_stops,
            saved: None,
        }
    }

    #[inline]
    pub fn viewport_base_abs_row(&self) -> usize {
        self.ring.total_rows().saturating_sub(self.rows as usize)
    }

    #[inline]
    pub fn abs_row(&self, screen_row: u16) -> usize {
        self.viewport_base_abs_row() + (screen_row.min(self.rows - 1) as usize)
    }

    pub fn clear_all(&mut self, style_id: u16) {
        self.ring.reset(self.cols, self.rows);
        if style_id != 0 {
            let base = self.viewport_base_abs_row();
            for r in 0..self.rows as usize {
                if let Some((cells, meta)) = self.ring.hot_row_pair_mut(base + r) {
                    cells.fill(Cell::blank(style_id));
                    meta.len_hint = 0;
                    meta.set_dirty(true);
                }
            }
        }
        self.cursor.col = 0;
        self.cursor.row = 0;
        self.cursor.pending_wrap = false;
    }

    pub fn resize(&mut self, new_cols: u16, new_rows: u16, is_alt: bool) {
        let new_cols = new_cols.max(1);
        let new_rows = new_rows.max(1);
        if is_alt {
            self.cols = new_cols;
            self.rows = new_rows;
            self.ring.reset(new_cols, new_rows);
            self.cursor.col = self.cursor.col.min(new_cols - 1);
            self.cursor.row = self.cursor.row.min(new_rows - 1);
        } else {
            let old_cursor_abs = self.abs_row(self.cursor.row);
            let old_cursor_col = self.cursor.col;
            self.ring.trim_trailing_blank_rows(old_cursor_abs + 1);
            let (new_cursor_abs, new_cursor_col) = self.ring.resize_reflow_with_cursor(
                new_cols,
                new_rows,
                0,
                old_cursor_abs,
                old_cursor_col,
            );
            self.cols = new_cols;
            self.rows = new_rows;
            let new_base = self.viewport_base_abs_row();
            self.cursor.row = new_cursor_abs
                .saturating_sub(new_base)
                .min(new_rows.saturating_sub(1) as usize) as u16;
            self.cursor.col = new_cursor_col.min(new_cols - 1);
        }
        self.tab_stops = default_tab_stops(new_cols);
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.scroll_left = 0;
        self.scroll_right = new_cols - 1;
        self.cursor.pending_wrap = false;
    }
}

fn default_tab_stops(cols: u16) -> Vec<bool> {
    (0..cols).map(|c| c > 0 && c % 8 == 0).collect()
}

/// Serialized viewport snapshot exchanged during cross-device attach/handoff.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TerminalSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub using_alt: bool,
    pub cursor: Cursor,
    pub modes: TerminalModes,
    pub title: String,
    pub cwd: Option<String>,
    pub styles: StyleTable,
    pub graphemes: GraphemePool,
    pub hyperlinks: HyperlinkPool,
    pub rows_data: Vec<(Vec<Cell>, crate::page::RowMeta)>,
}

/// Complete VT500 + Ghostty-class terminal state machine and screen manager.
#[derive(Clone, Debug)]
pub struct Terminal {
    pub primary: Screen,
    pub alternate: Screen,
    pub using_alt: bool,
    pub styles: StyleTable,
    pub graphemes: GraphemePool,
    pub hyperlinks: HyperlinkPool,
    pub modes: TerminalModes,
    pub kitty_kbd_primary: KittyKeyboardStack,
    pub kitty_kbd_alt: KittyKeyboardStack,
    pub prompts: PromptBlockIndex,
    pub graphics: KittyGraphicsStore,
    pub title: String,
    pub icon_title: String,
    pub cwd: Option<String>,
    pub bell_count: u64,
    pub viewport_scroll: usize,
    pub selection: Option<Selection>,
    pub pending_replies: Vec<Vec<u8>>,
    pub pending_clipboard: Option<(u8, Vec<u8>)>,
    pub pending_clipboard_read: Option<u8>,
    pub pending_notifications: Vec<(String, String)>,
    pub pending_kitty_clipboard: Vec<KittyClipboardEvent>,
    pub pending_tmux_events: Vec<TmuxEvent>,
    pub user_vars: HashMap<String, String>,
    pub attention_requested: bool,
    pub last_text_sizing: Option<KittyTextSizing>,
    pub inspector_recording: bool,
    pub vt_event_log: VecDeque<String>,
    pub progress: Option<ProgressReport>,
    pub pointer_shape: Option<String>,
    pub color_scheme_dark: bool,
    pub title_report_allowed: bool,
    pub pixel_size: (u32, u32),
    pub cell_pixel_size: (u16, u16),
    pub enquiry_response: String,
    pub grapheme_width_method: GraphemeWidthMethod,
    pub any_dirty: bool,
    default_fg: (u8, u8, u8),
    default_bg: (u8, u8, u8),
    default_cursor: (u8, u8, u8),
    default_palette: Box<[(u8, u8, u8); 256]>,
    osc_color_report_16bit: bool,
    fg_override: Option<(u8, u8, u8)>,
    bg_override: Option<(u8, u8, u8)>,
    cursor_override: Option<(u8, u8, u8)>,
    cursor_text_override: Option<(u8, u8, u8)>,
    selection_fg_override: Option<(u8, u8, u8)>,
    selection_bg_override: Option<(u8, u8, u8)>,
    palette_overrides: Box<[Option<(u8, u8, u8)>; 256]>,
    osc99_pending: HashMap<String, Osc99Pending>,
    pending_right_jump: Option<PendingRightJump>,
    tmux_parser: TmuxParser,
    last_graphic_char: Option<char>,
    cursor_style_code: u16,
    active_style: Style,
    active_style_id: u16,
    active_hyperlink_id: u16,
    parser: Parser,
}

impl Terminal {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self::with_scrollback(
            cols,
            rows,
            DEFAULT_HOT_SCROLLBACK_ROWS,
            DEFAULT_MAX_SCROLLBACK_ROWS,
        )
    }

    pub fn with_scrollback(
        cols: u16,
        rows: u16,
        hot_scrollback_rows: usize,
        max_scrollback_rows: usize,
    ) -> Self {
        let primary = Screen::new(cols, rows, hot_scrollback_rows, max_scrollback_rows);
        let alternate = Screen::new(cols, rows, rows as usize, 0);
        Self {
            primary,
            alternate,
            using_alt: false,
            styles: StyleTable::new(),
            graphemes: GraphemePool::new(),
            hyperlinks: HyperlinkPool::new(),
            modes: TerminalModes::default(),
            kitty_kbd_primary: KittyKeyboardStack::default(),
            kitty_kbd_alt: KittyKeyboardStack::default(),
            prompts: PromptBlockIndex::new(),
            graphics: KittyGraphicsStore::new(),
            title: String::from("Phantom"),
            icon_title: String::new(),
            cwd: None,
            bell_count: 0,
            viewport_scroll: 0,
            selection: None,
            pending_replies: Vec::new(),
            pending_clipboard: None,
            pending_clipboard_read: None,
            pending_notifications: Vec::new(),
            pending_kitty_clipboard: Vec::new(),
            pending_tmux_events: Vec::new(),
            user_vars: HashMap::new(),
            attention_requested: false,
            last_text_sizing: None,
            inspector_recording: false,
            vt_event_log: VecDeque::new(),
            progress: None,
            pointer_shape: None,
            color_scheme_dark: true,
            title_report_allowed: false,
            pixel_size: (0, 0),
            cell_pixel_size: (0, 0),
            enquiry_response: String::new(),
            grapheme_width_method: GraphemeWidthMethod::Unicode,
            any_dirty: true,
            default_fg: (220, 224, 232),
            default_bg: (24, 26, 32),
            default_cursor: (220, 224, 232),
            default_palette: Box::new(default_xterm_palette()),
            osc_color_report_16bit: true,
            fg_override: None,
            bg_override: None,
            cursor_override: None,
            cursor_text_override: None,
            selection_fg_override: None,
            selection_bg_override: None,
            palette_overrides: Box::new([None; 256]),
            osc99_pending: HashMap::new(),
            pending_right_jump: None,
            tmux_parser: TmuxParser::new(),
            last_graphic_char: None,
            cursor_style_code: 2,
            active_style: Style::default(),
            active_style_id: 0,
            active_hyperlink_id: 0,
            parser: Parser::new(),
        }
    }

    /// Configures theme default colors used for OSC 4/10/11/12 queries and reset behavior.
    pub fn set_default_colors(
        &mut self,
        fg: (u8, u8, u8),
        bg: (u8, u8, u8),
        cursor: (u8, u8, u8),
        palette_16: [(u8, u8, u8); 16],
        report_format_16bit: bool,
    ) {
        self.default_fg = fg;
        self.default_bg = bg;
        self.default_cursor = cursor;
        self.default_palette[..16].copy_from_slice(&palette_16);
        self.osc_color_report_16bit = report_format_16bit;
    }

    #[inline]
    pub fn effective_fg_override(&self) -> Option<(u8, u8, u8)> {
        self.fg_override
    }

    #[inline]
    pub fn effective_bg_override(&self) -> Option<(u8, u8, u8)> {
        self.bg_override
    }

    #[inline]
    pub fn effective_cursor_override(&self) -> Option<(u8, u8, u8)> {
        self.cursor_override
    }

    #[inline]
    pub fn effective_cursor_text_override(&self) -> Option<(u8, u8, u8)> {
        self.cursor_text_override
    }

    #[inline]
    pub fn effective_selection_fg_override(&self) -> Option<(u8, u8, u8)> {
        self.selection_fg_override
    }

    #[inline]
    pub fn effective_selection_bg_override(&self) -> Option<(u8, u8, u8)> {
        self.selection_bg_override
    }

    #[inline]
    pub fn palette_override(&self, idx: u8) -> Option<(u8, u8, u8)> {
        self.palette_overrides[idx as usize]
    }

    /// Resolves runs of `U+10EEEE` Kitty Unicode placeholder cells on the visible viewport
    /// against stored `U=1` virtual placements.
    pub fn resolve_unicode_placements(&self) -> Vec<ResolvedUnicodePlacement> {
        let screen = self.screen();
        let base = screen
            .viewport_base_abs_row()
            .saturating_sub(self.viewport_scroll);
        let rows = screen.rows as usize;
        let mut out = Vec::new();

        for r in 0..rows {
            let abs_row = base + r;
            let Some(cells) = screen.ring.hot_row_cells(abs_row) else {
                continue;
            };
            let mut active: Option<PlaceholderRun> = None;

            for (col_idx, cell) in cells.iter().enumerate() {
                if cell.is_wide_spacer() {
                    continue;
                }
                let parsed = parse_placeholder_cell(*cell, &self.styles, &self.graphemes);
                match (active.as_mut(), parsed) {
                    (Some(run), Some(next)) if run.can_append(&next) => {
                        run.width += 1;
                    }
                    (Some(run), Some(next)) => {
                        self.flush_placeholder_run(*run, &mut out);
                        active = Some(next.start(abs_row, col_idx as u16));
                    }
                    (Some(run), None) => {
                        self.flush_placeholder_run(*run, &mut out);
                        active = None;
                    }
                    (None, Some(next)) => {
                        active = Some(next.start(abs_row, col_idx as u16));
                    }
                    (None, None) => {}
                }
            }
            if let Some(run) = active {
                self.flush_placeholder_run(run, &mut out);
            }
        }
        out
    }

    fn flush_placeholder_run(&self, run: PlaceholderRun, out: &mut Vec<ResolvedUnicodePlacement>) {
        let image_id = run.image_id();
        let placement_id = run.placement_id.unwrap_or(0);
        if let Some(vp) = self
            .graphics
            .lookup_virtual_placement(image_id, placement_id)
        {
            out.push(ResolvedUnicodePlacement {
                abs_row: run.abs_row,
                col: run.col,
                image_id,
                placement_id: vp.placement_id,
                image_row: run.row,
                image_col: run.image_col,
                width: run.width,
                virtual_cols: vp.cols,
                virtual_rows: vp.rows,
                source_x: vp.source_x,
                source_y: vp.source_y,
                source_w: vp.source_w,
                source_h: vp.source_h,
            });
        }
    }

    /// Returns a human-readable VT inspector summary for the cell at viewport `(col, row)`.
    pub fn inspect_cell(&self, col: u16, row: u16) -> Option<String> {
        let (_, cells) = self.visible_row_hot(row)?;
        let cell = *cells.get(col as usize)?;
        let style = self.styles.get(cell.style_id);
        let text_desc = if cell.is_wide_spacer() {
            "wide-spacer".to_owned()
        } else if cell.is_grapheme() {
            let g = self.graphemes.get(cell.raw_value()).unwrap_or("");
            let cps: Vec<String> = g.chars().map(|c| format!("U+{:04X}", c as u32)).collect();
            format!("grapheme({:?}, [{}])", g, cps.join(" "))
        } else if let Some(ch) = cell.as_char() {
            format!("char({:?}, U+{:04X})", ch, ch as u32)
        } else {
            "empty".to_owned()
        };
        let mut parts = vec![
            format!("({col},{row}) {text_desc}"),
            format!(
                "fg={:?} bg={:?} ul={:?} ulc={:?} flags={:?}",
                style.fg, style.bg, style.underline, style.underline_color, style.flags
            ),
        ];
        if cell.is_wide() {
            parts.push("wide".to_owned());
        }
        if let Some(id) = cell.hyperlink_id()
            && let Some(entry) = self.hyperlinks.get(id)
        {
            parts.push(format!("link={}", entry.uri));
        }
        Some(parts.join(" "))
    }

    /// Returns a concise summary of currently active terminal modes for inspector display.
    pub fn modes_summary(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.using_alt {
            out.push("alt_screen".to_owned());
        }
        if self.modes.auto_wrap {
            out.push("auto_wrap".to_owned());
        }
        if self.modes.origin_mode {
            out.push("origin_mode".to_owned());
        }
        if self.modes.insert_mode {
            out.push("insert_mode".to_owned());
        }
        if self.modes.app_cursor_keys {
            out.push("app_cursor_keys".to_owned());
        }
        if self.modes.bracketed_paste {
            out.push("bracketed_paste".to_owned());
        }
        if self.modes.sync_output {
            out.push("sync_output".to_owned());
        }
        if self.modes.focus_events {
            out.push("focus_events".to_owned());
        }
        if self.modes.mouse_mode != MouseTrackingMode::None {
            out.push(format!("mouse_mode={:?}", self.modes.mouse_mode));
        }
        if self.modes.mouse_sgr {
            out.push("mouse_sgr".to_owned());
        }
        if self.modes.grapheme_clustering {
            out.push("grapheme_clustering".to_owned());
        }
        if self.modes.left_right_margin_mode {
            out.push("left_right_margin_mode".to_owned());
        }
        let kitty = self.kitty_keyboard_flags().bits();
        if kitty != 0 {
            out.push(format!("kitty_kbd=0x{kitty:02x}"));
        }
        if !self.screen().cursor.visible {
            out.push("cursor_hidden".to_owned());
        }
        out
    }

    pub(crate) fn record_vt_event(&mut self, summary: String) {
        if !self.inspector_recording {
            return;
        }
        if self.vt_event_log.len() >= VT_EVENT_LOG_CAP {
            self.vt_event_log.pop_front();
        }
        self.vt_event_log.push_back(summary);
    }

    #[inline]
    pub fn screen(&self) -> &Screen {
        if self.using_alt {
            &self.alternate
        } else {
            &self.primary
        }
    }

    #[inline]
    pub fn screen_mut(&mut self) -> &mut Screen {
        if self.using_alt {
            &mut self.alternate
        } else {
            &mut self.primary
        }
    }

    #[inline]
    pub fn cols(&self) -> u16 {
        self.screen().cols
    }

    #[inline]
    pub fn rows(&self) -> u16 {
        self.screen().rows
    }

    #[inline]
    pub fn active_style(&self) -> Style {
        self.active_style
    }

    #[inline]
    pub fn set_active_style(&mut self, style: Style) {
        self.active_style = style;
        self.active_style_id = self.styles.intern(style);
    }

    #[inline]
    pub fn kitty_keyboard_flags(&self) -> KittyKeyboardFlags {
        if self.using_alt {
            self.kitty_kbd_alt.current()
        } else {
            self.kitty_kbd_primary.current()
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut parser = core::mem::take(&mut self.parser);
        parser.feed(self, bytes);
        self.parser = parser;
        self.any_dirty = true;
    }

    pub fn feed_scalar(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut parser = core::mem::take(&mut self.parser);
        parser.feed_scalar(self, bytes);
        self.parser = parser;
        self.any_dirty = true;
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.pending_right_jump = None;
        self.primary.resize(cols, rows, false);
        self.alternate.resize(cols, rows, true);
        self.viewport_scroll = self.viewport_scroll.min(self.max_scroll_offset());
        self.any_dirty = true;
    }

    pub fn max_scroll_offset(&self) -> usize {
        self.screen().viewport_base_abs_row()
    }

    pub fn scroll_viewport(&mut self, delta_lines: isize) {
        if self.using_alt {
            self.viewport_scroll = 0;
            return;
        }
        let max = self.max_scroll_offset();
        let next = if delta_lines >= 0 {
            self.viewport_scroll.saturating_add(delta_lines as usize)
        } else {
            self.viewport_scroll
                .saturating_sub(delta_lines.unsigned_abs())
        };
        self.viewport_scroll = next.min(max);
        self.any_dirty = true;
    }

    pub fn visible_row(&mut self, screen_row: u16) -> Option<(crate::page::RowMeta, &[Cell])> {
        let base = self
            .screen()
            .viewport_base_abs_row()
            .saturating_sub(self.viewport_scroll);
        let abs = base + (screen_row as usize);
        self.screen_mut().ring.read_row(abs)
    }

    pub fn visible_row_hot(&self, screen_row: u16) -> Option<(crate::page::RowMeta, &[Cell])> {
        let screen = self.screen();
        let base = screen
            .viewport_base_abs_row()
            .saturating_sub(self.viewport_scroll);
        let abs = base + (screen_row as usize);
        let meta = *screen.ring.hot_row_meta(abs)?;
        let cells = screen.ring.hot_row_cells(abs)?;
        Some((meta, cells))
    }

    pub fn clear_dirty_flags(&mut self) {
        self.any_dirty = false;
        let screen = self.screen_mut();
        let base = screen.viewport_base_abs_row();
        let rows = screen.rows as usize;
        for r in 0..rows {
            if let Some((_, meta)) = screen.ring.hot_row_pair_mut(base + r) {
                meta.set_dirty(false);
            }
        }
    }

    pub fn search(
        &self,
        query: &str,
        use_regex: bool,
        case_insensitive: bool,
        max_matches: usize,
    ) -> Result<Vec<SearchMatch>, String> {
        SearchEngine::search(
            &self.screen().ring,
            &self.graphemes,
            query,
            use_regex,
            case_insensitive,
            max_matches,
        )
    }

    pub fn memory_stats(&self) -> PageMemoryStats {
        self.primary.ring.memory_stats()
    }

    pub fn selected_text(&mut self) -> Option<String> {
        let sel = self.selection?;
        let ((r0, _), (r1, _)) = sel.normalized();
        let mut out = String::new();
        for abs_row in r0..=r1 {
            let graphemes = &self.graphemes;
            if let Some((meta, cells)) = self
                .screen()
                .ring
                .hot_row_meta(abs_row)
                .and_then(|m| self.screen().ring.hot_row_cells(abs_row).map(|c| (*m, c)))
            {
                append_selected_row(cells, meta, graphemes, abs_row, sel, &mut out);
            } else {
                // Fallback to cold LRU read if selection reaches cold scrollback.
                let graphemes_copy = self.graphemes.clone();
                if let Some((meta, cells)) = self.screen_mut().ring.read_row(abs_row) {
                    append_selected_row(cells, meta, &graphemes_copy, abs_row, sel, &mut out);
                }
            }
            if abs_row < r1 {
                out.push('\n');
            }
        }
        Some(out)
    }

    /// Exports a compact LZ4-compressed viewport + recent history snapshot for fast sync attachment.
    pub fn export_snapshot(&mut self) -> Vec<u8> {
        let using_alt = self.using_alt;
        let screen = self.screen_mut();
        let total = screen.ring.total_rows();
        let keep = (screen.rows as usize).saturating_add(256).min(total);
        let start = total.saturating_sub(keep);
        let mut rows_data = Vec::with_capacity(keep);
        for abs_row in start..total {
            if let Some((meta, cells)) = screen.ring.read_row(abs_row) {
                rows_data.push((cells.to_vec(), meta));
            }
        }
        let cols = screen.cols;
        let rows = screen.rows;
        let cursor = screen.cursor;
        let snap = TerminalSnapshot {
            cols,
            rows,
            using_alt,
            cursor,
            modes: self.modes.clone(),
            title: self.title.clone(),
            cwd: self.cwd.clone(),
            styles: self.styles.clone(),
            graphemes: self.graphemes.clone(),
            hyperlinks: self.hyperlinks.clone(),
            rows_data,
        };
        let encoded = postcard::to_allocvec(&snap).unwrap_or_default();
        lz4_flex::compress_prepend_size(&encoded)
    }

    pub fn apply_snapshot(&mut self, lz4_bytes: &[u8]) -> Result<(), String> {
        let raw = lz4_flex::decompress_size_prepended(lz4_bytes).map_err(|e| e.to_string())?;
        let mut snap: TerminalSnapshot = postcard::from_bytes(&raw).map_err(|e| e.to_string())?;
        snap.styles.rebuild_index();
        snap.graphemes.rebuild_index();
        snap.hyperlinks.rebuild_index();

        self.using_alt = snap.using_alt;
        self.modes = snap.modes;
        self.title = snap.title;
        self.cwd = snap.cwd;
        self.styles = snap.styles;
        self.graphemes = snap.graphemes;
        self.hyperlinks = snap.hyperlinks;
        self.viewport_scroll = 0;

        let cols = snap.cols.max(1);
        let rows = snap.rows.max(1);
        self.primary.resize(cols, rows, true);
        self.alternate.resize(cols, rows, true);

        let screen = self.screen_mut();
        screen.ring.reset(cols, 1);
        // Replace with exact snapshot rows.
        screen.ring = PageRing::new(
            cols,
            snap.rows_data.len().max(rows as usize) as u16,
            DEFAULT_HOT_SCROLLBACK_ROWS,
            DEFAULT_MAX_SCROLLBACK_ROWS,
        );
        let total = screen.ring.total_rows();
        let base = total.saturating_sub(snap.rows_data.len());
        for (i, (cells, mut meta)) in snap.rows_data.into_iter().enumerate() {
            if let Some((dst, dst_meta)) = screen.ring.hot_row_pair_mut(base + i) {
                let n = dst.len().min(cells.len());
                dst[..n].copy_from_slice(&cells[..n]);
                meta.set_dirty(true);
                *dst_meta = meta;
            }
        }
        screen.cursor = snap.cursor;
        self.pending_right_jump = None;
        self.any_dirty = true;
        Ok(())
    }

    // --- Fast-path & VT action handlers ---

    #[inline]
    pub(crate) fn write_ascii_run(&mut self, run: &[u8]) {
        if run.is_empty() {
            return;
        }
        let style_id = self.active_style_id;
        let hyperlink_id = self.active_hyperlink_id;
        let auto_wrap = self.modes.auto_wrap;
        let lr_mode = self.modes.left_right_margin_mode;
        let zone = self.prompts.current_zone();
        let mut consumed = 0usize;
        let flags_hi = if hyperlink_id != 0 {
            crate::cell::FLAG_HYPERLINK
        } else {
            0
        };

        while consumed < run.len() {
            if self.screen().cursor.pending_wrap {
                if auto_wrap {
                    self.do_wrap_newline(zone);
                } else {
                    self.screen_mut().cursor.pending_wrap = false;
                }
            }

            let (abs_row, col, cols, right_limit) = {
                let s = self.screen();
                let limit = if lr_mode && s.cursor.col <= s.scroll_right {
                    (s.scroll_right as usize + 1).min(s.cols as usize)
                } else {
                    s.cols as usize
                };
                (
                    s.abs_row(s.cursor.row),
                    s.cursor.col as usize,
                    s.cols as usize,
                    limit,
                )
            };
            let avail = right_limit.saturating_sub(col).max(1);
            let take = avail.min(run.len() - consumed);

            if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
                if (meta.flags & crate::page::ROW_FLAG_WIDE) != 0 {
                    clear_wide_overlap(cells, col, (col + take).min(cols), style_id);
                }
                let dst_slice = &mut cells[col..col + take];
                let src_slice = &run[consumed..consumed + take];
                for i in 0..take {
                    dst_slice[i] = Cell {
                        payload: (src_slice[i] as u32) | flags_hi,
                        style_id,
                        extra: hyperlink_id,
                    };
                }
                meta.len_hint = meta.len_hint.max((col + take) as u16);
                meta.set_dirty(true);
            }

            consumed += take;
            let s = self.screen_mut();
            if col + take >= right_limit {
                s.cursor.col = (right_limit - 1) as u16;
                if auto_wrap {
                    s.cursor.pending_wrap = true;
                }
            } else {
                s.cursor.col = (col + take) as u16;
                s.cursor.pending_wrap = false;
            }
        }
        self.last_graphic_char = Some(run[run.len() - 1] as char);
    }

    pub(crate) fn write_char(&mut self, ch: char) {
        let cluster_mode = self.modes.grapheme_clustering;
        let unicode_width_mode = self.grapheme_width_method == GraphemeWidthMethod::Unicode;
        let raw_width = if ch == KITTY_UNICODE_PLACEHOLDER {
            1
        } else {
            UnicodeWidthChar::width(ch).unwrap_or(0)
        };

        if self.try_append_grapheme(ch, raw_width, cluster_mode, unicode_width_mode) {
            return;
        }

        if raw_width == 0 {
            return;
        }

        let wide = raw_width >= 2;
        let zone = self.prompts.current_zone();
        let auto_wrap = self.modes.auto_wrap;
        let lr_mode = self.modes.left_right_margin_mode;

        if self.screen().cursor.pending_wrap {
            if auto_wrap {
                self.do_wrap_newline(zone);
            } else {
                self.screen_mut().cursor.pending_wrap = false;
            }
        }

        let (cols, right_limit) = {
            let s = self.screen();
            let limit = if lr_mode && s.cursor.col <= s.scroll_right {
                (s.scroll_right + 1).min(s.cols)
            } else {
                s.cols
            };
            (s.cols, limit)
        };
        if wide && right_limit >= 2 && self.screen().cursor.col + 1 >= right_limit {
            if auto_wrap {
                self.do_wrap_newline(zone);
            } else {
                return;
            }
        }

        let insert_mode = self.modes.insert_mode;
        let style_id = self.active_style_id;
        let hyperlink_id = self.active_hyperlink_id;
        let abs_row = self.screen().abs_row(self.screen().cursor.row);
        let col = self.screen().cursor.col as usize;
        let cols_usize = cols as usize;
        let limit_usize = right_limit as usize;
        let cell_span = if wide && limit_usize >= 2 && col + 1 < limit_usize {
            2
        } else {
            1
        };

        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            clear_wide_overlap(cells, col, (col + cell_span).min(cols_usize), style_id);
            if insert_mode && col + cell_span < limit_usize {
                clear_wide_overlap(cells, limit_usize - cell_span, limit_usize, style_id);
                cells.copy_within(col..limit_usize - cell_span, col + cell_span);
            }
            if cell_span == 2 {
                cells[col] = Cell::from_char(ch, style_id, true, hyperlink_id);
                cells[col + 1] = Cell::wide_spacer(style_id, hyperlink_id);
                meta.flags |= crate::page::ROW_FLAG_WIDE;
            } else {
                cells[col] = Cell::from_char(ch, style_id, false, hyperlink_id);
            }
            if !ch.is_ascii() {
                meta.set_non_ascii(true);
            }
            meta.len_hint = meta.len_hint.max((col + cell_span) as u16);
            meta.set_dirty(true);
        }

        let s = self.screen_mut();
        if col + cell_span >= limit_usize {
            s.cursor.col = right_limit.saturating_sub(1);
            if auto_wrap {
                s.cursor.pending_wrap = true;
            }
        } else {
            s.cursor.col = (col + cell_span) as u16;
            s.cursor.pending_wrap = false;
        }
        self.last_graphic_char = Some(ch);
    }

    fn try_append_grapheme(
        &mut self,
        ch: char,
        raw_width: usize,
        cluster_mode: bool,
        unicode_width_mode: bool,
    ) -> bool {
        if ch.is_control() {
            return false;
        }
        let is_zero = raw_width == 0;
        let is_vs = is_variation_selector(ch);
        let is_zwj_ch = ch == '\u{200D}';
        let is_skin = is_skin_tone_modifier(ch);
        let is_ri = is_regional_indicator(ch);

        // Fast skip for ordinary characters without touching cell lookup unless needed.
        if !is_zero && !is_skin && !is_ri && !cluster_mode {
            return false;
        }

        let (abs_row, prev_col, right_limit) = {
            let s = self.screen();
            let left_edge = if self.modes.left_right_margin_mode && s.cursor.col >= s.scroll_left {
                s.scroll_left
            } else {
                0
            };
            let limit = if self.modes.left_right_margin_mode && s.cursor.col <= s.scroll_right {
                (s.scroll_right + 1).min(s.cols)
            } else {
                s.cols
            };
            let p_col = if s.cursor.pending_wrap {
                Some(s.cursor.col)
            } else if s.cursor.col > left_edge {
                Some(s.cursor.col - 1)
            } else {
                None
            };
            (s.abs_row(s.cursor.row), p_col, limit)
        };

        let Some(mut prev_col_u16) = prev_col else {
            return is_zero;
        };

        let (prev_cell, prev_text) = {
            let s = self.screen();
            let Some(cells) = s.ring.hot_row_cells(abs_row) else {
                return is_zero;
            };
            let mut idx = prev_col_u16 as usize;
            if idx >= cells.len() {
                return is_zero;
            }
            if cells[idx].is_wide_spacer() && idx > 0 {
                idx -= 1;
                prev_col_u16 = idx as u16;
            }
            let cell = cells[idx];
            let text = if cell.is_grapheme() {
                self.graphemes
                    .get(cell.raw_value())
                    .map(ToOwned::to_owned)
                    .unwrap_or_default()
            } else if let Some(base) = cell.as_char() {
                let mut tmp = String::with_capacity(4);
                tmp.push(base);
                tmp
            } else {
                String::new()
            };
            (cell, text)
        };

        if prev_text.is_empty() {
            return is_zero;
        }

        let prev_ends_zwj = cluster_mode && prev_text.ends_with('\u{200D}');
        let first_char = prev_text.chars().next().unwrap_or(' ');
        let prev_char_count = prev_text.chars().count();
        let prev_is_space = prev_cell.is_empty_space();

        let should_append = if prev_ends_zwj {
            true
        } else if is_zwj_ch || is_vs {
            cluster_mode
        } else if is_skin {
            cluster_mode && !prev_is_space
        } else if is_ri {
            cluster_mode && prev_char_count == 1 && is_regional_indicator(first_char)
        } else {
            is_zero
        };

        if !should_append {
            return is_zero && !cluster_mode;
        }

        let prev_wide = prev_cell.is_wide();
        let col_idx = prev_col_u16 as usize;
        let can_widen = col_idx + 1 < right_limit as usize;
        let desired_wide = if !unicode_width_mode {
            prev_wide
        } else if ch == '\u{FE0F}' {
            prev_wide || is_vs16_wide_candidate(first_char)
        } else if ch == '\u{FE0E}' {
            if prev_wide
                && is_vs16_wide_candidate(first_char)
                && UnicodeWidthChar::width(first_char).unwrap_or(0) < 2
            {
                false
            } else {
                prev_wide
            }
        } else if is_ri && prev_char_count == 1 && is_regional_indicator(first_char) {
            true
        } else if is_skin || prev_ends_zwj {
            prev_wide || raw_width >= 2 || is_vs16_wide_candidate(first_char)
        } else if ch == '\u{20E3}' {
            true
        } else {
            prev_wide
        };
        let new_wide = desired_wide && can_widen;

        let mut combined = prev_text;
        combined.push(ch);
        let gid = self.graphemes.intern(&combined);
        let style_id = prev_cell.style_id;
        let hyperlink_id = prev_cell.hyperlink_id().unwrap_or(0);
        let auto_wrap = self.modes.auto_wrap;

        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            cells[col_idx] = Cell::grapheme(gid, style_id, new_wide, hyperlink_id);
            if new_wide && !prev_wide {
                if col_idx + 1 < cells.len() {
                    clear_wide_overlap(cells, col_idx + 1, (col_idx + 2).min(cells.len()), style_id);
                    cells[col_idx + 1] = Cell::wide_spacer(style_id, hyperlink_id);
                }
                meta.flags |= crate::page::ROW_FLAG_WIDE;
                meta.len_hint = meta.len_hint.max((col_idx + 2) as u16);
            } else if !new_wide && prev_wide && col_idx + 1 < cells.len() && cells[col_idx + 1].is_wide_spacer() {
                cells[col_idx + 1] = Cell::blank(style_id);
            }
            meta.set_non_ascii(true);
            meta.set_dirty(true);
        }

        if new_wide && !prev_wide {
            let s = self.screen_mut();
            if col_idx + 2 >= right_limit as usize {
                s.cursor.col = right_limit.saturating_sub(1);
                if auto_wrap {
                    s.cursor.pending_wrap = true;
                }
            } else {
                s.cursor.col = (col_idx + 2) as u16;
                s.cursor.pending_wrap = false;
            }
        } else if !new_wide && prev_wide {
            let s = self.screen_mut();
            s.cursor.col = (col_idx + 1).min(right_limit.saturating_sub(1) as usize) as u16;
            s.cursor.pending_wrap = false;
        }
        true
    }

    fn do_wrap_newline(&mut self, zone: SemanticZone) {
        self.pending_right_jump = None;
        let abs_row = self.screen().abs_row(self.screen().cursor.row);
        if let Some((_, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            meta.set_wrapped(true);
            meta.set_right_prompt(false);
        }
        let left_margin = if self.modes.left_right_margin_mode {
            self.screen().scroll_left
        } else {
            0
        };
        self.screen_mut().cursor.col = left_margin;
        self.screen_mut().cursor.pending_wrap = false;
        self.index_down_with_zone(zone);
    }

    fn can_track_right_prompt(&self, abs_row: usize) -> bool {
        !self.using_alt
            && (!self.prompts.has_seen_osc133()
                || self
                    .primary
                    .ring
                    .hot_row_meta(abs_row)
                    .is_some_and(|m| m.semantic_zone == SemanticZone::Prompt as u8))
    }

    fn maybe_record_right_jump(&mut self, abs_row: usize, from_col: u16, to_col: u16) {
        if to_col < from_col.saturating_add(2) || !self.can_track_right_prompt(abs_row) {
            return;
        }
        if let Some(j) = self.pending_right_jump
            && j.abs_row == abs_row
            && j.to_col.saturating_sub(j.from_col) >= to_col.saturating_sub(from_col)
        {
            return;
        }
        if let Some(cells) = self.primary.ring.hot_row_cells(abs_row) {
            let (fc, tc) = (from_col as usize, to_col as usize);
            if tc <= cells.len() && cells[fc..tc].iter().all(is_default_blank) {
                self.pending_right_jump = Some(PendingRightJump {
                    abs_row,
                    from_col,
                    to_col,
                });
            }
        }
    }

    fn maybe_commit_right_jump(&mut self, abs_row: usize, new_col: u16) {
        let Some(jump) = self.pending_right_jump else {
            return;
        };
        if jump.abs_row != abs_row {
            self.pending_right_jump = None;
            return;
        }
        if new_col <= jump.from_col {
            self.pending_right_jump = None;
            if let Some((cells, meta)) = self.primary.ring.hot_row_pair_mut(abs_row) {
                let (fc, tc) = (jump.from_col as usize, jump.to_col as usize);
                if !meta.is_wrapped()
                    && tc <= cells.len()
                    && cells[fc..tc].iter().all(is_default_blank)
                    && detect_right_prompt_split(cells).is_some()
                {
                    meta.set_right_prompt(true);
                }
            }
        }
    }

    fn mark_right_prompt_if_present(&mut self, abs_row: usize) {
        if let Some((cells, meta)) = self.primary.ring.hot_row_pair_mut(abs_row)
            && !meta.is_wrapped()
            && detect_right_prompt_split(cells).is_some()
        {
            meta.set_right_prompt(true);
        }
    }

    pub(crate) fn bell(&mut self) {
        self.bell_count += 1;
    }

    pub(crate) fn backspace(&mut self) {
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        s.cursor.col = s.cursor.col.saturating_sub(1);
    }

    pub(crate) fn carriage_return(&mut self) {
        let lr = self.modes.left_right_margin_mode;
        let (old_abs, old_col, new_col) = {
            let s = self.screen_mut();
            let old_abs = s.abs_row(s.cursor.row);
            let old_col = s.cursor.col;
            s.cursor.pending_wrap = false;
            let new_col = if lr && s.cursor.col >= s.scroll_left {
                s.scroll_left
            } else {
                0
            };
            s.cursor.col = new_col;
            (old_abs, old_col, new_col)
        };
        if !self.using_alt && new_col < old_col {
            self.maybe_commit_right_jump(old_abs, new_col);
        }
    }

    pub(crate) fn tab(&mut self) {
        self.tab_forward(1);
    }

    pub(crate) fn tab_forward(&mut self, count: u16) {
        let lr = self.modes.left_right_margin_mode;
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        let max_col = if lr && s.cursor.col <= s.scroll_right {
            s.scroll_right
        } else {
            s.cols.saturating_sub(1)
        };
        let mut col = s.cursor.col;
        for _ in 0..count.max(1) {
            if col >= max_col {
                break;
            }
            let mut next = col + 1;
            while next < max_col && (next as usize) < s.tab_stops.len() && !s.tab_stops[next as usize] {
                next += 1;
            }
            col = next.min(max_col);
        }
        s.cursor.col = col;
    }

    pub(crate) fn tab_backward(&mut self, count: u16) {
        let lr = self.modes.left_right_margin_mode;
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        let min_col = if lr && s.cursor.col >= s.scroll_left {
            s.scroll_left
        } else {
            0
        };
        let mut col = s.cursor.col;
        for _ in 0..count.max(1) {
            if col <= min_col {
                break;
            }
            let mut prev = col - 1;
            while prev > min_col && (prev as usize) < s.tab_stops.len() && !s.tab_stops[prev as usize] {
                prev -= 1;
            }
            col = prev.max(min_col);
        }
        s.cursor.col = col;
    }

    pub(crate) fn repeat_char(&mut self, count: u16) {
        let Some(ch) = self.last_graphic_char else {
            return;
        };
        let n = count as usize;
        if ch.is_ascii() && (0x20..=0x7E).contains(&(ch as u8)) && !self.modes.insert_mode {
            let run = vec![ch as u8; n];
            self.write_ascii_run(&run);
        } else {
            for _ in 0..n {
                self.write_char(ch);
            }
        }
    }

    pub(crate) fn linefeed(&mut self) {
        let zone = self.prompts.current_zone();
        if !self.using_alt && zone == SemanticZone::Prompt {
            let abs_row = self.primary.abs_row(self.primary.cursor.row);
            self.mark_right_prompt_if_present(abs_row);
        }
        self.pending_right_jump = None;
        self.screen_mut().cursor.pending_wrap = false;
        self.index_down_with_zone(zone);
    }

    pub(crate) fn index_down(&mut self) {
        let zone = self.prompts.current_zone();
        self.index_down_with_zone(zone);
    }

    fn index_down_with_zone(&mut self, zone: SemanticZone) {
        self.pending_right_jump = None;
        let (row, top, bottom, rows, scroll_left, scroll_right, cols) = {
            let s = self.screen();
            (
                s.cursor.row,
                s.scroll_top,
                s.scroll_bottom,
                s.rows,
                s.scroll_left,
                s.scroll_right,
                s.cols,
            )
        };
        let has_lr_margins = self.modes.left_right_margin_mode
            && (scroll_left > 0 || scroll_right < cols.saturating_sub(1));
        if row == bottom {
            if top == 0 && bottom == rows.saturating_sub(1) && !has_lr_margins && !self.using_alt {
                let prev_total = self.primary.ring.total_rows();
                self.primary.ring.push_blank_row(self.active_style_id, zone);
                let new_total = self.primary.ring.total_rows();
                if new_total <= prev_total {
                    // Cold scrollback cap trimmed oldest rows; shift OSC 133 row offsets.
                    let trimmed = (prev_total + 1).saturating_sub(new_total);
                    self.prompts.shift_rows_after_trim(trimmed);
                }
            } else {
                self.scroll_region_up(top, bottom, 1);
            }
        } else if row + 1 < rows {
            self.screen_mut().cursor.row = row + 1;
        }
    }

    pub(crate) fn reverse_index(&mut self) {
        self.pending_right_jump = None;
        let (row, top, bottom) = {
            let s = self.screen();
            (s.cursor.row, s.scroll_top, s.scroll_bottom)
        };
        if row == top {
            self.scroll_region_down(top, bottom, 1);
        } else {
            self.screen_mut().cursor.row = row.saturating_sub(1);
        }
    }

    pub(crate) fn scroll_up(&mut self, count: u16) {
        let (top, bottom) = (self.screen().scroll_top, self.screen().scroll_bottom);
        self.scroll_region_up(top, bottom, count);
    }

    pub(crate) fn scroll_down(&mut self, count: u16) {
        let (top, bottom) = (self.screen().scroll_top, self.screen().scroll_bottom);
        self.scroll_region_down(top, bottom, count);
    }

    fn scroll_region_up(&mut self, top: u16, bottom: u16, count: u16) {
        self.pending_right_jump = None;
        if top >= bottom {
            return;
        }
        let style_id = self.active_style_id;
        let span = (bottom - top + 1) as usize;
        let count = (count as usize).min(span);
        let base = self.screen().viewport_base_abs_row();
        let cols = self.cols() as usize;
        let (left, right) = if self.modes.left_right_margin_mode {
            let s = self.screen();
            (
                (s.scroll_left as usize).min(cols.saturating_sub(1)),
                (s.scroll_right as usize).min(cols.saturating_sub(1)),
            )
        } else {
            (0, cols.saturating_sub(1))
        };
        let full_width = left == 0 && right + 1 >= cols;

        for r in (top as usize)..=(bottom as usize) {
            if r + count <= bottom as usize {
                let src_cells = self
                    .screen()
                    .ring
                    .hot_row_cells(base + r + count)
                    .map(|c| c[left..=right].to_vec());
                let src_meta = self.screen().ring.hot_row_meta(base + r + count).copied();
                if let (Some(src), Some(sm), Some((dst, dm))) = (
                    src_cells,
                    src_meta,
                    self.screen_mut().ring.hot_row_pair_mut(base + r),
                ) {
                    dst[left..=right].copy_from_slice(&src);
                    if full_width {
                        *dm = sm;
                    } else {
                        dm.len_hint = dm.len_hint.max((right + 1) as u16);
                    }
                    dm.set_dirty(true);
                }
            } else if let Some((dst, dm)) = self.screen_mut().ring.hot_row_pair_mut(base + r) {
                dst[left..=right].fill(Cell::blank(style_id));
                if full_width {
                    dm.flags = crate::page::ROW_FLAG_DIRTY;
                    dm.semantic_zone = 0;
                    dm.len_hint = 0;
                } else {
                    dm.set_dirty(true);
                }
            }
        }
    }

    fn scroll_region_down(&mut self, top: u16, bottom: u16, count: u16) {
        self.pending_right_jump = None;
        if top >= bottom {
            return;
        }
        let style_id = self.active_style_id;
        let span = (bottom - top + 1) as usize;
        let count = (count as usize).min(span);
        let base = self.screen().viewport_base_abs_row();
        let cols = self.cols() as usize;
        let (left, right) = if self.modes.left_right_margin_mode {
            let s = self.screen();
            (
                (s.scroll_left as usize).min(cols.saturating_sub(1)),
                (s.scroll_right as usize).min(cols.saturating_sub(1)),
            )
        } else {
            (0, cols.saturating_sub(1))
        };
        let full_width = left == 0 && right + 1 >= cols;

        for r in ((top as usize)..=(bottom as usize)).rev() {
            if r >= top as usize + count {
                let src_cells = self
                    .screen()
                    .ring
                    .hot_row_cells(base + r - count)
                    .map(|c| c[left..=right].to_vec());
                let src_meta = self.screen().ring.hot_row_meta(base + r - count).copied();
                if let (Some(src), Some(sm), Some((dst, dm))) = (
                    src_cells,
                    src_meta,
                    self.screen_mut().ring.hot_row_pair_mut(base + r),
                ) {
                    dst[left..=right].copy_from_slice(&src);
                    if full_width {
                        *dm = sm;
                    } else {
                        dm.len_hint = dm.len_hint.max((right + 1) as u16);
                    }
                    dm.set_dirty(true);
                }
            } else if let Some((dst, dm)) = self.screen_mut().ring.hot_row_pair_mut(base + r) {
                dst[left..=right].fill(Cell::blank(style_id));
                if full_width {
                    dm.flags = crate::page::ROW_FLAG_DIRTY;
                    dm.semantic_zone = 0;
                    dm.len_hint = 0;
                } else {
                    dm.set_dirty(true);
                }
            }
        }
    }

    pub(crate) fn move_cursor_rel(&mut self, dx: i32, dy: i32) {
        let (old_abs, old_col, new_col) = {
            let s = self.screen_mut();
            let old_abs = s.abs_row(s.cursor.row);
            let old_col = s.cursor.col;
            s.cursor.pending_wrap = false;
            let new_col = (s.cursor.col as i32 + dx).clamp(0, s.cols as i32 - 1) as u16;
            let new_row = (s.cursor.row as i32 + dy).clamp(0, s.rows as i32 - 1) as u16;
            s.cursor.col = new_col;
            s.cursor.row = new_row;
            (old_abs, old_col, new_col)
        };
        if !self.using_alt {
            if dy == 0 && new_col > old_col {
                self.maybe_record_right_jump(old_abs, old_col, new_col);
            } else if dy == 0 && new_col < old_col {
                self.maybe_commit_right_jump(old_abs, new_col);
            } else if dy != 0 {
                self.pending_right_jump = None;
            }
        }
    }

    pub(crate) fn set_cursor_col(&mut self, col: u16) {
        let origin = self.modes.origin_mode;
        let lr = self.modes.left_right_margin_mode;
        let (old_abs, old_col, new_col) = {
            let s = self.screen_mut();
            let old_abs = s.abs_row(s.cursor.row);
            let old_col = s.cursor.col;
            s.cursor.pending_wrap = false;
            let new_col = if origin && lr {
                (s.scroll_left.saturating_add(col)).min(s.scroll_right)
            } else {
                col.min(s.cols.saturating_sub(1))
            };
            s.cursor.col = new_col;
            (old_abs, old_col, new_col)
        };
        if !self.using_alt {
            if new_col > old_col {
                self.maybe_record_right_jump(old_abs, old_col, new_col);
            } else if new_col < old_col {
                self.maybe_commit_right_jump(old_abs, new_col);
            }
        }
    }

    pub(crate) fn set_cursor_row(&mut self, row: u16) {
        let origin = self.modes.origin_mode;
        let (old_row, new_row) = {
            let s = self.screen_mut();
            let old_row = s.cursor.row;
            s.cursor.pending_wrap = false;
            let base = if origin { s.scroll_top } else { 0 };
            let max = if origin {
                s.scroll_bottom
            } else {
                s.rows.saturating_sub(1)
            };
            let new_row = (base + row).min(max);
            s.cursor.row = new_row;
            (old_row, new_row)
        };
        if new_row != old_row {
            self.pending_right_jump = None;
        }
    }

    pub(crate) fn set_cursor_pos(&mut self, col: u16, row: u16) {
        self.set_cursor_row(row);
        self.set_cursor_col(col);
    }

    pub(crate) fn erase_in_line(&mut self, mode: u16) {
        let style_id = self.active_style_id;
        let (abs_row, col, cols) = {
            let s = self.screen();
            (
                s.abs_row(s.cursor.row),
                s.cursor.col as usize,
                s.cols as usize,
            )
        };
        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            match mode {
                0 => {
                    cells[col..cols].fill(Cell::blank(style_id));
                    meta.len_hint = meta.len_hint.min(col as u16);
                    meta.set_right_prompt(false);
                    meta.set_wrapped(false);
                }
                1 => {
                    let end = (col + 1).min(cols);
                    cells[..end].fill(Cell::blank(style_id));
                }
                2 => {
                    cells.fill(Cell::blank(style_id));
                    meta.len_hint = 0;
                    meta.set_wrapped(false);
                    meta.set_right_prompt(false);
                }
                _ => {}
            }
            meta.set_dirty(true);
        }
        if matches!(mode, 0 | 2) {
            self.pending_right_jump = None;
        }
    }

    pub(crate) fn erase_in_display(&mut self, mode: u16) {
        let style_id = self.active_style_id;
        let (cur_row, cur_col, rows) = {
            let s = self.screen();
            (s.cursor.row, s.cursor.col as usize, s.rows)
        };
        let base = self.screen().viewport_base_abs_row();
        match mode {
            0 => {
                self.erase_in_line(0);
                for r in (cur_row + 1)..rows {
                    if let Some((cells, meta)) =
                        self.screen_mut().ring.hot_row_pair_mut(base + r as usize)
                    {
                        cells.fill(Cell::blank(style_id));
                        meta.len_hint = 0;
                        meta.set_wrapped(false);
                        meta.set_right_prompt(false);
                        meta.semantic_zone = SemanticZone::None as u8;
                        meta.set_dirty(true);
                    }
                }
            }
            1 => {
                for r in 0..cur_row {
                    if let Some((cells, meta)) =
                        self.screen_mut().ring.hot_row_pair_mut(base + r as usize)
                    {
                        cells.fill(Cell::blank(style_id));
                        meta.len_hint = 0;
                        meta.set_wrapped(false);
                        meta.set_right_prompt(false);
                        meta.semantic_zone = SemanticZone::None as u8;
                        meta.set_dirty(true);
                    }
                }
                if let Some((cells, meta)) = self
                    .screen_mut()
                    .ring
                    .hot_row_pair_mut(base + cur_row as usize)
                {
                    let end = (cur_col + 1).min(cells.len());
                    cells[..end].fill(Cell::blank(style_id));
                    meta.set_dirty(true);
                }
            }
            2 | 3 => {
                if mode == 3 && !self.using_alt {
                    let cols = self.cols();
                    self.primary.ring.reset(cols, rows);
                } else {
                    for r in 0..rows {
                        if let Some((cells, meta)) =
                            self.screen_mut().ring.hot_row_pair_mut(base + r as usize)
                        {
                            cells.fill(Cell::blank(style_id));
                            meta.len_hint = 0;
                            meta.set_wrapped(false);
                            meta.set_right_prompt(false);
                            meta.semantic_zone = SemanticZone::None as u8;
                            meta.set_dirty(true);
                        }
                    }
                }
            }
            _ => {}
        }
        self.pending_right_jump = None;
    }

    pub(crate) fn erase_chars(&mut self, count: u16) {
        let style_id = self.active_style_id;
        let (abs_row, col, cols) = {
            let s = self.screen();
            (
                s.abs_row(s.cursor.row),
                s.cursor.col as usize,
                s.cols as usize,
            )
        };
        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            let end = (col + count as usize).min(cols);
            clear_wide_overlap(cells, col, end, style_id);
            cells[col..end].fill(Cell::blank(style_id));
            meta.set_dirty(true);
        }
    }

    pub(crate) fn insert_chars(&mut self, count: u16) {
        let style_id = self.active_style_id;
        let lr = self.modes.left_right_margin_mode;
        let (abs_row, col, right_limit) = {
            let s = self.screen();
            let limit = if lr && s.cursor.col <= s.scroll_right {
                (s.scroll_right as usize + 1).min(s.cols as usize)
            } else {
                s.cols as usize
            };
            (
                s.abs_row(s.cursor.row),
                s.cursor.col as usize,
                limit,
            )
        };
        let n = (count as usize).min(right_limit.saturating_sub(col));
        if n == 0 {
            return;
        }
        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            cells.copy_within(col..right_limit - n, col + n);
            cells[col..col + n].fill(Cell::blank(style_id));
            meta.len_hint = (meta.len_hint as usize + n).min(right_limit) as u16;
            meta.set_dirty(true);
        }
    }

    pub(crate) fn delete_chars(&mut self, count: u16) {
        let style_id = self.active_style_id;
        let lr = self.modes.left_right_margin_mode;
        let (abs_row, col, right_limit) = {
            let s = self.screen();
            let limit = if lr && s.cursor.col <= s.scroll_right {
                (s.scroll_right as usize + 1).min(s.cols as usize)
            } else {
                s.cols as usize
            };
            (
                s.abs_row(s.cursor.row),
                s.cursor.col as usize,
                limit,
            )
        };
        let n = (count as usize).min(right_limit.saturating_sub(col));
        if n == 0 {
            return;
        }
        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            clear_wide_overlap(cells, col, col + n, style_id);
            cells.copy_within(col + n..right_limit, col);
            cells[right_limit - n..right_limit].fill(Cell::blank(style_id));
            meta.len_hint = (meta.len_hint as usize).saturating_sub(n) as u16;
            meta.set_dirty(true);
        }
    }

    pub(crate) fn insert_lines(&mut self, count: u16) {
        let (row, bottom) = (self.screen().cursor.row, self.screen().scroll_bottom);
        if row <= bottom {
            self.scroll_region_down(row, bottom, count);
        }
    }

    pub(crate) fn delete_lines(&mut self, count: u16) {
        let (row, bottom) = (self.screen().cursor.row, self.screen().scroll_bottom);
        if row <= bottom {
            self.scroll_region_up(row, bottom, count);
        }
    }

    pub(crate) fn set_scroll_region(&mut self, top: u16, bottom: u16) {
        let origin_mode = self.modes.origin_mode;
        let lr_mode = self.modes.left_right_margin_mode;
        let s = self.screen_mut();
        let bottom = bottom.min(s.rows.saturating_sub(1));
        if top < bottom {
            s.scroll_top = top;
            s.scroll_bottom = bottom;
        } else {
            s.scroll_top = 0;
            s.scroll_bottom = s.rows.saturating_sub(1);
        }
        s.cursor.col = if origin_mode && lr_mode {
            s.scroll_left
        } else {
            0
        };
        s.cursor.row = if origin_mode { s.scroll_top } else { 0 };
        s.cursor.pending_wrap = false;
    }

    pub(crate) fn set_left_right_margins(&mut self, left: u16, right: u16) {
        let origin_mode = self.modes.origin_mode;
        let s = self.screen_mut();
        let max_col = s.cols.saturating_sub(1);
        let right = right.min(max_col);
        if left < right {
            s.scroll_left = left;
            s.scroll_right = right;
        } else {
            s.scroll_left = 0;
            s.scroll_right = max_col;
        }
        s.cursor.col = if origin_mode { s.scroll_left } else { 0 };
        s.cursor.row = if origin_mode { s.scroll_top } else { 0 };
        s.cursor.pending_wrap = false;
    }

    pub(crate) fn save_cursor(&mut self) {
        let origin_mode = self.modes.origin_mode;
        let style = self.active_style;
        let s = self.screen_mut();
        s.saved = Some(SavedCursor {
            cursor: s.cursor,
            style,
            origin_mode,
        });
    }

    pub(crate) fn restore_cursor(&mut self) {
        if let Some(saved) = self.screen_mut().saved.clone() {
            let (old_abs, old_col, new_abs, new_col) = {
                let s = self.screen_mut();
                let old_abs = s.abs_row(s.cursor.row);
                let old_col = s.cursor.col;
                s.cursor.col = saved.cursor.col.min(s.cols.saturating_sub(1));
                s.cursor.row = saved.cursor.row.min(s.rows.saturating_sub(1));
                s.cursor.pending_wrap = false;
                let new_abs = s.abs_row(s.cursor.row);
                let new_col = s.cursor.col;
                (old_abs, old_col, new_abs, new_col)
            };
            self.modes.origin_mode = saved.origin_mode;
            self.set_active_style(saved.style);
            if !self.using_alt {
                if new_abs == old_abs && new_col < old_col {
                    self.maybe_commit_right_jump(new_abs, new_col);
                } else if new_abs != old_abs {
                    self.pending_right_jump = None;
                }
            }
        }
    }

    pub(crate) fn set_tab_stop(&mut self) {
        let s = self.screen_mut();
        let col = s.cursor.col as usize;
        if col < s.tab_stops.len() {
            s.tab_stops[col] = true;
        }
    }

    pub(crate) fn clear_tab_stop(&mut self, mode: u16) {
        let s = self.screen_mut();
        match mode {
            0 => {
                let col = s.cursor.col as usize;
                if col < s.tab_stops.len() {
                    s.tab_stops[col] = false;
                }
            }
            3 => s.tab_stops.fill(false),
            _ => {}
        }
    }

    pub(crate) fn set_cursor_style(&mut self, ps: u16) {
        self.cursor_style_code = if ps == 0 { 2 } else { ps.min(6) };
        self.screen_mut().cursor.style = match ps {
            0..=2 => CursorStyle::Block,
            3 | 4 => CursorStyle::Underline,
            5 | 6 => CursorStyle::Bar,
            _ => CursorStyle::Block,
        };
    }

    pub(crate) fn set_dec_private_mode(&mut self, mode: u16, enable: bool) {
        match mode {
            1 => self.modes.app_cursor_keys = enable,
            6 => {
                self.modes.origin_mode = enable;
                self.set_cursor_pos(0, 0);
            }
            7 => self.modes.auto_wrap = enable,
            25 => self.screen_mut().cursor.visible = enable,
            47 | 1047 => self.switch_alt_screen(enable, false),
            69 => {
                self.modes.left_right_margin_mode = enable;
                if !enable {
                    let s = self.screen_mut();
                    s.scroll_left = 0;
                    s.scroll_right = s.cols.saturating_sub(1);
                }
            }
            1049 => self.switch_alt_screen(enable, true),
            1000 => {
                self.modes.mouse_mode = if enable {
                    MouseTrackingMode::X10
                } else {
                    MouseTrackingMode::None
                };
            }
            1002 => {
                self.modes.mouse_mode = if enable {
                    MouseTrackingMode::ButtonEvent
                } else {
                    MouseTrackingMode::None
                };
            }
            1003 => {
                self.modes.mouse_mode = if enable {
                    MouseTrackingMode::AnyEvent
                } else {
                    MouseTrackingMode::None
                };
            }
            1004 => self.modes.focus_events = enable,
            1006 => self.modes.mouse_sgr = enable,
            2004 => self.modes.bracketed_paste = enable,
            2026 => self.modes.sync_output = enable,
            2027 => self.modes.grapheme_clustering = enable,
            _ => {}
        }
    }

    fn switch_alt_screen(&mut self, enable: bool, save_and_clear: bool) {
        if enable == self.using_alt {
            return;
        }
        if enable {
            if save_and_clear {
                self.save_cursor();
            }
            self.using_alt = true;
            if save_and_clear {
                self.alternate.clear_all(0);
            }
            self.viewport_scroll = 0;
        } else {
            self.using_alt = false;
            if save_and_clear {
                self.restore_cursor();
            }
        }
    }

    pub(crate) fn full_reset(&mut self) {
        let cols = self.cols();
        let rows = self.rows();
        self.using_alt = false;
        self.primary.clear_all(0);
        self.alternate.clear_all(0);
        self.primary.tab_stops = default_tab_stops(cols);
        self.primary.scroll_top = 0;
        self.primary.scroll_bottom = rows.saturating_sub(1);
        self.primary.scroll_left = 0;
        self.primary.scroll_right = cols.saturating_sub(1);
        self.alternate.scroll_left = 0;
        self.alternate.scroll_right = cols.saturating_sub(1);
        self.modes = TerminalModes::default();
        self.active_style = Style::default();
        self.active_style_id = 0;
        self.active_hyperlink_id = 0;
        self.cursor_style_code = 2;
        self.last_graphic_char = None;
        self.fg_override = None;
        self.bg_override = None;
        self.cursor_override = None;
        self.cursor_text_override = None;
        self.selection_fg_override = None;
        self.selection_bg_override = None;
        self.palette_overrides.fill(None);
        self.osc99_pending.clear();
        self.attention_requested = false;
        self.last_text_sizing = None;
        self.progress = None;
        self.pointer_shape = None;
        self.viewport_scroll = 0;
        self.selection = None;
        self.pending_right_jump = None;
    }

    pub(crate) fn soft_reset(&mut self) {
        self.modes.origin_mode = false;
        self.modes.insert_mode = false;
        self.modes.app_cursor_keys = false;
        self.modes.auto_wrap = true;
        self.modes.left_right_margin_mode = false;
        self.active_style = Style::default();
        self.active_style_id = 0;
        self.active_hyperlink_id = 0;
        self.last_graphic_char = None;
        self.pending_right_jump = None;
        let s = self.screen_mut();
        s.cursor.visible = true;
        s.cursor.pending_wrap = false;
        s.scroll_top = 0;
        s.scroll_bottom = s.rows.saturating_sub(1);
        s.scroll_left = 0;
        s.scroll_right = s.cols.saturating_sub(1);
        s.saved = None;
    }

    pub(crate) fn decaln(&mut self) {
        self.pending_right_jump = None;
        self.modes.origin_mode = false;
        self.modes.left_right_margin_mode = false;
        let (rows, cols, base) = {
            let s = self.screen_mut();
            s.scroll_top = 0;
            s.scroll_bottom = s.rows.saturating_sub(1);
            s.scroll_left = 0;
            s.scroll_right = s.cols.saturating_sub(1);
            s.cursor.col = 0;
            s.cursor.row = 0;
            s.cursor.pending_wrap = false;
            (s.rows, s.cols, s.viewport_base_abs_row())
        };
        let fill = Cell::ascii(b'E', 0, 0);
        for r in 0..rows as usize {
            if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(base + r) {
                cells.fill(fill);
                meta.flags = crate::page::ROW_FLAG_DIRTY;
                meta.semantic_zone = 0;
                meta.len_hint = cols;
            }
        }
    }

    pub(crate) fn push_kitty_keyboard(&mut self, flags: u8) {
        let f = KittyKeyboardFlags::from_bits_truncate(flags);
        if self.using_alt {
            self.kitty_kbd_alt.push(f);
        } else {
            self.kitty_kbd_primary.push(f);
        }
    }

    pub(crate) fn pop_kitty_keyboard(&mut self, count: usize) {
        if self.using_alt {
            self.kitty_kbd_alt.pop(count);
        } else {
            self.kitty_kbd_primary.pop(count);
        }
    }

    pub(crate) fn set_kitty_keyboard(&mut self, flags: u8, mode: u16) {
        let f = KittyKeyboardFlags::from_bits_truncate(flags);
        if self.using_alt {
            self.kitty_kbd_alt.set(f, mode);
        } else {
            self.kitty_kbd_primary.set(f, mode);
        }
    }

    pub(crate) fn query_kitty_keyboard(&mut self) {
        let bits = self.kitty_keyboard_flags().bits();
        self.pending_replies
            .push(format!("\x1b[?{bits}u").into_bytes());
    }

    pub(crate) fn send_primary_da(&mut self) {
        self.pending_replies.push(b"\x1b[?62;22c".to_vec());
    }

    pub(crate) fn send_secondary_da(&mut self) {
        self.pending_replies.push(b"\x1b[>1;10;0c".to_vec());
    }

    pub(crate) fn send_xtversion(&mut self) {
        self.pending_replies.push(
            concat!("\x1bP>|phantom ", env!("CARGO_PKG_VERSION"), "\x1b\\")
                .as_bytes()
                .to_vec(),
        );
    }

    pub(crate) fn decrqm_dec(&mut self, mode: u16) {
        let pm = match mode {
            1 => bool_pm(self.modes.app_cursor_keys),
            6 => bool_pm(self.modes.origin_mode),
            7 => bool_pm(self.modes.auto_wrap),
            25 => bool_pm(self.screen().cursor.visible),
            47 | 1047 | 1049 => bool_pm(self.using_alt),
            69 => bool_pm(self.modes.left_right_margin_mode),
            1000 => bool_pm(self.modes.mouse_mode == MouseTrackingMode::X10),
            1002 => bool_pm(self.modes.mouse_mode == MouseTrackingMode::ButtonEvent),
            1003 => bool_pm(self.modes.mouse_mode == MouseTrackingMode::AnyEvent),
            1004 => bool_pm(self.modes.focus_events),
            1006 => bool_pm(self.modes.mouse_sgr),
            2004 => bool_pm(self.modes.bracketed_paste),
            2026 => bool_pm(self.modes.sync_output),
            2027 => bool_pm(self.modes.grapheme_clustering),
            _ => 0,
        };
        self.pending_replies
            .push(format!("\x1b[?{mode};{pm}$y").into_bytes());
    }

    pub(crate) fn decrqm_ansi(&mut self, mode: u16) {
        let pm = match mode {
            4 => bool_pm(self.modes.insert_mode),
            _ => 0,
        };
        self.pending_replies
            .push(format!("\x1b[{mode};{pm}$y").into_bytes());
    }

    pub(crate) fn device_status_report(&mut self, code: u16) {
        match code {
            5 => self.pending_replies.push(b"\x1b[0n".to_vec()),
            6 => {
                let r = self.screen().cursor.row + 1;
                let c = self.screen().cursor.col + 1;
                self.pending_replies
                    .push(format!("\x1b[{r};{c}R").into_bytes());
            }
            _ => {}
        }
    }

    pub(crate) fn dec_device_status_report(&mut self, code: u16) {
        match code {
            6 => {
                let r = self.screen().cursor.row + 1;
                let c = self.screen().cursor.col + 1;
                self.pending_replies
                    .push(format!("\x1b[?{r};{c}R").into_bytes());
            }
            996 => {
                let val = if self.color_scheme_dark { 1 } else { 2 };
                self.pending_replies
                    .push(format!("\x1b[?997;{val}n").into_bytes());
            }
            _ => {}
        }
    }

    pub(crate) fn window_op(&mut self, params: &[u16]) {
        let op = params.first().copied().unwrap_or(0);
        match op {
            14 => {
                let (w, h) = if self.pixel_size.0 > 0 && self.pixel_size.1 > 0 {
                    self.pixel_size
                } else if self.cell_pixel_size.0 > 0 && self.cell_pixel_size.1 > 0 {
                    (
                        self.cols() as u32 * self.cell_pixel_size.0 as u32,
                        self.rows() as u32 * self.cell_pixel_size.1 as u32,
                    )
                } else {
                    (0, 0)
                };
                self.pending_replies
                    .push(format!("\x1b[4;{h};{w}t").into_bytes());
            }
            16 => {
                let (cw, ch) = self.cell_pixel_size;
                self.pending_replies
                    .push(format!("\x1b[6;{ch};{cw}t").into_bytes());
            }
            18 => {
                let rows = self.rows();
                let cols = self.cols();
                self.pending_replies
                    .push(format!("\x1b[8;{rows};{cols}t").into_bytes());
            }
            21 if self.title_report_allowed => {
                self.pending_replies
                    .push(format!("\x1b]l{}\x1b\\", self.title).into_bytes());
            }
            _ => {}
        }
    }

    pub(crate) fn handle_enq(&mut self) {
        if !self.enquiry_response.is_empty() {
            self.pending_replies
                .push(self.enquiry_response.as_bytes().to_vec());
        }
    }

    pub(crate) fn handle_dcs(&mut self, raw: &[u8]) {
        if self.inspector_recording {
            let snippet = String::from_utf8_lossy(&raw[..raw.len().min(120)]);
            self.record_vt_event(format!("DCS {snippet}"));
        }
        if let Some(rest) = raw.strip_prefix(b"+q") {
            self.handle_xtgettcap(rest);
        } else if let Some(rest) = raw.strip_prefix(b"$q") {
            self.handle_decrqss(rest);
        }
    }

    pub(crate) fn enter_tmux_mode(&mut self) {
        self.tmux_parser.reset();
        if self.inspector_recording {
            self.record_vt_event("DCS 1000p (tmux enter)".to_owned());
        }
        self.pending_tmux_events.push(TmuxEvent::Enter);
    }

    pub(crate) fn feed_tmux_byte(&mut self, byte: u8) {
        if let Some(ev) = self.tmux_parser.put(byte) {
            self.pending_tmux_events.push(ev);
        }
    }

    pub(crate) fn exit_tmux_mode(&mut self) {
        self.tmux_parser.reset();
        if self.inspector_recording {
            self.record_vt_event("DCS 1000p (tmux exit)".to_owned());
        }
        self.pending_tmux_events
            .push(TmuxEvent::Exit { reason: None });
    }

    fn handle_xtgettcap(&mut self, payload: &[u8]) {
        for hex_cap in payload.split(|&b| b == b';') {
            if hex_cap.is_empty() {
                continue;
            }
            let hex_str = core::str::from_utf8(hex_cap).unwrap_or("");
            let Some(cap_bytes) = decode_hex(hex_str) else {
                self.pending_replies
                    .push(format!("\x1bP0+r{hex_str}\x1b\\").into_bytes());
                continue;
            };
            let Ok(name) = core::str::from_utf8(&cap_bytes) else {
                self.pending_replies
                    .push(format!("\x1bP0+r{hex_str}\x1b\\").into_bytes());
                continue;
            };
            if let Some(val) = xtgettcap_lookup(name) {
                if val.is_empty() {
                    self.pending_replies
                        .push(format!("\x1bP1+r{hex_str}\x1b\\").into_bytes());
                } else {
                    let val_hex = encode_hex(val.as_bytes());
                    self.pending_replies
                        .push(format!("\x1bP1+r{hex_str}={val_hex}\x1b\\").into_bytes());
                }
            } else {
                self.pending_replies
                    .push(format!("\x1bP0+r{hex_str}\x1b\\").into_bytes());
            }
        }
    }

    fn handle_decrqss(&mut self, pt: &[u8]) {
        match pt {
            b"m" => {
                let sgr = serialize_sgr(self.active_style);
                self.pending_replies
                    .push(format!("\x1bP1$r{sgr}m\x1b\\").into_bytes());
            }
            b"r" => {
                let s = self.screen();
                let top = s.scroll_top + 1;
                let bottom = s.scroll_bottom + 1;
                self.pending_replies
                    .push(format!("\x1bP1$r{top};{bottom}r\x1b\\").into_bytes());
            }
            b"s" if self.modes.left_right_margin_mode => {
                let s = self.screen();
                let left = s.scroll_left + 1;
                let right = s.scroll_right + 1;
                self.pending_replies
                    .push(format!("\x1bP1$r{left};{right}s\x1b\\").into_bytes());
            }
            b" q" => {
                let code = self.cursor_style_code;
                self.pending_replies
                    .push(format!("\x1bP1$r{code} q\x1b\\").into_bytes());
            }
            _ => {
                self.pending_replies.push(b"\x1bP0$r\x1b\\".to_vec());
            }
        }
    }

    pub(crate) fn set_title(&mut self, title: &str) {
        self.title.clear();
        self.title.push_str(title);
    }

    pub(crate) fn set_icon_title(&mut self, icon: &str) {
        self.icon_title.clear();
        self.icon_title.push_str(icon);
    }

    pub(crate) fn set_cwd(&mut self, uri_or_path: &str) {
        self.cwd = Some(uri_or_path.to_owned());
    }

    pub(crate) fn set_hyperlink(&mut self, id_attr: &str, uri: &str) {
        self.active_hyperlink_id = if uri.is_empty() {
            0
        } else {
            self.hyperlinks.intern(id_attr, uri)
        };
    }

    pub(crate) fn handle_osc4(&mut self, rest: &str, used_bel: bool) {
        let term_seq = if used_bel { "\x07" } else { "\x1b\\" };
        let mut parts = rest.split(';');
        while let (Some(idx_str), Some(spec)) = (parts.next(), parts.next()) {
            let Ok(idx) = idx_str.parse::<u8>() else {
                continue;
            };
            if spec == "?" {
                let rgb = self.palette_overrides[idx as usize]
                    .unwrap_or(self.default_palette[idx as usize]);
                let formatted = format_osc_color(rgb, self.osc_color_report_16bit);
                self.pending_replies
                    .push(format!("\x1b]4;{idx};{formatted}{term_seq}").into_bytes());
            } else if let Some(rgb) = parse_osc_color(spec) {
                self.palette_overrides[idx as usize] = Some(rgb);
            }
        }
    }

    pub(crate) fn handle_osc_dynamic_color(&mut self, base_code: u16, rest: &str, used_bel: bool) {
        let term_seq = if used_bel { "\x07" } else { "\x1b\\" };
        for (offset, spec) in rest.split(';').enumerate() {
            let code = base_code + offset as u16;
            if code > 12 {
                break;
            }
            if spec == "?" {
                let rgb = match code {
                    10 => self.fg_override.unwrap_or(self.default_fg),
                    11 => self.bg_override.unwrap_or(self.default_bg),
                    12 => self.cursor_override.unwrap_or(self.default_cursor),
                    _ => continue,
                };
                let formatted = format_osc_color(rgb, self.osc_color_report_16bit);
                self.pending_replies
                    .push(format!("\x1b]{code};{formatted}{term_seq}").into_bytes());
            } else if let Some(rgb) = parse_osc_color(spec) {
                match code {
                    10 => self.fg_override = Some(rgb),
                    11 => self.bg_override = Some(rgb),
                    12 => self.cursor_override = Some(rgb),
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn reset_palette_colors(&mut self, rest: &str) {
        if rest.is_empty() {
            self.palette_overrides.fill(None);
            return;
        }
        for part in rest.split(';') {
            if let Ok(idx) = part.parse::<u8>() {
                self.palette_overrides[idx as usize] = None;
            }
        }
    }

    pub(crate) fn reset_fg_color(&mut self) {
        self.fg_override = None;
    }

    pub(crate) fn reset_bg_color(&mut self) {
        self.bg_override = None;
    }

    pub(crate) fn reset_cursor_color(&mut self) {
        self.cursor_override = None;
    }

    pub(crate) fn handle_osc9(&mut self, rest: &str) {
        if rest == "4" || rest.starts_with("4;") {
            let mut parts = rest.split(';');
            let _ = parts.next(); // "4"
            let state = parts.next().unwrap_or("0");
            let pct = parts
                .next()
                .and_then(|p| p.parse::<u8>().ok())
                .unwrap_or(0)
                .min(100);
            let report = match state {
                "0" => ProgressReport::Hidden,
                "1" => ProgressReport::Normal(pct),
                "2" => ProgressReport::Error(pct),
                "3" => ProgressReport::Indeterminate,
                "4" => ProgressReport::Paused(pct),
                _ => return,
            };
            self.progress = Some(report);
        } else if !rest.is_empty() {
            self.pending_notifications
                .push((String::new(), rest.to_owned()));
        }
    }

    pub(crate) fn handle_osc777(&mut self, rest: &str) {
        let Some((subcmd, tail)) = rest.split_once(';') else {
            return;
        };
        if subcmd != "notify" {
            return;
        }
        let (title, body) = tail.split_once(';').unwrap_or((tail, ""));
        self.pending_notifications
            .push((title.to_owned(), body.to_owned()));
    }

    pub(crate) fn set_pointer_shape(&mut self, shape: &str) {
        self.pointer_shape = if shape.is_empty() {
            None
        } else {
            Some(shape.to_owned())
        };
    }

    pub(crate) fn handle_osc52(&mut self, sel: u8, b64: &[u8]) {
        if b64 == b"?" {
            self.pending_clipboard_read = Some(sel);
            return;
        }
        self.pending_clipboard = Some((sel, b64.to_vec()));
    }

    pub(crate) fn handle_osc133(&mut self, payload: &str) {
        let (abs_row, col) = {
            let s = self.screen();
            (s.abs_row(s.cursor.row), s.cursor.col)
        };
        let mut parts = payload.split(';');
        let marker = parts.next().unwrap_or("");
        match marker {
            "A" => {
                if !self.using_alt {
                    // Break Zsh PROMPT_SP soft-wrap so command output does not merge with the new prompt on reflow.
                    if col == 0
                        && abs_row > 0
                        && let Some((_, prev_meta)) =
                            self.primary.ring.hot_row_pair_mut(abs_row - 1)
                    {
                        prev_meta.set_wrapped(false);
                    }
                    if let Some((_, meta)) = self.primary.ring.hot_row_pair_mut(abs_row) {
                        meta.semantic_zone = SemanticZone::Prompt as u8;
                    }
                }
                self.pending_right_jump = None;
            }
            "P" => {
                let kind = parts.find_map(|p| p.strip_prefix("k=")).unwrap_or("i");
                if !self.using_alt {
                    if kind == "i"
                        && abs_row > 0
                        && let Some((_, prev_meta)) =
                            self.primary.ring.hot_row_pair_mut(abs_row - 1)
                        && prev_meta.semantic_zone != SemanticZone::Prompt as u8
                    {
                        prev_meta.set_wrapped(false);
                    }
                    if let Some((_, meta)) = self.primary.ring.hot_row_pair_mut(abs_row) {
                        meta.semantic_zone = SemanticZone::Prompt as u8;
                    }
                }
            }
            "B" => {
                if !self.using_alt {
                    if let Some((_, meta)) = self.primary.ring.hot_row_pair_mut(abs_row)
                        && meta.semantic_zone == SemanticZone::None as u8
                    {
                        meta.semantic_zone = SemanticZone::Prompt as u8;
                    }
                    self.mark_right_prompt_if_present(abs_row);
                }
            }
            "C" | "D" => {
                self.pending_right_jump = None;
            }
            _ => {}
        }
        self.prompts.handle_osc133(payload, abs_row);
    }

    pub(crate) fn handle_osc21(&mut self, rest: &str, used_bel: bool) {
        let term_seq = if used_bel { "\x07" } else { "\x1b\\" };
        for kv in rest.split(';') {
            if kv.is_empty() {
                continue;
            }
            let (key, val) = match kv.split_once('=') {
                Some((k, v)) => (k, v.trim()),
                None => (kv, ""),
            };
            if key.is_empty() {
                continue;
            }
            let palette_idx = if key.bytes().all(|b| b.is_ascii_digit()) {
                key.parse::<u8>().ok()
            } else {
                None
            };
            if val.is_empty() {
                match (key, palette_idx) {
                    ("foreground", _) => self.fg_override = None,
                    ("background", _) => self.bg_override = None,
                    ("cursor", _) => self.cursor_override = None,
                    ("cursor_text", _) => self.cursor_text_override = None,
                    ("selection_foreground", _) => self.selection_fg_override = None,
                    ("selection_background", _) => self.selection_bg_override = None,
                    (_, Some(idx)) => self.palette_overrides[idx as usize] = None,
                    _ => {}
                }
            } else if val == "?" {
                let rgb = match (key, palette_idx) {
                    ("foreground", _) => self.fg_override.unwrap_or(self.default_fg),
                    ("background", _) => self.bg_override.unwrap_or(self.default_bg),
                    ("cursor", _) => self.cursor_override.unwrap_or(self.default_cursor),
                    ("cursor_text", _) => {
                        self.cursor_text_override.unwrap_or(self.default_bg)
                    }
                    ("selection_foreground", _) => {
                        self.selection_fg_override.unwrap_or(self.default_bg)
                    }
                    ("selection_background", _) => {
                        self.selection_bg_override.unwrap_or(self.default_fg)
                    }
                    (_, Some(idx)) => {
                        self.palette_overrides[idx as usize].unwrap_or(self.default_palette[idx as usize])
                    }
                    _ => continue,
                };
                let formatted = format_osc_color(rgb, self.osc_color_report_16bit);
                self.pending_replies
                    .push(format!("\x1b]21;{key}={formatted}{term_seq}").into_bytes());
            } else if let Some(rgb) = parse_osc_color(val) {
                match (key, palette_idx) {
                    ("foreground", _) => self.fg_override = Some(rgb),
                    ("background", _) => self.bg_override = Some(rgb),
                    ("cursor", _) => self.cursor_override = Some(rgb),
                    ("cursor_text", _) => self.cursor_text_override = Some(rgb),
                    ("selection_foreground", _) => self.selection_fg_override = Some(rgb),
                    ("selection_background", _) => self.selection_bg_override = Some(rgb),
                    (_, Some(idx)) => self.palette_overrides[idx as usize] = Some(rgb),
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn handle_osc66(&mut self, rest: &str) {
        let Some((meta, payload)) = rest.split_once(';') else {
            return;
        };
        if payload.len() > 4096 || payload.bytes().any(|b| b < 0x20 || b == 0x7F) {
            return;
        }
        let mut sizing = KittyTextSizing {
            scale: 1,
            width: 0,
            numerator: 0,
            denominator: 0,
        };
        if !meta.is_empty() {
            for kv in meta.split(':') {
                let Some((k, v)) = kv.split_once('=') else {
                    continue;
                };
                if !v.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let Ok(num) = v.parse::<u8>() else {
                    continue;
                };
                match k {
                    "s" if (1..=7).contains(&num) => sizing.scale = num,
                    "w" if num <= 7 => sizing.width = num,
                    "n" if num <= 15 => sizing.numerator = num,
                    "d" if num <= 15 => sizing.denominator = num,
                    _ => {}
                }
            }
        }
        self.last_text_sizing = Some(sizing);
        for ch in payload.chars() {
            self.write_char(ch);
        }
    }

    pub(crate) fn handle_osc99(&mut self, rest: &str) {
        let Some((meta, raw_payload)) = rest.split_once(';') else {
            return;
        };
        let mut id = String::new();
        let mut done = true;
        let mut payload_kind = "title";
        let mut encoded = false;
        let mut urgency = 1u8;
        let mut occasion = Osc99Occasion::Always;

        for kv in meta.split(':') {
            let Some((k, v)) = kv.split_once('=') else {
                continue;
            };
            match k {
                "i" => id = v.to_owned(),
                "d" => done = v != "0",
                "p" => payload_kind = v,
                "e" => encoded = v == "1",
                "u" => {
                    urgency = match v {
                        "0" => 0,
                        "2" => 2,
                        _ => 1,
                    };
                }
                "o" => {
                    occasion = match v {
                        "unfocused" => Osc99Occasion::Unfocused,
                        "never" => Osc99Occasion::Never,
                        _ => Osc99Occasion::Always,
                    };
                }
                _ => {}
            }
        }

        let decoded_owned;
        let text = if encoded {
            let Ok(bytes) = decode_base64(raw_payload.as_bytes()) else {
                return;
            };
            let Ok(s) = String::from_utf8(bytes) else {
                return;
            };
            decoded_owned = s;
            decoded_owned.as_str()
        } else {
            raw_payload
        };

        if !done && self.osc99_pending.len() >= OSC99_PENDING_CAP && !self.osc99_pending.contains_key(&id) {
            return;
        }
        let mut pending = self.osc99_pending.remove(&id).unwrap_or_default();
        pending.urgency = urgency;
        if occasion != Osc99Occasion::Always {
            pending.occasion = occasion;
        }
        match payload_kind {
            "title" => pending.title.push_str(text),
            "body" => pending.body.push_str(text),
            _ => {}
        }

        if done {
            if pending.occasion != Osc99Occasion::Never
                && (!pending.title.is_empty() || !pending.body.is_empty())
            {
                self.pending_notifications
                    .push((pending.title, pending.body));
            }
        } else {
            self.osc99_pending.insert(id, pending);
        }
    }

    pub(crate) fn handle_osc1337(&mut self, rest: &str) {
        let Some((key, value)) = rest.split_once('=') else {
            return;
        };
        if key.eq_ignore_ascii_case("CurrentDir") {
            if !value.is_empty() {
                self.set_cwd(value);
            }
        } else if key.eq_ignore_ascii_case("SetUserVar") {
            if let Some((var_name, b64_val)) = value.split_once('=')
                && !var_name.is_empty()
            {
                if b64_val.is_empty() {
                    self.user_vars.remove(var_name);
                } else if let Ok(bytes) = decode_base64(b64_val.as_bytes())
                    && let Ok(decoded) = String::from_utf8(bytes)
                {
                    self.user_vars.insert(var_name.to_owned(), decoded);
                }
            }
        } else if key.eq_ignore_ascii_case("CursorShape") {
            let style = match value {
                "0" => CursorStyle::Block,
                "1" => CursorStyle::Bar,
                "2" => CursorStyle::Underline,
                _ => return,
            };
            self.screen_mut().cursor.style = style;
        } else if key.eq_ignore_ascii_case("RequestAttention") {
            self.attention_requested = !value.eq_ignore_ascii_case("no")
                && !value.eq_ignore_ascii_case("false")
                && value != "0";
        }
    }

    pub(crate) fn handle_osc5522(&mut self, rest: &str) {
        let (meta, raw_payload) = match rest.split_once(';') {
            Some((m, p)) => (m, Some(p)),
            None => (rest, None),
        };
        let mut op = "";
        let mut id: Option<String> = None;
        let mut mime: Option<String> = None;
        let mut loc: Option<String> = None;

        for kv in meta.split(':') {
            let Some((k, v)) = kv.split_once('=') else {
                continue;
            };
            if v.is_empty() {
                continue;
            }
            match k {
                "type" => op = v,
                "id" => id = Some(v.to_owned()),
                "mime" => mime = Some(v.to_owned()),
                "loc" => loc = Some(v.to_owned()),
                _ => {}
            }
        }

        let decode_mimes = |payload: Option<&str>, fallback_mime: &Option<String>| -> Vec<String> {
            if let Some(p) = payload
                && !p.is_empty()
                && let Ok(bytes) = decode_base64(p.as_bytes())
                && let Ok(s) = core::str::from_utf8(&bytes)
            {
                let list: Vec<String> = s
                    .split_ascii_whitespace()
                    .filter(|m| !m.is_empty())
                    .map(ToOwned::to_owned)
                    .collect();
                if !list.is_empty() {
                    return list;
                }
            }
            fallback_mime.iter().cloned().collect()
        };

        let event = match op {
            "write" => KittyClipboardEvent::Write {
                id,
                mimes: decode_mimes(raw_payload, &mime),
                loc,
            },
            "read" => KittyClipboardEvent::Read {
                id,
                mimes: decode_mimes(raw_payload, &mime),
                loc,
            },
            "wdata" => {
                let data = raw_payload
                    .and_then(|p| decode_base64(p.as_bytes()).ok())
                    .unwrap_or_default();
                KittyClipboardEvent::WriteData { id, mime, data }
            }
            "rdata" => {
                let data = raw_payload
                    .and_then(|p| decode_base64(p.as_bytes()).ok())
                    .unwrap_or_default();
                KittyClipboardEvent::ReadData { id, mime, data }
            }
            _ => return,
        };
        self.pending_kitty_clipboard.push(event);
    }

    pub(crate) fn handle_apc(&mut self, raw: &[u8]) {
        if self.inspector_recording {
            let hdr_end = memchr::memchr(b';', raw).unwrap_or(raw.len()).min(100);
            let hdr = String::from_utf8_lossy(&raw[..hdr_end]);
            self.record_vt_event(format!("APC {hdr} (len={})", raw.len()));
        }
        let abs_row = self.screen().abs_row(self.screen().cursor.row);
        let col = self.screen().cursor.col;
        self.graphics.handle_apc(raw, abs_row, col);
        let replies = self.graphics.take_replies();
        if !replies.is_empty() {
            self.pending_replies.extend(replies);
        }
    }
}

#[inline]
fn bool_pm(active: bool) -> u8 {
    if active { 1 } else { 2 }
}

#[inline]
fn is_variation_selector(ch: char) -> bool {
    matches!(ch, '\u{FE0E}' | '\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

#[inline]
fn is_skin_tone_modifier(ch: char) -> bool {
    matches!(ch, '\u{1F3FB}'..='\u{1F3FF}')
}

#[inline]
fn is_regional_indicator(ch: char) -> bool {
    matches!(ch, '\u{1F1E6}'..='\u{1F1FF}')
}

#[inline]
fn is_vs16_wide_candidate(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x00A9
            | 0x00AE
            | 0x203C
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x2199
            | 0x21A9..=0x21AA
            | 0x231A..=0x231B
            | 0x2328
            | 0x23CF
            | 0x23E9..=0x23F3
            | 0x23F8..=0x23FA
            | 0x24C2
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
            | 0x2600..=0x26FF
            | 0x2700..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x1F000..=0x1FAFF
    )
}

fn default_xterm_palette() -> [(u8, u8, u8); 256] {
    let mut pal = [(0u8, 0u8, 0u8); 256];
    let base16: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 0, 0),
        (0, 205, 0),
        (205, 205, 0),
        (0, 0, 238),
        (205, 0, 205),
        (0, 205, 205),
        (229, 229, 229),
        (127, 127, 127),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (92, 92, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    pal[..16].copy_from_slice(&base16);
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    for i in 0..216 {
        let r = CUBE[i / 36];
        let g = CUBE[(i / 6) % 6];
        let b = CUBE[i % 6];
        pal[16 + i] = (r, g, b);
    }
    for i in 0..24 {
        let v = (8 + i * 10) as u8;
        pal[232 + i] = (v, v, v);
    }
    pal
}

fn parse_osc_color(spec: &str) -> Option<(u8, u8, u8)> {
    let spec = spec.trim();
    if let Some(rgb_part) = spec.strip_prefix("rgb:") {
        let mut it = rgb_part.split('/');
        let r = parse_hex_channel(it.next()?)?;
        let g = parse_hex_channel(it.next()?)?;
        let b = parse_hex_channel(it.next()?)?;
        if it.next().is_some() {
            return None;
        }
        return Some((r, g, b));
    }
    if let Some(hex) = spec.strip_prefix('#') {
        let len = hex.len();
        if !matches!(len, 3 | 6 | 9 | 12) {
            return None;
        }
        let step = len / 3;
        let r = parse_hex_channel(&hex[0..step])?;
        let g = parse_hex_channel(&hex[step..step * 2])?;
        let b = parse_hex_channel(&hex[step * 2..step * 3])?;
        return Some((r, g, b));
    }
    if let Some(rgbi_part) = spec.strip_prefix("rgbi:") {
        let mut it = rgbi_part.split('/');
        let r = parse_unit_float_channel(it.next()?)?;
        let g = parse_unit_float_channel(it.next()?)?;
        let b = parse_unit_float_channel(it.next()?)?;
        if it.next().is_some() {
            return None;
        }
        return Some((r, g, b));
    }
    None
}

fn parse_unit_float_channel(s: &str) -> Option<u8> {
    let val = s.parse::<f32>().ok()?;
    if !(0.0..=1.0).contains(&val) {
        return None;
    }
    Some((val * 255.0).round() as u8)
}

#[derive(Clone, Copy, Debug)]
struct IncompletePlaceholder {
    image_id_low: u32,
    image_id_high: Option<u8>,
    placement_id: Option<u32>,
    row: Option<u32>,
    image_col: Option<u32>,
}

impl IncompletePlaceholder {
    fn start(self, abs_row: usize, col: u16) -> PlaceholderRun {
        PlaceholderRun {
            abs_row,
            col,
            image_id_low: self.image_id_low,
            image_id_high: self.image_id_high,
            placement_id: self.placement_id,
            row: self.row.unwrap_or(0),
            image_col: self.image_col.unwrap_or(0),
            width: 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PlaceholderRun {
    abs_row: usize,
    col: u16,
    image_id_low: u32,
    image_id_high: Option<u8>,
    placement_id: Option<u32>,
    row: u32,
    image_col: u32,
    width: u32,
}

impl PlaceholderRun {
    fn can_append(&self, next: &IncompletePlaceholder) -> bool {
        self.image_id_low == next.image_id_low
            && self.placement_id == next.placement_id
            && (next.row.is_none() || next.row == Some(self.row))
            && (next.image_col.is_none() || next.image_col == Some(self.image_col + self.width))
            && (next.image_id_high.is_none() || next.image_id_high == self.image_id_high)
    }

    fn image_id(&self) -> u32 {
        self.image_id_low | ((self.image_id_high.unwrap_or(0) as u32) << 24)
    }
}

fn color_to_kitty_id(c: Color) -> u32 {
    match c {
        Color::Default => 0,
        Color::Indexed(v) => v as u32,
        Color::Rgb(r, g, b) => ((r as u32) << 16) | ((g as u32) << 8) | (b as u32),
    }
}

fn parse_placeholder_cell(
    cell: Cell,
    styles: &StyleTable,
    graphemes: &GraphemePool,
) -> Option<IncompletePlaceholder> {
    let mut row = None;
    let mut image_col = None;
    let mut image_id_high = None;

    if cell.is_grapheme() {
        let g = graphemes.get(cell.raw_value())?;
        let mut chars = g.chars();
        if chars.next()? != KITTY_UNICODE_PLACEHOLDER {
            return None;
        }
        if let Some(c0) = chars.next() {
            row = kitty_diacritic_index(c0);
            if let Some(c1) = chars.next() {
                image_col = kitty_diacritic_index(c1);
                if let Some(c2) = chars.next() {
                    image_id_high = kitty_diacritic_index(c2).and_then(|v| u8::try_from(v).ok());
                }
            }
        }
    } else if cell.as_char()? != KITTY_UNICODE_PLACEHOLDER {
        return None;
    }

    let style = styles.get(cell.style_id);
    let pid = color_to_kitty_id(style.underline_color);
    Some(IncompletePlaceholder {
        image_id_low: color_to_kitty_id(style.fg),
        image_id_high,
        placement_id: (pid != 0).then_some(pid),
        row,
        image_col,
    })
}

fn parse_hex_channel(s: &str) -> Option<u8> {
    if s.is_empty() || s.len() > 4 {
        return None;
    }
    let val = u16::from_str_radix(s, 16).ok()?;
    let byte = match s.len() {
        1 => (val * 0x11) as u8,
        2 => val as u8,
        3 => (val >> 4) as u8,
        4 => (val >> 8) as u8,
        _ => return None,
    };
    Some(byte)
}

fn format_osc_color((r, g, b): (u8, u8, u8), format_16bit: bool) -> String {
    if format_16bit {
        format!(
            "rgb:{:04x}/{:04x}/{:04x}",
            (r as u16) * 0x0101,
            (g as u16) * 0x0101,
            (b as u16) * 0x0101
        )
    } else {
        format!("rgb:{r:02x}/{g:02x}/{b:02x}")
    }
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_nibble(bytes[i])?;
        let lo = hex_nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

fn xtgettcap_lookup(name: &str) -> Option<&'static str> {
    match name {
        "TN" => Some("phantom"),
        "RGB" => Some("8/8/8"),
        "Tc" | "Su" | "Sync" | "fullkbd" | "XF" | "XT" | "bce" | "ccc" => Some(""),
        "Smulx" => Some("\x1b[4:%p1%dm"),
        "Setulc" => Some("\x1b[58:2::%p1%{65536}%/%d:%p1%{256}%/%{255}%&%d:%p1%{255}%&%d%;m"),
        "Ms" => Some("\x1b]52;%p1%s;%p2%s\x07"),
        "Se" => Some("\x1b[2 q"),
        "Ss" => Some("\x1b[%p1%d q"),
        "colors" => Some("256"),
        "indn" => Some("\x1b[%p1%dS"),
        "U8" => Some("1"),
        "ritm" => Some("\x1b[23m"),
        "sitm" => Some("\x1b[3m"),
        "smxx" => Some("\x1b[9m"),
        "rmxx" => Some("\x1b[29m"),
        "Smol" => Some("\x1b[53m"),
        "Rmol" => Some("\x1b[55m"),
        _ => None,
    }
}

pub(crate) fn serialize_sgr(style: Style) -> String {
    use crate::cell::{Color, StyleFlags, UnderlineStyle};
    let mut parts: Vec<String> = vec!["0".into()];
    if style.flags.contains(StyleFlags::BOLD) {
        parts.push("1".into());
    }
    if style.flags.contains(StyleFlags::DIM) {
        parts.push("2".into());
    }
    if style.flags.contains(StyleFlags::ITALIC) {
        parts.push("3".into());
    }
    match style.underline {
        UnderlineStyle::None => {}
        UnderlineStyle::Single => parts.push("4".into()),
        UnderlineStyle::Double => parts.push("4:2".into()),
        UnderlineStyle::Curly => parts.push("4:3".into()),
        UnderlineStyle::Dotted => parts.push("4:4".into()),
        UnderlineStyle::Dashed => parts.push("4:5".into()),
    }
    if style.flags.contains(StyleFlags::BLINK) {
        parts.push("5".into());
    }
    if style.flags.contains(StyleFlags::INVERSE) {
        parts.push("7".into());
    }
    if style.flags.contains(StyleFlags::HIDDEN) {
        parts.push("8".into());
    }
    if style.flags.contains(StyleFlags::STRIKETHROUGH) {
        parts.push("9".into());
    }
    if style.flags.contains(StyleFlags::OVERLINE) {
        parts.push("53".into());
    }
    match style.fg {
        Color::Default => {}
        Color::Indexed(n) if n < 8 => parts.push(format!("{}", 30 + n)),
        Color::Indexed(n) if n < 16 => parts.push(format!("{}", 82 + n)),
        Color::Indexed(n) => parts.push(format!("38;5;{n}")),
        Color::Rgb(r, g, b) => parts.push(format!("38;2;{r};{g};{b}")),
    }
    match style.bg {
        Color::Default => {}
        Color::Indexed(n) if n < 8 => parts.push(format!("{}", 40 + n)),
        Color::Indexed(n) if n < 16 => parts.push(format!("{}", 92 + n)),
        Color::Indexed(n) => parts.push(format!("48;5;{n}")),
        Color::Rgb(r, g, b) => parts.push(format!("48;2;{r};{g};{b}")),
    }
    match style.underline_color {
        Color::Default => {}
        Color::Indexed(n) => parts.push(format!("58;5;{n}")),
        Color::Rgb(r, g, b) => parts.push(format!("58;2;{r};{g};{b}")),
    }
    parts.join(";")
}

fn clear_wide_overlap(cells: &mut [Cell], start: usize, end: usize, blank_style: u16) {
    let len = cells.len();
    let s = start.min(len);
    let e = end.min(len);
    if s < len && cells[s].is_wide_spacer() && s > 0 {
        cells[s - 1] = Cell::blank(blank_style);
        cells[s] = Cell::blank(blank_style);
    }
    if e > 0 && e < len && cells[e].is_wide_spacer() {
        cells[e - 1] = Cell::blank(blank_style);
        cells[e] = Cell::blank(blank_style);
    }
    for i in s..e {
        if cells[i].is_wide() && i + 1 < len && cells[i + 1].is_wide_spacer() {
            cells[i + 1] = Cell::blank(blank_style);
        }
    }
}

fn append_selected_row(
    cells: &[Cell],
    meta: crate::page::RowMeta,
    graphemes: &GraphemePool,
    abs_row: usize,
    sel: Selection,
    out: &mut String,
) {
    let ((r0, c0), (r1, c1)) = sel.normalized();
    let mut start_col = if abs_row == r0 { c0 as usize } else { 0 };
    if start_col < cells.len() && cells[start_col].is_wide_spacer() && start_col > 0 {
        start_col -= 1;
    }
    let end_col = if abs_row == r1 {
        (c1 as usize + 1).min(cells.len())
    } else {
        (meta.len_hint as usize).min(cells.len())
    };
    if start_col >= end_col {
        return;
    }
    for cell in &cells[start_col..end_col] {
        if cell.is_wide_spacer() {
            continue;
        }
        if cell.is_grapheme() {
            if let Some(g) = graphemes.get(cell.raw_value()) {
                out.push_str(g);
            }
        } else if let Some(ch) = cell.as_char() {
            out.push(ch);
        }
    }
}
