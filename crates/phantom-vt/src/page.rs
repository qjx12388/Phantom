use std::collections::VecDeque;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use crate::cell::Cell;

pub const PAGE_ROWS: usize = 64;
pub const DEFAULT_HOT_SCROLLBACK_ROWS: usize = 4096;
pub const DEFAULT_MAX_SCROLLBACK_ROWS: usize = 200_000;
const DECOMPRESS_LRU_CAP: usize = 8;

pub const ROW_FLAG_WRAPPED: u8 = 1 << 0;
pub const ROW_FLAG_DIRTY: u8 = 1 << 1;
pub const ROW_FLAG_NON_ASCII: u8 = 1 << 2;
pub const ROW_FLAG_WIDE: u8 = 1 << 3;
pub const ROW_FLAG_RIGHT_PROMPT: u8 = 1 << 4;

#[inline]
pub(crate) fn is_default_blank(c: &Cell) -> bool {
    c.is_empty_space() && c.style_id == 0 && c.extra == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RightPromptSplit {
    pub left_len: usize,
    pub right_start: usize,
    pub right_end: usize,
    pub right_margin: usize,
}

/// Detects a left prompt segment separated from a right-aligned badge by a blank gap.
pub(crate) fn detect_right_prompt_split(cells: &[Cell]) -> Option<RightPromptSplit> {
    let row_cols = cells.len();
    if row_cols < 4 {
        return None;
    }
    let mut right_end = row_cols;
    while right_end > 0 && is_default_blank(&cells[right_end - 1]) {
        right_end -= 1;
    }
    let right_margin = row_cols - right_end;
    if right_end == 0 || right_margin > 1 {
        return None;
    }

    let mut best_start = 0usize;
    let mut best_len = 0usize;
    let mut idx = 0usize;
    while idx < right_end {
        if is_default_blank(&cells[idx]) {
            let run_start = idx;
            while idx < right_end && is_default_blank(&cells[idx]) {
                idx += 1;
            }
            let run_len = idx - run_start;
            if run_len >= 2 && run_len >= best_len {
                best_start = run_start;
                best_len = run_len;
            }
        } else {
            idx += 1;
        }
    }
    if best_len < 2 {
        return None;
    }
    Some(RightPromptSplit {
        left_len: best_start,
        right_start: best_start + best_len,
        right_end,
        right_margin,
    })
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SemanticZone {
    #[default]
    None = 0,
    Prompt = 1,
    Input = 2,
    Output = 3,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Pod, Zeroable)]
pub struct RowMeta {
    pub flags: u8,
    pub semantic_zone: u8,
    pub len_hint: u16,
}

const _: () = assert!(core::mem::size_of::<RowMeta>() == 4);

impl RowMeta {
    #[inline]
    pub const fn is_wrapped(self) -> bool {
        (self.flags & ROW_FLAG_WRAPPED) != 0
    }

    #[inline]
    pub fn set_wrapped(&mut self, wrapped: bool) {
        if wrapped {
            self.flags |= ROW_FLAG_WRAPPED;
        } else {
            self.flags &= !ROW_FLAG_WRAPPED;
        }
    }

    #[inline]
    pub const fn is_dirty(self) -> bool {
        (self.flags & ROW_FLAG_DIRTY) != 0
    }

    #[inline]
    pub fn set_dirty(&mut self, dirty: bool) {
        if dirty {
            self.flags |= ROW_FLAG_DIRTY;
        } else {
            self.flags &= !ROW_FLAG_DIRTY;
        }
    }

    #[inline]
    pub const fn has_non_ascii(self) -> bool {
        (self.flags & ROW_FLAG_NON_ASCII) != 0
    }

    #[inline]
    pub fn set_non_ascii(&mut self, non_ascii: bool) {
        if non_ascii {
            self.flags |= ROW_FLAG_NON_ASCII;
        } else {
            self.flags &= !ROW_FLAG_NON_ASCII;
        }
    }

    #[inline]
    pub const fn has_right_prompt(self) -> bool {
        (self.flags & ROW_FLAG_RIGHT_PROMPT) != 0
    }

    #[inline]
    pub fn set_right_prompt(&mut self, value: bool) {
        if value {
            self.flags |= ROW_FLAG_RIGHT_PROMPT;
        } else {
            self.flags &= !ROW_FLAG_RIGHT_PROMPT;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Page {
    pub id: u64,
    pub cols: u16,
    pub row_count: u16,
    pub cells: Vec<Cell>,
    pub metas: Vec<RowMeta>,
}

impl Page {
    pub fn new(id: u64, cols: u16) -> Self {
        let cap_cells = PAGE_ROWS * (cols as usize);
        Self {
            id,
            cols,
            row_count: 0,
            cells: Vec::with_capacity(cap_cells),
            metas: Vec::with_capacity(PAGE_ROWS),
        }
    }

    pub fn clear_for_reuse(&mut self, id: u64, cols: u16) {
        self.id = id;
        self.cols = cols;
        self.row_count = 0;
        self.cells.clear();
        self.metas.clear();
        let needed = PAGE_ROWS * (cols as usize);
        if self.cells.capacity() < needed {
            self.cells.reserve(needed - self.cells.capacity());
        }
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        (self.row_count as usize) >= PAGE_ROWS
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.row_count as usize
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.row_count == 0
    }

    pub fn push_blank_row(&mut self, style_id: u16, zone: SemanticZone) -> usize {
        debug_assert!(!self.is_full());
        let cols = self.cols as usize;
        let idx = self.row_count as usize;
        self.cells
            .resize(self.cells.len() + cols, Cell::blank(style_id));
        self.metas.push(RowMeta {
            flags: ROW_FLAG_DIRTY,
            semantic_zone: zone as u8,
            len_hint: 0,
        });
        self.row_count += 1;
        idx
    }

    #[inline]
    pub fn row_cells(&self, row: usize) -> &[Cell] {
        let cols = self.cols as usize;
        let start = row * cols;
        &self.cells[start..start + cols]
    }

    #[inline]
    pub fn row_cells_mut(&mut self, row: usize) -> &mut [Cell] {
        let cols = self.cols as usize;
        let start = row * cols;
        &mut self.cells[start..start + cols]
    }

    #[inline]
    pub fn row_meta(&self, row: usize) -> &RowMeta {
        &self.metas[row]
    }

    #[inline]
    pub fn row_meta_mut(&mut self, row: usize) -> &mut RowMeta {
        &mut self.metas[row]
    }

    pub fn heap_bytes(&self) -> usize {
        self.cells.capacity() * core::mem::size_of::<Cell>()
            + self.metas.capacity() * core::mem::size_of::<RowMeta>()
    }

    pub fn compress_into(&self, scratch: &mut Vec<u8>) -> CompressedPage {
        let meta_bytes = bytemuck::cast_slice(&self.metas);
        let cell_bytes = cell_slice_as_bytes(&self.cells);
        scratch.clear();
        scratch.reserve(meta_bytes.len() + cell_bytes.len());
        scratch.extend_from_slice(meta_bytes);
        scratch.extend_from_slice(cell_bytes);

        let lz4_data = lz4_flex::compress_prepend_size(scratch);
        CompressedPage {
            id: self.id,
            cols: self.cols,
            row_count: self.row_count,
            uncompressed_bytes: scratch.len(),
            lz4_data,
        }
    }

    pub fn from_compressed(c: &CompressedPage) -> Option<Self> {
        let raw = lz4_flex::decompress_size_prepended(&c.lz4_data).ok()?;
        let row_count = c.row_count as usize;
        let cols = c.cols as usize;
        let meta_bytes_len = row_count * core::mem::size_of::<RowMeta>();
        let cell_bytes_len = row_count * cols * core::mem::size_of::<Cell>();
        if raw.len() != meta_bytes_len + cell_bytes_len {
            return None;
        }
        let metas: Vec<RowMeta> = bytes_to_pod_vec(&raw[..meta_bytes_len]);
        let cells: Vec<Cell> = bytes_to_pod_vec(&raw[meta_bytes_len..]);
        Some(Self {
            id: c.id,
            cols: c.cols,
            row_count: c.row_count,
            cells,
            metas,
        })
    }
}

#[derive(Clone, Debug)]
pub struct CompressedPage {
    pub id: u64,
    pub cols: u16,
    pub row_count: u16,
    pub uncompressed_bytes: usize,
    pub lz4_data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageMemoryStats {
    pub hot_rows: usize,
    pub cold_rows: usize,
    pub hot_bytes: usize,
    pub cold_compressed_bytes: usize,
    pub cold_uncompressed_bytes: usize,
    pub total_resident_bytes: usize,
    pub compression_ratio: f64,
}

/// Chunked page ring storing recent rows uncompressed ("hot") and older scrollback in LZ4 ("cold").
#[derive(Clone, Debug)]
pub struct PageRing {
    cols: u16,
    next_page_id: u64,
    hot_scrollback_rows: usize,
    max_scrollback_rows: usize,
    hot_pages: VecDeque<Page>,
    cold_pages: VecDeque<CompressedPage>,
    free_pages: Vec<Page>,
    lru_cache: VecDeque<Page>,
    compress_scratch: Vec<u8>,
    total_rows: usize,
    hot_row_count: usize,
    cold_row_count: usize,
}

impl PageRing {
    pub fn new(
        cols: u16,
        visible_rows: u16,
        hot_scrollback_rows: usize,
        max_scrollback_rows: usize,
    ) -> Self {
        let mut ring = Self {
            cols: cols.max(1),
            next_page_id: 1,
            hot_scrollback_rows: hot_scrollback_rows.max(PAGE_ROWS),
            max_scrollback_rows,
            hot_pages: VecDeque::with_capacity(64),
            cold_pages: VecDeque::new(),
            free_pages: Vec::with_capacity(8),
            lru_cache: VecDeque::with_capacity(DECOMPRESS_LRU_CAP),
            compress_scratch: Vec::with_capacity(PAGE_ROWS * (cols as usize) * 8 + PAGE_ROWS * 4),
            total_rows: 0,
            hot_row_count: 0,
            cold_row_count: 0,
        };
        for _ in 0..visible_rows.max(1) {
            ring.push_blank_row(0, SemanticZone::None);
        }
        ring
    }

    #[inline]
    pub fn cols(&self) -> u16 {
        self.cols
    }

    #[inline]
    pub fn total_rows(&self) -> usize {
        self.total_rows
    }

    pub fn set_scrollback_limits(&mut self, hot_rows: usize, max_rows: usize) {
        self.hot_scrollback_rows = hot_rows.max(PAGE_ROWS);
        self.max_scrollback_rows = max_rows;
    }

    pub fn push_blank_row(&mut self, style_id: u16, zone: SemanticZone) -> usize {
        let need_new_page = self.hot_pages.back().is_none_or(Page::is_full);
        if need_new_page {
            let id = self.next_page_id;
            self.next_page_id += 1;
            let page = if let Some(mut recycled) = self.free_pages.pop() {
                recycled.clear_for_reuse(id, self.cols);
                recycled
            } else {
                Page::new(id, self.cols)
            };
            self.hot_pages.push_back(page);
        }
        let abs_idx = self.total_rows;
        if let Some(back) = self.hot_pages.back_mut() {
            back.push_blank_row(style_id, zone);
        }
        self.total_rows += 1;
        self.hot_row_count += 1;
        self.maintain_tiers();
        abs_idx
    }

    /// Compresses overflow hot pages into LZ4 cold pages and trims oldest cold pages past cap.
    fn maintain_tiers(&mut self) {
        while self.hot_row_count > self.hot_scrollback_rows && self.hot_pages.len() > 2 {
            if let Some(front) = self.hot_pages.pop_front() {
                let rows = front.len();
                self.hot_row_count -= rows;
                if self.max_scrollback_rows > 0 {
                    let compressed = front.compress_into(&mut self.compress_scratch);
                    self.cold_row_count += rows;
                    self.cold_pages.push_back(compressed);
                } else {
                    self.total_rows -= rows;
                }
                if self.free_pages.len() < 8 {
                    self.free_pages.push(front);
                }
            }
        }

        // Keep at least visible window untouched; cap historical cold rows.
        while self.cold_row_count > self.max_scrollback_rows {
            if let Some(oldest) = self.cold_pages.pop_front() {
                let rows = oldest.row_count as usize;
                self.cold_row_count -= rows;
                self.total_rows -= rows;
                self.lru_cache.retain(|p| p.id != oldest.id);
            } else {
                break;
            }
        }
    }

    #[inline]
    pub fn hot_row_pair_mut(&mut self, abs_row: usize) -> Option<(&mut [Cell], &mut RowMeta)> {
        if abs_row < self.cold_row_count || abs_row >= self.total_rows {
            return None;
        }
        let rem = abs_row - self.cold_row_count;
        let page_idx = rem / PAGE_ROWS;
        let row_in_page = rem % PAGE_ROWS;
        let page = self.hot_pages.get_mut(page_idx)?;
        debug_assert!(row_in_page < page.len());
        let cols = page.cols as usize;
        let start = row_in_page * cols;
        Some((
            &mut page.cells[start..start + cols],
            &mut page.metas[row_in_page],
        ))
    }

    #[inline]
    pub fn hot_row_cells(&self, abs_row: usize) -> Option<&[Cell]> {
        if abs_row < self.cold_row_count || abs_row >= self.total_rows {
            return None;
        }
        let rem = abs_row - self.cold_row_count;
        let page = self.hot_pages.get(rem / PAGE_ROWS)?;
        Some(page.row_cells(rem % PAGE_ROWS))
    }

    #[inline]
    pub fn hot_row_meta(&self, abs_row: usize) -> Option<&RowMeta> {
        if abs_row < self.cold_row_count || abs_row >= self.total_rows {
            return None;
        }
        let rem = abs_row - self.cold_row_count;
        let page = self.hot_pages.get(rem / PAGE_ROWS)?;
        Some(page.row_meta(rem % PAGE_ROWS))
    }

    /// Reads any row (hot or cold LZ4) by decompressing into the bounded LRU cache if needed.
    pub fn read_row(&mut self, abs_row: usize) -> Option<(RowMeta, &[Cell])> {
        if abs_row >= self.total_rows {
            return None;
        }
        if abs_row >= self.cold_row_count {
            let rem = abs_row - self.cold_row_count;
            let page = self.hot_pages.get(rem / PAGE_ROWS)?;
            let row_in_page = rem % PAGE_ROWS;
            return Some((*page.row_meta(row_in_page), page.row_cells(row_in_page)));
        }

        let mut rem = abs_row;
        let mut target_idx = None;
        let mut page_id = 0;
        let mut row_in_page = 0;
        for (idx, cp) in self.cold_pages.iter().enumerate() {
            let len = cp.row_count as usize;
            if rem < len {
                target_idx = Some(idx);
                page_id = cp.id;
                row_in_page = rem;
                break;
            }
            rem -= len;
        }
        let cp_idx = target_idx?;

        if let Some(pos) = self.lru_cache.iter().position(|p| p.id == page_id) {
            if pos != self.lru_cache.len() - 1
                && let Some(p) = self.lru_cache.remove(pos)
            {
                self.lru_cache.push_back(p);
            }
        } else {
            let decompressed = Page::from_compressed(&self.cold_pages[cp_idx])?;
            if self.lru_cache.len() >= DECOMPRESS_LRU_CAP {
                self.lru_cache.pop_front();
            }
            self.lru_cache.push_back(decompressed);
        }

        let page = self.lru_cache.back()?;
        Some((*page.row_meta(row_in_page), page.row_cells(row_in_page)))
    }

    /// Streams through every cold and hot page sequentially with a single reusable decompression buffer.
    pub fn visit_all_rows<F>(&self, mut f: F)
    where
        F: FnMut(usize, RowMeta, &[Cell]) -> bool,
    {
        let mut abs_row = 0usize;
        let mut scratch_raw = Vec::new();
        for cp in &self.cold_pages {
            if let Ok(raw) = lz4_flex::decompress_size_prepended(&cp.lz4_data) {
                scratch_raw.clear();
                scratch_raw.extend_from_slice(&raw);
                let row_count = cp.row_count as usize;
                let cols = cp.cols as usize;
                let meta_bytes_len = row_count * core::mem::size_of::<RowMeta>();
                let cell_bytes_len = row_count * cols * core::mem::size_of::<Cell>();
                if scratch_raw.len() == meta_bytes_len + cell_bytes_len {
                    let metas: Vec<RowMeta> = bytes_to_pod_vec(&scratch_raw[..meta_bytes_len]);
                    let cells: Vec<Cell> = bytes_to_pod_vec(&scratch_raw[meta_bytes_len..]);
                    for (r, meta) in metas.iter().enumerate().take(row_count) {
                        let start = r * cols;
                        if !f(abs_row, *meta, &cells[start..start + cols]) {
                            return;
                        }
                        abs_row += 1;
                    }
                    continue;
                }
            }
            abs_row += cp.row_count as usize;
        }
        for hp in &self.hot_pages {
            for r in 0..hp.len() {
                if !f(abs_row, *hp.row_meta(r), hp.row_cells(r)) {
                    return;
                }
                abs_row += 1;
            }
        }
    }

    /// Reset entire ring cleanly to `visible_rows` blank lines at `cols` width.
    pub fn reset(&mut self, cols: u16, visible_rows: u16) {
        self.cols = cols.max(1);
        self.hot_pages.clear();
        self.cold_pages.clear();
        self.lru_cache.clear();
        self.total_rows = 0;
        self.hot_row_count = 0;
        self.cold_row_count = 0;
        for _ in 0..visible_rows.max(1) {
            self.push_blank_row(0, SemanticZone::None);
        }
    }

    pub fn trim_trailing_blank_rows(&mut self, min_total_rows: usize) {
        let floor = min_total_rows.max(1);
        while self.total_rows > floor {
            let Some(back) = self.hot_pages.back_mut() else {
                break;
            };
            if back.is_empty() {
                self.hot_pages.pop_back();
                continue;
            }
            let r = back.len() - 1;
            let meta = back.row_meta(r);
            let blank = !meta.is_wrapped() && back.row_cells(r).iter().all(is_default_blank);
            if !blank {
                break;
            }
            let cols = back.cols as usize;
            let new_len = back.cells.len().saturating_sub(cols);
            back.cells.truncate(new_len);
            back.metas.pop();
            back.row_count -= 1;
            self.total_rows -= 1;
            self.hot_row_count -= 1;
            if back.is_empty()
                && let Some(empty) = self.hot_pages.pop_back()
                && self.free_pages.len() < 8
            {
                self.free_pages.push(empty);
            }
        }
    }

    /// Rebuilds the ring with a new column count while preserving existing lines with soft-wrap reflow.
    pub fn resize_reflow(&mut self, new_cols: u16, min_visible_rows: u16, default_style: u16) {
        let _ = self.resize_reflow_with_cursor(new_cols, min_visible_rows, default_style, 0, 0);
    }

    /// Rebuilds the ring with a new column count while preserving existing lines with soft-wrap reflow
    /// and returning the updated `(cursor_abs_row, cursor_col)` position.
    pub fn resize_reflow_with_cursor(
        &mut self,
        new_cols: u16,
        min_visible_rows: u16,
        default_style: u16,
        cursor_abs_row: usize,
        cursor_col: u16,
    ) -> (usize, u16) {
        let new_cols = new_cols.max(1);
        if new_cols == self.cols {
            while self.total_rows < min_visible_rows as usize {
                self.push_blank_row(default_style, SemanticZone::None);
            }
            return (
                cursor_abs_row.min(self.total_rows.saturating_sub(1)),
                cursor_col.min(new_cols - 1),
            );
        }

        // Collect logical lines cleanly from cold + hot pages while tracking cursor offset.
        struct LogicalLine {
            cells: Vec<Cell>,
            zone: u8,
            cursor_off: Option<usize>,
            right_prompt: Option<RightPromptSplit>,
        }
        let mut logical_lines: Vec<LogicalLine> = Vec::with_capacity(self.total_rows);
        let mut current_line: Vec<Cell> = Vec::new();
        let mut current_zone: u8 = 0;
        let mut current_cursor_off: Option<usize> = None;

        self.visit_all_rows(|abs, meta, cells| {
            if current_line.is_empty()
                && !meta.is_wrapped()
                && meta.has_right_prompt()
                && let Some(split) = detect_right_prompt_split(cells)
            {
                logical_lines.push(LogicalLine {
                    cells: cells[..split.right_end].to_vec(),
                    zone: meta.semantic_zone,
                    cursor_off: (abs == cursor_abs_row).then_some(cursor_col as usize),
                    right_prompt: Some(split),
                });
                current_zone = 0;
                return true;
            }
            let len_hint = (meta.len_hint as usize).min(cells.len());
            if abs == cursor_abs_row {
                current_cursor_off = Some(current_line.len() + cursor_col as usize);
            }
            if current_line.is_empty() {
                current_zone = meta.semantic_zone;
            }
            if meta.is_wrapped() {
                current_line.extend_from_slice(cells);
            } else {
                current_line.extend_from_slice(&cells[..len_hint]);
                // Trim trailing blank cells that carry default style.
                while current_line.last().is_some_and(is_default_blank) {
                    current_line.pop();
                }
                logical_lines.push(LogicalLine {
                    cells: core::mem::take(&mut current_line),
                    zone: current_zone,
                    cursor_off: current_cursor_off.take(),
                    right_prompt: None,
                });
                current_zone = 0;
            }
            true
        });
        if !current_line.is_empty() || current_cursor_off.is_some() {
            logical_lines.push(LogicalLine {
                cells: current_line,
                zone: current_zone,
                cursor_off: current_cursor_off,
                right_prompt: None,
            });
        }

        // Re-emit wrapped lines at `new_cols`.
        self.cols = new_cols;
        self.hot_pages.clear();
        self.cold_pages.clear();
        self.lru_cache.clear();
        self.total_rows = 0;
        self.hot_row_count = 0;
        self.cold_row_count = 0;

        let cols_usize = new_cols as usize;
        let mut cursor_seen = false;
        let mut rows_after_cursor = 0usize;
        let mut new_cursor_col = cursor_col.min(new_cols - 1);

        for logical in logical_lines {
            let zone = match logical.zone {
                1 => SemanticZone::Prompt,
                2 => SemanticZone::Input,
                3 => SemanticZone::Output,
                _ => SemanticZone::None,
            };
            let (line, cur_off) = if let Some(split) = logical.right_prompt {
                let left = &logical.cells[..split.left_len];
                let right = &logical.cells[split.right_start..split.right_end];
                let margin = split.right_margin;
                let min_needed = left.len() + 2 + right.len() + margin;
                if min_needed <= cols_usize {
                    let new_right_start = cols_usize - margin - right.len();
                    let new_right_end = new_right_start + right.len();
                    let abs = self.push_blank_row(default_style, zone);
                    if let Some((dst, meta)) = self.hot_row_pair_mut(abs) {
                        dst[..left.len()].copy_from_slice(left);
                        dst[new_right_start..new_right_end].copy_from_slice(right);
                        meta.len_hint = new_right_end as u16;
                        meta.set_wrapped(false);
                        meta.set_right_prompt(true);
                        meta.set_non_ascii(
                            left.iter()
                                .chain(right.iter())
                                .any(|c| (c.payload & crate::cell::FLAG_COMPLEX) != 0),
                        );
                        if left.iter().chain(right.iter()).any(|c| c.is_wide()) {
                            meta.flags |= ROW_FLAG_WIDE;
                        }
                    }
                    if cursor_seen {
                        rows_after_cursor += 1;
                    } else if let Some(off) = logical.cursor_off {
                        cursor_seen = true;
                        new_cursor_col = if off >= split.right_start {
                            (new_right_start + (off - split.right_start)).min(cols_usize - 1) as u16
                        } else {
                            off.min(new_right_start.saturating_sub(1)) as u16
                        };
                    }
                    continue;
                }
                // Collapse the dead padding gap to one blank cell when too narrow.
                let mut compact = Vec::with_capacity(left.len() + 1 + right.len());
                compact.extend_from_slice(left);
                compact.push(Cell::blank(default_style));
                compact.extend_from_slice(right);
                let remapped_off = logical.cursor_off.map(|off| {
                    if off >= split.right_start {
                        left.len() + 1 + (off - split.right_start)
                    } else {
                        off.min(left.len() + 1)
                    }
                });
                (compact, remapped_off)
            } else {
                (logical.cells, logical.cursor_off)
            };

            if line.is_empty() {
                self.push_blank_row(default_style, zone);
                if cursor_seen {
                    rows_after_cursor += 1;
                } else if let Some(off) = cur_off {
                    cursor_seen = true;
                    new_cursor_col = (off as u16).min(new_cols - 1);
                }
                continue;
            }
            let num_chunks = line.len().div_ceil(cols_usize);
            let target = cur_off.map(|off| {
                if off / cols_usize >= num_chunks {
                    (num_chunks - 1, new_cols - 1)
                } else {
                    (off / cols_usize, (off % cols_usize) as u16)
                }
            });
            let mut pos = 0;
            let mut chunk_idx = 0usize;
            while pos < line.len() {
                let abs = self.push_blank_row(default_style, zone);
                let end = (pos + cols_usize).min(line.len());
                let slice = &line[pos..end];
                if let Some((dst, meta)) = self.hot_row_pair_mut(abs) {
                    dst[..slice.len()].copy_from_slice(slice);
                    meta.len_hint = slice.len() as u16;
                    meta.set_wrapped(end < line.len());
                    meta.set_non_ascii(
                        slice
                            .iter()
                            .any(|c| (c.payload & crate::cell::FLAG_COMPLEX) != 0),
                    );
                    if slice.iter().any(|c| c.is_wide()) {
                        meta.flags |= ROW_FLAG_WIDE;
                    }
                }
                if cursor_seen {
                    rows_after_cursor += 1;
                } else if let Some((t_chunk, t_col)) = target
                    && t_chunk == chunk_idx
                {
                    cursor_seen = true;
                    new_cursor_col = t_col;
                }
                pos = end;
                chunk_idx += 1;
            }
        }

        let new_cursor_abs = if cursor_seen {
            self.total_rows.saturating_sub(1 + rows_after_cursor)
        } else {
            self.total_rows.saturating_sub(1)
        };

        while self.total_rows < min_visible_rows as usize {
            self.push_blank_row(default_style, SemanticZone::None);
        }

        (new_cursor_abs, new_cursor_col)
    }

    pub fn memory_stats(&self) -> PageMemoryStats {
        let hot_bytes: usize = self.hot_pages.iter().map(Page::heap_bytes).sum();
        let cold_compressed_bytes: usize =
            self.cold_pages.iter().map(|p| p.lz4_data.capacity()).sum();
        let cold_uncompressed_bytes: usize =
            self.cold_pages.iter().map(|p| p.uncompressed_bytes).sum();
        let lru_bytes: usize = self.lru_cache.iter().map(Page::heap_bytes).sum();
        let total_resident_bytes = hot_bytes + cold_compressed_bytes + lru_bytes;
        let compression_ratio = if cold_compressed_bytes > 0 {
            cold_uncompressed_bytes as f64 / cold_compressed_bytes as f64
        } else {
            1.0
        };
        PageMemoryStats {
            hot_rows: self.hot_row_count,
            cold_rows: self.cold_row_count,
            hot_bytes,
            cold_compressed_bytes,
            cold_uncompressed_bytes,
            total_resident_bytes,
            compression_ratio,
        }
    }
}

#[inline]
fn cell_slice_as_bytes(cells: &[Cell]) -> &[u8] {
    bytemuck::cast_slice(cells)
}

#[inline]
fn bytes_to_pod_vec<T: Pod>(bytes: &[u8]) -> Vec<T> {
    let elem = core::mem::size_of::<T>();
    let count = bytes.len() / elem;
    let mut out = vec![T::zeroed(); count];
    // SAFETY: `T: Pod` guarantees no padding invariants or invalid bit patterns;
    // `copy_nonoverlapping` handles unaligned source byte slices safely.
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), out.as_mut_ptr().cast::<u8>(), count * elem);
    }
    out
}
