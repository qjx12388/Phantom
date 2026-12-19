use std::path::PathBuf;

use phantom_config::themes::RgbColor;
use phantom_ui::layout::{FocusDir, SplitAxis};
use phantom_ui::palette::PaletteAction;
use phantom_vt::{Color, Selection, StyleFlags, Terminal};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Fullscreen, WindowId, WindowLevel};

use crate::menu::MenuAction;
use crate::util::{open_path_or_url, unescape_ghostty_bytes};
use crate::{PhantomApp, UndoEntry, get_clipboard_text, set_clipboard_text};

/// Executes any of Ghostty 1.4.0's 88 keybind actions (plus `session_switcher`).
/// Returns `true` if the action was recognized and performed, or `false` if unrecognized
/// or not currently performable (allowing `performable:` / `end_search` to fall through).
pub(crate) fn execute_ghostty_action(
    app: &mut PhantomApp,
    win_id: WindowId,
    action: &str,
    event_loop: &ActiveEventLoop,
) -> bool {
    let trimmed = action.trim();
    if trimmed.is_empty() {
        return false;
    }
    let (cmd, arg) = trimmed
        .split_once(':')
        .map(|(c, a)| (c.trim(), a.trim()))
        .unwrap_or((trimmed, ""));

    match cmd {
        "ignore" | "unbind" => return true,
        "csi" => {
            let mut buf = b"\x1b[".to_vec();
            buf.extend_from_slice(&unescape_ghostty_bytes(arg));
            app.write_to_active_pane(win_id, &buf);
        }
        "esc" => {
            let mut buf = vec![0x1b];
            buf.extend_from_slice(&unescape_ghostty_bytes(arg));
            app.write_to_active_pane(win_id, &buf);
        }
        "text" => {
            let bytes = unescape_ghostty_bytes(arg);
            app.write_to_active_pane(win_id, &bytes);
        }
        "cursor_key" => {
            let app_cursor = app
                .active_pane_in(win_id)
                .is_some_and(|p| p.terminal.modes.app_cursor_keys);
            let suffix = match arg.to_ascii_lowercase().as_str() {
                "up" | "a" => 'A',
                "down" | "b" => 'B',
                "right" | "c" => 'C',
                "left" | "d" => 'D',
                "home" | "h" => 'H',
                "end" | "f" => 'F',
                _ => return false,
            };
            let prefix = if app_cursor { "\x1bO" } else { "\x1b[" };
            let seq = format!("{prefix}{suffix}");
            app.write_to_active_pane(win_id, seq.as_bytes());
        }
        "reset" => {
            if let Some(pane) = app.active_pane_mut_in(win_id) {
                pane.terminal.feed(b"\x1b[!p\x1b[3J\x1b[2J\x1b[H");
                pane.terminal.viewport_scroll = 0;
                pane.terminal.selection = None;
            }
            app.request_redraw_win(win_id);
        }
        "copy_to_clipboard" => {
            return app.copy_selection_in(win_id);
        }
        "paste_from_clipboard" | "paste_from_selection" => {
            let Some(txt) = get_clipboard_text() else {
                return false;
            };
            if txt.is_empty() {
                return false;
            }
            app.paste_text_into_window(win_id, &txt);
        }
        "copy_url_to_clipboard" => {
            let url = app.windows.get(&win_id).and_then(|w| w.hovered_url.clone());
            let Some(url) = url else {
                return false;
            };
            set_clipboard_text(&url);
            app.maybe_toast_app_notification(win_id, "clipboard-copy", "Copied URL to clipboard");
        }
        "copy_title_to_clipboard" => {
            let title = app
                .active_pane_in(win_id)
                .map(|p| p.terminal.title.clone())
                .unwrap_or_default();
            if title.is_empty() {
                return false;
            }
            set_clipboard_text(&title);
            app.maybe_toast_app_notification(win_id, "clipboard-copy", "Copied title to clipboard");
        }
        "increase_font_size" => {
            let delta = arg.parse::<f32>().ok().unwrap_or(1.0);
            app.adjust_window_font_size(win_id, delta, false);
        }
        "decrease_font_size" => {
            let delta = arg.parse::<f32>().ok().unwrap_or(1.0);
            app.adjust_window_font_size(win_id, -delta, false);
        }
        "reset_font_size" => {
            let target = app.default_font_size;
            app.adjust_window_font_size(win_id, target, true);
        }
        "set_font_size" => {
            let Ok(size) = arg.parse::<f32>() else {
                return false;
            };
            app.adjust_window_font_size(win_id, size, true);
        }
        "search" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.search_bar.open_bar();
                ws.ui.search_bar.query = arg.to_owned();
            }
            app.refresh_search_matches(win_id);
        }
        "search_selection" => {
            app.execute_menu_action_in(win_id, MenuAction::UseSelectionForFind, event_loop);
        }
        "navigate_search" => match arg {
            "previous" | "prev" => {
                if app
                    .windows
                    .get(&win_id)
                    .is_none_or(|w| !w.ui.search_bar.open || w.ui.search_bar.matches.is_empty())
                {
                    return false;
                }
                app.execute_menu_action_in(win_id, MenuAction::FindPrevious, event_loop);
            }
            _ => {
                if app
                    .windows
                    .get(&win_id)
                    .is_none_or(|w| !w.ui.search_bar.open || w.ui.search_bar.matches.is_empty())
                {
                    return false;
                }
                app.execute_menu_action_in(win_id, MenuAction::FindNext, event_loop);
            }
        },
        "start_search" => {
            app.execute_menu_action_in(win_id, MenuAction::Find, event_loop);
        }
        "end_search" => {
            let is_open = app.windows.get(&win_id).is_some_and(|w| w.ui.search_bar.open);
            if !is_open {
                return false;
            }
            app.execute_menu_action_in(win_id, MenuAction::HideFindBar, event_loop);
        }
        "clear_screen" => {
            app.execute_palette_action_in(win_id, PaletteAction::ClearScreen, event_loop);
        }
        "select_all" => {
            app.select_all_in(win_id);
        }
        "scroll_to_top" => {
            if let Some(p) = app.active_pane_mut_in(win_id) {
                let max_scroll = p.terminal.screen().viewport_base_abs_row();
                p.terminal.viewport_scroll = max_scroll;
            }
            app.request_redraw_win(win_id);
        }
        "scroll_to_bottom" => {
            if let Some(p) = app.active_pane_mut_in(win_id) {
                p.terminal.viewport_scroll = 0;
            }
            app.request_redraw_win(win_id);
        }
        "scroll_to_selection" => {
            let has_sel = app
                .active_pane_in(win_id)
                .is_some_and(|p| p.terminal.selection.is_some());
            if !has_sel {
                return false;
            }
            app.execute_menu_action_in(win_id, MenuAction::JumpToSelection, event_loop);
        }
        "scroll_to_row" => {
            let Ok(row) = arg.parse::<usize>() else {
                return false;
            };
            if let Some(p) = app.active_pane_mut_in(win_id) {
                let base = p.terminal.screen().viewport_base_abs_row();
                p.terminal.viewport_scroll = base.saturating_sub(row);
            }
            app.request_redraw_win(win_id);
        }
        "scroll_page_up" => {
            if let Some(p) = app.active_pane_mut_in(win_id) {
                let rows = p.terminal.rows().max(1) as isize;
                p.terminal.scroll_viewport(rows);
            }
            app.request_redraw_win(win_id);
        }
        "scroll_page_down" => {
            if let Some(p) = app.active_pane_mut_in(win_id) {
                let rows = p.terminal.rows().max(1) as isize;
                p.terminal.scroll_viewport(-rows);
            }
            app.request_redraw_win(win_id);
        }
        "scroll_page_fractional" => {
            let Ok(frac) = arg.parse::<f32>() else {
                return false;
            };
            if let Some(p) = app.active_pane_mut_in(win_id) {
                let rows = p.terminal.rows().max(1) as f32;
                // Negative fractional scrolls up (back into history), positive scrolls down.
                let delta = (-rows * frac).round() as isize;
                if delta != 0 {
                    p.terminal.scroll_viewport(delta);
                }
            }
            app.request_redraw_win(win_id);
        }
        "scroll_page_lines" => {
            let Ok(lines) = arg.parse::<isize>() else {
                return false;
            };
            if let Some(p) = app.active_pane_mut_in(win_id) {
                p.terminal.scroll_viewport(-lines);
            }
            app.request_redraw_win(win_id);
        }
        "adjust_selection" => {
            return adjust_selection_in(app, win_id, arg);
        }
        "jump_to_prompt" => {
            if arg.starts_with('-') {
                app.execute_palette_action_in(win_id, PaletteAction::JumpPrevPrompt, event_loop);
            } else {
                app.execute_palette_action_in(win_id, PaletteAction::JumpNextPrompt, event_loop);
            }
        }
        "write_scrollback_file" => {
            return write_buffer_file(app, win_id, BufferScope::Scrollback, arg);
        }
        "write_screen_file" => {
            return write_buffer_file(app, win_id, BufferScope::Screen, arg);
        }
        "write_selection_file" => {
            return write_buffer_file(app, win_id, BufferScope::Selection, arg);
        }
        "new_window" => {
            app.request_new_window(Some(win_id), None, event_loop);
        }
        "new_tab" => {
            app.new_tab_in(win_id);
        }
        "previous_tab" => {
            app.execute_menu_action_in(win_id, MenuAction::PreviousTab, event_loop);
        }
        "next_tab" => {
            app.execute_menu_action_in(win_id, MenuAction::NextTab, event_loop);
        }
        "last_tab" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                let last = ws.ui.layout.tabs.len().saturating_sub(1);
                ws.ui.layout.select_tab(last);
            }
            app.sync_pane_grid_sizes(win_id);
            app.sync_menu_checks(win_id);
            app.request_redraw_win(win_id);
        }
        "goto_tab" => {
            if let Ok(n) = arg.parse::<usize>()
                && n > 0
                && let Some(ws) = app.windows.get_mut(&win_id)
            {
                let idx = (n - 1).min(ws.ui.layout.tabs.len().saturating_sub(1));
                ws.ui.layout.select_tab(idx);
            } else {
                return false;
            }
            app.sync_pane_grid_sizes(win_id);
            app.sync_menu_checks(win_id);
            app.request_redraw_win(win_id);
        }
        "move_tab" => {
            let delta = arg.parse::<isize>().ok().unwrap_or(1);
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.layout.move_tab(delta);
            }
            app.request_redraw_win(win_id);
        }
        "move_tab_to_new_window" => {
            app.move_active_tab_to_new_window(win_id, event_loop);
        }
        "toggle_tab_overview" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.toggle_tab_overview();
            }
            app.request_redraw_win(win_id);
        }
        "prompt_surface_title" => {
            app.execute_menu_action_in(win_id, MenuAction::ChangeTerminalTitle, event_loop);
        }
        "prompt_tab_title" => {
            app.execute_menu_action_in(win_id, MenuAction::ChangeTabTitle, event_loop);
        }
        "prompt_window_title" => {
            #[cfg(target_os = "macos")]
            {
                let cur = app
                    .windows
                    .get(&win_id)
                    .and_then(|w| w.window_title_override.clone())
                    .or_else(|| app.config.window_title.clone())
                    .unwrap_or_else(|| "Phantom".to_owned());
                if let Some(next) = crate::macos_menu::prompt_text_dialog(
                    "Change Window Title",
                    "Enter a new title for the current window:",
                    &cur,
                ) && let Some(ws) = app.windows.get_mut(&win_id)
                {
                    ws.window_title_override = if next.is_empty() {
                        None
                    } else {
                        ws.window.set_title(&next);
                        Some(next)
                    };
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = &arg;
        }
        "set_surface_title" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                let pid = ws.ui.layout.active_pane();
                if let Some(p) = ws.panes.get_mut(&pid) {
                    p.terminal.title = arg.to_owned();
                }
                if ws.window_title_override.is_none() && app.config.window_title.is_none() {
                    ws.window
                        .set_title(&crate::format_window_title(arg, ws.bell_title_marker));
                }
            }
            app.request_redraw_win(win_id);
        }
        "set_tab_title" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                let idx = ws.ui.layout.active_tab;
                if let Some(tab) = ws.ui.layout.tabs.get_mut(idx) {
                    let tab_id = tab.id;
                    if arg.is_empty() {
                        ws.custom_tab_titles.remove(&tab_id);
                    } else {
                        tab.title = arg.to_owned();
                        ws.custom_tab_titles.insert(tab_id);
                    }
                }
            }
            app.request_redraw_win(win_id);
        }
        "set_window_title" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.window_title_override = if arg.is_empty() {
                    None
                } else {
                    ws.window.set_title(arg);
                    Some(arg.to_owned())
                };
            }
            app.request_redraw_win(win_id);
        }
        "new_split" => {
            let (axis, insert_first) = match arg {
                "down" => (SplitAxis::Vertical, false),
                "up" => (SplitAxis::Vertical, true),
                "left" => (SplitAxis::Horizontal, true),
                "auto" => {
                    let landscape = app
                        .windows
                        .get(&win_id)
                        .and_then(|w| w.renderer.as_ref())
                        .is_none_or(|r| {
                            let (vw, vh) = r.viewport_size();
                            vw >= vh
                        });
                    if landscape {
                        (SplitAxis::Horizontal, false)
                    } else {
                        (SplitAxis::Vertical, false)
                    }
                }
                _ => (SplitAxis::Horizontal, false),
            };
            app.split_active_in(win_id, axis, insert_first);
        }
        "goto_split" => match arg {
            "previous" | "prev" => {
                app.execute_menu_action_in(win_id, MenuAction::SelectPrevSplit, event_loop)
            }
            "next" => app.execute_menu_action_in(win_id, MenuAction::SelectNextSplit, event_loop),
            "up" | "top" => {
                app.execute_menu_action_in(win_id, MenuAction::SelectSplitAbove, event_loop)
            }
            "down" | "bottom" => {
                app.execute_menu_action_in(win_id, MenuAction::SelectSplitBelow, event_loop)
            }
            "left" => app.execute_menu_action_in(win_id, MenuAction::SelectSplitLeft, event_loop),
            "right" => {
                app.execute_menu_action_in(win_id, MenuAction::SelectSplitRight, event_loop)
            }
            _ => return false,
        },
        "goto_window" => {
            if app.window_order.len() <= 1 {
                return false;
            }
            let cur = app
                .window_order
                .iter()
                .position(|&id| id == win_id)
                .unwrap_or(0);
            let next_idx = match arg {
                "previous" | "prev" => {
                    (cur + app.window_order.len() - 1) % app.window_order.len()
                }
                "next" | "" => (cur + 1) % app.window_order.len(),
                other => match other.parse::<usize>() {
                    Ok(n) if n > 0 => (n - 1).min(app.window_order.len() - 1),
                    _ => return false,
                },
            };
            let target = app.window_order[next_idx];
            app.active_window = Some(target);
            if let Some(ws) = app.windows.get(&target) {
                ws.window.focus_window();
                ws.window.request_redraw();
            }
        }
        "toggle_split_zoom" => {
            app.execute_menu_action_in(win_id, MenuAction::ZoomSplit, event_loop);
        }
        "toggle_readonly" => {
            app.execute_menu_action_in(win_id, MenuAction::ToggleReadonly, event_loop);
        }
        "resize_split" => {
            let mut parts = arg.split(',');
            let dir_name = parts.next().unwrap_or("").trim();
            let amount = parts
                .next()
                .and_then(|s| s.trim().parse::<f32>().ok())
                .unwrap_or(10.0);
            let dir = match dir_name {
                "up" => FocusDir::Up,
                "down" => FocusDir::Down,
                "left" => FocusDir::Left,
                "right" => FocusDir::Right,
                _ => return false,
            };
            let delta = if let Some(ws) = app.windows.get(&win_id)
                && let Some(r) = &ws.renderer
            {
                let (vw, vh) = r.viewport_size();
                let dim = match dir {
                    FocusDir::Left | FocusDir::Right => vw.max(1) as f32,
                    FocusDir::Up | FocusDir::Down => vh.max(1) as f32,
                };
                (amount / dim).clamp(0.01, 0.35)
            } else {
                0.05
            };
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.layout.resize_active_split(dir, delta);
            }
            app.sync_pane_grid_sizes(win_id);
            app.request_redraw_win(win_id);
        }
        "equalize_splits" => {
            app.execute_menu_action_in(win_id, MenuAction::EqualizeSplits, event_loop);
        }
        "reset_window_size" => {
            app.execute_menu_action_in(win_id, MenuAction::ReturnToDefaultSize, event_loop);
        }
        "inspector" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.inspector_open = match arg {
                    "show" => true,
                    "hide" => false,
                    _ => !ws.ui.inspector_open,
                };
            }
            app.refresh_inspector_lines(win_id);
            app.sync_menu_checks(win_id);
            app.request_redraw_win(win_id);
        }
        "show_gtk_inspector" => {
            // Clean desktop fallback: toggle built-in terminal inspector.
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.inspector_open = true;
            }
            app.refresh_inspector_lines(win_id);
            app.request_redraw_win(win_id);
        }
        "show_on_screen_keyboard" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.mobile_bar.visible = !ws.ui.mobile_bar.visible;
            }
            app.sync_pane_grid_sizes(win_id);
            app.request_redraw_win(win_id);
        }
        "open_config" => {
            app.execute_menu_action_in(win_id, MenuAction::OpenConfig, event_loop);
        }
        "reload_config" => {
            app.execute_palette_action_in(win_id, PaletteAction::ReloadConfig, event_loop);
        }
        "close_surface" => {
            app.request_close_active_pane(win_id, event_loop);
        }
        "close_tab" => match arg {
            "other" => app.close_other_tabs_in(win_id),
            "right" => app.close_tabs_right_in(win_id),
            _ => app.request_close_active_tab(win_id, event_loop),
        },
        "close_window" => {
            app.request_close_window(win_id, event_loop);
        }
        "close_all_windows" => {
            app.shutdown_and_exit(event_loop);
        }
        "toggle_maximize" => {
            if let Some(ws) = app.windows.get(&win_id) {
                ws.window.set_maximized(!ws.window.is_maximized());
            }
        }
        "toggle_fullscreen" => {
            app.toggle_fullscreen_in(win_id);
        }
        "toggle_window_decorations" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                let cur = ws
                    .decorations_override
                    .unwrap_or(!matches!(app.config.window_decoration.as_str(), "none" | "false"));
                let next = !cur;
                ws.decorations_override = Some(next);
                ws.window.set_decorations(next);
            }
            app.request_redraw_win(win_id);
        }
        "toggle_window_float_on_top" => {
            app.execute_menu_action_in(win_id, MenuAction::ToggleFloatOnTop, event_loop);
        }
        "toggle_secure_input" => {
            app.execute_menu_action_in(win_id, MenuAction::ToggleSecureInput, event_loop);
        }
        "toggle_mouse_reporting" => {
            app.mouse_reporting_enabled = !app.mouse_reporting_enabled;
            let msg = if app.mouse_reporting_enabled {
                "Mouse reporting enabled"
            } else {
                "Mouse reporting disabled"
            };
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.show_toast(msg, 1.5);
            }
            app.request_redraw_win(win_id);
        }
        "toggle_command_palette" => {
            app.execute_menu_action_in(win_id, MenuAction::CommandPalette, event_loop);
        }
        "session_switcher" => {
            app.execute_palette_action_in(win_id, PaletteAction::SessionSwitcher, event_loop);
        }
        "toggle_quick_terminal" => {
            app.toggle_quick_terminal_in(win_id);
        }
        "toggle_visibility" => {
            app.execute_menu_action_in(win_id, MenuAction::ToggleVisibility, event_loop);
        }
        "toggle_background_opacity" => {
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.window_opacity_override = if ws.window_opacity_override.is_some() {
                    None
                } else {
                    Some(1.0)
                };
            }
            app.request_redraw_win(win_id);
        }
        "check_for_updates" => {
            app.execute_menu_action_in(win_id, MenuAction::CheckForUpdates, event_loop);
        }
        "undo" => {
            app.apply_undo_in(win_id, false);
        }
        "redo" => {
            app.apply_undo_in(win_id, true);
        }
        "end_key_sequence" => {
            app.keybind_state.end_sequence();
        }
        "activate_key_table" => {
            app.keybind_state.activate_table(arg, false);
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.show_toast(format!("Key table: {arg}"), 1.5);
            }
            app.request_redraw_win(win_id);
        }
        "activate_key_table_once" => {
            app.keybind_state.activate_table(arg, true);
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui.show_toast(format!("Key table (once): {arg}"), 1.5);
            }
            app.request_redraw_win(win_id);
        }
        "deactivate_key_table" => {
            app.keybind_state.deactivate_table();
            app.request_redraw_win(win_id);
        }
        "deactivate_all_key_tables" => {
            app.keybind_state.deactivate_all_tables();
            app.request_redraw_win(win_id);
        }
        "quit" => {
            app.shutdown_and_exit(event_loop);
        }
        "crash" => {
            if std::env::var("PHANTOM_ALLOW_CRASH_ACTION").as_deref() == Ok("1") {
                panic!("explicit Ghostty `crash` action triggered");
            }
            tracing::warn!("Ghostty `crash` action ignored (set PHANTOM_ALLOW_CRASH_ACTION=1 to force)");
            if let Some(ws) = app.windows.get_mut(&win_id) {
                ws.ui
                    .show_toast("`crash` action guarded (no panic triggered)", 2.0);
            }
            app.request_redraw_win(win_id);
        }
        _ => return false,
    }
    true
}

fn adjust_selection_in(app: &mut PhantomApp, win_id: WindowId, dir: &str) -> bool {
    let Some(pane) = app.active_pane_mut_in(win_id) else {
        return false;
    };
    let rows = pane.terminal.rows().max(1);
    let cols = pane.terminal.cols().max(1);
    let total_rows = pane.terminal.screen().ring.total_rows();
    let max_abs = total_rows.saturating_sub(1);
    let base = pane.terminal.screen().viewport_base_abs_row();
    let cur = pane.terminal.screen().cursor;

    let mut sel = pane.terminal.selection.unwrap_or(Selection {
        start_abs_row: base + cur.row as usize,
        start_col: cur.col,
        end_abs_row: base + cur.row as usize,
        end_col: cur.col,
    });

    match dir.trim().to_ascii_lowercase().as_str() {
        "left" => {
            if sel.end_col > 0 {
                sel.end_col -= 1;
            } else if sel.end_abs_row > 0 {
                sel.end_abs_row -= 1;
                sel.end_col = cols - 1;
            }
        }
        "right" => {
            if sel.end_col + 1 < cols {
                sel.end_col += 1;
            } else if sel.end_abs_row < max_abs {
                sel.end_abs_row += 1;
                sel.end_col = 0;
            }
        }
        "up" => {
            sel.end_abs_row = sel.end_abs_row.saturating_sub(1);
        }
        "down" => {
            sel.end_abs_row = (sel.end_abs_row + 1).min(max_abs);
        }
        "page_up" => {
            sel.end_abs_row = sel.end_abs_row.saturating_sub(rows as usize);
        }
        "page_down" => {
            sel.end_abs_row = (sel.end_abs_row + rows as usize).min(max_abs);
        }
        "home" | "beginning_of_line" => {
            sel.end_col = 0;
        }
        "end" | "end_of_line" => {
            sel.end_col = cols - 1;
        }
        _ => return false,
    }
    pane.terminal.selection = Some(sel);
    app.request_redraw_win(win_id);
    true
}

#[derive(Clone, Copy)]
enum BufferScope {
    Scrollback,
    Screen,
    Selection,
}

fn write_buffer_file(
    app: &mut PhantomApp,
    win_id: WindowId,
    scope: BufferScope,
    raw_arg: &str,
) -> bool {
    let mut parts = raw_arg.split(',');
    let mode = parts.next().unwrap_or("open").trim().to_ascii_lowercase();
    let format = parts.next().unwrap_or("plain").trim().to_ascii_lowercase();

    let theme = app.config.theme.clone();
    let Some(pane) = app.active_pane_mut_in(win_id) else {
        return false;
    };
    let content = match scope {
        BufferScope::Selection => {
            let Some(text) = pane.terminal.selected_text() else {
                return false;
            };
            match format.as_str() {
                "html" => wrap_html(&text, theme.background, theme.foreground),
                _ => text,
            }
        }
        BufferScope::Screen => export_terminal_rows(&mut pane.terminal, false, &format, &theme),
        BufferScope::Scrollback => {
            export_terminal_rows(&mut pane.terminal, true, &format, &theme)
        }
    };

    let ext = match format.as_str() {
        "html" => "html",
        "vt" => "ansi",
        _ => "txt",
    };
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path: PathBuf = std::env::temp_dir().join(format!("phantom-buffer-{unique}.{ext}"));
    if let Err(e) = std::fs::write(&path, content.as_bytes()) {
        tracing::warn!("failed writing buffer file {}: {e}", path.display());
        return false;
    }
    let path_str = path.display().to_string();
    match mode.as_str() {
        "copy" => {
            set_clipboard_text(&path_str);
            app.maybe_toast_app_notification(
                win_id,
                "clipboard-copy",
                &format!("Saved & copied path: {path_str}"),
            );
        }
        "paste" => {
            app.paste_text_into_window(win_id, &path_str);
        }
        _ => {
            open_path_or_url(&path_str);
        }
    }
    true
}

fn export_terminal_rows(
    term: &mut Terminal,
    include_scrollback: bool,
    format: &str,
    theme: &phantom_config::themes::Theme,
) -> String {
    let cols = term.cols() as usize;
    let total = term.screen().ring.total_rows();
    let vis_rows = term.rows() as usize;
    let start_row = if include_scrollback {
        0
    } else {
        total.saturating_sub(vis_rows)
    };
    let styles = term.styles.clone();
    let mut out = String::new();

    if format == "html" {
        out.push_str(&format!(
            "<!doctype html><html><body style=\"background:{};color:{};font-family:monospace;white-space:pre;\">",
            theme.background.to_hex(),
            theme.foreground.to_hex()
        ));
    }

    for abs_row in start_row..total {
        let Some((_meta, cells)) = term.screen_mut().ring.read_row(abs_row) else {
            continue;
        };
        let line_cells: Vec<_> = cells.iter().take(cols).copied().collect();
        match format {
            "vt" => {
                let mut prev_style = 0u16;
                for c in line_cells {
                    if c.is_wide_spacer() {
                        continue;
                    }
                    if c.style_id != prev_style {
                        let st = styles.get(c.style_id);
                        out.push_str("\x1b[0");
                        if st.flags.contains(StyleFlags::BOLD) {
                            out.push_str(";1");
                        }
                        if st.flags.contains(StyleFlags::ITALIC) {
                            out.push_str(";3");
                        }
                        if let Color::Rgb(r, g, b) = st.fg {
                            out.push_str(&format!(";38;2;{r};{g};{b}"));
                        }
                        if let Color::Rgb(r, g, b) = st.bg {
                            out.push_str(&format!(";48;2;{r};{g};{b}"));
                        }
                        out.push('m');
                        prev_style = c.style_id;
                    }
                    out.push(c.as_char().unwrap_or(' '));
                }
                if prev_style != 0 {
                    out.push_str("\x1b[0m");
                }
                out.push('\n');
            }
            "html" => {
                for c in line_cells {
                    if c.is_wide_spacer() {
                        continue;
                    }
                    let ch = c.as_char().unwrap_or(' ');
                    match ch {
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        '&' => out.push_str("&amp;"),
                        other => out.push(other),
                    }
                }
                out.push('\n');
            }
            _ => {
                let mut line = String::new();
                for c in line_cells {
                    if c.is_wide_spacer() {
                        continue;
                    }
                    line.push(c.as_char().unwrap_or(' '));
                }
                out.push_str(line.trim_end());
                out.push('\n');
            }
        }
    }

    if format == "html" {
        out.push_str("</body></html>\n");
    }
    out
}

fn wrap_html(text: &str, bg: RgbColor, fg: RgbColor) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!doctype html><html><body style=\"background:{};color:{};font-family:monospace;white-space:pre;\">{escaped}</body></html>\n",
        bg.to_hex(),
        fg.to_hex()
    )
}

pub(crate) fn push_undo(ws: &mut crate::WindowState, entry: UndoEntry) {
    ws.undo_stack.push(entry);
    ws.redo_stack.clear();
}

pub(crate) fn map_fullscreen_enter(
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    non_native: &str,
    win: &winit::window::Window,
) {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowExtMacOS;
        if matches!(
            non_native.trim().to_ascii_lowercase().as_str(),
            "true" | "visible-menu" | "padded-notch"
        ) {
            win.set_simple_fullscreen(true);
            return;
        }
    }
    win.set_fullscreen(Some(Fullscreen::Borderless(None)));
}

pub(crate) fn map_fullscreen_exit(win: &winit::window::Window) {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowExtMacOS;
        if win.simple_fullscreen() {
            win.set_simple_fullscreen(false);
            return;
        }
    }
    win.set_fullscreen(None);
}

pub(crate) fn is_window_fullscreen(win: &winit::window::Window) -> bool {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowExtMacOS;
        if win.simple_fullscreen() {
            return true;
        }
    }
    win.fullscreen().is_some()
}

pub(crate) fn apply_quick_terminal_geometry(
    win: &winit::window::Window,
    position: &str,
) {
    let scale = win.scale_factor();
    let (mon_x, mon_y, mon_w, mon_h) = win
        .current_monitor()
        .or_else(|| win.primary_monitor())
        .map(|m| {
            let p = m.position().to_logical::<f64>(scale);
            let s = m.size().to_logical::<f64>(scale);
            (p.x, p.y, s.width.max(800.0), s.height.max(600.0))
        })
        .unwrap_or((0.0, 0.0, 1440.0, 900.0));

    let (w, h, x, y) = match position.trim().to_ascii_lowercase().as_str() {
        "bottom" => {
            let h = (mon_h * 0.42).max(280.0);
            (mon_w, h, mon_x, mon_y + mon_h - h)
        }
        "left" => {
            let w = (mon_w * 0.42).max(480.0);
            (w, mon_h, mon_x, mon_y)
        }
        "right" => {
            let w = (mon_w * 0.42).max(480.0);
            (w, mon_h, mon_x + mon_w - w, mon_y)
        }
        "center" => {
            let w = (mon_w * 0.72).max(760.0);
            let h = (mon_h * 0.62).max(420.0);
            (w, h, mon_x + (mon_w - w) * 0.5, mon_y + (mon_h - h) * 0.5)
        }
        _ => {
            // "top" default
            let h = (mon_h * 0.42).max(280.0);
            (mon_w, h, mon_x, mon_y)
        }
    };
    let _ = win.request_inner_size(winit::dpi::LogicalSize::new(w, h));
    win.set_outer_position(winit::dpi::LogicalPosition::new(x.round() as i32, y.round() as i32));
    win.set_window_level(WindowLevel::AlwaysOnTop);
}
