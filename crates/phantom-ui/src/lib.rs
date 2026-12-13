pub mod anim;
pub mod layout;
pub mod mobile_bar;
pub mod palette;
pub mod search_bar;
pub mod switcher;

use std::collections::HashMap;

use anim::Spring;
use layout::{PaneId, PaneViewport, WorkspaceLayout};
use mobile_bar::MobileBar;
use palette::CommandPalette;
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
    pub inspector_open: bool,
    pub inspector_lines: Vec<String>,
    pub show_tab_bar: String,
    pub split_divider_color: Option<RgbColor>,
    pub unfocused_split_opacity: f32,
    pub unfocused_split_fill: Option<RgbColor>,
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
            inspector_open: false,
            inspector_lines: Vec::new(),
            show_tab_bar: "auto".into(),
            split_divider_color: None,
            unfocused_split_opacity: 0.7,
            unfocused_split_fill: None,
        }
    }

    pub fn step_animations(&mut self, dt_secs: f32) -> bool {
        let mut active = false;
        for spring in self.scroll_springs.values_mut() {
            if spring.step(dt_secs) {
                active = true;
            }
        }
        active
    }

    pub fn scroll_offset_for(&self, pane: PaneId) -> f32 {
        self.scroll_springs
            .get(&pane)
            .map(|s| s.value)
            .unwrap_or(0.0)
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
        let mut rects = Vec::with_capacity(64);
        let mut text_runs = Vec::with_capacity(64);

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
        let content_x = left_inset + padding_x * scale;
        let content_y = top_inset + tab_h + padding_y * scale;
        let content_w = (viewport_w - left_inset - right_inset - 2.0 * padding_x * scale).max(1.0);
        let content_h =
            (viewport_h - top_inset - bottom_inset - tab_h - mobile_h - 2.0 * padding_y * scale)
                .max(1.0);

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
        for sash in sashes {
            rects.push(UiRectInstance {
                rect: [sash.x, sash.y, sash.w.max(1.0), sash.h.max(1.0)],
                fill_rgba: divider_rgba,
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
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
                        rect: [p.x - 1.0, p.y - 1.0, p.w + 2.0, p.h + 2.0],
                        fill_rgba: 0,
                        border_rgba: theme.accent.to_rgba_u32(180),
                        radius_px: 4.0 * scale,
                        border_width: 1.5 * scale,
                    });
                }
            }
        }

        // Smooth top tab strip
        if tab_h > 0.0 {
            rects.push(UiRectInstance {
                rect: [
                    left_inset,
                    top_inset,
                    viewport_w - left_inset - right_inset,
                    tab_h,
                ],
                fill_rgba: theme.ui_surface.to_rgba_u32(245),
                border_rgba: theme.ui_border.to_rgba_u32(255),
                radius_px: 0.0,
                border_width: 1.0,
            });
            let count = self.layout.tabs.len().max(1) as f32;
            let tw =
                ((viewport_w - left_inset - right_inset - 12.0 * scale) / count).min(200.0 * scale);
            for (idx, tab) in self.layout.tabs.iter().enumerate() {
                let active = idx == self.layout.active_tab;
                let tx = left_inset + 6.0 * scale + (idx as f32) * (tw + 4.0 * scale);
                let ty = top_inset + 4.0 * scale;
                rects.push(UiRectInstance {
                    rect: [tx, ty, tw, tab_h - 8.0 * scale],
                    fill_rgba: if active {
                        theme.background.to_rgba_u32(255)
                    } else {
                        theme.ui_surface.to_rgba_u32(200)
                    },
                    border_rgba: if active {
                        theme.accent.to_rgba_u32(220)
                    } else {
                        theme.ui_border.to_rgba_u32(140)
                    },
                    radius_px: 6.0 * scale,
                    border_width: 1.0,
                });
                text_runs.push(UiTextRun {
                    x: tx + 10.0 * scale,
                    y: ty + 5.0 * scale,
                    text: format!("{}: {}", idx + 1, tab.title),
                    px_size: 12.0 * scale,
                    rgba: if active {
                        theme.foreground.to_rgba_u32(255)
                    } else {
                        RgbColor::new(150, 155, 175).to_rgba_u32(230)
                    },
                });
            }
        }

        // Floating Search Bar (top right)
        if self.search_bar.open {
            let bw = (360.0 * scale).min(viewport_w * 0.85);
            let bh = 38.0 * scale;
            let bx = viewport_w - right_inset - bw - 14.0 * scale;
            let by = content_y + 8.0 * scale;
            rects.push(UiRectInstance {
                rect: [bx, by, bw, bh],
                fill_rgba: theme.ui_surface.to_rgba_u32(246),
                border_rgba: theme.accent.to_rgba_u32(235),
                radius_px: 8.0 * scale,
                border_width: 1.5,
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
            let mode_tag = if self.search_bar.use_regex {
                "[.*]"
            } else {
                "[Ab]"
            };
            text_runs.push(UiTextRun {
                x: bx + 12.0 * scale,
                y: by + 11.0 * scale,
                text: format!("{mode_tag} {}   ({count_txt})", self.search_bar.query),
                px_size: 13.0 * scale,
                rgba: theme.foreground.to_rgba_u32(255),
            });
        }

        // Floating Command Palette OR Session/SSH Switcher
        if self.palette.open {
            let pw = (540.0 * scale).min(viewport_w * 0.9);
            let items = self.palette.filtered();
            let shown = items.len().min(8);
            let row_h = 30.0 * scale;
            let ph = 52.0 * scale + (shown as f32) * row_h;
            let px = (viewport_w - pw) * 0.5;
            let py = content_y + 28.0 * scale;
            rects.push(UiRectInstance {
                rect: [px, py, pw, ph],
                fill_rgba: theme.ui_surface.to_rgba_u32(248),
                border_rgba: theme.accent.to_rgba_u32(240),
                radius_px: 10.0 * scale,
                border_width: 1.5,
            });
            text_runs.push(UiTextRun {
                x: px + 14.0 * scale,
                y: py + 12.0 * scale,
                text: format!("> {}", self.palette.query),
                px_size: 14.0 * scale,
                rgba: theme.accent.to_rgba_u32(255),
            });
            for (i, (_, entry)) in items.into_iter().take(8).enumerate() {
                let ry = py + 44.0 * scale + (i as f32) * row_h;
                if i == self.palette.selected {
                    rects.push(UiRectInstance {
                        rect: [px + 8.0 * scale, ry, pw - 16.0 * scale, row_h - 2.0 * scale],
                        fill_rgba: theme.selection_bg.to_rgba_u32(240),
                        border_rgba: 0,
                        radius_px: 6.0 * scale,
                        border_width: 0.0,
                    });
                }
                text_runs.push(UiTextRun {
                    x: px + 16.0 * scale,
                    y: ry + 7.0 * scale,
                    text: if entry.shortcut.is_empty() {
                        entry.label.to_owned()
                    } else {
                        format!("{}   [{}]", entry.label, entry.shortcut)
                    },
                    px_size: 13.0 * scale,
                    rgba: theme.foreground.to_rgba_u32(255),
                });
            }
        } else if self.switcher.open {
            let pw = (540.0 * scale).min(viewport_w * 0.9);
            let items = self.switcher.filtered();
            let shown = items.len().min(8);
            let row_h = 32.0 * scale;
            let ph = 52.0 * scale + (shown.max(1) as f32) * row_h;
            let px = (viewport_w - pw) * 0.5;
            let py = content_y + 28.0 * scale;
            rects.push(UiRectInstance {
                rect: [px, py, pw, ph],
                fill_rgba: theme.ui_surface.to_rgba_u32(248),
                border_rgba: theme.accent.to_rgba_u32(240),
                radius_px: 10.0 * scale,
                border_width: 1.5,
            });
            text_runs.push(UiTextRun {
                x: px + 14.0 * scale,
                y: py + 12.0 * scale,
                text: format!("Switch Session / SSH: {}", self.switcher.query),
                px_size: 14.0 * scale,
                rgba: theme.accent.to_rgba_u32(255),
            });
            for (i, entry) in items.into_iter().take(8).enumerate() {
                let ry = py + 44.0 * scale + (i as f32) * row_h;
                if i == self.switcher.selected {
                    rects.push(UiRectInstance {
                        rect: [px + 8.0 * scale, ry, pw - 16.0 * scale, row_h - 2.0 * scale],
                        fill_rgba: theme.selection_bg.to_rgba_u32(240),
                        border_rgba: 0,
                        radius_px: 6.0 * scale,
                        border_width: 0.0,
                    });
                }
                text_runs.push(UiTextRun {
                    x: px + 16.0 * scale,
                    y: ry + 7.0 * scale,
                    text: format!("{} — {}", entry.label, entry.subtitle),
                    px_size: 13.0 * scale,
                    rgba: theme.foreground.to_rgba_u32(255),
                });
            }
        }

        // Mobile Touch Accessory Keybar
        let mobile_bar_y = viewport_h - bottom_inset - mobile_h;
        if self.mobile_bar.visible {
            rects.push(UiRectInstance {
                rect: [0.0, mobile_bar_y, viewport_w, mobile_h],
                fill_rgba: theme.ui_surface.to_rgba_u32(245),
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

        // Terminal Inspector HUD (bottom right)
        if self.inspector_open && !self.inspector_lines.is_empty() {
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
                fill_rgba: theme.ui_surface.to_rgba_u32(244),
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

        UiDrawList {
            rects,
            text_runs,
            pane_viewports,
            mobile_bar_y,
        }
    }
}
