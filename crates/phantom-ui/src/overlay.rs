use crate::inspector::InspectorTab;
use crate::layout::PaneId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneScrollInfo {
    pub pane_id: PaneId,
    pub total_rows: usize,
    pub visible_rows: usize,
    /// Rows scrolled upward from the bottom of scrollback (0 = live bottom).
    pub viewport_scroll: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarRect {
    pub pane_id: PaneId,
    pub track_x: f32,
    pub track_y: f32,
    pub track_w: f32,
    pub track_h: f32,
    pub thumb_y: f32,
    pub thumb_h: f32,
    pub hit_x: f32,
    pub hit_w: f32,
    pub max_scroll: usize,
}

impl ScrollbarRect {
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        x >= self.hit_x
            && x <= self.hit_x + self.hit_w
            && y >= self.track_y
            && y <= self.track_y + self.track_h
    }

    pub fn target_viewport_scroll_for_y(&self, y: f32) -> (usize, f32) {
        let usable = (self.track_h - self.thumb_h).max(1.0);
        let top_ratio = ((y - self.thumb_h * 0.5 - self.track_y) / usable).clamp(0.0, 1.0);
        let target_viewport_scroll = ((1.0 - top_ratio) * self.max_scroll as f32).round() as usize;
        (target_viewport_scroll.min(self.max_scroll), top_ratio)
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<ScrollbarHit> {
        if !self.contains_point(x, y) {
            return None;
        }
        let on_thumb = y >= self.thumb_y && y <= self.thumb_y + self.thumb_h;
        let (target_viewport_scroll, ratio) = self.target_viewport_scroll_for_y(y);
        Some(ScrollbarHit {
            pane_id: self.pane_id,
            on_thumb,
            target_viewport_scroll,
            ratio,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarHit {
    pub pane_id: PaneId,
    pub on_thumb: bool,
    pub target_viewport_scroll: usize,
    /// Normalized vertical position: 0.0 = top of scrollback, 1.0 = bottom.
    pub ratio: f32,
}

pub fn compute_scrollbar_rect(
    pane_x: f32,
    pane_y: f32,
    pane_w: f32,
    pane_h: f32,
    scale: f32,
    info: &PaneScrollInfo,
) -> Option<ScrollbarRect> {
    if info.visible_rows == 0 || info.total_rows <= info.visible_rows {
        return None;
    }
    if pane_w <= 4.0 || pane_h <= 4.0 {
        return None;
    }
    let s = scale.max(0.5);
    let margin = 2.0 * s;
    let track_w = (4.0 * s).min((pane_w - margin * 2.0).max(2.0));
    let track_x = pane_x + pane_w - track_w - margin;
    let track_y = pane_y + margin;
    let track_h = (pane_h - 2.0 * margin).max(1.0);

    let max_scroll = info.total_rows - info.visible_rows;
    let visible_ratio = (info.visible_rows as f32 / info.total_rows as f32).clamp(0.0, 1.0);
    let min_thumb_h = (20.0 * s).min(track_h);
    let thumb_h = (track_h * visible_ratio).clamp(min_thumb_h, track_h);
    let scroll_frac = (info.viewport_scroll.min(max_scroll) as f32 / max_scroll as f32).clamp(0.0, 1.0);
    let thumb_y = track_y + (track_h - thumb_h) * (1.0 - scroll_frac);

    let hit_w = (12.0 * s).max(track_w + margin).min(pane_w);
    let hit_x = pane_x + pane_w - hit_w;

    Some(ScrollbarRect {
        pane_id: info.pane_id,
        track_x,
        track_y,
        track_w,
        track_h,
        thumb_y,
        thumb_h,
        hit_x,
        hit_w,
        max_scroll,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeOverlayMode {
    Always,
    Never,
    AfterFirst,
}

impl ResizeOverlayMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "always" | "true" => Self::Always,
            "never" | "false" => Self::Never,
            _ => Self::AfterFirst,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeOverlayPosition {
    Center,
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl ResizeOverlayPosition {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "top-left" => Self::TopLeft,
            "top-center" => Self::TopCenter,
            "top-right" => Self::TopRight,
            "bottom-left" => Self::BottomLeft,
            "bottom-center" => Self::BottomCenter,
            "bottom-right" => Self::BottomRight,
            _ => Self::Center,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn place_rect(
        self,
        area_x: f32,
        area_y: f32,
        area_w: f32,
        area_h: f32,
        pill_w: f32,
        pill_h: f32,
        margin: f32,
    ) -> (f32, f32) {
        let x = match self {
            Self::TopLeft | Self::BottomLeft => area_x + margin,
            Self::TopCenter | Self::Center | Self::BottomCenter => {
                area_x + (area_w - pill_w) * 0.5
            }
            Self::TopRight | Self::BottomRight => area_x + area_w - pill_w - margin,
        };
        let y = match self {
            Self::TopLeft | Self::TopCenter | Self::TopRight => area_y + margin,
            Self::Center => area_y + (area_h - pill_h) * 0.5,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight => {
                area_y + area_h - pill_h - margin
            }
        };
        (x, y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResizeOverlayState {
    pub cols: u16,
    pub rows: u16,
    pub remaining_secs: f32,
    pub total_secs: f32,
}

impl ResizeOverlayState {
    pub fn alpha(&self) -> f32 {
        if self.total_secs <= 0.0 {
            return 0.0;
        }
        let fade_window = (self.total_secs * 0.3).clamp(0.05, 0.25);
        if self.remaining_secs >= fade_window {
            1.0
        } else {
            (self.remaining_secs / fade_window).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressState {
    Normal(u8),
    Error(u8),
    Indeterminate,
    Paused(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmDialogAction {
    CloseSurface,
    PasteUnsafe,
    RestoreSession,
    Custom(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmDialogHit {
    Confirm,
    Cancel,
    Outside,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmDialog {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub cancel_label: String,
    pub action: ConfirmDialogAction,
    pub selected_confirm: bool,
}

impl ConfirmDialog {
    pub fn new(
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        cancel_label: impl Into<String>,
        action: ConfirmDialogAction,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            cancel_label: cancel_label.into(),
            action,
            selected_confirm: true,
        }
    }

    pub fn close_surface() -> Self {
        Self::new(
            "Close Terminal?",
            "A process is still running in this terminal.",
            "Close",
            "Cancel",
            ConfirmDialogAction::CloseSurface,
        )
    }

    pub fn paste_protection(preview: &str) -> Self {
        let sanitized: String = preview
            .chars()
            .take(120)
            .map(|ch| match ch {
                '\r' => '↵',
                '\n' => '↵',
                '\t' => '→',
                c if c.is_control() => '·',
                c => c,
            })
            .collect();
        let message = if sanitized.is_empty() {
            "Clipboard contains potentially unsafe control characters.".into()
        } else {
            format!("Clipboard contains newlines or control characters: {sanitized}")
        };
        Self::new(
            "Confirm Paste",
            message,
            "Paste",
            "Cancel",
            ConfirmDialogAction::PasteUnsafe,
        )
    }

    pub fn restore_session(window_count: usize, tab_count: usize, pane_count: usize) -> Self {
        let w = if window_count == 1 { "window" } else { "windows" };
        let t = if tab_count == 1 { "tab" } else { "tabs" };
        let p = if pane_count == 1 { "pane" } else { "panes" };
        Self::new(
            "Restore Previous Session?",
            format!(
                "Previous session has {window_count} {w}, {tab_count} {t}, and {pane_count} {p}. Restore previous windows, tabs, and split layouts?"
            ),
            "Restore",
            "Start Fresh",
            ConfirmDialogAction::RestoreSession,
        )
    }

    pub fn toggle_selection(&mut self) {
        self.selected_confirm = !self.selected_confirm;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchBarHit {
    ToggleRegex,
    ToggleCaseSensitive,
    Input,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabOverview {
    pub open: bool,
    pub selected: usize,
}

impl TabOverview {
    pub fn open(&mut self, active_tab: usize) {
        self.open = true;
        self.selected = active_tab;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn toggle(&mut self, active_tab: usize, tab_count: usize) {
        self.open = !self.open;
        if self.open {
            self.selected = active_tab.min(tab_count.saturating_sub(1));
        }
    }

    pub fn move_selection(&mut self, delta: isize, tab_count: usize) {
        if tab_count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(tab_count as isize) as usize;
    }

    pub fn accept(&mut self, tab_count: usize) -> Option<usize> {
        if !self.open || tab_count == 0 {
            self.open = false;
            return None;
        }
        let idx = self.selected.min(tab_count - 1);
        self.open = false;
        Some(idx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaddingResult {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// Computes scaled left/right/top/bottom padding, optionally distributing
/// sub-cell remainder pixels symmetrically around the terminal grid.
pub fn compute_balanced_padding(
    avail_w: f32,
    avail_h: f32,
    scale: f32,
    padding: (f32, f32, f32, f32),
    cell_size: Option<(f32, f32)>,
    padding_balance: bool,
) -> PaddingResult {
    let mut left = padding.0.max(0.0) * scale;
    let mut right = padding.1.max(0.0) * scale;
    let mut top = padding.2.max(0.0) * scale;
    let mut bottom = padding.3.max(0.0) * scale;

    if padding_balance
        && let Some((cell_w, cell_h)) = cell_size
        && cell_w > 0.0
        && cell_h > 0.0
    {
        let inner_w = (avail_w - left - right).max(0.0);
        if inner_w >= cell_w {
            let extra_x = inner_w - (inner_w / cell_w).floor() * cell_w;
            left += extra_x * 0.5;
            right += extra_x * 0.5;
        }
        let inner_h = (avail_h - top - bottom).max(0.0);
        if inner_h >= cell_h {
            let extra_y = inner_h - (inner_h / cell_h).floor() * cell_h;
            top += extra_y * 0.5;
            bottom += extra_y * 0.5;
        }
    }

    PaddingResult {
        left,
        right,
        top,
        bottom,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl CachedRect {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedConfirmRects {
    pub card: CachedRect,
    pub confirm_btn: CachedRect,
    pub cancel_btn: CachedRect,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedSearchRects {
    pub bar: CachedRect,
    pub regex_btn: CachedRect,
    pub case_btn: CachedRect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayListHit {
    Item(usize),
    Scrollbar(usize),
    Card,
    Outside,
}

/// Computes the clamped top-row scroll offset so `selected` stays inside `[offset, offset + visible)`.
pub fn clamp_list_scroll(
    total: usize,
    selected: usize,
    scroll_offset: usize,
    visible: usize,
) -> usize {
    if total == 0 || visible == 0 || total <= visible {
        return 0;
    }
    let max_offset = total - visible;
    let mut offset = scroll_offset.min(max_offset);
    let sel = selected.min(total - 1);
    if sel < offset {
        offset = sel;
    } else if sel >= offset + visible {
        offset = sel + 1 - visible;
    }
    offset.min(max_offset)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedOverlayScrollbar {
    pub track_y: f32,
    pub track_h: f32,
    pub thumb_h: f32,
    pub hit_x: f32,
    pub hit_w: f32,
    pub max_offset: usize,
}

impl CachedOverlayScrollbar {
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        x >= self.hit_x
            && x <= self.hit_x + self.hit_w
            && y >= self.track_y
            && y <= self.track_y + self.track_h
    }

    pub fn target_offset(&self, y: f32) -> usize {
        let usable = (self.track_h - self.thumb_h).max(1.0);
        let ratio = ((y - self.thumb_h * 0.5 - self.track_y) / usable).clamp(0.0, 1.0);
        ((ratio * self.max_offset as f32).round() as usize).min(self.max_offset)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CachedOverlayList {
    pub card: CachedRect,
    pub rows: Vec<(usize, CachedRect)>,
    pub scrollbar: Option<CachedOverlayScrollbar>,
    pub visible_rows: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedInspectorRects {
    pub panel: CachedRect,
    pub close_btn: CachedRect,
    pub tabs: [(InspectorTab, CachedRect); 4],
    pub visible_lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabBarHit {
    Tab(usize),
    Close(usize),
    NewTab,
    EmptyStrip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabContextAction {
    NewTabRight,
    RenameTab,
    MoveToNewWindow,
    CloseTab,
    CloseOtherTabs,
    CloseTabsToRight,
}

impl TabContextAction {
    pub const ALL: [TabContextAction; 6] = [
        TabContextAction::NewTabRight,
        TabContextAction::RenameTab,
        TabContextAction::MoveToNewWindow,
        TabContextAction::CloseTab,
        TabContextAction::CloseOtherTabs,
        TabContextAction::CloseTabsToRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TabContextAction::NewTabRight => "New Tab to Right",
            TabContextAction::RenameTab => "Rename Tab…",
            TabContextAction::MoveToNewWindow => "Move Tab to New Window",
            TabContextAction::CloseTab => "Close Tab",
            TabContextAction::CloseOtherTabs => "Close Other Tabs",
            TabContextAction::CloseTabsToRight => "Close Tabs to the Right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabContextMenu {
    pub tab_idx: usize,
    pub x: f32,
    pub y: f32,
    pub hovered: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabContextMenuHit {
    Action {
        tab_idx: usize,
        action: TabContextAction,
    },
    Ignored,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabDragVisual {
    pub tab_idx: usize,
    pub offset_x: f32,
    pub detaching: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedTabContextMenu {
    pub card: CachedRect,
    pub tab_idx: usize,
    pub items: Vec<(TabContextAction, bool, CachedRect)>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CachedGeometry {
    pub tab_strip_rect: Option<CachedRect>,
    pub tab_rects: Vec<CachedRect>,
    pub tab_close_rects: Vec<Option<CachedRect>>,
    pub tab_new_btn_rect: Option<CachedRect>,
    pub tab_context_menu: Option<CachedTabContextMenu>,
    pub sash_hit_rects: Vec<CachedRect>,
    pub scrollbars: Vec<ScrollbarRect>,
    pub confirm_rects: Option<CachedConfirmRects>,
    pub search_rects: Option<CachedSearchRects>,
    pub tab_overview_rects: Vec<CachedRect>,
    pub overlay_list: Option<CachedOverlayList>,
    pub inspector_rects: Option<CachedInspectorRects>,
}
