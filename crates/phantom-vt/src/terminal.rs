use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthChar;

use crate::cell::{Cell, GraphemePool, HyperlinkPool, Style, StyleTable};
use crate::page::{
    DEFAULT_HOT_SCROLLBACK_ROWS, DEFAULT_MAX_SCROLLBACK_ROWS, PageMemoryStats, PageRing,
    SemanticZone,
};
use crate::parser::Parser;
use crate::protocols::{
    KittyGraphicsStore, KittyKeyboardFlags, KittyKeyboardStack, PromptBlockIndex,
};
use crate::search::{SearchEngine, SearchMatch};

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
        } else {
            let old_base = self.viewport_base_abs_row();
            let old_total = self.ring.total_rows();
            self.ring.resize_reflow(new_cols, new_rows, 0);
            self.cols = new_cols;
            self.rows = new_rows;
            let _ = (old_base, old_total);
        }
        self.tab_stops = default_tab_stops(new_cols);
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.cursor.col = self.cursor.col.min(new_cols - 1);
        self.cursor.row = self.cursor.row.min(new_rows - 1);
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
    pub cwd: Option<String>,
    pub bell_count: u64,
    pub viewport_scroll: usize,
    pub selection: Option<Selection>,
    pub pending_replies: Vec<Vec<u8>>,
    pub pending_clipboard: Option<(u8, Vec<u8>)>,
    pub any_dirty: bool,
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
            cwd: None,
            bell_count: 0,
            viewport_scroll: 0,
            selection: None,
            pending_replies: Vec::new(),
            pending_clipboard: None,
            any_dirty: true,
            active_style: Style::default(),
            active_style_id: 0,
            active_hyperlink_id: 0,
            parser: Parser::new(),
        }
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

            let (abs_row, col, cols) = {
                let s = self.screen();
                (
                    s.abs_row(s.cursor.row),
                    s.cursor.col as usize,
                    s.cols as usize,
                )
            };
            let avail = cols.saturating_sub(col).max(1);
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
            if col + take >= cols {
                s.cursor.col = (cols - 1) as u16;
                if auto_wrap {
                    s.cursor.pending_wrap = true;
                }
            } else {
                s.cursor.col = (col + take) as u16;
                s.cursor.pending_wrap = false;
            }
        }
    }

    pub(crate) fn write_char(&mut self, ch: char) {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width == 0 {
            return;
        }
        let wide = width >= 2;
        let zone = self.prompts.current_zone();
        let auto_wrap = self.modes.auto_wrap;

        if self.screen().cursor.pending_wrap {
            if auto_wrap {
                self.do_wrap_newline(zone);
            } else {
                self.screen_mut().cursor.pending_wrap = false;
            }
        }

        let cols = self.cols();
        if wide && cols >= 2 && self.screen().cursor.col + 1 >= cols {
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
        let cell_span = if wide && cols_usize >= 2 { 2 } else { 1 };

        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            clear_wide_overlap(cells, col, (col + cell_span).min(cols_usize), style_id);
            if insert_mode && col + cell_span < cols_usize {
                clear_wide_overlap(cells, cols_usize - cell_span, cols_usize, style_id);
                cells.copy_within(col..cols_usize - cell_span, col + cell_span);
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
        if col + cell_span >= cols_usize {
            s.cursor.col = cols.saturating_sub(1);
            if auto_wrap {
                s.cursor.pending_wrap = true;
            }
        } else {
            s.cursor.col = (col + cell_span) as u16;
            s.cursor.pending_wrap = false;
        }
    }

    fn do_wrap_newline(&mut self, zone: SemanticZone) {
        let abs_row = self.screen().abs_row(self.screen().cursor.row);
        if let Some((_, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            meta.set_wrapped(true);
        }
        self.screen_mut().cursor.col = 0;
        self.screen_mut().cursor.pending_wrap = false;
        self.index_down_with_zone(zone);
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
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        s.cursor.col = 0;
    }

    pub(crate) fn tab(&mut self) {
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        let mut next = s.cursor.col + 1;
        while (next as usize) < s.tab_stops.len() && !s.tab_stops[next as usize] {
            next += 1;
        }
        s.cursor.col = next.min(s.cols.saturating_sub(1));
    }

    pub(crate) fn linefeed(&mut self) {
        let zone = self.prompts.current_zone();
        self.screen_mut().cursor.pending_wrap = false;
        self.index_down_with_zone(zone);
    }

    pub(crate) fn index_down(&mut self) {
        let zone = self.prompts.current_zone();
        self.index_down_with_zone(zone);
    }

    fn index_down_with_zone(&mut self, zone: SemanticZone) {
        let (row, top, bottom, rows) = {
            let s = self.screen();
            (s.cursor.row, s.scroll_top, s.scroll_bottom, s.rows)
        };
        if row == bottom {
            if top == 0 && bottom == rows.saturating_sub(1) && !self.using_alt {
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
        if top >= bottom {
            return;
        }
        let style_id = self.active_style_id;
        let span = (bottom - top + 1) as usize;
        let count = (count as usize).min(span);
        let base = self.screen().viewport_base_abs_row();
        let cols = self.cols() as usize;

        for r in (top as usize)..=(bottom as usize) {
            if r + count <= bottom as usize {
                let src_cells = self
                    .screen()
                    .ring
                    .hot_row_cells(base + r + count)
                    .map(|c| c.to_vec());
                let src_meta = self.screen().ring.hot_row_meta(base + r + count).copied();
                if let (Some(src), Some(sm), Some((dst, dm))) = (
                    src_cells,
                    src_meta,
                    self.screen_mut().ring.hot_row_pair_mut(base + r),
                ) {
                    dst[..cols].copy_from_slice(&src[..cols]);
                    *dm = sm;
                    dm.set_dirty(true);
                }
            } else if let Some((dst, dm)) = self.screen_mut().ring.hot_row_pair_mut(base + r) {
                dst.fill(Cell::blank(style_id));
                dm.flags = crate::page::ROW_FLAG_DIRTY;
                dm.len_hint = 0;
            }
        }
    }

    fn scroll_region_down(&mut self, top: u16, bottom: u16, count: u16) {
        if top >= bottom {
            return;
        }
        let style_id = self.active_style_id;
        let span = (bottom - top + 1) as usize;
        let count = (count as usize).min(span);
        let base = self.screen().viewport_base_abs_row();
        let cols = self.cols() as usize;

        for r in ((top as usize)..=(bottom as usize)).rev() {
            if r >= top as usize + count {
                let src_cells = self
                    .screen()
                    .ring
                    .hot_row_cells(base + r - count)
                    .map(|c| c.to_vec());
                let src_meta = self.screen().ring.hot_row_meta(base + r - count).copied();
                if let (Some(src), Some(sm), Some((dst, dm))) = (
                    src_cells,
                    src_meta,
                    self.screen_mut().ring.hot_row_pair_mut(base + r),
                ) {
                    dst[..cols].copy_from_slice(&src[..cols]);
                    *dm = sm;
                    dm.set_dirty(true);
                }
            } else if let Some((dst, dm)) = self.screen_mut().ring.hot_row_pair_mut(base + r) {
                dst.fill(Cell::blank(style_id));
                dm.flags = crate::page::ROW_FLAG_DIRTY;
                dm.len_hint = 0;
            }
        }
    }

    pub(crate) fn move_cursor_rel(&mut self, dx: i32, dy: i32) {
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        let new_col = (s.cursor.col as i32 + dx).clamp(0, s.cols as i32 - 1) as u16;
        let new_row = (s.cursor.row as i32 + dy).clamp(0, s.rows as i32 - 1) as u16;
        s.cursor.col = new_col;
        s.cursor.row = new_row;
    }

    pub(crate) fn set_cursor_col(&mut self, col: u16) {
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        s.cursor.col = col.min(s.cols.saturating_sub(1));
    }

    pub(crate) fn set_cursor_row(&mut self, row: u16) {
        let origin = self.modes.origin_mode;
        let s = self.screen_mut();
        s.cursor.pending_wrap = false;
        let base = if origin { s.scroll_top } else { 0 };
        let max = if origin {
            s.scroll_bottom
        } else {
            s.rows.saturating_sub(1)
        };
        s.cursor.row = (base + row).min(max);
    }

    pub(crate) fn set_cursor_pos(&mut self, col: u16, row: u16) {
        self.set_cursor_col(col);
        self.set_cursor_row(row);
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
                }
                1 => {
                    let end = (col + 1).min(cols);
                    cells[..end].fill(Cell::blank(style_id));
                }
                2 => {
                    cells.fill(Cell::blank(style_id));
                    meta.len_hint = 0;
                    meta.set_wrapped(false);
                }
                _ => {}
            }
            meta.set_dirty(true);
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
                            meta.set_dirty(true);
                        }
                    }
                }
            }
            _ => {}
        }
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
        let (abs_row, col, cols) = {
            let s = self.screen();
            (
                s.abs_row(s.cursor.row),
                s.cursor.col as usize,
                s.cols as usize,
            )
        };
        let n = (count as usize).min(cols.saturating_sub(col));
        if n == 0 {
            return;
        }
        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            cells.copy_within(col..cols - n, col + n);
            cells[col..col + n].fill(Cell::blank(style_id));
            meta.len_hint = (meta.len_hint as usize + n).min(cols) as u16;
            meta.set_dirty(true);
        }
    }

    pub(crate) fn delete_chars(&mut self, count: u16) {
        let style_id = self.active_style_id;
        let (abs_row, col, cols) = {
            let s = self.screen();
            (
                s.abs_row(s.cursor.row),
                s.cursor.col as usize,
                s.cols as usize,
            )
        };
        let n = (count as usize).min(cols.saturating_sub(col));
        if n == 0 {
            return;
        }
        if let Some((cells, meta)) = self.screen_mut().ring.hot_row_pair_mut(abs_row) {
            clear_wide_overlap(cells, col, col + n, style_id);
            cells.copy_within(col + n..cols, col);
            cells[cols - n..cols].fill(Cell::blank(style_id));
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
        let s = self.screen_mut();
        let bottom = bottom.min(s.rows.saturating_sub(1));
        if top < bottom {
            s.scroll_top = top;
            s.scroll_bottom = bottom;
        } else {
            s.scroll_top = 0;
            s.scroll_bottom = s.rows.saturating_sub(1);
        }
        s.cursor.col = 0;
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
            let s = self.screen_mut();
            s.cursor.col = saved.cursor.col.min(s.cols.saturating_sub(1));
            s.cursor.row = saved.cursor.row.min(s.rows.saturating_sub(1));
            s.cursor.pending_wrap = false;
            self.modes.origin_mode = saved.origin_mode;
            self.set_active_style(saved.style);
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
        self.modes = TerminalModes::default();
        self.active_style = Style::default();
        self.active_style_id = 0;
        self.active_hyperlink_id = 0;
        self.viewport_scroll = 0;
        self.selection = None;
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

    pub(crate) fn set_title(&mut self, title: &str) {
        self.title.clear();
        self.title.push_str(title);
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

    pub(crate) fn handle_osc52(&mut self, sel: u8, b64: &[u8]) {
        if b64 == b"?" {
            return;
        }
        self.pending_clipboard = Some((sel, b64.to_vec()));
    }

    pub(crate) fn handle_osc133(&mut self, payload: &str) {
        let abs_row = self.screen().abs_row(self.screen().cursor.row);
        self.prompts.handle_osc133(payload, abs_row);
    }

    pub(crate) fn handle_apc(&mut self, raw: &[u8]) {
        let abs_row = self.screen().abs_row(self.screen().cursor.row);
        let col = self.screen().cursor.col;
        self.graphics.handle_apc(raw, abs_row, col);
    }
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
