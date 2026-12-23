pub mod anim;
pub mod inspector;
pub mod layout;
pub mod mobile_bar;
pub mod overlay;
pub mod palette;
pub mod search_bar;
pub mod switcher;

use std::collections::HashMap;
use std::sync::Mutex;

use anim::Spring;
pub use inspector::{InspectorHit, InspectorTab, TerminalInspectorState};
use layout::{PaneId, PaneViewport, WorkspaceLayout};
use mobile_bar::MobileBar;
pub use overlay::{
    ConfirmDialog, ConfirmDialogAction, ConfirmDialogHit, OverlayListHit, PaddingResult,
    PaneScrollInfo, ProgressState, ResizeOverlayMode, ResizeOverlayPosition, ResizeOverlayState,
    ScrollbarHit, ScrollbarRect, SearchBarHit, TabBarHit, TabContextAction, TabContextMenu,
    TabContextMenuHit, TabDragVisual, TabOverview, clamp_list_scroll, compute_balanced_padding,
    compute_scrollbar_rect,
};
use overlay::{
    CachedConfirmRects, CachedGeometry, CachedInspectorRects, CachedOverlayList,
    CachedOverlayScrollbar, CachedRect, CachedSearchRects, CachedTabContextMenu,
};
use palette::CommandPalette;
pub use palette::split_shortcut_symbols;
use phantom_config::themes::{RgbColor, Theme};
use phantom_gpu::{UiRectInstance, UiTextRun};
use search_bar::SearchBar;
use switcher::SessionSwitcher;

#[derive(Clone, Copy, Debug, Default)]
pub struct SafeInsets {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

pub struct UiDrawList {
    pub rects: Vec<UiRectInstance>,
    pub text_runs: Vec<UiTextRun>,
    pub pane_viewports: Vec<PaneViewport>,
    pub mobile_bar_y: f32,
}

pub struct UiState {
    pub layout: WorkspaceLayout,
    pub palette: CommandPalette,
    pub search_bar: SearchBar,
    pub switcher: SessionSwitcher,
    pub mobile_bar: MobileBar,
    pub safe_insets: SafeInsets,
    pub scroll_springs: HashMap<PaneId, Spring>,
    pub status_toast: Option<String>,
    pub status_toast_remaining_secs: f32,
    status_toast_timed: bool,
    pub inspector_open: bool,
    pub inspector_lines: Vec<String>,
    pub inspector: TerminalInspectorState,
    pub show_tab_bar: String,
    pub split_divider_color: Option<RgbColor>,
    pub unfocused_split_opacity: f32,
    pub unfocused_split_fill: Option<RgbColor>,
    pub scrollbar_mode: String,
    pub pane_scrolls: HashMap<PaneId, PaneScrollInfo>,
    pub resize_overlay_mode: ResizeOverlayMode,
    pub resize_overlay_position: ResizeOverlayPosition,
    pub resize_overlay_duration_secs: f32,
    pub resize_overlay: Option<ResizeOverlayState>,
    resize_overlay_seen_first: bool,
    pub progress_style: bool,
    pub progress: Option<ProgressState>,
    pub progress_phase: f32,
    pub link_previews: bool,
    pub hovered_url: Option<String>,
    pub confirm_dialog: Option<ConfirmDialog>,
    pub tab_overview: TabOverview,
    pub hovered_tab: Option<usize>,
    pub hovered_tab_close: Option<usize>,
    pub hovered_new_tab: bool,
    pub tab_drag: Option<TabDragVisual>,
    pub tab_context_menu: Option<TabContextMenu>,
    pub padding_balance: bool,
    pub cell_size: Option<(f32, f32)>,
    pub asymmetric_padding: Option<(f32, f32, f32, f32)>,
    cached_geometry: Mutex<CachedGeometry>,
}

impl Default for UiState {
    fn default() -> Self {
        Self::new(cfg!(any(target_os = "ios", target_os = "android")))
    }
}

impl UiState {
    pub fn new(is_mobile: bool) -> Self {
        let mobile_bar = MobileBar {
            visible: is_mobile,
            ..Default::default()
        };
        Self {
            layout: WorkspaceLayout::new(),
            palette: CommandPalette::default(),
            search_bar: SearchBar::default(),
            switcher: SessionSwitcher::default(),
            mobile_bar,
            safe_insets: SafeInsets::default(),
            scroll_springs: HashMap::new(),
            status_toast: None,
            status_toast_remaining_secs: 0.0,
            status_toast_timed: false,
            inspector_open: false,
            inspector_lines: Vec::new(),
            inspector: TerminalInspectorState::default(),
            show_tab_bar: "auto".into(),
            split_divider_color: None,
            unfocused_split_opacity: 0.7,
            unfocused_split_fill: None,
            scrollbar_mode: "system".into(),
            pane_scrolls: HashMap::new(),
            resize_overlay_mode: ResizeOverlayMode::AfterFirst,
            resize_overlay_position: ResizeOverlayPosition::Center,
            resize_overlay_duration_secs: 0.75,
            resize_overlay: None,
            resize_overlay_seen_first: false,
            progress_style: true,
            progress: None,
            progress_phase: 0.0,
            link_previews: true,
            hovered_url: None,
            confirm_dialog: None,
            tab_overview: TabOverview::default(),
            hovered_tab: None,
            hovered_tab_close: None,
            hovered_new_tab: false,
            tab_drag: None,
            tab_context_menu: None,
            padding_balance: false,
            cell_size: None,
            asymmetric_padding: None,
            cached_geometry: Mutex::new(CachedGeometry::default()),
        }
    }

    pub fn set_scrollbar_mode(&mut self, mode: impl Into<String>) {
        self.scrollbar_mode = mode.into();
    }

    pub fn set_pane_scroll(&mut self, info: PaneScrollInfo) {
        self.pane_scrolls.insert(info.pane_id, info);
    }

    pub fn set_pane_scrolls(&mut self, infos: impl IntoIterator<Item = PaneScrollInfo>) {
        self.pane_scrolls.clear();
        for info in infos {
            self.pane_scrolls.insert(info.pane_id, info);
        }
    }

    pub fn notify_resize(&mut self, cols: u16, rows: u16) {
        match self.resize_overlay_mode {
            ResizeOverlayMode::Never => {}
            ResizeOverlayMode::AfterFirst if !self.resize_overlay_seen_first => {
                self.resize_overlay_seen_first = true;
            }
            ResizeOverlayMode::Always | ResizeOverlayMode::AfterFirst => {
                self.resize_overlay_seen_first = true;
                let total = self.resize_overlay_duration_secs.max(0.05);
                self.resize_overlay = Some(ResizeOverlayState {
                    cols,
                    rows,
                    remaining_secs: total,
                    total_secs: total,
                });
            }
        }
    }

    pub fn show_toast(&mut self, message: impl Into<String>, duration_secs: f32) {
        self.status_toast = Some(message.into());
        self.status_toast_remaining_secs = duration_secs.max(0.05);
        self.status_toast_timed = true;
    }

    pub fn show_confirm_dialog(&mut self, dialog: ConfirmDialog) {
        self.confirm_dialog = Some(dialog);
    }

    pub fn confirm_dialog_enter(&mut self) -> Option<(ConfirmDialogHit, ConfirmDialogAction)> {
        let dialog = self.confirm_dialog.take()?;
        let hit = if dialog.selected_confirm {
            ConfirmDialogHit::Confirm
        } else {
            ConfirmDialogHit::Cancel
        };
        Some((hit, dialog.action))
    }

    pub fn confirm_dialog_escape(&mut self) -> Option<ConfirmDialogAction> {
        self.confirm_dialog.take().map(|d| d.action)
    }

    pub fn toggle_tab_overview(&mut self) {
        self.tab_overview
            .toggle(self.layout.active_tab, self.layout.tabs.len());
    }

    pub fn tab_overview_move(&mut self, delta: isize) {
        self.tab_overview
            .move_selection(delta, self.layout.tabs.len());
    }

    pub fn tab_overview_accept(&mut self) -> Option<usize> {
        let idx = self.tab_overview.accept(self.layout.tabs.len())?;
        self.layout.select_tab(idx);
        Some(idx)
    }

    pub fn step_animations(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.max(0.0);
        let mut active = false;
        for spring in self.scroll_springs.values_mut() {
            if spring.step(dt_secs) {
                active = true;
            }
        }

        if let Some(ro) = &mut self.resize_overlay {
            ro.remaining_secs -= dt;
            if ro.remaining_secs <= 0.0 {
                self.resize_overlay = None;
            } else {
                active = true;
            }
        }

        if self.status_toast_timed {
            if self.status_toast.is_some() {
                self.status_toast_remaining_secs -= dt;
                if self.status_toast_remaining_secs <= 0.0 {
                    self.status_toast = None;
                    self.status_toast_remaining_secs = 0.0;
                    self.status_toast_timed = false;
                } else {
                    active = true;
                }
            } else {
                self.status_toast_timed = false;
                self.status_toast_remaining_secs = 0.0;
            }
        }

        if self.progress_style && matches!(self.progress, Some(ProgressState::Indeterminate)) {
            self.progress_phase = (self.progress_phase + dt * 0.9).rem_euclid(1.0);
            active = true;
        }

        active
    }

    pub fn scroll_offset_for(&self, pane: PaneId) -> f32 {
        self.scroll_springs
            .get(&pane)
            .map(|s| s.value)
            .unwrap_or(0.0)
    }

    pub fn snap_scroll_spring(&mut self, pane: PaneId) -> bool {
        if let Some(sp) = self.scroll_springs.get_mut(&pane) {
            let moved = sp.value != 0.0 || sp.velocity != 0.0 || sp.target != 0.0;
            sp.snap(0.0);
            moved
        } else {
            false
        }
    }

    pub fn hit_test_tab(&self, x: f32, y: f32) -> Option<usize> {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .tab_rects
            .iter()
            .position(|rect| rect.contains(x, y))
    }

    pub fn hit_test_tab_bar(&self, x: f32, y: f32) -> Option<TabBarHit> {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        for (idx, rect_opt) in cache.tab_close_rects.iter().enumerate() {
            if let Some(rect) = rect_opt
                && rect.contains(x, y)
            {
                return Some(TabBarHit::Close(idx));
            }
        }
        if let Some(idx) = cache.tab_rects.iter().position(|r| r.contains(x, y)) {
            return Some(TabBarHit::Tab(idx));
        }
        if let Some(new_btn) = cache.tab_new_btn_rect
            && new_btn.contains(x, y)
        {
            return Some(TabBarHit::NewTab);
        }
        if let Some(strip) = cache.tab_strip_rect
            && strip.contains(x, y)
        {
            return Some(TabBarHit::EmptyStrip);
        }
        None
    }

    pub fn tab_rect(&self, idx: usize) -> Option<(f32, f32, f32, f32)> {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache.tab_rects.get(idx).map(|r| (r.x, r.y, r.w, r.h))
    }

    pub fn tab_strip_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache.tab_strip_rect.map(|r| (r.x, r.y, r.w, r.h))
    }

    pub fn tab_drop_index(&self, x: f32) -> Option<usize> {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        if cache.tab_rects.is_empty() {
            return None;
        }
        for (idx, r) in cache.tab_rects.iter().enumerate() {
            if x < r.x + r.w * 0.5 {
                return Some(idx);
            }
        }
        Some(cache.tab_rects.len() - 1)
    }

    pub fn open_tab_context_menu(&mut self, tab_idx: usize, x: f32, y: f32) {
        if tab_idx < self.layout.tabs.len() {
            self.tab_context_menu = Some(TabContextMenu {
                tab_idx,
                x,
                y,
                hovered: None,
            });
        }
    }

    pub fn close_tab_context_menu(&mut self) {
        self.tab_context_menu = None;
    }

    pub fn hit_test_tab_context_menu(&self, x: f32, y: f32) -> Option<TabContextMenuHit> {
        self.tab_context_menu.as_ref()?;
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        let menu = cache.tab_context_menu.as_ref()?;
        if !menu.card.contains(x, y) {
            return Some(TabContextMenuHit::Outside);
        }
        for &(action, enabled, rect) in &menu.items {
            if rect.contains(x, y) {
                return Some(if enabled {
                    TabContextMenuHit::Action {
                        tab_idx: menu.tab_idx,
                        action,
                    }
                } else {
                    TabContextMenuHit::Ignored
                });
            }
        }
        Some(TabContextMenuHit::Ignored)
    }

    pub fn hover_tab_context_menu(&mut self, x: f32, y: f32) -> bool {
        let next = {
            let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
            cache.tab_context_menu.as_ref().and_then(|menu| {
                menu.items
                    .iter()
                    .position(|&(_, enabled, rect)| enabled && rect.contains(x, y))
            })
        };
        if let Some(menu) = &mut self.tab_context_menu
            && menu.hovered != next
        {
            menu.hovered = next;
            return true;
        }
        false
    }

    pub fn move_tab_context_menu_selection(&mut self, delta: isize) -> bool {
        let enabled_indices: Vec<usize> = {
            let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .tab_context_menu
                .as_ref()
                .map(|m| {
                    m.items
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &(_, en, _))| en.then_some(i))
                        .collect()
                })
                .unwrap_or_default()
        };
        if enabled_indices.is_empty() {
            return false;
        }
        let Some(menu) = &mut self.tab_context_menu else {
            return false;
        };
        let next = match menu
            .hovered
            .and_then(|h| enabled_indices.iter().position(|&idx| idx == h))
        {
            Some(pos) => {
                let n = (pos as isize + delta).rem_euclid(enabled_indices.len() as isize) as usize;
                enabled_indices[n]
            }
            None if delta < 0 => *enabled_indices.last().unwrap(),
            None => enabled_indices[0],
        };
        if menu.hovered != Some(next) {
            menu.hovered = Some(next);
            true
        } else {
            false
        }
    }

    pub fn activate_tab_context_menu_selection(&mut self) -> Option<(usize, TabContextAction)> {
        let menu = self.tab_context_menu?;
        let hovered = menu.hovered?;
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        let cached = cache.tab_context_menu.as_ref()?;
        let &(action, enabled, _) = cached.items.get(hovered)?;
        if enabled {
            let tab_idx = cached.tab_idx;
            drop(cache);
            self.tab_context_menu = None;
            Some((tab_idx, action))
        } else {
            None
        }
    }

    pub fn hit_test_sash(&self, x: f32, y: f32) -> Option<usize> {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .sash_hit_rects
            .iter()
            .position(|rect| rect.contains(x, y))
    }

    pub fn hit_test_scrollbar(&self, x: f32, y: f32) -> Option<ScrollbarHit> {
        if self.scrollbar_mode.eq_ignore_ascii_case("never") {
            return None;
        }
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache.scrollbars.iter().find_map(|sb| sb.hit_test(x, y))
    }

    pub fn scrollbar_target_for(&self, pane_id: PaneId, y: f32) -> Option<usize> {
        if self.scrollbar_mode.eq_ignore_ascii_case("never") {
            return None;
        }
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .scrollbars
            .iter()
            .find(|sb| sb.pane_id == pane_id)
            .map(|sb| sb.target_viewport_scroll_for_y(y).0)
    }

    pub fn hit_test_scrollbar_in(
        &self,
        x: f32,
        y: f32,
        viewports: &[PaneViewport],
        scale: f32,
    ) -> Option<ScrollbarHit> {
        if self.scrollbar_mode.eq_ignore_ascii_case("never") {
            return None;
        }
        for vp in viewports {
            if let Some(info) = self.pane_scrolls.get(&vp.pane_id)
                && let Some(sb) = compute_scrollbar_rect(vp.x, vp.y, vp.w, vp.h, scale, info)
                && let Some(hit) = sb.hit_test(x, y)
            {
                return Some(hit);
            }
        }
        None
    }

    pub fn hit_test_confirm_dialog(&self, x: f32, y: f32) -> Option<ConfirmDialogHit> {
        self.confirm_dialog.as_ref()?;
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        let rects = cache.confirm_rects?;
        if rects.confirm_btn.contains(x, y) {
            Some(ConfirmDialogHit::Confirm)
        } else if rects.cancel_btn.contains(x, y) {
            Some(ConfirmDialogHit::Cancel)
        } else {
            let _ = rects.card;
            Some(ConfirmDialogHit::Outside)
        }
    }

    pub fn hit_test_search_bar(&self, x: f32, y: f32) -> Option<SearchBarHit> {
        if !self.search_bar.open {
            return None;
        }
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        let rects = cache.search_rects?;
        if rects.regex_btn.contains(x, y) {
            Some(SearchBarHit::ToggleRegex)
        } else if rects.case_btn.contains(x, y) {
            Some(SearchBarHit::ToggleCaseSensitive)
        } else if rects.bar.contains(x, y) {
            Some(SearchBarHit::Input)
        } else {
            None
        }
    }

    pub fn hit_test_tab_overview(&self, x: f32, y: f32) -> Option<usize> {
        if !self.tab_overview.open {
            return None;
        }
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .tab_overview_rects
            .iter()
            .position(|rect| rect.contains(x, y))
    }

    pub fn overlay_visible_rows(&self) -> usize {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .overlay_list
            .as_ref()
            .map(|l| l.visible_rows)
            .unwrap_or(8)
            .max(1)
    }

    pub fn hit_test_overlay_list(&self, x: f32, y: f32) -> Option<OverlayListHit> {
        if !self.palette.open && !self.switcher.open {
            return None;
        }
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        let list = cache.overlay_list.as_ref()?;
        if let Some(sb) = &list.scrollbar
            && sb.contains_point(x, y)
        {
            return Some(OverlayListHit::Scrollbar(sb.target_offset(y)));
        }
        if let Some((idx, _)) = list.rows.iter().find(|(_, rect)| rect.contains(x, y)) {
            return Some(OverlayListHit::Item(*idx));
        }
        if list.card.contains(x, y) {
            Some(OverlayListHit::Card)
        } else {
            Some(OverlayListHit::Outside)
        }
    }

    pub fn overlay_scrollbar_target(&self, y: f32) -> Option<usize> {
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        let sb = cache.overlay_list.as_ref()?.scrollbar.as_ref()?;
        Some(sb.target_offset(y))
    }

    pub fn hit_test_inspector(&self, x: f32, y: f32) -> Option<InspectorHit> {
        if !self.inspector.open {
            return None;
        }
        let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
        let rects = cache.inspector_rects.as_ref()?;
        if rects.close_btn.contains(x, y) {
            return Some(InspectorHit::Close);
        }
        for (tab, rect) in &rects.tabs {
            if rect.contains(x, y) {
                return Some(InspectorHit::Tab(*tab));
            }
        }
        if rects.panel.contains(x, y) {
            Some(InspectorHit::Panel)
        } else {
            Some(InspectorHit::Outside)
        }
    }

    pub fn inspector_scroll(&mut self, delta: isize) {
        let visible = {
            let cache = self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .inspector_rects
                .as_ref()
                .map(|r| r.visible_lines)
                .unwrap_or(16)
                .max(1)
        };
        self.inspector.scroll_by(delta, visible);
    }

    pub fn build_draw_list(
        &self,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
        theme: &Theme,
        padding_x: f32,
        padding_y: f32,
    ) -> UiDrawList {
        let padding = self
            .asymmetric_padding
            .unwrap_or((padding_x, padding_x, padding_y, padding_y));
        self.build_draw_list_ex(
            viewport_w,
            viewport_h,
            scale,
            theme,
            padding,
            self.cell_size,
            self.padding_balance,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_draw_list_ex(
        &self,
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
        theme: &Theme,
        padding: (f32, f32, f32, f32),
        cell_size: Option<(f32, f32)>,
        padding_balance: bool,
    ) -> UiDrawList {
        let mut rects = Vec::with_capacity(96);
        let mut text_runs = Vec::with_capacity(96);
        let mut cache = CachedGeometry::default();

        let top_inset = self.safe_insets.top;
        let bottom_inset = self.safe_insets.bottom;
        let left_inset = self.safe_insets.left;
        let right_inset = self.safe_insets.right;

        let show_tabs = match self.show_tab_bar.as_str() {
            "never" => false,
            "always" => true,
            _ => self.layout.tabs.len() > 1 || self.mobile_bar.visible,
        };
        let tab_h = if show_tabs { 32.0 * scale } else { 0.0 };
        let mobile_h = self.mobile_bar.height_px(scale);

        let avail_w = (viewport_w - left_inset - right_inset).max(1.0);
        let avail_h = (viewport_h - top_inset - bottom_inset - tab_h - mobile_h).max(1.0);
        let pad = compute_balanced_padding(
            avail_w,
            avail_h,
            scale,
            padding,
            cell_size,
            padding_balance,
        );

        let content_x = left_inset + pad.left;
        let content_y = top_inset + tab_h + pad.top;
        let content_w = (avail_w - pad.left - pad.right).max(1.0);
        let content_h = (avail_h - pad.top - pad.bottom).max(1.0);

        let (pane_viewports, sashes) = self.layout.compute_active_layout(
            content_x,
            content_y,
            content_w,
            content_h,
            2.0 * scale,
        );

        // Split dividers, unfocused pane dim veil, & focused pane highlight hairline
        let divider_rgba = self
            .split_divider_color
            .unwrap_or(theme.ui_border)
            .to_rgba_u32(255);
        let grab_pad = (4.0 * scale).max(3.0);
        for sash in sashes {
            let sw = sash.w.max(1.0);
            let sh = sash.h.max(1.0);
            rects.push(UiRectInstance {
                rect: [sash.x, sash.y, sw, sh],
                fill_rgba: divider_rgba,
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
            let hit_rect = match sash.axis {
                layout::SplitAxis::Horizontal => CachedRect {
                    x: sash.x - grab_pad,
                    y: sash.y,
                    w: sw + grab_pad * 2.0,
                    h: sh,
                },
                layout::SplitAxis::Vertical => CachedRect {
                    x: sash.x,
                    y: sash.y - grab_pad,
                    w: sw,
                    h: sh + grab_pad * 2.0,
                },
            };
            cache.sash_hit_rects.push(hit_rect);
        }

        if pane_viewports.len() > 1 {
            let dim_opacity = self.unfocused_split_opacity.clamp(0.15, 1.0);
            let veil_alpha = ((1.0 - dim_opacity) * 255.0).round() as u8;
            let veil_color = self.unfocused_split_fill.unwrap_or(theme.background);
            for p in &pane_viewports {
                if !p.focused && veil_alpha > 0 {
                    rects.push(UiRectInstance {
                        rect: [p.x, p.y, p.w, p.h],
                        fill_rgba: veil_color.to_rgba_u32(veil_alpha),
                        border_rgba: 0,
                        radius_px: 0.0,
                        border_width: 0.0,
                    });
                }
                if p.focused {
                    rects.push(UiRectInstance {
                        rect: [p.x, p.y, p.w, p.h],
                        fill_rgba: 0,
                        border_rgba: theme.accent.to_rgba_u32(180),
                        radius_px: 4.0 * scale,
                        border_width: 1.5 * scale,
                    });
                }
            }
        }

        // Per-pane proportional right-edge scrollbars
        if !self.scrollbar_mode.eq_ignore_ascii_case("never") {
            for vp in &pane_viewports {
                if let Some(info) = self.pane_scrolls.get(&vp.pane_id)
                    && let Some(sb) =
                        compute_scrollbar_rect(vp.x, vp.y, vp.w, vp.h, scale, info)
                {
                    rects.push(UiRectInstance {
                        rect: [sb.track_x, sb.track_y, sb.track_w, sb.track_h],
                        fill_rgba: theme.ui_surface.to_rgba_u32(12),
                        border_rgba: 0,
                        radius_px: sb.track_w * 0.5,
                        border_width: 0.0,
                    });
                    rects.push(UiRectInstance {
                        rect: [sb.track_x, sb.thumb_y, sb.track_w, sb.thumb_h],
                        fill_rgba: if vp.focused {
                            theme.foreground.to_rgba_u32(90)
                        } else {
                            theme.foreground.to_rgba_u32(55)
                        },
                        border_rgba: 0,
                        radius_px: sb.track_w * 0.5,
                        border_width: 0.0,
                    });
                    cache.scrollbars.push(sb);
                }
            }
        }

        // Chrome-style top tab strip (attached active tab, dividers, hover pills, × and + buttons)
        if tab_h > 0.0 {
            let strip_x = left_inset;
            let strip_w = viewport_w - left_inset - right_inset;
            rects.push(UiRectInstance {
                rect: [strip_x, top_inset, strip_w, tab_h],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
            // Bottom hairline separating strip from content (active tab skirt draws over it).
            rects.push(UiRectInstance {
                rect: [strip_x, top_inset + tab_h - 1.0, strip_w, 1.0],
                fill_rgba: theme.ui_border.to_rgba_u32(180),
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
            cache.tab_strip_rect = Some(CachedRect {
                x: strip_x,
                y: top_inset,
                w: strip_w,
                h: tab_h,
            });

            let tab_count = self.layout.tabs.len();
            let count = tab_count.max(1) as f32;
            let gap = 2.0 * scale;
            let new_btn_sz = 24.0 * scale;
            let usable = (strip_w - 12.0 * scale - new_btn_sz - 8.0 * scale - gap * (count - 1.0))
                .max(24.0 * scale);
            let tw = (usable / count).min(200.0 * scale).max(48.0 * scale);
            let dragged_idx = self.tab_drag.map(|d| d.tab_idx).filter(|&i| i < tab_count);
            let mut order: Vec<usize> = (0..tab_count).filter(|&i| Some(i) != dragged_idx).collect();
            if let Some(di) = dragged_idx {
                order.push(di);
            }

            cache.tab_rects = vec![
                CachedRect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                };
                tab_count
            ];
            cache.tab_close_rects = vec![None; tab_count];

            for idx in 0..tab_count {
                let tx = strip_x + 6.0 * scale + (idx as f32) * (tw + gap);
                let active = idx == self.layout.active_tab;
                let ty = top_inset + 4.0 * scale;
                let th = if active {
                    tab_h - 4.0 * scale
                } else {
                    tab_h - 8.0 * scale
                };
                cache.tab_rects[idx] = CachedRect {
                    x: tx,
                    y: ty,
                    w: tw,
                    h: th,
                };
                let hovered = self.hovered_tab == Some(idx);
                let show_close = active || hovered || tw >= 90.0 * scale;
                if show_close && tw >= 44.0 * scale {
                    let close_sz = 16.0 * scale;
                    let cx = tx + tw - close_sz - 6.0 * scale;
                    let cy = top_inset + 4.0 * scale + (tab_h - 8.0 * scale - close_sz) * 0.5;
                    cache.tab_close_rects[idx] = Some(CachedRect {
                        x: cx,
                        y: cy,
                        w: close_sz,
                        h: close_sz,
                    });
                }
            }

            for idx in order {
                let tab = &self.layout.tabs[idx];
                let active = idx == self.layout.active_tab;
                let hovered = self.hovered_tab == Some(idx);
                let drag = self.tab_drag.filter(|d| d.tab_idx == idx);
                let base_rect = cache.tab_rects[idx];
                let draw_x = if let Some(d) = drag {
                    (base_rect.x + d.offset_x)
                        .clamp(strip_x, (strip_x + strip_w - tw).max(strip_x))
                } else {
                    base_rect.x
                };
                let ty = base_rect.y;
                let th = base_rect.h;
                let detaching = drag.is_some_and(|d| d.detaching);

                if active {
                    rects.push(UiRectInstance {
                        rect: [draw_x, ty, tw, th],
                        fill_rgba: theme.background.to_rgba_u32(255),
                        border_rgba: if detaching {
                            theme.accent.to_rgba_u32(240)
                        } else {
                            theme.ui_border.to_rgba_u32(180)
                        },
                        radius_px: 7.0 * scale,
                        border_width: if detaching { 1.5 } else { 1.0 },
                    });
                    if !detaching {
                        // Flat bottom skirt merges the active tab cleanly into the viewport.
                        let skirt_h = (7.0 * scale).min(th);
                        rects.push(UiRectInstance {
                            rect: [draw_x, top_inset + tab_h - skirt_h, tw, skirt_h],
                            fill_rgba: theme.background.to_rgba_u32(255),
                            border_rgba: 0,
                            radius_px: 0.0,
                            border_width: 0.0,
                        });
                    }
                    // Subtle top accent bar matching the active theme.
                    rects.push(UiRectInstance {
                        rect: [
                            draw_x + 8.0 * scale,
                            ty,
                            (tw - 16.0 * scale).max(4.0),
                            (2.0 * scale).max(1.5),
                        ],
                        fill_rgba: theme.accent.to_rgba_u32(235),
                        border_rgba: 0,
                        radius_px: 1.0 * scale,
                        border_width: 0.0,
                    });
                } else {
                    if hovered || drag.is_some() {
                        rects.push(UiRectInstance {
                            rect: [draw_x, ty, tw, th],
                            fill_rgba: theme.foreground.to_rgba_u32(if drag.is_some() {
                                36
                            } else {
                                22
                            }),
                            border_rgba: if detaching {
                                theme.accent.to_rgba_u32(220)
                            } else {
                                0
                            },
                            radius_px: 7.0 * scale,
                            border_width: if detaching { 1.5 } else { 0.0 },
                        });
                    }
                    let next_active_or_hovered = idx + 1 < tab_count
                        && (idx + 1 == self.layout.active_tab
                            || self.hovered_tab == Some(idx + 1)
                            || dragged_idx == Some(idx + 1));
                    if idx + 1 < tab_count && !hovered && drag.is_none() && !next_active_or_hovered {
                        let sep_h = (tab_h - 14.0 * scale).max(8.0);
                        rects.push(UiRectInstance {
                            rect: [
                                draw_x + tw + gap * 0.5,
                                top_inset + (tab_h - sep_h) * 0.5,
                                1.0,
                                sep_h,
                            ],
                            fill_rgba: theme.ui_border.to_rgba_u32(120),
                            border_rgba: 0,
                            radius_px: 0.0,
                            border_width: 0.0,
                        });
                    }
                }

                let mut close_reserve = 0.0;
                if let Some(cr) = cache.tab_close_rects[idx] {
                    let close_x = cr.x + (draw_x - base_rect.x);
                    close_reserve = cr.w + 6.0 * scale;
                    if self.hovered_tab_close == Some(idx) {
                        rects.push(UiRectInstance {
                            rect: [close_x, cr.y, cr.w, cr.h],
                            fill_rgba: theme.foreground.to_rgba_u32(38),
                            border_rgba: 0,
                            radius_px: cr.w * 0.5,
                            border_width: 0.0,
                        });
                    }
                    text_runs.push(UiTextRun {
                        x: close_x + 4.0 * scale,
                        y: cr.y + 1.0 * scale,
                        text: "×".into(),
                        px_size: 12.0 * scale,
                        rgba: if self.hovered_tab_close == Some(idx) || active {
                            theme.foreground.to_rgba_u32(235)
                        } else {
                            RgbColor::new(150, 155, 175).to_rgba_u32(210)
                        },
                    });
                }

                let tab_max_chars = ((tw - 14.0 * scale - close_reserve) / (7.5 * scale.max(0.5)))
                    .floor()
                    .max(3.0) as usize;
                text_runs.push(UiTextRun {
                    x: draw_x + 10.0 * scale,
                    y: top_inset + 9.0 * scale,
                    text: truncate_chars(&format!("{}: {}", idx + 1, tab.title), tab_max_chars),
                    px_size: 12.0 * scale,
                    rgba: if active {
                        theme.foreground.to_rgba_u32(255)
                    } else if hovered {
                        theme.foreground.to_rgba_u32(220)
                    } else {
                        RgbColor::new(150, 155, 175).to_rgba_u32(230)
                    },
                });
            }

            // '+' new-tab button immediately after the last tab.
            let new_x = (strip_x + 6.0 * scale + count * (tw + gap) + 4.0 * scale)
                .min(strip_x + strip_w - new_btn_sz - 4.0 * scale);
            let new_y = top_inset + (tab_h - new_btn_sz) * 0.5;
            if self.hovered_new_tab {
                rects.push(UiRectInstance {
                    rect: [new_x, new_y, new_btn_sz, new_btn_sz],
                    fill_rgba: theme.foreground.to_rgba_u32(28),
                    border_rgba: 0,
                    radius_px: new_btn_sz * 0.5,
                    border_width: 0.0,
                });
            }
            text_runs.push(UiTextRun {
                x: new_x + 7.5 * scale,
                y: new_y + 4.0 * scale,
                text: "+".into(),
                px_size: 14.5 * scale,
                rgba: if self.hovered_new_tab {
                    theme.foreground.to_rgba_u32(250)
                } else {
                    RgbColor::new(160, 168, 188).to_rgba_u32(230)
                },
            });
            cache.tab_new_btn_rect = Some(CachedRect {
                x: new_x,
                y: new_y,
                w: new_btn_sz,
                h: new_btn_sz,
            });
        }

        // Thin top progress bar (Ghostty progress-style / OSC 9;4)
        if self.progress_style
            && let Some(progress) = self.progress
        {
            let bar_x = left_inset;
            let bar_y = top_inset + tab_h;
            let bar_w = avail_w;
            let bar_h = (3.0 * scale).max(2.0);
            rects.push(UiRectInstance {
                rect: [bar_x, bar_y, bar_w, bar_h],
                fill_rgba: theme.ui_border.to_rgba_u32(70),
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
            match progress {
                ProgressState::Normal(pct) => {
                    let frac = pct.min(100) as f32 / 100.0;
                    if frac > 0.0 {
                        rects.push(UiRectInstance {
                            rect: [bar_x, bar_y, bar_w * frac, bar_h],
                            fill_rgba: theme.accent.to_rgba_u32(245),
                            border_rgba: 0,
                            radius_px: 0.0,
                            border_width: 0.0,
                        });
                    }
                }
                ProgressState::Error(pct) => {
                    let frac = if pct == 0 {
                        1.0
                    } else {
                        pct.min(100) as f32 / 100.0
                    };
                    rects.push(UiRectInstance {
                        rect: [bar_x, bar_y, bar_w * frac, bar_h],
                        fill_rgba: RgbColor::new(235, 87, 87).to_rgba_u32(245),
                        border_rgba: 0,
                        radius_px: 0.0,
                        border_width: 0.0,
                    });
                }
                ProgressState::Paused(pct) => {
                    let frac = pct.min(100) as f32 / 100.0;
                    if frac > 0.0 {
                        rects.push(UiRectInstance {
                            rect: [bar_x, bar_y, bar_w * frac, bar_h],
                            fill_rgba: RgbColor::new(235, 185, 65).to_rgba_u32(245),
                            border_rgba: 0,
                            radius_px: 0.0,
                            border_width: 0.0,
                        });
                    }
                }
                ProgressState::Indeterminate => {
                    let seg_w = (bar_w * 0.28).max(24.0 * scale).min(bar_w);
                    let travel = (bar_w - seg_w).max(0.0);
                    let phase = self.progress_phase.clamp(0.0, 1.0);
                    let t = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
                    rects.push(UiRectInstance {
                        rect: [bar_x + travel * t, bar_y, seg_w, bar_h],
                        fill_rgba: theme.accent.to_rgba_u32(245),
                        border_rgba: 0,
                        radius_px: 0.0,
                        border_width: 0.0,
                    });
                }
            }
        }

        // Floating Search Bar (top right) with clickable [.*] and [Aa] toggles
        if self.search_bar.open {
            let bw = (380.0 * scale).min(viewport_w * 0.85);
            let bh = 38.0 * scale;
            let bx = viewport_w - right_inset - bw - 14.0 * scale;
            let by = content_y + 8.0 * scale;
            rects.push(UiRectInstance {
                rect: [bx, by, bw, bh],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.accent.to_rgba_u32(235),
                radius_px: 8.0 * scale,
                border_width: 1.5,
            });

            let regex_btn = CachedRect {
                x: bx + 8.0 * scale,
                y: by + 6.0 * scale,
                w: 34.0 * scale,
                h: bh - 12.0 * scale,
            };
            let case_btn = CachedRect {
                x: bx + 46.0 * scale,
                y: by + 6.0 * scale,
                w: 32.0 * scale,
                h: bh - 12.0 * scale,
            };
            let case_sensitive = !self.search_bar.case_insensitive;

            rects.push(UiRectInstance {
                rect: [regex_btn.x, regex_btn.y, regex_btn.w, regex_btn.h],
                fill_rgba: if self.search_bar.use_regex {
                    theme.accent.to_rgba_u32(215)
                } else {
                    theme.background.to_rgba_u32(200)
                },
                border_rgba: if self.search_bar.use_regex {
                    theme.accent.to_rgba_u32(255)
                } else {
                    theme.ui_border.to_rgba_u32(170)
                },
                radius_px: 4.0 * scale,
                border_width: 1.0,
            });
            text_runs.push(UiTextRun {
                x: regex_btn.x + 4.0 * scale,
                y: regex_btn.y + 6.0 * scale,
                text: "[.*]".into(),
                px_size: 11.5 * scale,
                rgba: if self.search_bar.use_regex {
                    theme.background.to_rgba_u32(255)
                } else {
                    theme.foreground.to_rgba_u32(190)
                },
            });

            rects.push(UiRectInstance {
                rect: [case_btn.x, case_btn.y, case_btn.w, case_btn.h],
                fill_rgba: if case_sensitive {
                    theme.accent.to_rgba_u32(215)
                } else {
                    theme.background.to_rgba_u32(200)
                },
                border_rgba: if case_sensitive {
                    theme.accent.to_rgba_u32(255)
                } else {
                    theme.ui_border.to_rgba_u32(170)
                },
                radius_px: 4.0 * scale,
                border_width: 1.0,
            });
            text_runs.push(UiTextRun {
                x: case_btn.x + 4.0 * scale,
                y: case_btn.y + 6.0 * scale,
                text: "[Aa]".into(),
                px_size: 11.5 * scale,
                rgba: if case_sensitive {
                    theme.background.to_rgba_u32(255)
                } else {
                    theme.foreground.to_rgba_u32(190)
                },
            });

            let count_txt = if let Some(err) = &self.search_bar.error {
                format!("err: {err}")
            } else if self.search_bar.matches.is_empty() {
                "0/0".into()
            } else {
                format!(
                    "{}/{}",
                    self.search_bar.selected + 1,
                    self.search_bar.matches.len()
                )
            };
            if self.search_bar.query_selected_all && !self.search_bar.query.is_empty() {
                let qw = (self.search_bar.query.chars().count() as f32 * 7.8 * scale)
                    .min((bw - 140.0 * scale).max(16.0 * scale));
                rects.push(UiRectInstance {
                    rect: [bx + 84.0 * scale, by + 9.0 * scale, qw + 4.0 * scale, 20.0 * scale],
                    fill_rgba: theme.selection_bg.to_rgba_u32(255),
                    border_rgba: 0,
                    radius_px: 3.0 * scale,
                    border_width: 0.0,
                });
            }
            text_runs.push(UiTextRun {
                x: bx + 86.0 * scale,
                y: by + 11.0 * scale,
                text: format!("{}   ({count_txt})", self.search_bar.query),
                px_size: 13.0 * scale,
                rgba: theme.foreground.to_rgba_u32(255),
            });

            cache.search_rects = Some(CachedSearchRects {
                bar: CachedRect {
                    x: bx,
                    y: by,
                    w: bw,
                    h: bh,
                },
                regex_btn,
                case_btn,
            });
        }

        // Floating Command Palette OR Session/SSH Switcher
        struct OverlayRow {
            label: String,
            description: String,
            shortcut: String,
        }
        let overlay_list_data = if self.palette.open {
            let use_unified =
                self.palette.show_all_entries || !self.palette.custom_entries.is_empty();
            let rows: Vec<OverlayRow> = if use_unified {
                self.palette
                    .filtered_items()
                    .into_iter()
                    .map(|(_, item)| OverlayRow {
                        label: item.label,
                        description: item.description,
                        shortcut: item.shortcut,
                    })
                    .collect()
            } else {
                self.palette
                    .filtered()
                    .into_iter()
                    .map(|(_, entry)| OverlayRow {
                        label: entry.label.to_owned(),
                        description: String::new(),
                        shortcut: entry.shortcut.to_owned(),
                    })
                    .collect()
            };
            let has_descriptions = rows.iter().any(|r| !r.description.is_empty());
            Some((
                "> ".to_owned(),
                self.palette.query.clone(),
                self.palette.query_selected_all,
                rows,
                self.palette.selected,
                self.palette.scroll_offset,
                if has_descriptions {
                    44.0 * scale
                } else {
                    30.0 * scale
                },
                has_descriptions,
                true,
            ))
        } else if self.switcher.open {
            let rows: Vec<OverlayRow> = self
                .switcher
                .filtered()
                .into_iter()
                .map(|entry| OverlayRow {
                    label: if entry.subtitle.is_empty() {
                        entry.label.clone()
                    } else {
                        format!("{} — {}", entry.label, entry.subtitle)
                    },
                    description: String::new(),
                    shortcut: String::new(),
                })
                .collect();
            Some((
                self.switcher.header_prefix().to_owned(),
                self.switcher.query.clone(),
                self.switcher.query_selected_all,
                rows,
                self.switcher.selected,
                self.switcher.scroll_offset,
                32.0 * scale,
                false,
                false,
            ))
        } else {
            None
        };

        if let Some((
            prefix,
            query,
            query_selected_all,
            row_items,
            selected,
            scroll_offset,
            row_h,
            has_descriptions,
            is_palette,
        )) = overlay_list_data
        {
            let pw = (540.0 * scale).min(viewport_w * 0.9);
            let px = (viewport_w - pw) * 0.5;
            let py = content_y + 28.0 * scale;
            let max_visible = ((avail_h - 104.0 * scale) / row_h).floor().clamp(3.0, 10.0) as usize;
            let total = row_items.len();
            let shown = total.min(max_visible);
            let start = clamp_list_scroll(total, selected, scroll_offset, max_visible);
            let has_scrollbar = total > shown;
            let item_w = if has_scrollbar {
                pw - 22.0 * scale
            } else {
                pw - 16.0 * scale
            };
            let header_max_chars = ((pw - 32.0 * scale) / (7.6 * scale.max(0.5)))
                .floor()
                .max(8.0) as usize;
            let ph = 52.0 * scale + (shown.max(1) as f32) * row_h;

            rects.push(UiRectInstance {
                rect: [px, py, pw, ph],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.accent.to_rgba_u32(240),
                radius_px: 10.0 * scale,
                border_width: 1.5,
            });
            if query_selected_all && !query.is_empty() {
                let prefix_w = prefix.chars().count() as f32 * 8.4 * scale;
                let query_w = (query.chars().count() as f32 * 8.4 * scale)
                    .min((pw - 32.0 * scale - prefix_w).max(12.0 * scale));
                rects.push(UiRectInstance {
                    rect: [
                        px + 12.0 * scale + prefix_w,
                        py + 10.0 * scale,
                        query_w + 4.0 * scale,
                        21.0 * scale,
                    ],
                    fill_rgba: theme.selection_bg.to_rgba_u32(255),
                    border_rgba: 0,
                    radius_px: 3.0 * scale,
                    border_width: 0.0,
                });
            }
            text_runs.push(UiTextRun {
                x: px + 14.0 * scale,
                y: py + 12.0 * scale,
                text: truncate_chars(&format!("{prefix}{query}"), header_max_chars),
                px_size: 14.0 * scale,
                rgba: theme.accent.to_rgba_u32(255),
            });

            if total == 0 {
                text_runs.push(UiTextRun {
                    x: px + 16.0 * scale,
                    y: py + 44.0 * scale + (row_h - 13.0 * scale) * 0.5,
                    text: if is_palette {
                        "No matching commands".into()
                    } else {
                        "No matching entries".into()
                    },
                    px_size: 13.0 * scale,
                    rgba: theme.foreground.to_rgba_u32(145),
                });
            }

            let mut cached_rows = Vec::with_capacity(shown);
            for (rel_idx, (abs_idx, row)) in row_items
                .into_iter()
                .enumerate()
                .skip(start)
                .take(shown)
                .enumerate()
            {
                let ry = py + 44.0 * scale + (rel_idx as f32) * row_h;
                let row_h_inner = row_h - 2.0 * scale;
                if abs_idx == selected {
                    rects.push(UiRectInstance {
                        rect: [px + 8.0 * scale, ry, item_w, row_h_inner],
                        fill_rgba: theme.selection_bg.to_rgba_u32(255),
                        border_rgba: 0,
                        radius_px: 6.0 * scale,
                        border_width: 0.0,
                    });
                }
                cached_rows.push((
                    abs_idx,
                    CachedRect {
                        x: px + 8.0 * scale,
                        y: ry,
                        w: item_w,
                        h: row_h_inner,
                    },
                ));

                let symbols = palette::split_shortcut_symbols(&row.shortcut);
                let pill_gap = 3.0 * scale;
                let pill_h = 20.0 * scale;
                let pill_widths: Vec<f32> = symbols
                    .iter()
                    .map(|sym| {
                        if sym.chars().count() == 1 && !sym.is_ascii() {
                            20.0 * scale
                        } else {
                            let cw = sym
                                .chars()
                                .map(|c| if c.is_ascii() { 7.2 } else { 10.5 })
                                .sum::<f32>()
                                * scale;
                            (cw + 10.0 * scale).max(20.0 * scale)
                        }
                    })
                    .collect();
                let pills_total_w = if pill_widths.is_empty() {
                    0.0
                } else {
                    pill_widths.iter().sum::<f32>()
                        + pill_gap * (pill_widths.len().saturating_sub(1) as f32)
                };
                let avail_text_w = if pills_total_w == 0.0 {
                    item_w - 16.0 * scale
                } else {
                    (item_w - pills_total_w - 28.0 * scale).max(60.0 * scale)
                };
                let label_max_chars = (avail_text_w / (7.6 * scale.max(0.5)))
                    .floor()
                    .max(8.0) as usize;
                let desc_max_chars = (avail_text_w / (6.4 * scale.max(0.5)))
                    .floor()
                    .max(8.0) as usize;

                if has_descriptions && !row.description.is_empty() {
                    text_runs.push(UiTextRun {
                        x: px + 16.0 * scale,
                        y: ry + 6.0 * scale,
                        text: truncate_chars(&row.label, label_max_chars),
                        px_size: 13.0 * scale,
                        rgba: theme.foreground.to_rgba_u32(255),
                    });
                    text_runs.push(UiTextRun {
                        x: px + 16.0 * scale,
                        y: ry + 24.0 * scale,
                        text: truncate_chars(&row.description, desc_max_chars),
                        px_size: 11.0 * scale,
                        rgba: theme.foreground.to_rgba_u32(145),
                    });
                } else {
                    let text_y = if has_descriptions {
                        ry + 14.0 * scale
                    } else {
                        ry + 7.0 * scale
                    };
                    text_runs.push(UiTextRun {
                        x: px + 16.0 * scale,
                        y: text_y,
                        text: truncate_chars(&row.label, label_max_chars),
                        px_size: 13.0 * scale,
                        rgba: theme.foreground.to_rgba_u32(255),
                    });
                }

                if !symbols.is_empty() {
                    let pill_y = ry + (row_h_inner - pill_h) * 0.5;
                    let mut sx = px + 8.0 * scale + item_w - 10.0 * scale - pills_total_w;
                    for (sym, w) in symbols.into_iter().zip(pill_widths) {
                        rects.push(UiRectInstance {
                            rect: [sx, pill_y, w, pill_h],
                            fill_rgba: theme.background.to_rgba_u32(220),
                            border_rgba: theme.ui_border.to_rgba_u32(180),
                            radius_px: 4.0 * scale,
                            border_width: 1.0,
                        });
                        let text_est_w = sym
                            .chars()
                            .map(|c| if c.is_ascii() { 6.8 } else { 10.5 })
                            .sum::<f32>()
                            * scale;
                        text_runs.push(UiTextRun {
                            x: sx + ((w - text_est_w) * 0.5).max(3.0 * scale),
                            y: pill_y + 3.5 * scale,
                            text: sym,
                            px_size: 11.5 * scale,
                            rgba: theme.foreground.to_rgba_u32(225),
                        });
                        sx += w + pill_gap;
                    }
                }
            }

            let cached_sb = if has_scrollbar {
                let track_w = 4.0 * scale;
                let track_x = px + pw - 9.0 * scale;
                let track_y = py + 44.0 * scale;
                let track_h = ((shown as f32) * row_h - 4.0 * scale).max(1.0);
                let visible_ratio = (shown as f32 / total as f32).clamp(0.0, 1.0);
                let min_thumb_h = (20.0 * scale).min(track_h);
                let thumb_h = (track_h * visible_ratio).clamp(min_thumb_h, track_h);
                let max_offset = total - shown;
                let frac = (start as f32 / max_offset as f32).clamp(0.0, 1.0);
                let thumb_y = track_y + (track_h - thumb_h) * frac;

                // Use ui_border (not ui_surface) so overlay card opacity checks stay strictly alpha=255.
                rects.push(UiRectInstance {
                    rect: [track_x, track_y, track_w, track_h],
                    fill_rgba: theme.ui_border.to_rgba_u32(70),
                    border_rgba: 0,
                    radius_px: track_w * 0.5,
                    border_width: 0.0,
                });
                rects.push(UiRectInstance {
                    rect: [track_x, thumb_y, track_w, thumb_h],
                    fill_rgba: theme.foreground.to_rgba_u32(115),
                    border_rgba: 0,
                    radius_px: track_w * 0.5,
                    border_width: 0.0,
                });
                Some(CachedOverlayScrollbar {
                    track_y,
                    track_h,
                    thumb_h,
                    hit_x: px + pw - 14.0 * scale,
                    hit_w: 14.0 * scale,
                    max_offset,
                })
            } else {
                None
            };

            cache.overlay_list = Some(CachedOverlayList {
                card: CachedRect {
                    x: px,
                    y: py,
                    w: pw,
                    h: ph,
                },
                rows: cached_rows,
                scrollbar: cached_sb,
                visible_rows: max_visible,
            });
        }

        // Mobile Touch Accessory Keybar
        let mobile_bar_y = viewport_h - bottom_inset - mobile_h;
        if self.mobile_bar.visible {
            rects.push(UiRectInstance {
                rect: [0.0, mobile_bar_y, viewport_w, mobile_h],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.ui_border.to_rgba_u32(255),
                radius_px: 0.0,
                border_width: 1.0,
            });
            for btn in self.mobile_bar.buttons(viewport_w, mobile_bar_y, scale) {
                let armed = (btn.key == mobile_bar::MobileKey::CtrlToggle
                    && self.mobile_bar.ctrl_armed)
                    || (btn.key == mobile_bar::MobileKey::AltToggle && self.mobile_bar.alt_armed);
                rects.push(UiRectInstance {
                    rect: [btn.x, btn.y, btn.w, btn.h],
                    fill_rgba: if armed {
                        theme.accent.to_rgba_u32(230)
                    } else {
                        theme.background.to_rgba_u32(240)
                    },
                    border_rgba: theme.ui_border.to_rgba_u32(220),
                    radius_px: 6.0 * scale,
                    border_width: 1.0,
                });
                text_runs.push(UiTextRun {
                    x: btn.x + 6.0 * scale,
                    y: btn.y + 10.0 * scale,
                    text: btn.label.into(),
                    px_size: 11.0 * scale,
                    rgba: theme.foreground.to_rgba_u32(255),
                });
            }
        }

        // Link Preview Pill (bottom-left)
        let mut toast_bottom_offset = 14.0 * scale;
        if self.link_previews
            && let Some(url) = self.hovered_url.as_deref()
            && !url.is_empty()
        {
            let max_chars = ((viewport_w * 0.72) / (6.8 * scale.max(0.5)))
                .floor()
                .clamp(24.0, 140.0) as usize;
            let display_url = truncate_chars(url, max_chars);
            let pill_w = ((display_url.chars().count() as f32 * 6.8 + 22.0) * scale)
                .min((avail_w - 20.0 * scale).max(60.0));
            let pill_h = 26.0 * scale;
            let px = left_inset + 10.0 * scale;
            let py = (mobile_bar_y - pill_h - 10.0 * scale).max(content_y);
            rects.push(UiRectInstance {
                rect: [px, py, pill_w, pill_h],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.ui_border.to_rgba_u32(220),
                radius_px: 6.0 * scale,
                border_width: 1.0,
            });
            text_runs.push(UiTextRun {
                x: px + 10.0 * scale,
                y: py + 6.5 * scale,
                text: display_url,
                px_size: 11.5 * scale,
                rgba: theme.foreground.to_rgba_u32(245),
            });
            toast_bottom_offset = 46.0 * scale;
        }

        // Status Toast Banner (bottom-center, timed fade when shown via show_toast)
        if let Some(toast) = self.status_toast.as_deref()
            && !toast.is_empty()
        {
            let alpha_f = if self.status_toast_timed {
                (self.status_toast_remaining_secs / 0.3).clamp(0.0, 1.0)
            } else {
                1.0
            };
            if alpha_f > 0.01 {
                let display_toast = truncate_chars(toast, 96);
                let tw = ((display_toast.chars().count() as f32 * 7.2 + 28.0) * scale)
                    .min((avail_w - 24.0 * scale).max(80.0));
                let th = 30.0 * scale;
                let tx = left_inset + (avail_w - tw) * 0.5;
                let ty = (mobile_bar_y - th - toast_bottom_offset).max(content_y + 8.0 * scale);
                rects.push(UiRectInstance {
                    rect: [tx, ty, tw, th],
                    fill_rgba: theme.ui_surface.to_rgba_u32((255.0 * alpha_f).round() as u8),
                    border_rgba: theme.accent.to_rgba_u32((220.0 * alpha_f).round() as u8),
                    radius_px: 8.0 * scale,
                    border_width: 1.25,
                });
                text_runs.push(UiTextRun {
                    x: tx + 14.0 * scale,
                    y: ty + 8.0 * scale,
                    text: display_toast,
                    px_size: 12.0 * scale,
                    rgba: theme.foreground.to_rgba_u32((255.0 * alpha_f).round() as u8),
                });
            }
        }

        // Terminal Inspector: interactive docked right-side 4-tab panel,
        // falling back to legacy bottom-right HUD when only `inspector_open` is set.
        if self.inspector.open {
            let iw = (380.0 * scale)
                .min((viewport_w * 0.46).max(260.0 * scale))
                .min((viewport_w - left_inset - right_inset - 16.0 * scale).max(160.0 * scale));
            let ix = (viewport_w - right_inset - iw - 8.0 * scale).max(left_inset + 4.0 * scale);
            let iy = top_inset + tab_h + 4.0 * scale;
            let ih = (mobile_bar_y - iy - 4.0 * scale).max(120.0 * scale);

            rects.push(UiRectInstance {
                rect: [ix, iy, iw, ih],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.accent.to_rgba_u32(230),
                radius_px: 8.0 * scale,
                border_width: 1.5,
            });
            text_runs.push(UiTextRun {
                x: ix + 12.0 * scale,
                y: iy + 10.0 * scale,
                text: "Terminal Inspector".into(),
                px_size: 13.0 * scale,
                rgba: theme.accent.to_rgba_u32(255),
            });

            let close_w = 24.0 * scale;
            let close_h = 22.0 * scale;
            let close_btn = CachedRect {
                x: ix + iw - close_w - 10.0 * scale,
                y: iy + 7.0 * scale,
                w: close_w,
                h: close_h,
            };
            rects.push(UiRectInstance {
                rect: [close_btn.x, close_btn.y, close_btn.w, close_btn.h],
                fill_rgba: theme.background.to_rgba_u32(220),
                border_rgba: theme.ui_border.to_rgba_u32(180),
                radius_px: 4.0 * scale,
                border_width: 1.0,
            });
            text_runs.push(UiTextRun {
                x: close_btn.x + 8.0 * scale,
                y: close_btn.y + 4.0 * scale,
                text: "x".into(),
                px_size: 12.0 * scale,
                rgba: theme.foreground.to_rgba_u32(235),
            });

            let tab_gap = 6.0 * scale;
            let tab_area_w = (iw - 24.0 * scale).max(80.0 * scale);
            let tab_w = ((tab_area_w - tab_gap * 3.0) / 4.0).max(24.0 * scale);
            let tab_y = iy + 36.0 * scale;
            let tab_h_pill = 26.0 * scale;
            let mut tab_rects = [(InspectorTab::Screen, CachedRect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }); 4];
            for (idx, tab) in InspectorTab::ALL.into_iter().enumerate() {
                let tx = ix + 12.0 * scale + (idx as f32) * (tab_w + tab_gap);
                let rect = CachedRect {
                    x: tx,
                    y: tab_y,
                    w: tab_w,
                    h: tab_h_pill,
                };
                let active = tab == self.inspector.active_tab;
                rects.push(UiRectInstance {
                    rect: [rect.x, rect.y, rect.w, rect.h],
                    fill_rgba: if active {
                        theme.accent.to_rgba_u32(225)
                    } else {
                        theme.background.to_rgba_u32(220)
                    },
                    border_rgba: if active {
                        theme.accent.to_rgba_u32(255)
                    } else {
                        theme.ui_border.to_rgba_u32(180)
                    },
                    radius_px: 5.0 * scale,
                    border_width: 1.0,
                });
                let label = tab.label();
                let est_w = label.chars().count() as f32 * 6.5 * scale;
                text_runs.push(UiTextRun {
                    x: rect.x + ((rect.w - est_w) * 0.5).max(4.0 * scale),
                    y: rect.y + 6.0 * scale,
                    text: label.into(),
                    px_size: 11.5 * scale,
                    rgba: if active {
                        theme.background.to_rgba_u32(255)
                    } else {
                        theme.foreground.to_rgba_u32(215)
                    },
                });
                tab_rects[idx] = (tab, rect);
            }

            rects.push(UiRectInstance {
                rect: [ix + 12.0 * scale, iy + 68.0 * scale, (iw - 24.0 * scale).max(1.0), 1.0],
                fill_rgba: theme.ui_border.to_rgba_u32(150),
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });

            let body_y = iy + 74.0 * scale;
            let body_h = (ih - 82.0 * scale).max(18.0 * scale);
            let row_h = 17.0 * scale;
            let visible_lines = (body_h / row_h).floor().max(1.0) as usize;
            let lines = self.inspector.active_lines();
            let total = lines.len();
            let max_offset = total.saturating_sub(visible_lines);
            let start = self.inspector.scroll_offset.min(max_offset);
            let has_sb = total > visible_lines;
            let text_area_w = if has_sb {
                iw - 30.0 * scale
            } else {
                iw - 24.0 * scale
            };
            let max_chars = (text_area_w / (6.8 * scale.max(0.5))).floor().max(8.0) as usize;

            if lines.is_empty() {
                text_runs.push(UiTextRun {
                    x: ix + 12.0 * scale,
                    y: body_y,
                    text: self.inspector.active_tab.empty_hint().into(),
                    px_size: 11.5 * scale,
                    rgba: theme.foreground.to_rgba_u32(145),
                });
            } else {
                for (i, line) in lines.into_iter().skip(start).take(visible_lines).enumerate() {
                    text_runs.push(UiTextRun {
                        x: ix + 12.0 * scale,
                        y: body_y + (i as f32) * row_h,
                        text: truncate_chars(&line, max_chars),
                        px_size: 11.5 * scale,
                        rgba: theme.foreground.to_rgba_u32(245),
                    });
                }
            }

            if has_sb {
                let track_w = 4.0 * scale;
                let track_x = ix + iw - 9.0 * scale;
                let track_y = body_y;
                let track_h = body_h.max(1.0);
                let visible_ratio = (visible_lines as f32 / total as f32).clamp(0.0, 1.0);
                let min_thumb_h = (20.0 * scale).min(track_h);
                let thumb_h = (track_h * visible_ratio).clamp(min_thumb_h, track_h);
                let frac = (start as f32 / max_offset as f32).clamp(0.0, 1.0);
                let thumb_y = track_y + (track_h - thumb_h) * frac;

                // Use ui_border (not ui_surface) so overlay opacity checks stay strictly alpha=255.
                rects.push(UiRectInstance {
                    rect: [track_x, track_y, track_w, track_h],
                    fill_rgba: theme.ui_border.to_rgba_u32(70),
                    border_rgba: 0,
                    radius_px: track_w * 0.5,
                    border_width: 0.0,
                });
                rects.push(UiRectInstance {
                    rect: [track_x, thumb_y, track_w, thumb_h],
                    fill_rgba: theme.foreground.to_rgba_u32(115),
                    border_rgba: 0,
                    radius_px: track_w * 0.5,
                    border_width: 0.0,
                });
            }

            cache.inspector_rects = Some(CachedInspectorRects {
                panel: CachedRect {
                    x: ix,
                    y: iy,
                    w: iw,
                    h: ih,
                },
                close_btn,
                tabs: tab_rects,
                visible_lines,
            });
        } else if self.inspector_open && !self.inspector_lines.is_empty() {
            let max_chars = self
                .inspector_lines
                .iter()
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(24)
                .max(18) as f32;
            let iw = ((max_chars * 7.6 + 28.0).max(360.0) * scale)
                .min((viewport_w - 24.0 * scale).max(120.0));
            let row_h = 18.0 * scale;
            let ih = 36.0 * scale + (self.inspector_lines.len() as f32) * row_h;
            let ix = viewport_w - right_inset - iw - 12.0 * scale;
            let iy = (mobile_bar_y - ih - 12.0 * scale).max(content_y + 8.0 * scale);
            rects.push(UiRectInstance {
                rect: [ix, iy, iw, ih],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.accent.to_rgba_u32(230),
                radius_px: 8.0 * scale,
                border_width: 1.5,
            });
            text_runs.push(UiTextRun {
                x: ix + 12.0 * scale,
                y: iy + 10.0 * scale,
                text: "Terminal Inspector".into(),
                px_size: 13.0 * scale,
                rgba: theme.accent.to_rgba_u32(255),
            });
            for (i, line) in self.inspector_lines.iter().enumerate() {
                text_runs.push(UiTextRun {
                    x: ix + 12.0 * scale,
                    y: iy + 32.0 * scale + (i as f32) * row_h,
                    text: line.clone(),
                    px_size: 11.5 * scale,
                    rgba: theme.foreground.to_rgba_u32(245),
                });
            }
        }

        // Timed Resize Overlay Pill (`cols × rows`)
        if self.resize_overlay_mode != ResizeOverlayMode::Never
            && let Some(ro) = self.resize_overlay
        {
            let alpha_f = ro.alpha();
            if alpha_f > 0.01 {
                let label = format!("{} × {}", ro.cols, ro.rows);
                let pill_w = ((label.chars().count() as f32 * 9.5 + 32.0) * scale)
                    .max(110.0 * scale)
                    .min(content_w);
                let pill_h = (38.0 * scale).min(content_h);
                let (rx, ry) = self.resize_overlay_position.place_rect(
                    content_x,
                    content_y,
                    content_w,
                    content_h,
                    pill_w,
                    pill_h,
                    16.0 * scale,
                );
                rects.push(UiRectInstance {
                    rect: [rx, ry, pill_w, pill_h],
                    fill_rgba: theme.ui_surface.to_rgba_u32((255.0 * alpha_f).round() as u8),
                    border_rgba: theme.accent.to_rgba_u32((235.0 * alpha_f).round() as u8),
                    radius_px: 10.0 * scale,
                    border_width: 1.5,
                });
                text_runs.push(UiTextRun {
                    x: rx + 18.0 * scale,
                    y: ry + 11.0 * scale,
                    text: label,
                    px_size: 14.0 * scale,
                    rgba: theme.foreground.to_rgba_u32((255.0 * alpha_f).round() as u8),
                });
            }
        }

        // Tab Overview Grid Overlay
        if self.tab_overview.open && !self.layout.tabs.is_empty() {
            rects.push(UiRectInstance {
                rect: [0.0, 0.0, viewport_w, viewport_h],
                fill_rgba: RgbColor::new(0, 0, 0).to_rgba_u32(145),
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
            let count = self.layout.tabs.len();
            let cols = (count as f32).sqrt().ceil().clamp(1.0, 4.0) as usize;
            let rows = count.div_ceil(cols);
            let grid_gap = 14.0 * scale;
            let outer_pad = 20.0 * scale;
            let panel_w = (viewport_w * 0.84).min(880.0 * scale).max(220.0 * scale);
            let panel_h = (viewport_h * 0.78)
                .min(54.0 * scale + outer_pad + (rows as f32) * (110.0 * scale + grid_gap))
                .max(160.0 * scale);
            let panel_x = (viewport_w - panel_w) * 0.5;
            let panel_y = (viewport_h - panel_h) * 0.5;

            rects.push(UiRectInstance {
                rect: [panel_x, panel_y, panel_w, panel_h],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.ui_border.to_rgba_u32(240),
                radius_px: 12.0 * scale,
                border_width: 1.5,
            });
            text_runs.push(UiTextRun {
                x: panel_x + outer_pad,
                y: panel_y + 16.0 * scale,
                text: format!("Tab Overview ({count})"),
                px_size: 14.0 * scale,
                rgba: theme.accent.to_rgba_u32(255),
            });

            let grid_x = panel_x + outer_pad;
            let grid_y = panel_y + 46.0 * scale;
            let grid_w = (panel_w - outer_pad * 2.0).max(1.0);
            let grid_h = (panel_h - 46.0 * scale - outer_pad).max(1.0);
            let card_w = ((grid_w - grid_gap * (cols.saturating_sub(1) as f32)) / cols as f32)
                .max(40.0 * scale);
            let card_h = ((grid_h - grid_gap * (rows.saturating_sub(1) as f32)) / rows as f32)
                .max(40.0 * scale);

            for (idx, tab) in self.layout.tabs.iter().enumerate() {
                let col = idx % cols;
                let row = idx / cols;
                let cx = grid_x + (col as f32) * (card_w + grid_gap);
                let cy = grid_y + (row as f32) * (card_h + grid_gap);
                let is_selected = idx == self.tab_overview.selected;
                let is_active = idx == self.layout.active_tab;

                rects.push(UiRectInstance {
                    rect: [cx, cy, card_w, card_h],
                    fill_rgba: theme.background.to_rgba_u32(255),
                    border_rgba: if is_selected {
                        theme.accent.to_rgba_u32(255)
                    } else if is_active {
                        theme.accent.to_rgba_u32(150)
                    } else {
                        theme.ui_border.to_rgba_u32(180)
                    },
                    radius_px: 8.0 * scale,
                    border_width: if is_selected { 2.0 } else { 1.0 },
                });
                cache.tab_overview_rects.push(CachedRect {
                    x: cx,
                    y: cy,
                    w: card_w,
                    h: card_h,
                });

                let mut panes = Vec::new();
                tab.root.collect_panes(&mut panes);
                let meta = if tab.zoomed_pane.is_some() {
                    format!(
                        "{} pane{} · zoomed",
                        panes.len(),
                        if panes.len() == 1 { "" } else { "s" }
                    )
                } else {
                    format!(
                        "{} pane{}",
                        panes.len(),
                        if panes.len() == 1 { "" } else { "s" }
                    )
                };
                let card_max_chars = ((card_w - 24.0 * scale) / (8.0 * scale.max(0.5)))
                    .floor()
                    .max(4.0) as usize;
                text_runs.push(UiTextRun {
                    x: cx + 12.0 * scale,
                    y: cy + 12.0 * scale,
                    text: truncate_chars(&format!("{}: {}", idx + 1, tab.title), card_max_chars),
                    px_size: 13.0 * scale,
                    rgba: theme.foreground.to_rgba_u32(255),
                });
                text_runs.push(UiTextRun {
                    x: cx + 12.0 * scale,
                    y: cy + 34.0 * scale,
                    text: meta,
                    px_size: 11.5 * scale,
                    rgba: RgbColor::new(160, 168, 188).to_rgba_u32(235),
                });
            }
        }

        // Right-click Tab Context Menu
        if let Some(menu) = self.tab_context_menu
            && menu.tab_idx < self.layout.tabs.len()
        {
            let tab_count = self.layout.tabs.len();
            let row_h = 26.0 * scale;
            let sep_h = 9.0 * scale;
            let pad_v = 6.0 * scale;
            let mw = (206.0 * scale).min((viewport_w - 16.0 * scale).max(120.0));
            let mh = pad_v * 2.0 + (TabContextAction::ALL.len() as f32) * row_h + sep_h;
            let mx = menu
                .x
                .clamp(left_inset + 4.0 * scale, (viewport_w - right_inset - mw - 4.0 * scale).max(left_inset + 4.0 * scale));
            let my = menu
                .y
                .clamp(top_inset + 4.0 * scale, (viewport_h - bottom_inset - mh - 4.0 * scale).max(top_inset + 4.0 * scale));
            rects.push(UiRectInstance {
                rect: [mx, my, mw, mh],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.ui_border.to_rgba_u32(220),
                radius_px: 8.0 * scale,
                border_width: 1.0,
            });

            let mut cur_y = my + pad_v;
            let mut items = Vec::with_capacity(TabContextAction::ALL.len());
            for (i, action) in TabContextAction::ALL.into_iter().enumerate() {
                if action == TabContextAction::CloseTab {
                    rects.push(UiRectInstance {
                        rect: [mx + 10.0 * scale, cur_y + 4.0 * scale, mw - 20.0 * scale, 1.0],
                        fill_rgba: theme.ui_border.to_rgba_u32(140),
                        border_rgba: 0,
                        radius_px: 0.0,
                        border_width: 0.0,
                    });
                    cur_y += sep_h;
                }
                let enabled = match action {
                    TabContextAction::NewTabRight | TabContextAction::RenameTab => true,
                    TabContextAction::MoveToNewWindow
                    | TabContextAction::CloseTab
                    | TabContextAction::CloseOtherTabs => tab_count > 1,
                    TabContextAction::CloseTabsToRight => menu.tab_idx + 1 < tab_count,
                };
                let item_rect = CachedRect {
                    x: mx + 4.0 * scale,
                    y: cur_y,
                    w: mw - 8.0 * scale,
                    h: row_h,
                };
                if enabled && menu.hovered == Some(i) {
                    rects.push(UiRectInstance {
                        rect: [item_rect.x, item_rect.y, item_rect.w, item_rect.h],
                        fill_rgba: theme.accent.to_rgba_u32(45),
                        border_rgba: 0,
                        radius_px: 5.0 * scale,
                        border_width: 0.0,
                    });
                }
                text_runs.push(UiTextRun {
                    x: item_rect.x + 10.0 * scale,
                    y: item_rect.y + 6.0 * scale,
                    text: action.label().into(),
                    px_size: 12.0 * scale,
                    rgba: if enabled {
                        theme.foreground.to_rgba_u32(245)
                    } else {
                        RgbColor::new(120, 126, 145).to_rgba_u32(170)
                    },
                });
                items.push((action, enabled, item_rect));
                cur_y += row_h;
            }
            cache.tab_context_menu = Some(CachedTabContextMenu {
                card: CachedRect {
                    x: mx,
                    y: my,
                    w: mw,
                    h: mh,
                },
                tab_idx: menu.tab_idx,
                items,
            });
        }

        // Confirmation / Paste Protection Modal (topmost)
        if let Some(dialog) = &self.confirm_dialog {
            rects.push(UiRectInstance {
                rect: [0.0, 0.0, viewport_w, viewport_h],
                fill_rgba: RgbColor::new(0, 0, 0).to_rgba_u32(140),
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
            let wrapped = wrap_lines(&dialog.message, 52, 5);
            let cw = (440.0 * scale).min(viewport_w * 0.88).max(220.0 * scale);
            let ch = 128.0 * scale + (wrapped.len().saturating_sub(1) as f32) * 18.0 * scale;
            let cx = (viewport_w - cw) * 0.5;
            let cy = (viewport_h - ch) * 0.5;
            rects.push(UiRectInstance {
                rect: [cx, cy, cw, ch],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.accent.to_rgba_u32(240),
                radius_px: 12.0 * scale,
                border_width: 1.5,
            });
            text_runs.push(UiTextRun {
                x: cx + 20.0 * scale,
                y: cy + 18.0 * scale,
                text: dialog.title.clone(),
                px_size: 15.0 * scale,
                rgba: theme.accent.to_rgba_u32(255),
            });
            for (i, line) in wrapped.into_iter().enumerate() {
                text_runs.push(UiTextRun {
                    x: cx + 20.0 * scale,
                    y: cy + 48.0 * scale + (i as f32) * 18.0 * scale,
                    text: line,
                    px_size: 12.5 * scale,
                    rgba: theme.foreground.to_rgba_u32(245),
                });
            }

            let btn_w = 104.0 * scale;
            let btn_h = 32.0 * scale;
            let btn_y = cy + ch - btn_h - 18.0 * scale;
            let confirm_btn = CachedRect {
                x: cx + cw - btn_w - 20.0 * scale,
                y: btn_y,
                w: btn_w,
                h: btn_h,
            };
            let cancel_btn = CachedRect {
                x: confirm_btn.x - btn_w - 12.0 * scale,
                y: btn_y,
                w: btn_w,
                h: btn_h,
            };

            rects.push(UiRectInstance {
                rect: [cancel_btn.x, cancel_btn.y, cancel_btn.w, cancel_btn.h],
                fill_rgba: if !dialog.selected_confirm {
                    theme.accent.to_rgba_u32(255)
                } else {
                    theme.background.to_rgba_u32(255)
                },
                border_rgba: if !dialog.selected_confirm {
                    theme.accent.to_rgba_u32(255)
                } else {
                    theme.ui_border.to_rgba_u32(220)
                },
                radius_px: 6.0 * scale,
                border_width: 1.0,
            });
            text_runs.push(UiTextRun {
                x: cancel_btn.x + 18.0 * scale,
                y: cancel_btn.y + 9.0 * scale,
                text: dialog.cancel_label.clone(),
                px_size: 12.5 * scale,
                rgba: if !dialog.selected_confirm {
                    theme.background.to_rgba_u32(255)
                } else {
                    theme.foreground.to_rgba_u32(245)
                },
            });

            rects.push(UiRectInstance {
                rect: [confirm_btn.x, confirm_btn.y, confirm_btn.w, confirm_btn.h],
                fill_rgba: if dialog.selected_confirm {
                    theme.accent.to_rgba_u32(255)
                } else {
                    theme.background.to_rgba_u32(255)
                },
                border_rgba: if dialog.selected_confirm {
                    theme.accent.to_rgba_u32(255)
                } else {
                    theme.ui_border.to_rgba_u32(220)
                },
                radius_px: 6.0 * scale,
                border_width: 1.0,
            });
            text_runs.push(UiTextRun {
                x: confirm_btn.x + 18.0 * scale,
                y: confirm_btn.y + 9.0 * scale,
                text: dialog.confirm_label.clone(),
                px_size: 12.5 * scale,
                rgba: if dialog.selected_confirm {
                    theme.background.to_rgba_u32(255)
                } else {
                    theme.foreground.to_rgba_u32(245)
                },
            });

            cache.confirm_rects = Some(CachedConfirmRects {
                card: CachedRect {
                    x: cx,
                    y: cy,
                    w: cw,
                    h: ch,
                },
                confirm_btn,
                cancel_btn,
            });
        }

        *self.cached_geometry.lock().unwrap_or_else(|e| e.into_inner()) = cache;

        UiDrawList {
            rects,
            text_runs,
            pane_viewports,
            mobile_bar_y,
        }
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_owned();
    }
    let take = max_chars.saturating_sub(1);
    let mut out: String = input.chars().take(take).collect();
    out.push('…');
    out
}

fn wrap_lines(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let word_len = word.chars().count();
        let cur_len = current.chars().count();
        if !current.is_empty() && cur_len + 1 + word_len > max_chars {
            lines.push(std::mem::take(&mut current));
            if lines.len() >= max_lines {
                if let Some(last) = lines.last_mut() {
                    *last = truncate_chars(last, max_chars);
                }
                return lines;
            }
        }
        if !current.is_empty() {
            current.push(' ');
        }
        if word_len > max_chars {
            current.push_str(&truncate_chars(word, max_chars));
        } else {
            current.push_str(word);
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(truncate_chars(text, max_chars));
    }
    lines
}
