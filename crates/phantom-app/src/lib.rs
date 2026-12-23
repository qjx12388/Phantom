mod actions;
pub mod cli;
pub mod ipc;
pub mod keybinds;
#[cfg(target_os = "macos")]
mod macos_menu;
pub mod menu;
pub mod util;
pub mod workspace_store;

use std::collections::{HashMap, HashSet};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::io::Read;
use std::path::PathBuf;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(not(target_os = "macos"))]
use actions::apply_quick_terminal_geometry;
use actions::{
    execute_ghostty_action, is_window_fullscreen, map_fullscreen_enter, map_fullscreen_exit,
    push_undo,
};
use keybinds::{KeybindMatch, KeybindState, format_ghostty_trigger, format_physical_trigger};
use menu::MenuAction;
use phantom_config::ghostty::{apply_ghostty_cli_args, apply_ghostty_config_str};
use phantom_config::themes::{builtin_themes, by_name, resolve_theme};
use phantom_config::watcher::ConfigWatcher;
use phantom_config::{Config, CursorShape, SshProfile};
use phantom_gpu::{
    AlphaBlending, BackgroundImageFit, BackgroundImagePosition, PaneRenderExtras, PaneRenderView,
    Renderer, SearchHighlightRange, UiRectInstance, UiTextRun,
};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use phantom_pty::{FullSpawnOptions, LocalPty};
use phantom_ssh::known_hosts::HostKeyPolicy;
use phantom_ssh::{SshAuthMethod, SshClient, SshShellEvent, SshWriteCmd};
use phantom_sync::{
    DeviceIdentity, Namespace, PeerTrust, SessionSummary, StateStore, SyncClientConn, SyncMessage,
    connect_quic, connect_ws, smart_connect,
};
use phantom_ui::anim::Spring;
use phantom_ui::layout::{FocusDir, PaneId, SplitAxis, Tab};
use phantom_ui::mobile_bar::{MobileBar, MobileKey};
use phantom_ui::palette::{CustomPaletteEntry, PaletteAction, PaletteCommand};
use phantom_ui::switcher::{SwitcherEntry, SwitcherTarget};
use phantom_ui::{
    ConfirmDialog, ConfirmDialogHit, InspectorHit, OverlayListHit, PaneScrollInfo, ProgressState,
    ResizeOverlayMode, ResizeOverlayPosition, SearchBarHit, TabBarHit, TabContextAction,
    TabContextMenuHit, TabDragVisual, UiState,
};
use phantom_vt::protocols::{
    KeyEventKind, KeyMods, KittyKeyboardFlags, MouseButtonKind, TermKey, encode_key_event_full,
    encode_mouse_event,
};
use phantom_vt::{GraphemeWidthMethod, MouseTrackingMode, ProgressReport, Selection, Terminal};
use tokio::sync::mpsc as tokio_mpsc;
use tracing::{info, warn};
use util::{
    base64_decode, base64_encode, build_render_style_options, decode_input_entry,
    detect_link_at_with_rules, is_unsafe_paste, map_pointer_shape, open_path_or_url,
    parse_command_line, parse_osc7_cwd, play_bell_audio, send_desktop_notification,
    sync_terminal_theme, visible_row_text, word_bounds_at,
};
use workspace_store::{
    MAX_SAVED_ALT_BYTES, MAX_SAVED_SCROLLBACK_LINES, MAX_SAVED_VT_BYTES, SavedPane, SavedPaneKind,
    SavedTab, SavedWindow, WorkspaceSnapshot, build_restore_replay_bytes, bundles_sorted_recent,
    encode_split_tree, encode_vt_blob, find_bundle, load_store, now_unix_secs,
    rebuild_layout_from_saved, save_store_atomic, should_prompt_restore_for_mode, upsert_bundle,
};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey};
#[cfg(target_os = "macos")]
use winit::keyboard::ModifiersKeyState;
#[cfg(target_os = "macos")]
use winit::platform::macos::{OptionAsAlt, WindowAttributesExtMacOS, WindowExtMacOS};
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

fn key_without_modifiers_compat(event: &winit::event::KeyEvent) -> Key {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    {
        event.key_without_modifiers()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        event.logical_key.clone()
    }
}
use winit::window::{CursorIcon, UserAttentionType, Window, WindowId, WindowLevel};

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
const WINDOW_ICON_RGBA: &[u8] = include_bytes!("../../../assets/icons/window_icon_64.rgba");

const SYNC_OUTPUT_TIMEOUT: Duration = Duration::from_millis(200);
const RESIZE_SYNC_DEBOUNCE: Duration = Duration::from_millis(80);

static GLOBAL_MOBILE_INSETS: Mutex<(f32, f32, f32, f32)> = Mutex::new((0.0, 0.0, 0.0, 0.0));
static GLOBAL_PROXY: OnceLock<Mutex<Option<EventLoopProxy<AppEvent>>>> = OnceLock::new();

pub fn set_mobile_safe_insets(top: f32, bottom: f32, left: f32, right: f32) {
    if let Ok(mut g) = GLOBAL_MOBILE_INSETS.lock() {
        *g = (top, bottom, left, right);
    }
    if let Some(lock) = GLOBAL_PROXY.get()
        && let Ok(guard) = lock.lock()
        && let Some(proxy) = &*guard
    {
        let _ = proxy.send_event(AppEvent::Redraw);
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn dispatch_menu_action(action: MenuAction) {
    if let Some(lock) = GLOBAL_PROXY.get()
        && let Ok(guard) = lock.lock()
        && let Some(proxy) = &*guard
    {
        let _ = proxy.send_event(AppEvent::MenuAction(action));
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub config_path: Option<PathBuf>,
    pub theme_override: Option<String>,
    pub connect_addr: Option<String>,
    pub attach_session: Option<u64>,
    pub ssh_profile: Option<String>,
    pub shell_override: Option<String>,
}

/// Strips a stale device-independent macOS Command (`SUPER`) flag left latched by
/// external `CGEventPost` callers when neither L/R Command device bit nor OS Command
/// key state is active.
pub fn sanitize_macos_modifiers(
    mut state: ModifiersState,
    lsuper_pressed: bool,
    rsuper_pressed: bool,
    os_cmd_active: bool,
) -> ModifiersState {
    if state.super_key() && !lsuper_pressed && !rsuper_pressed && !os_cmd_active {
        state.remove(ModifiersState::SUPER);
    }
    state
}

/// Compute the next smooth-scroll spring pixel offset after a viewport scroll step.
/// Returns `None` when smooth scrolling is disabled, no scroll happened, or the viewport
/// is at/reaches either scroll boundary (bottom `0` or top `max_scroll`), preventing
/// rubber-band overscroll bounce.
pub fn next_smooth_scroll_offset(
    current_offset: f32,
    smooth_scroll: bool,
    before: usize,
    after: usize,
    max_scroll: usize,
) -> Option<f32> {
    let actual_delta = after as isize - before as isize;
    if !smooth_scroll || actual_delta == 0 || after == 0 || after >= max_scroll {
        return None;
    }
    Some((current_offset + (actual_delta as f32) * 8.0).clamp(-48.0, 48.0))
}

/// Computes how many scrollback lines to scroll per tick while drag-selecting near or
/// beyond the top/bottom edges of the active terminal grid. Positive scrolls up into
/// scrollback; negative scrolls down toward the live bottom.
pub fn selection_autoscroll_lines(
    mouse_y: f32,
    pane_top: f32,
    grid_bottom: f32,
    viewport_h: f32,
    cell_h: f32,
    scale: f32,
) -> isize {
    if cell_h <= 0.0 || grid_bottom <= pane_top || viewport_h <= 0.0 {
        return 0;
    }
    let edge = (4.0 * scale.max(1.0)).min(cell_h.max(1.0) * 0.35);
    let top_trigger = pane_top.max(edge);
    let bottom_trigger = grid_bottom.min(viewport_h - edge);
    if top_trigger >= bottom_trigger {
        return 0;
    }
    if mouse_y < top_trigger {
        let overshoot = (top_trigger - mouse_y).max(0.0);
        (1 + (overshoot / (cell_h.max(8.0) * 1.5)) as isize).min(8)
    } else if mouse_y >= bottom_trigger {
        let overshoot = (mouse_y - bottom_trigger).max(0.0);
        -(1 + (overshoot / (cell_h.max(8.0) * 1.5)) as isize).min(8)
    } else {
        0
    }
}

/// Applies a left mouse click to terminal selection state. Shift+Click extends an
/// existing selection across scrollback pages; returns `(selection, keep_selecting)`.
pub fn apply_selection_click(
    existing: Option<Selection>,
    shift_held: bool,
    click_count: u8,
    abs_row: usize,
    col: u16,
    word_bounds: (u16, u16),
    max_col: u16,
) -> (Selection, bool) {
    if shift_held
        && click_count == 1
        && let Some(mut sel) = existing
    {
        sel.end_abs_row = abs_row;
        sel.end_col = col;
        return (sel, true);
    }
    let sel = match click_count {
        2 => Selection {
            start_abs_row: abs_row,
            start_col: word_bounds.0,
            end_abs_row: abs_row,
            end_col: word_bounds.1,
        },
        3 => Selection {
            start_abs_row: abs_row,
            start_col: 0,
            end_abs_row: abs_row,
            end_col: max_col,
        },
        _ => Selection {
            start_abs_row: abs_row,
            start_col: col,
            end_abs_row: abs_row,
            end_col: col,
        },
    };
    (sel, click_count == 1)
}

/// Returns the target tab index for a horizontal drag based on tab center X coordinates.
pub fn tab_drag_target_index(drag_x: f32, tab_centers: &[f32]) -> Option<usize> {
    if tab_centers.is_empty() {
        return None;
    }
    for (idx, &center) in tab_centers.iter().enumerate() {
        if drag_x < center {
            return Some(idx);
        }
    }
    Some(tab_centers.len() - 1)
}

/// Returns true once a dragged tab leaves the tab strip vertically by Chrome's detach margin.
pub fn tab_drag_is_detached(mouse_y: f32, strip_top: f32, strip_bottom: f32, scale: f32) -> bool {
    let thresh = 28.0 * scale.max(1.0);
    mouse_y < strip_top - thresh || mouse_y > strip_bottom + thresh
}

/// Finds the first candidate window whose top drop band `(x, y, w, h)` contains `(screen_x, screen_y)`.
pub fn find_merge_target_window(
    screen_x: f64,
    screen_y: f64,
    candidates: &[(usize, f64, f64, f64, f64)],
) -> Option<usize> {
    candidates.iter().find_map(|&(id, x, y, w, h)| {
        (screen_x >= x && screen_x <= x + w && screen_y >= y && screen_y <= y + h).then_some(id)
    })
}

pub fn select_spawn_command<'a>(
    use_initial_cmd: bool,
    exec_command: Option<&'a str>,
    initial_command: Option<&'a str>,
    shell_override: Option<&'a str>,
    config_shell: Option<&'a str>,
) -> Option<&'a str> {
    if use_initial_cmd {
        exec_command
            .or(initial_command)
            .or(shell_override)
            .or(config_shell)
    } else {
        shell_override.or(config_shell)
    }
}

pub fn format_effective_config(
    config_path: Option<&std::path::Path>,
    theme_override: Option<&str>,
) -> String {
    let mut cfg = Config::load_or_default(config_path);
    if let Some(name) = theme_override
        && let Some(t) = resolve_theme(name, None, true)
    {
        cfg.theme = t;
    }
    cfg.format_ghostty_config()
}

pub enum AppEvent {
    PtyData { pane_id: PaneId, bytes: Vec<u8> },
    PtyExited { pane_id: PaneId },
    ConfigReloaded(Box<Config>),
    SyncConnected { conn: SyncClientConn },
    SyncIncoming(SyncMessage),
    SyncDisconnected(String),
    MenuAction(MenuAction),
    IpcAction(String),
    GlobalHotkey(String),
    Redraw,
}

pub(crate) enum PaneBackend {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    Local(Arc<LocalPty>),
    Remote {
        session_id: u64,
    },
    Ssh(tokio_mpsc::UnboundedSender<SshWriteCmd>),
    Disconnected,
}

impl PaneBackend {
    fn is_live(&self) -> bool {
        !matches!(self, PaneBackend::Disconnected)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum UndoEntry {
    TerminalTitle {
        pane_id: PaneId,
        prev: String,
    },
    TabTitle {
        tab_idx: usize,
        prev: String,
    },
    FontSize {
        prev: f32,
    },
}

pub(crate) struct PaneState {
    pub(crate) terminal: Terminal,
    pub(crate) backend: PaneBackend,
    pub(crate) initial_cwd: Option<PathBuf>,
    pub(crate) ssh_profile: Option<SshProfile>,
    pub(crate) last_cols: u16,
    pub(crate) last_rows: u16,
    pub(crate) readonly: bool,
    pub(crate) last_bell_count: u64,
    pub(crate) last_pointer_shape: Option<String>,
    pub(crate) active_cmd_block_id: Option<u64>,
    pub(crate) active_cmd_started_at: Option<Instant>,
    pub(crate) last_notified_cmd_id: u64,
}

pub(crate) struct WindowState {
    pub(crate) window: Arc<Window>,
    pub(crate) renderer: Option<Renderer>,
    pub(crate) ui: UiState,
    pub(crate) panes: HashMap<PaneId, PaneState>,
    pub(crate) window_font_size: f32,
    pub(crate) window_opacity_override: Option<f32>,
    pub(crate) decorations_override: Option<bool>,
    pub(crate) window_title_override: Option<String>,
    pub(crate) custom_tab_titles: HashSet<phantom_ui::layout::TabId>,
    pub(crate) modifiers: ModifiersState,
    pub(crate) left_alt_down: bool,
    pub(crate) right_alt_down: bool,
    pub(crate) mouse_pos: (f32, f32),
    pub(crate) selecting: bool,
    pub(crate) next_selection_autoscroll_at: Option<Instant>,
    pub(crate) dragging_sash: Option<usize>,
    pub(crate) dragging_scrollbar: Option<PaneId>,
    pub(crate) dragging_overlay_scrollbar: bool,
    pub(crate) overlay_scroll_accum: f32,
    pub(crate) last_click_time: Option<Instant>,
    pub(crate) last_click_pos: (f32, f32),
    pub(crate) click_count: u8,
    pub(crate) hovered_hyperlink_id: Option<u16>,
    pub(crate) hovered_url: Option<String>,
    pub(crate) focused: bool,
    pub(crate) shader_enabled: bool,
    pub(crate) last_touch_y: Option<f32>,
    pub(crate) ime_preedit: String,
    pub(crate) ime_cursor: Option<(usize, usize)>,
    pub(crate) last_ime_area: Option<(i32, i32, u32, u32)>,
    pub(crate) float_on_top: bool,
    pub(crate) quick_terminal: bool,
    pub(crate) saved_normal_size: Option<(f64, f64)>,
    pub(crate) saved_normal_pos: Option<(i32, i32)>,
    pub(crate) default_window_size: (f64, f64),
    pub(crate) sync_output_deadline: Option<Instant>,
    pub(crate) pending_resize_sync_at: Option<Instant>,
    pub(crate) pending_close_pane: Option<PaneId>,
    pub(crate) pending_close_tab_idx: Option<usize>,
    pub(crate) pending_close_window: bool,
    pub(crate) pending_paste_text: Option<String>,
    pub(crate) pending_restore_snapshot: Option<WorkspaceSnapshot>,
    pub(crate) active_mouse_button: Option<MouseButtonKind>,
    pub(crate) dragging_tab: Option<TabDragState>,
    pub(crate) last_tab_strip_click: Option<(Instant, (f32, f32))>,
    pub(crate) tab_wheel_accum: f32,
    pub(crate) bell_title_marker: bool,
    pub(crate) undo_stack: Vec<UndoEntry>,
    pub(crate) redo_stack: Vec<UndoEntry>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TabDragState {
    pub(crate) tab_idx: usize,
    pub(crate) start_x: f32,
    pub(crate) start_y: f32,
    pub(crate) dragging: bool,
    pub(crate) detaching: bool,
}

struct PendingMovedTab {
    tab: Tab,
    panes: HashMap<PaneId, PaneState>,
    inherited_font_size: f32,
    custom_title: bool,
    drop_position: Option<(f64, f64)>,
}

enum WindowInitMode {
    Fresh,
    MovedTab(PendingMovedTab),
    Restored(SavedWindow),
}

pub struct PhantomApp {
    opts: LaunchOptions,
    ghostty_cli_args: Vec<String>,
    exec_command: Option<String>,
    startup_action: Option<String>,
    pub(crate) config: Config,
    pub(crate) default_font_size: f32,
    theme_spec: Option<String>,
    dark_mode: bool,
    pub(crate) windows: HashMap<WindowId, WindowState>,
    pub(crate) window_order: Vec<WindowId>,
    pub(crate) active_window: Option<WindowId>,
    pane_to_win: HashMap<PaneId, WindowId>,
    next_global_pane_id: u64,
    initial_window_created: bool,
    quit_deadline: Option<Instant>,
    pub(crate) keybind_state: KeybindState,
    pub(crate) mouse_reporting_enabled: bool,
    remote_to_pane: HashMap<u64, PaneId>,
    remote_sessions: Vec<SessionSummary>,
    sync_conn: Option<SyncClientConn>,
    pending_remote_attaches: Vec<(WindowId, PaneId, u64)>,
    workspace_store_path: PathBuf,
    state_store: StateStore,
    identity: DeviceIdentity,
    runtime: tokio::runtime::Runtime,
    proxy: EventLoopProxy<AppEvent>,
    ipc_socket_path: Option<PathBuf>,
    _watcher: Option<ConfigWatcher>,
    start_time: Instant,
    last_anim_tick: Instant,
    next_blink_at: Instant,
    cursor_blink_on: bool,
    secure_input: bool,
    manual_secure_input: bool,
    #[cfg(target_os = "macos")]
    mac_menu: Option<macos_menu::MacMenuState>,
    #[cfg(target_os = "macos")]
    global_hotkeys: macos_menu::GlobalHotkeyManager,
}

impl PhantomApp {
    pub fn run_with_event_loop(
        event_loop: EventLoop<AppEvent>,
        opts: LaunchOptions,
    ) -> Result<(), Box<dyn std::error::Error>> {
        Self::run_with_cli(event_loop, opts, Vec::new(), None, None)
    }

    pub fn run_with_cli(
        event_loop: EventLoop<AppEvent>,
        opts: LaunchOptions,
        ghostty_cli_args: Vec<String>,
        exec_command: Option<String>,
        startup_action: Option<String>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let proxy = event_loop.create_proxy();
        let lock = GLOBAL_PROXY.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = lock.lock() {
            *g = Some(proxy.clone());
        }
        let mut app = Self::new(opts, proxy);
        app.apply_cli_overrides(ghostty_cli_args, exec_command, startup_action);
        event_loop.run_app(&mut app)?;
        Ok(())
    }

    pub fn apply_cli_overrides(
        &mut self,
        ghostty_args: Vec<String>,
        exec_command: Option<String>,
        startup_action: Option<String>,
    ) {
        if !ghostty_args.is_empty() {
            if let Err(errs) = apply_ghostty_cli_args(&ghostty_args, &mut self.config) {
                warn!("CLI Ghostty override error(s): {}", errs.join("; "));
            }
            self.ghostty_cli_args = ghostty_args;
            self.default_font_size = self.config.font_size;
            self.theme_spec = self
                .config
                .ghostty_options
                .get("theme")
                .and_then(|v| v.last().cloned())
                .or_else(|| self.opts.theme_override.clone());
            self.keybind_state.rebuild_from_config(&self.config);
        }
        self.exec_command = exec_command;
        if self.exec_command.is_some() {
            self.config.quit_after_last_window_closed = true;
            self.config.quit_after_last_window_closed_delay_ms = None;
        }
        self.startup_action = startup_action;
    }

    pub fn new(opts: LaunchOptions, proxy: EventLoopProxy<AppEvent>) -> Self {
        let mut config = Config::load_or_default(opts.config_path.as_deref());
        if !config.ghostty_unknown_keys.is_empty() {
            warn!(
                "Ignoring unknown Ghostty config key(s): {}",
                config.ghostty_unknown_keys.join(", ")
            );
        }
        let theme_spec = opts.theme_override.clone().or_else(|| {
            config
                .ghostty_options
                .get("theme")
                .and_then(|v| v.last().cloned())
        });
        let dark_mode = true;
        if let Some(name) = &opts.theme_override
            && let Some(t) = resolve_theme(name, None, dark_mode)
        {
            config.theme = t;
        }
        if let Some(addr) = &opts.connect_addr {
            config.sync.enabled = true;
            if addr.starts_with("ws://") || addr.starts_with("wss://") {
                config.sync.ws_fallback_url = Some(addr.clone());
                config.sync.lan_addr = None;
            } else {
                config.sync.lan_addr = Some(addr.clone());
            }
        }

        let data_dir = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("phantom");
        let workspace_store_path = data_dir.join("workspaces.toml");
        let identity = DeviceIdentity::load_or_generate(&data_dir.join("identity.key"))
            .unwrap_or_else(|_| DeviceIdentity::generate());
        let state_store =
            StateStore::load_or_new(&data_dir.join("client-state.bin"), identity.device_id());

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("create tokio runtime");

        let cfg_path = Config::resolve_active_config_path(opts.config_path.as_deref());
        let proxy_cfg = proxy.clone();
        let watcher = ConfigWatcher::start(cfg_path, move |updated| {
            let _ = proxy_cfg.send_event(AppEvent::ConfigReloaded(Box::new(updated)));
        })
        .ok();

        let mut keybind_state = KeybindState::default();
        keybind_state.rebuild_from_config(&config);
        let default_font_size = config.font_size;
        let mouse_reporting_enabled = config.mouse_reporting;

        let app = Self {
            opts,
            ghostty_cli_args: Vec::new(),
            exec_command: None,
            startup_action: None,
            config,
            default_font_size,
            theme_spec,
            dark_mode,
            windows: HashMap::new(),
            window_order: Vec::new(),
            active_window: None,
            pane_to_win: HashMap::new(),
            next_global_pane_id: 1,
            initial_window_created: false,
            quit_deadline: None,
            keybind_state,
            mouse_reporting_enabled,
            remote_to_pane: HashMap::new(),
            remote_sessions: Vec::new(),
            sync_conn: None,
            pending_remote_attaches: Vec::new(),
            workspace_store_path,
            state_store,
            identity,
            runtime,
            proxy,
            ipc_socket_path: None,
            _watcher: watcher,
            start_time: Instant::now(),
            last_anim_tick: Instant::now(),
            next_blink_at: Instant::now() + Duration::from_millis(530),
            cursor_blink_on: true,
            secure_input: false,
            manual_secure_input: false,
            #[cfg(target_os = "macos")]
            mac_menu: None,
            #[cfg(target_os = "macos")]
            global_hotkeys: macos_menu::GlobalHotkeyManager::new(),
        };

        if app.config.sync.enabled {
            app.connect_sync_daemon();
        }
        app
    }

    fn alloc_pane_id(&mut self) -> PaneId {
        let id = PaneId(self.next_global_pane_id);
        self.next_global_pane_id += 1;
        id
    }

    fn compute_default_window_size(&self) -> (f64, f64) {
        let init_w = if self.config.window_width > 0 {
            (self.config.window_width as f64 * (self.config.font_size as f64 * 0.62)
                + (self.config.padding_left as f64 + self.config.padding_right as f64))
                .max(360.0)
        } else {
            1180.0
        };
        let init_h = if self.config.window_height > 0 {
            (self.config.window_height as f64 * (self.config.font_size as f64 * 1.35)
                + (self.config.padding_top as f64 + self.config.padding_bottom as f64))
                .max(240.0)
        } else {
            760.0
        };
        (init_w, init_h)
    }

    fn create_window_internal(
        &mut self,
        event_loop: &ActiveEventLoop,
        source_win: Option<WindowId>,
        mode: WindowInitMode,
        is_initial: bool,
    ) -> Option<WindowId> {
        let (moved_tab, restored_win) = match mode {
            WindowInitMode::Fresh => (None, None),
            WindowInitMode::MovedTab(m) => (Some(m), None),
            WindowInitMode::Restored(s) => (None, Some(s)),
        };
        let is_restored = restored_win.is_some();
        let inherited_cwd = if !is_restored
            && moved_tab.is_none()
            && self.config.window_inherit_working_directory
        {
            source_win.and_then(|sw| self.active_cwd_in(sw))
        } else {
            None
        };
        let inherited_font = moved_tab
            .as_ref()
            .map(|m| m.inherited_font_size)
            .or_else(|| restored_win.as_ref().map(|s| s.font_size.clamp(7.0, 72.0)))
            .or_else(|| {
                if self.config.window_inherit_font_size {
                    source_win.and_then(|sw| self.windows.get(&sw).map(|w| w.window_font_size))
                } else {
                    None
                }
            })
            .unwrap_or(self.config.font_size);
        let default_window_size = restored_win
            .as_ref()
            .map(|s| (s.width.clamp(320.0, 8192.0), s.height.clamp(200.0, 8192.0)))
            .unwrap_or_else(|| self.compute_default_window_size());
        let init_title = restored_win
            .as_ref()
            .and_then(|s| s.title_override.as_deref())
            .or(self.config.window_title.as_deref())
            .unwrap_or("Phantom");
        let init_decorations = restored_win
            .as_ref()
            .and_then(|s| s.decorations_override)
            .unwrap_or(!matches!(
                self.config.window_decoration.as_str(),
                "none" | "false"
            ));
        let init_maximized = restored_win
            .as_ref()
            .map(|s| s.maximized)
            .unwrap_or(self.config.maximize);
        let transparent = self.config.opacity < 1.0 || self.config.background_blur;
        #[allow(unused_mut)]
        let mut attrs = Window::default_attributes()
            .with_title(init_title)
            .with_transparent(transparent)
            .with_blur(self.config.background_blur)
            .with_decorations(init_decorations)
            .with_maximized(init_maximized)
            .with_inner_size(winit::dpi::LogicalSize::new(
                default_window_size.0,
                default_window_size.1,
            ));
        if let Some(wt) = map_winit_theme(&self.config.window_theme) {
            attrs = attrs.with_theme(Some(wt));
        }
        #[cfg(target_os = "macos")]
        {
            attrs = attrs
                .with_has_shadow(self.config.macos_window_shadow)
                .with_option_as_alt(parse_option_as_alt(&self.config.macos_option_as_alt));
            match self.config.macos_titlebar_style.as_str() {
                "hidden" => attrs = attrs.with_titlebar_hidden(true),
                "transparent" | "tabs" => attrs = attrs.with_titlebar_transparent(true),
                _ => {}
            }
            if self.config.macos_window_buttons == "hidden" {
                attrs = attrs.with_titlebar_buttons_hidden(true);
            }
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Ok(icon) = winit::window::Icon::from_rgba(WINDOW_ICON_RGBA.to_vec(), 64, 64) {
            attrs = attrs.with_window_icon(Some(icon));
        }

        let win = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                warn!("failed to create window: {e}");
                return None;
            }
        };
        win.set_ime_allowed(true);
        if let Some(drop_pos) = moved_tab.as_ref().and_then(|m| m.drop_position) {
            win.set_outer_position(winit::dpi::PhysicalPosition::new(
                (drop_pos.0 - 120.0).max(0.0) as i32,
                (drop_pos.1 - 20.0).max(0.0) as i32,
            ));
        } else if let Some(ref s) = restored_win {
            if let (Some(px), Some(py)) = (s.x, s.y) {
                win.set_outer_position(winit::dpi::LogicalPosition::new(px, py));
            }
        } else if self.windows.is_empty()
            && let (Some(px), Some(py)) =
                (self.config.window_position_x, self.config.window_position_y)
        {
            win.set_outer_position(winit::dpi::LogicalPosition::new(px, py));
        }
        if let Some(wt) = win.theme() {
            self.update_system_dark_mode(matches!(wt, winit::window::Theme::Dark));
        }
        if !is_restored && self.config.fullscreen {
            map_fullscreen_enter(&self.config.macos_non_native_fullscreen, &win);
        }

        let win_id = win.id();
        let mut ui = UiState::default();
        ui.palette.show_all_entries = !self.config.command_palette_cleared;
        let mut restored_custom_titles = HashSet::new();
        let mut restored_panes: Vec<(PaneId, SavedPane)> = Vec::new();
        if let Some(ref moved) = moved_tab {
            ui.layout.tabs = vec![moved.tab.clone()];
            ui.layout.active_tab = 0;
        } else if let Some(ref saved) = restored_win {
            let (layout, custom_ids, panes) =
                rebuild_layout_from_saved(&saved.tabs, saved.active_tab, &mut || {
                    self.alloc_pane_id()
                });
            ui.layout = layout;
            restored_custom_titles = custom_ids;
            restored_panes = panes;
        } else {
            let new_id = self.alloc_pane_id();
            ui.layout.set_initial_pane_id(new_id);
        }

        let sz = win.inner_size();
        let scale = win.scale_factor() as f32;
        let renderer = match Renderer::new(
            win.clone(),
            sz.width,
            sz.height,
            &self.config.font_family,
            inherited_font,
            scale,
        ) {
            Ok(r) => Some(r),
            Err(e) => {
                warn!("wgpu init failed: {e}");
                None
            }
        };

        let float_on_top = restored_win.as_ref().is_some_and(|s| s.float_on_top);
        if float_on_top {
            win.set_window_level(WindowLevel::AlwaysOnTop);
        }
        let ws = WindowState {
            window: win,
            renderer,
            ui,
            panes: HashMap::new(),
            window_font_size: inherited_font,
            window_opacity_override: restored_win.as_ref().and_then(|s| s.opacity_override),
            decorations_override: restored_win.as_ref().and_then(|s| s.decorations_override),
            window_title_override: restored_win.as_ref().and_then(|s| s.title_override.clone()),
            custom_tab_titles: restored_custom_titles,
            modifiers: ModifiersState::empty(),
            left_alt_down: false,
            right_alt_down: false,
            mouse_pos: (0.0, 0.0),
            selecting: false,
            next_selection_autoscroll_at: None,
            dragging_sash: None,
            dragging_scrollbar: None,
            dragging_overlay_scrollbar: false,
            overlay_scroll_accum: 0.0,
            last_click_time: None,
            last_click_pos: (0.0, 0.0),
            click_count: 0,
            hovered_hyperlink_id: None,
            hovered_url: None,
            focused: true,
            shader_enabled: false,
            last_touch_y: None,
            ime_preedit: String::new(),
            ime_cursor: None,
            last_ime_area: None,
            float_on_top,
            quick_terminal: false,
            saved_normal_size: None,
            saved_normal_pos: None,
            default_window_size,
            sync_output_deadline: None,
            pending_resize_sync_at: None,
            pending_close_pane: None,
            pending_close_tab_idx: None,
            pending_close_window: false,
            pending_paste_text: None,
            pending_restore_snapshot: None,
            active_mouse_button: None,
            dragging_tab: None,
            last_tab_strip_click: None,
            tab_wheel_accum: 0.0,
            bell_title_marker: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        };

        self.quit_deadline = None;
        self.windows.insert(win_id, ws);
        self.window_order.push(win_id);
        self.active_window = Some(win_id);

        let had_moved_tab = moved_tab.is_some();
        if let Some(moved) = moved_tab {
            let mut moved_ids = Vec::new();
            moved.tab.root.collect_panes(&mut moved_ids);
            if let Some(ws_mut) = self.windows.get_mut(&win_id) {
                ws_mut.panes = moved.panes;
                if moved.custom_title {
                    ws_mut.custom_tab_titles.insert(moved.tab.id);
                }
            }
            for pid in moved_ids {
                self.pane_to_win.insert(pid, win_id);
            }
        }

        self.apply_config_to_window(win_id);
        let mut init_grid: Option<(u16, u16)> = None;
        if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(r) = &ws.renderer
        {
            let m = r.atlas.metrics();
            let s = ws.window.scale_factor();
            let cell_w_log = (m.cell_w as f64 / s).max(1.0);
            let cell_h_log = (m.cell_h as f64 / s).max(1.0);
            let tab_h_log = if self
                .config
                .window_show_tab_bar
                .eq_ignore_ascii_case("always")
            {
                32.0
            } else {
                0.0
            };
            let pad_x_log = (self.config.padding_left + self.config.padding_right) as f64;
            let pad_y_log = (self.config.padding_top + self.config.padding_bottom) as f64;
            if !is_restored && (self.config.window_width > 0 || self.config.window_height > 0) {
                let target_w = if self.config.window_width > 0 {
                    (self.config.window_width as f64) * cell_w_log + pad_x_log
                } else {
                    ws.default_window_size.0
                };
                let target_h = if self.config.window_height > 0 {
                    (self.config.window_height as f64) * cell_h_log + pad_y_log + tab_h_log
                } else {
                    ws.default_window_size.1
                };
                ws.default_window_size = (target_w.max(320.0), target_h.max(200.0));
                let _ = ws.window.request_inner_size(winit::dpi::LogicalSize::new(
                    ws.default_window_size.0,
                    ws.default_window_size.1,
                ));
                let cols = ((ws.default_window_size.0 - pad_x_log) / cell_w_log)
                    .floor()
                    .max(4.0) as u16;
                let rows = ((ws.default_window_size.1 - pad_y_log - tab_h_log) / cell_h_log)
                    .floor()
                    .max(2.0) as u16;
                init_grid = Some((cols, rows));
            } else {
                let cur = ws.window.inner_size().to_logical::<f64>(s);
                let cols = ((cur.width - pad_x_log) / cell_w_log).floor().max(4.0) as u16;
                let rows = ((cur.height - pad_y_log - tab_h_log) / cell_h_log)
                    .floor()
                    .max(2.0) as u16;
                init_grid = Some((cols, rows));
            }
        }

        let mut pending_replays: Vec<(PaneId, Vec<u8>)> = Vec::new();
        if is_restored {
            for (pane_id, saved_pane) in restored_panes {
                if let Some(replay) = build_restore_replay_bytes(&saved_pane) {
                    pending_replays.push((pane_id, replay));
                }
                let cwd = saved_pane
                    .cwd
                    .as_deref()
                    .map(PathBuf::from)
                    .filter(|p| p.is_dir());
                match saved_pane.kind {
                    SavedPaneKind::Local => {
                        self.spawn_local_pane(win_id, pane_id, false, cwd, init_grid);
                    }
                    SavedPaneKind::Ssh => {
                        if let Some(profile) = saved_pane.ssh_profile.clone() {
                            self.spawn_ssh_pane(win_id, pane_id, profile);
                        } else {
                            self.spawn_local_pane(win_id, pane_id, false, cwd, init_grid);
                        }
                    }
                    SavedPaneKind::Remote => {
                        self.spawn_local_pane(win_id, pane_id, false, None, init_grid);
                        if let Some(sid) = saved_pane.remote_session_id {
                            if self.sync_conn.is_some() {
                                self.attach_remote_session(win_id, pane_id, sid);
                            } else {
                                self.pending_remote_attaches.push((win_id, pane_id, sid));
                            }
                        }
                    }
                }
                if let Some(ws_mut) = self.windows.get_mut(&win_id)
                    && let Some(p) = ws_mut.panes.get_mut(&pane_id)
                {
                    p.readonly = saved_pane.readonly;
                    if !saved_pane.title.is_empty() {
                        p.terminal.title = saved_pane.title;
                    }
                }
            }
        } else if !had_moved_tab {
            let first_pane = self.windows[&win_id].ui.layout.active_pane();
            self.spawn_initial_pane(win_id, first_pane, is_initial, inherited_cwd, init_grid);
        }

        self.sync_pane_grid_sizes(win_id);
        if is_restored {
            if !pending_replays.is_empty()
                && let Some(ws_mut) = self.windows.get_mut(&win_id)
            {
                for (pane_id, replay) in pending_replays {
                    if let Some(pane) = ws_mut.panes.get_mut(&pane_id) {
                        let ssh_banner = matches!(pane.backend, PaneBackend::Ssh(_))
                            .then(|| pane.ssh_profile.as_ref())
                            .flatten()
                            .map(|prof| {
                                format!(
                                    "Connecting via SSH to {}@{}:{}...\r\n",
                                    prof.user, prof.host, prof.port
                                )
                            });
                        if ssh_banner.is_some() {
                            pane.terminal.feed(b"\x1b[3J\x1b[2J\x1b[H");
                        }
                        pane.terminal.feed(&replay);
                        // Sanitize post-replay terminal state so saved VT cannot leave modes stuck or fire replies.
                        pane.terminal.using_alt = false;
                        pane.terminal.modes = phantom_vt::TerminalModes::default();
                        pane.terminal.viewport_scroll = 0;
                        pane.terminal.pending_replies.clear();
                        pane.terminal.pending_notifications.clear();
                        pane.terminal.pending_clipboard = None;
                        pane.terminal.pending_clipboard_read = None;
                        if let Some(banner) = ssh_banner {
                            pane.terminal.feed(banner.as_bytes());
                        }
                    }
                }
            }
            if self.config.window_title.is_none()
                && let Some(ws) = self.windows.get(&win_id)
                && ws.window_title_override.is_none()
                && let Some(active_pane) = ws.panes.get(&ws.ui.layout.active_pane())
            {
                ws.window.set_title(&format_window_title(
                    &active_pane.terminal.title,
                    ws.bell_title_marker,
                ));
            }
            self.sync_menu_checks(win_id);
        }
        self.request_redraw_win(win_id);
        Some(win_id)
    }

    pub(crate) fn request_new_window(
        &mut self,
        source_win: Option<WindowId>,
        moved_tab: Option<PendingMovedTab>,
        event_loop: &ActiveEventLoop,
    ) {
        let mode = match moved_tab {
            Some(m) => WindowInitMode::MovedTab(m),
            None => WindowInitMode::Fresh,
        };
        let _ = self.create_window_internal(event_loop, source_win, mode, false);
    }

    pub(crate) fn move_active_tab_to_new_window(
        &mut self,
        win_id: WindowId,
        event_loop: &ActiveEventLoop,
    ) {
        let Some(idx) = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_tab) else {
            return;
        };
        self.move_tab_at_to_new_window(win_id, idx, None, event_loop);
    }

    pub(crate) fn move_tab_at_to_new_window(
        &mut self,
        win_id: WindowId,
        tab_idx: usize,
        drop_position: Option<(f64, f64)>,
        event_loop: &ActiveEventLoop,
    ) {
        let (tab, moved_panes, font, custom_title, next_src_pid) = {
            let Some(ws) = self.windows.get_mut(&win_id) else {
                return;
            };
            if ws.ui.layout.tabs.len() <= 1 || tab_idx >= ws.ui.layout.tabs.len() {
                return;
            }
            let tab = ws.ui.layout.tabs.remove(tab_idx);
            if tab_idx < ws.ui.layout.active_tab {
                ws.ui.layout.active_tab -= 1;
            } else if ws.ui.layout.active_tab >= ws.ui.layout.tabs.len() {
                ws.ui.layout.active_tab = ws.ui.layout.tabs.len() - 1;
            }
            let custom_title = ws.custom_tab_titles.remove(&tab.id);
            let mut ids = Vec::new();
            tab.root.collect_panes(&mut ids);
            let mut moved_panes = HashMap::new();
            for pid in &ids {
                if let Some(p) = ws.panes.remove(pid) {
                    moved_panes.insert(*pid, p);
                }
            }
            let next_src_pid = ws.ui.layout.active_pane();
            (tab, moved_panes, ws.window_font_size, custom_title, next_src_pid)
        };
        self.sync_pane_grid_sizes(win_id);
        self.on_active_pane_changed(win_id, None, next_src_pid);
        self.request_new_window(
            Some(win_id),
            Some(PendingMovedTab {
                tab,
                panes: moved_panes,
                inherited_font_size: font,
                custom_title,
                drop_position,
            }),
            event_loop,
        );
    }

    pub(crate) fn move_tab_to_existing_window(
        &mut self,
        src_win: WindowId,
        tab_idx: usize,
        dst_win: WindowId,
        insert_idx: usize,
        event_loop: &ActiveEventLoop,
    ) {
        if src_win == dst_win {
            return;
        }
        let (tab, moved_panes, moved_ids, custom_title, src_empty, src_next_pid) = {
            let Some(ws) = self.windows.get_mut(&src_win) else {
                return;
            };
            if tab_idx >= ws.ui.layout.tabs.len() {
                return;
            }
            let tab = ws.ui.layout.tabs.remove(tab_idx);
            let custom_title = ws.custom_tab_titles.remove(&tab.id);
            let mut ids = Vec::new();
            tab.root.collect_panes(&mut ids);
            let mut moved_panes = HashMap::new();
            for pid in &ids {
                if let Some(p) = ws.panes.remove(pid) {
                    moved_panes.insert(*pid, p);
                }
            }
            let src_empty = ws.ui.layout.tabs.is_empty();
            let src_next_pid = if src_empty {
                None
            } else {
                if tab_idx < ws.ui.layout.active_tab {
                    ws.ui.layout.active_tab -= 1;
                } else if ws.ui.layout.active_tab >= ws.ui.layout.tabs.len() {
                    ws.ui.layout.active_tab = ws.ui.layout.tabs.len() - 1;
                }
                Some(ws.ui.layout.active_pane())
            };
            (tab, moved_panes, ids, custom_title, src_empty, src_next_pid)
        };
        let (dst_prev_pid, dst_new_pid) = {
            let Some(dst_ws) = self.windows.get_mut(&dst_win) else {
                return;
            };
            let prev = dst_ws.ui.layout.active_pane();
            let tab_id = tab.id;
            dst_ws.ui.layout.insert_tab_at(insert_idx, tab);
            if custom_title {
                dst_ws.custom_tab_titles.insert(tab_id);
            }
            dst_ws.panes.extend(moved_panes);
            let next = dst_ws.ui.layout.active_pane();
            dst_ws.window.focus_window();
            (prev, next)
        };
        for pid in moved_ids {
            self.pane_to_win.insert(pid, dst_win);
        }
        if src_empty {
            self.close_window_now(src_win, event_loop);
        } else if let Some(src_next) = src_next_pid {
            self.sync_pane_grid_sizes(src_win);
            self.on_active_pane_changed(src_win, None, src_next);
        }
        self.active_window = Some(dst_win);
        self.sync_pane_grid_sizes(dst_win);
        self.on_active_pane_changed(dst_win, Some(dst_prev_pid), dst_new_pid);
    }

    fn spawn_initial_pane(
        &mut self,
        win_id: WindowId,
        pane_id: PaneId,
        is_first_ever: bool,
        cwd_override: Option<PathBuf>,
        init_grid: Option<(u16, u16)>,
    ) {
        if is_first_ever
            && let Some(ssh_name) = self.opts.ssh_profile.clone()
            && let Some(profile) = self
                .config
                .ssh_profiles
                .iter()
                .find(|p| p.name == ssh_name)
                .cloned()
        {
            self.spawn_ssh_pane(win_id, pane_id, profile);
            return;
        }
        self.spawn_local_pane(win_id, pane_id, is_first_ever, cwd_override, init_grid);
    }

    fn create_terminal_instance(&self, cols: u16, rows: u16) -> Terminal {
        let hot = if self.config.scrollback_compression {
            self.config.hot_scrollback_lines
        } else {
            self.config
                .scrollback_lines
                .max(self.config.hot_scrollback_lines)
        };
        let mut terminal = Terminal::with_scrollback(cols, rows, hot, self.config.scrollback_lines);
        self.apply_config_to_terminal(&mut terminal);
        terminal
    }

    fn apply_config_to_terminal(&self, terminal: &mut Terminal) {
        terminal.screen_mut().cursor.style = map_cursor_shape(self.config.cursor_style);
        terminal.title_report_allowed = self.config.title_report;
        terminal.enquiry_response = self.config.enquiry_response.clone();
        terminal
            .graphics
            .set_max_storage_bytes(self.config.image_storage_limit as usize);
        terminal.grapheme_width_method =
            if self.config.grapheme_width_method.eq_ignore_ascii_case("legacy") {
                GraphemeWidthMethod::Legacy
            } else {
                GraphemeWidthMethod::Unicode
            };
        terminal.color_scheme_dark = self.dark_mode;
        sync_terminal_theme(terminal, &self.config);
    }

    fn spawn_local_pane(
        &mut self,
        win_id: WindowId,
        pane_id: PaneId,
        use_initial_cmd: bool,
        cwd_override: Option<PathBuf>,
        init_grid: Option<(u16, u16)>,
    ) {
        let (cols, rows) = init_grid.unwrap_or((100, 30));
        let (cell_w, cell_h) = self
            .windows
            .get(&win_id)
            .and_then(|w| w.renderer.as_ref())
            .map(|r| {
                let m = r.atlas.metrics();
                (m.cell_w.round().max(1.0) as u16, m.cell_h.round().max(1.0) as u16)
            })
            .unwrap_or((8, 16));
        let mut terminal = self.create_terminal_instance(cols, rows);
        terminal.pixel_size = (
            (cols as u32) * (cell_w as u32),
            (rows as u32) * (cell_h as u32),
        );
        terminal.cell_pixel_size = (cell_w, cell_h);

        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        let (backend, initial_cwd) = {
            let cmd_spec = select_spawn_command(
                use_initial_cmd,
                self.exec_command.as_deref(),
                self.config.initial_command.as_deref(),
                self.opts.shell_override.as_deref(),
                self.config.shell.as_deref(),
            );
            let parts = cmd_spec.map(parse_command_line).unwrap_or_default();
            let exe = parts.first().cloned();
            let args: Vec<String> = parts.into_iter().skip(1).collect();
            let wd = cwd_override.or_else(|| self.resolve_working_dir());
            let features_str = if self.config.shell_integration_features.is_empty() {
                None
            } else {
                Some(self.config.shell_integration_features.join(","))
            };
            let spawn_opts = FullSpawnOptions {
                working_directory: wd.as_deref(),
                term: self.config.term.as_deref(),
                pixel_width: cols.saturating_mul(cell_w),
                pixel_height: rows.saturating_mul(cell_h),
                shell_integration_features: features_str.as_deref(),
            };
            let backend = match LocalPty::spawn_with_full_options(
                exe.as_deref(),
                &args,
                cols,
                rows,
                &self.config.env,
                self.config.shell_integration,
                spawn_opts,
            ) {
                Ok((pty, mut reader)) => {
                    for entry in &self.config.input {
                        let bytes = decode_input_entry(entry);
                        if !bytes.is_empty() {
                            let _ = pty.write_bytes(&bytes);
                        }
                    }
                    let pty = Arc::new(pty);
                    let exited_sent = Arc::new(AtomicBool::new(false));
                    let proxy_read = self.proxy.clone();
                    let sent_read = Arc::clone(&exited_sent);
                    std::thread::Builder::new()
                        .name(format!("phantom-pty-{}", pane_id.0))
                        .spawn(move || {
                            let mut buf = vec![0u8; 64 * 1024];
                            loop {
                                match reader.read(&mut buf) {
                                    Ok(0) | Err(_) => {
                                        if !sent_read.swap(true, Ordering::AcqRel) {
                                            let _ = proxy_read
                                                .send_event(AppEvent::PtyExited { pane_id });
                                        }
                                        break;
                                    }
                                    Ok(n) => {
                                        let _ = proxy_read.send_event(AppEvent::PtyData {
                                            pane_id,
                                            bytes: buf[..n].to_vec(),
                                        });
                                    }
                                }
                            }
                        })
                        .ok();

                    let pty_wait = Arc::clone(&pty);
                    let proxy_wait = self.proxy.clone();
                    std::thread::Builder::new()
                        .name(format!("phantom-pty-wait-{}", pane_id.0))
                        .spawn(move || {
                            let _ = pty_wait.wait_exit();
                            std::thread::sleep(Duration::from_millis(30));
                            if !exited_sent.swap(true, Ordering::AcqRel) {
                                let _ = proxy_wait.send_event(AppEvent::PtyExited { pane_id });
                            }
                        })
                        .ok();

                    PaneBackend::Local(pty)
                }
                Err(e) => {
                    terminal.feed(format!("\r\n[PTY unavailable: {e}]\r\n").as_bytes());
                    PaneBackend::Disconnected
                }
            };
            (backend, wd)
        };

        #[cfg(any(target_os = "ios", target_os = "android"))]
        let (backend, initial_cwd): (PaneBackend, Option<PathBuf>) = {
            let _ = (use_initial_cmd, cwd_override);
            terminal.feed(
                "\r\nPhantom Mobile — Tap Cmd/Switcher to attach to a paired phantomd host or SSH profile.\r\n".as_bytes(),
            );
            (PaneBackend::Disconnected, None)
        };

        self.pane_to_win.insert(pane_id, win_id);
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.panes.insert(
                pane_id,
                PaneState {
                    terminal,
                    backend,
                    initial_cwd,
                    ssh_profile: None,
                    last_cols: cols,
                    last_rows: rows,
                    readonly: false,
                    last_bell_count: 0,
                    last_pointer_shape: None,
                    active_cmd_block_id: None,
                    active_cmd_started_at: None,
                    last_notified_cmd_id: 0,
                },
            );
        }
    }

    fn spawn_ssh_pane(&mut self, win_id: WindowId, pane_id: PaneId, profile: SshProfile) {
        let cols = 100;
        let rows = 30;
        let mut terminal = self.create_terminal_instance(cols, rows);
        terminal.feed(
            format!(
                "Connecting via SSH to {}@{}:{}...\r\n",
                profile.user, profile.host, profile.port
            )
            .as_bytes(),
        );

        let saved_profile = profile.clone();
        let (tx_in, mut rx_in) = tokio_mpsc::unbounded_channel::<SshWriteCmd>();
        let proxy = self.proxy.clone();
        self.runtime.spawn(async move {
            let auth = if let Some(id_file) = &profile.identity_file {
                SshAuthMethod::KeyFile {
                    path: PathBuf::from(id_file),
                    passphrase: None,
                }
            } else {
                SshAuthMethod::Password(String::new())
            };
            match SshClient::connect(&profile, auth, HostKeyPolicy::TrustOnFirstUse, None).await {
                Ok(client) => match client.open_shell(cols, rows).await {
                    Ok(shell) => {
                        let (ssh_tx, mut ssh_rx) = shell.split_io();
                        tokio::spawn(async move {
                            while let Some(cmd) = rx_in.recv().await {
                                let _ = ssh_tx.send(cmd);
                            }
                        });
                        while let Some(ev) = ssh_rx.recv().await {
                            match ev {
                                SshShellEvent::Data(bytes) => {
                                    let _ = proxy.send_event(AppEvent::PtyData { pane_id, bytes });
                                }
                                SshShellEvent::Closed => {
                                    let _ = proxy.send_event(AppEvent::PtyExited { pane_id });
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(e) => {
                        let _ = proxy.send_event(AppEvent::PtyData {
                            pane_id,
                            bytes: format!("\r\n[SSH shell error: {e}]\r\n").into_bytes(),
                        });
                    }
                },
                Err(e) => {
                    let _ = proxy.send_event(AppEvent::PtyData {
                        pane_id,
                        bytes: format!("\r\n[SSH connect failed: {e}]\r\n").into_bytes(),
                    });
                }
            }
        });

        self.pane_to_win.insert(pane_id, win_id);
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.panes.insert(
                pane_id,
                PaneState {
                    terminal,
                    backend: PaneBackend::Ssh(tx_in),
                    initial_cwd: None,
                    ssh_profile: Some(saved_profile),
                    last_cols: cols,
                    last_rows: rows,
                    readonly: false,
                    last_bell_count: 0,
                    last_pointer_shape: None,
                    active_cmd_block_id: None,
                    active_cmd_started_at: None,
                    last_notified_cmd_id: 0,
                },
            );
        }
    }

    fn connect_sync_daemon(&self) {
        let sync_cfg = self.config.sync.clone();
        let identity = self.identity.clone();
        let proxy = self.proxy.clone();
        self.runtime.spawn(async move {
            let res = if let Some(ws) = &sync_cfg.ws_fallback_url {
                if sync_cfg.lan_addr.is_none() && sync_cfg.remote_addr.is_none() {
                    connect_ws(ws, &identity, &PeerTrust::AcceptAnySigned).await
                } else {
                    smart_connect(&sync_cfg, &identity, &PeerTrust::AcceptAnySigned).await
                }
            } else if let Some(lan) = &sync_cfg.lan_addr {
                if let Ok(addr) = lan.parse() {
                    connect_quic(addr, &identity, &PeerTrust::AcceptAnySigned).await
                } else {
                    smart_connect(&sync_cfg, &identity, &PeerTrust::AcceptAnySigned).await
                }
            } else {
                smart_connect(&sync_cfg, &identity, &PeerTrust::AcceptAnySigned).await
            };

            match res {
                Ok(mut sess) => {
                    let _ = sess.conn.send(SyncMessage::ListSessionsReq);
                    let _ = proxy.send_event(AppEvent::SyncConnected { conn: sess.conn });
                    while let Some(msg) = sess.rx.recv().await {
                        let _ = proxy.send_event(AppEvent::SyncIncoming(msg));
                    }
                    let _ = proxy.send_event(AppEvent::SyncDisconnected("stream closed".into()));
                }
                Err(e) => {
                    let _ = proxy.send_event(AppEvent::SyncDisconnected(e.to_string()));
                }
            }
        });
    }

    fn attach_remote_session(&mut self, win_id: WindowId, pane_id: PaneId, session_id: u64) {
        let Some(conn) = &self.sync_conn else {
            return;
        };
        let (cols, rows) = self
            .windows
            .get(&win_id)
            .and_then(|w| w.panes.get(&pane_id))
            .map(|p| (p.last_cols, p.last_rows))
            .unwrap_or((100, 30));
        self.remote_to_pane.insert(session_id, pane_id);
        if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(p) = ws.panes.get_mut(&pane_id)
        {
            p.backend = PaneBackend::Remote { session_id };
        }
        let _ = conn.send(SyncMessage::AttachSession {
            session_id,
            cols,
            rows,
        });
    }

    pub(crate) fn active_pane_in(&self, win_id: WindowId) -> Option<&PaneState> {
        let ws = self.windows.get(&win_id)?;
        ws.panes.get(&ws.ui.layout.active_pane())
    }

    pub(crate) fn active_pane_mut_in(&mut self, win_id: WindowId) -> Option<&mut PaneState> {
        let ws = self.windows.get_mut(&win_id)?;
        let pid = ws.ui.layout.active_pane();
        ws.panes.get_mut(&pid)
    }

    fn active_cwd_in(&self, win_id: WindowId) -> Option<PathBuf> {
        let cwd = self.active_pane_in(win_id)?.terminal.cwd.as_deref()?;
        parse_osc7_cwd(cwd)
    }

    pub(crate) fn write_to_pane(&mut self, win_id: WindowId, pane_id: PaneId, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let sync_conn = self.sync_conn.as_ref();
        if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(pane) = ws.panes.get_mut(&pane_id)
            && !pane.readonly
        {
            Self::send_backend_bytes(&pane.backend, sync_conn, bytes);
        }
    }

    pub(crate) fn write_to_active_pane(&mut self, win_id: WindowId, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let clear_sel = self.config.selection_clear_on_typing;
        let scroll_bottom = self.config.scroll_to_bottom_on_keystroke;
        let sync_conn = self.sync_conn.as_ref();
        if let Some(ws) = self.windows.get_mut(&win_id) {
            let pid = ws.ui.layout.active_pane();
            if let Some(pane) = ws.panes.get_mut(&pid) {
                if pane.readonly {
                    return;
                }
                if clear_sel {
                    pane.terminal.selection = None;
                }
                if scroll_bottom {
                    pane.terminal.viewport_scroll = 0;
                    ws.ui.snap_scroll_spring(pid);
                }
                Self::send_backend_bytes(&pane.backend, sync_conn, bytes);
            }
        }
    }

    pub(crate) fn snap_active_scroll_spring(&mut self, win_id: WindowId) {
        if let Some(ws) = self.windows.get_mut(&win_id) {
            let pid = ws.ui.layout.active_pane();
            ws.ui.snap_scroll_spring(pid);
        }
    }

    fn send_backend_bytes(backend: &PaneBackend, sync_conn: Option<&SyncClientConn>, bytes: &[u8]) {
        match backend {
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            PaneBackend::Local(pty) => {
                let _ = pty.write_bytes(bytes);
            }
            PaneBackend::Remote { session_id } => {
                if let Some(conn) = sync_conn {
                    let _ = conn.send(SyncMessage::PtyInput {
                        session_id: *session_id,
                        bytes: bytes.to_vec(),
                    });
                }
            }
            PaneBackend::Ssh(tx) => {
                let _ = tx.send(SshWriteCmd::Input(bytes.to_vec()));
            }
            PaneBackend::Disconnected => {}
        }
    }

    fn current_padding(&self) -> (f32, f32, f32, f32) {
        (
            self.config.padding_left,
            self.config.padding_right,
            self.config.padding_top,
            self.config.padding_bottom,
        )
    }

    pub(crate) fn sync_pane_grid_sizes(&mut self, win_id: WindowId) {
        let padding = self.current_padding();
        let padding_balance = self.config.window_padding_balance;
        let sync_conn = self.sync_conn.as_ref();
        let Some(ws) = self.windows.get_mut(&win_id) else {
            return;
        };
        ws.pending_resize_sync_at = None;
        let Some(renderer) = &ws.renderer else {
            return;
        };
        let (vp_w, vp_h) = renderer.viewport_size();
        let metrics = renderer.atlas.metrics();
        let scale = ws.window.scale_factor() as f32;
        let cell_size = Some((metrics.cell_w, metrics.cell_h));
        ws.ui.cell_size = cell_size;
        ws.ui.asymmetric_padding = Some(padding);
        ws.ui.padding_balance = padding_balance;
        let draw_list = ws.ui.build_draw_list_ex(
            vp_w as f32,
            vp_h as f32,
            scale,
            &self.config.theme,
            padding,
            cell_size,
            padding_balance,
        );
        let cw_px = metrics.cell_w.round().max(1.0) as u16;
        let ch_px = metrics.cell_h.round().max(1.0) as u16;
        let mut active_resized: Option<(u16, u16)> = None;
        let active_pid = ws.ui.layout.active_pane();

        for vp in draw_list.pane_viewports {
            let cols = ((vp.w / metrics.cell_w).floor() as u16).max(4);
            let rows = ((vp.h / metrics.cell_h).floor() as u16).max(2);
            let pix_w = cols.saturating_mul(cw_px);
            let pix_h = rows.saturating_mul(ch_px);
            if let Some(pane) = ws.panes.get_mut(&vp.pane_id) {
                pane.terminal.pixel_size = (pix_w as u32, pix_h as u32);
                pane.terminal.cell_pixel_size = (cw_px, ch_px);
                if pane.last_cols != cols || pane.last_rows != rows {
                    pane.last_cols = cols;
                    pane.last_rows = rows;
                    pane.terminal.resize(cols, rows);
                    if vp.pane_id == active_pid {
                        active_resized = Some((cols, rows));
                    }
                    match &pane.backend {
                        #[cfg(not(any(target_os = "ios", target_os = "android")))]
                        PaneBackend::Local(pty) => {
                            let _ = pty.resize_with_pixels(cols, rows, pix_w, pix_h);
                        }
                        PaneBackend::Remote { session_id } => {
                            if let Some(conn) = sync_conn {
                                let _ = conn.send(SyncMessage::Resize {
                                    session_id: *session_id,
                                    cols,
                                    rows,
                                });
                            }
                        }
                        PaneBackend::Ssh(tx) => {
                            let _ = tx.send(SshWriteCmd::Resize { cols, rows });
                        }
                        PaneBackend::Disconnected => {}
                    }
                }
            }
        }
        if let Some((cols, rows)) = active_resized {
            ws.ui.notify_resize(cols, rows);
        }
    }

    fn compute_pane_grid(&self, win_id: WindowId, pane_id: PaneId) -> Option<(u16, u16)> {
        let ws = self.windows.get(&win_id)?;
        let r = ws.renderer.as_ref()?;
        let (vw, vh) = r.viewport_size();
        let scale = ws.window.scale_factor() as f32;
        let metrics = r.atlas.metrics();
        let dl = ws.ui.build_draw_list_ex(
            vw as f32,
            vh as f32,
            scale,
            &self.config.theme,
            self.current_padding(),
            Some((metrics.cell_w, metrics.cell_h)),
            self.config.window_padding_balance,
        );
        let vp = dl.pane_viewports.iter().find(|v| v.pane_id == pane_id)?;
        let cols = ((vp.w / metrics.cell_w).floor() as u16).max(4);
        let rows = ((vp.h / metrics.cell_h).floor() as u16).max(2);
        Some((cols, rows))
    }

    pub(crate) fn new_tab_in(&mut self, win_id: WindowId) {
        self.new_tab_at_in(win_id, None, None);
    }

    pub(crate) fn new_tab_at_in(
        &mut self,
        win_id: WindowId,
        insert_idx: Option<usize>,
        inherit_from_tab: Option<usize>,
    ) {
        let cwd = if self.config.tab_inherit_working_directory {
            if let Some(src_idx) = inherit_from_tab {
                self.windows
                    .get(&win_id)
                    .and_then(|ws| ws.ui.layout.tabs.get(src_idx))
                    .and_then(|t| {
                        self.windows
                            .get(&win_id)
                            .and_then(|ws| ws.panes.get(&t.active_pane))
                    })
                    .and_then(|p| p.terminal.cwd.as_deref())
                    .and_then(parse_osc7_cwd)
            } else {
                self.active_cwd_in(win_id)
            }
        } else {
            None
        };
        let at_current = self
            .config
            .window_new_tab_position
            .trim()
            .eq_ignore_ascii_case("current");
        let new_id = self.alloc_pane_id();
        let prev_pid = if let Some(ws) = self.windows.get_mut(&win_id) {
            let prev = ws.ui.layout.active_pane();
            if let Some(idx) = insert_idx {
                ws.ui.layout.new_tab_at_index_with_id(idx, new_id, "Shell");
            } else {
                ws.ui.layout.new_tab_with_id(new_id, "Shell", at_current);
            }
            Some(prev)
        } else {
            return;
        };
        let init_grid = self.compute_pane_grid(win_id, new_id);
        self.spawn_local_pane(win_id, new_id, false, cwd, init_grid);
        self.sync_pane_grid_sizes(win_id);
        self.on_active_pane_changed(win_id, prev_pid, new_id);
    }

    pub(crate) fn split_active_in(
        &mut self,
        win_id: WindowId,
        axis: SplitAxis,
        insert_first: bool,
    ) {
        let cwd = if self.config.split_inherit_working_directory {
            self.active_cwd_in(win_id)
        } else {
            None
        };
        let new_id = self.alloc_pane_id();
        let prev_pid = if let Some(ws) = self.windows.get_mut(&win_id) {
            let prev = ws.ui.layout.active_pane();
            ws.ui.layout.split_active_dir_with_id(new_id, axis, insert_first);
            Some(prev)
        } else {
            return;
        };
        let init_grid = self.compute_pane_grid(win_id, new_id);
        self.spawn_local_pane(win_id, new_id, false, cwd, init_grid);
        self.sync_pane_grid_sizes(win_id);
        self.on_active_pane_changed(win_id, prev_pid, new_id);
    }

    pub(crate) fn execute_palette_action_in(
        &mut self,
        win_id: WindowId,
        action: PaletteAction,
        event_loop: &ActiveEventLoop,
    ) {
        match action {
            PaletteAction::NewTab => self.new_tab_in(win_id),
            PaletteAction::ClosePane => self.request_close_active_pane(win_id, event_loop),
            PaletteAction::SplitHorizontal => {
                self.split_active_in(win_id, SplitAxis::Horizontal, false)
            }
            PaletteAction::SplitVertical => {
                self.split_active_in(win_id, SplitAxis::Vertical, false)
            }
            PaletteAction::NextTheme => {
                let themes = builtin_themes();
                let pos = themes
                    .iter()
                    .position(|t| t.name == self.config.theme.name)
                    .unwrap_or(0);
                let next = themes[(pos + 1) % themes.len()].clone();
                self.config.theme = next.clone();
                self.theme_spec = Some(next.name.clone());
                self.apply_config_to_all_windows();
                if let Some(conn) = &self.sync_conn {
                    let entry =
                        self.state_store
                            .set(Namespace::Theme, "active", next.name.into_bytes());
                    let _ = conn.send(SyncMessage::StateSync {
                        entries: vec![entry],
                    });
                }
            }
            PaletteAction::ReloadConfig => {
                self.reload_config_from_disk();
                self.maybe_toast_app_notification(
                    win_id,
                    "config-reload",
                    "Reloaded configuration",
                );
            }
            PaletteAction::SearchScrollback => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.search_bar.open_bar();
                }
            }
            PaletteAction::ClearScreen => {
                if let Some(pane) = self.active_pane_mut_in(win_id) {
                    pane.terminal.feed(b"\x1b[3J\x1b[2J\x1b[H");
                    pane.terminal.viewport_scroll = 0;
                }
            }
            PaletteAction::SessionSwitcher => {
                let mut entries = Vec::new();
                if let Some(ws) = self.windows.get(&win_id) {
                    for tab in &ws.ui.layout.tabs {
                        let mut pane_ids = Vec::new();
                        tab.root.collect_panes(&mut pane_ids);
                        for pid in pane_ids {
                            let title = ws
                                .panes
                                .get(&pid)
                                .map(|p| p.terminal.title.clone())
                                .unwrap_or_else(|| "Shell".into());
                            entries.push(SwitcherEntry {
                                label: format!("Local Pane #{} ({})", pid.0, title),
                                subtitle: tab.title.clone(),
                                target: SwitcherTarget::LocalPane(pid),
                            });
                        }
                    }
                }
                for sess in &self.remote_sessions {
                    entries.push(SwitcherEntry {
                        label: format!("Remote #{} {}", sess.session_id, sess.name),
                        subtitle: format!(
                            "{}x{} ({} attached)",
                            sess.cols, sess.rows, sess.attached_clients
                        ),
                        target: SwitcherTarget::RemoteSession(sess.clone()),
                    });
                }
                for prof in &self.config.ssh_profiles {
                    entries.push(SwitcherEntry {
                        label: format!("SSH: {}", prof.name),
                        subtitle: format!("{}@{}:{}", prof.user, prof.host, prof.port),
                        target: SwitcherTarget::SshHost(prof.clone()),
                    });
                }
                let store = load_store(&self.workspace_store_path);
                for bundle in bundles_sorted_recent(&store) {
                    entries.push(SwitcherEntry {
                        label: format!("Workspace: {}", bundle.name),
                        subtitle: bundle.snapshot.summary_label(),
                        target: SwitcherTarget::RestoreWorkspaceBundle(bundle.name.clone()),
                    });
                }
                if let Some(conn) = &self.sync_conn {
                    let _ = conn.send(SyncMessage::ListSessionsReq);
                }
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.switcher.open_with(entries);
                }
            }
            PaletteAction::ToggleCustomShader => {
                let shaders = self.collect_custom_shader_sources();
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.shader_enabled = !ws.shader_enabled;
                    if let Some(r) = &mut ws.renderer {
                        if ws.shader_enabled {
                            if !shaders.is_empty() {
                                r.set_custom_shaders(&shaders);
                            } else {
                                r.enable_default_post_shader(true);
                            }
                        } else {
                            r.set_custom_shaders(&[]);
                        }
                    }
                }
            }
            PaletteAction::ToggleMobileBar => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.mobile_bar.visible = !ws.ui.mobile_bar.visible;
                }
                self.sync_pane_grid_sizes(win_id);
            }
            PaletteAction::ZoomIn => self.adjust_window_font_size(win_id, 1.0, false),
            PaletteAction::ZoomOut => self.adjust_window_font_size(win_id, -1.0, false),
            PaletteAction::ResetZoom => {
                let def = self.default_font_size;
                self.adjust_window_font_size(win_id, def, true);
            }
            PaletteAction::SelectFontFamily => self.open_font_family_picker(win_id),
            PaletteAction::SetFontSize => self.open_font_size_picker(win_id),
            PaletteAction::SaveWorkspaceBundle => self.prompt_save_workspace_bundle(win_id),
            PaletteAction::RestoreWorkspaceBundle => self.open_workspace_bundle_picker(win_id),
            PaletteAction::JumpPrevPrompt => {
                if let Some(pane) = self.active_pane_mut_in(win_id) {
                    let cur_abs = pane
                        .terminal
                        .screen()
                        .viewport_base_abs_row()
                        .saturating_sub(pane.terminal.viewport_scroll);
                    if let Some(target_row) = pane.terminal.prompts.jump_prev_prompt(cur_abs) {
                        let base = pane.terminal.screen().viewport_base_abs_row();
                        pane.terminal.viewport_scroll = base.saturating_sub(target_row);
                    }
                }
            }
            PaletteAction::JumpNextPrompt => {
                if let Some(pane) = self.active_pane_mut_in(win_id) {
                    let cur_abs = pane
                        .terminal
                        .screen()
                        .viewport_base_abs_row()
                        .saturating_sub(pane.terminal.viewport_scroll);
                    if let Some(target_row) = pane.terminal.prompts.jump_next_prompt(cur_abs) {
                        let base = pane.terminal.screen().viewport_base_abs_row();
                        pane.terminal.viewport_scroll = base.saturating_sub(target_row);
                    } else {
                        pane.terminal.viewport_scroll = 0;
                    }
                }
            }
        }
        self.request_redraw_win(win_id);
    }

    pub(crate) fn open_font_family_picker(&mut self, win_id: WindowId) {
        let families = self
            .windows
            .get(&win_id)
            .and_then(|ws| ws.renderer.as_ref().map(|r| r.atlas.available_font_families()))
            .unwrap_or_else(phantom_gpu::atlas::list_available_font_families);
        let current = self.config.font_family.trim().to_owned();
        let mut entries = Vec::with_capacity(families.len() + 1);
        entries.push(SwitcherEntry {
            label: "Default (JetBrains Mono)".into(),
            subtitle: if current.is_empty() {
                "Bundled default (current)".into()
            } else {
                "Bundled default".into()
            },
            target: SwitcherTarget::FontFamily(String::new()),
        });
        let mut initial_selected = 0;
        for fam in families {
            let is_current = !current.is_empty()
                && (fam.name.eq_ignore_ascii_case(&current)
                    || (current.eq_ignore_ascii_case(".SF NS Mono")
                        && fam.name.eq_ignore_ascii_case("SF Mono")));
            if is_current {
                initial_selected = entries.len();
            }
            let subtitle = match (fam.monospaced, is_current) {
                (true, true) => "Monospace (current)",
                (true, false) => "Monospace",
                (false, true) => "Current",
                (false, false) => "",
            };
            entries.push(SwitcherEntry {
                label: fam.name.clone(),
                subtitle: subtitle.into(),
                target: SwitcherTarget::FontFamily(fam.name),
            });
        }
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.palette.open = false;
            ws.ui
                .switcher
                .open_with_prompt("Font Family: ", entries, initial_selected, false);
            ws.overlay_scroll_accum = 0.0;
            ws.dragging_overlay_scrollbar = false;
            ws.window.request_redraw();
        }
    }

    pub(crate) fn open_font_size_picker(&mut self, win_id: WindowId) {
        let Some(win_size) = self.windows.get(&win_id).map(|ws| ws.window_font_size) else {
            return;
        };
        let cfg_size = self.config.font_size;
        let mut sizes: Vec<f32> = vec![
            8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 20.0, 22.0, 24.0, 28.0, 32.0,
        ];
        for extra in [cfg_size, win_size] {
            if !sizes.iter().any(|&s| (s - extra).abs() < 0.01) {
                sizes.push(extra);
            }
        }
        sizes.sort_by(|a, b| a.total_cmp(b));

        let mut initial_selected = 0;
        let mut entries = Vec::with_capacity(sizes.len());
        for sz in sizes {
            let is_win = (sz - win_size).abs() < 0.01;
            let is_cfg = (sz - cfg_size).abs() < 0.01;
            if is_win {
                initial_selected = entries.len();
            }
            let subtitle = match (is_win, is_cfg) {
                (true, true) => "Current default",
                (true, false) => "Current window (Enter to save as default)",
                (false, true) => "Saved default",
                (false, false) => "",
            };
            entries.push(SwitcherEntry {
                label: format!("{} pt", Config::format_font_size(sz)),
                subtitle: subtitle.into(),
                target: SwitcherTarget::FontSize(sz),
            });
        }
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.palette.open = false;
            ws.ui
                .switcher
                .open_with_prompt("Font Size (pt): ", entries, initial_selected, true);
            ws.overlay_scroll_accum = 0.0;
            ws.dragging_overlay_scrollbar = false;
            ws.window.request_redraw();
        }
    }

    fn strip_ghostty_cli_flag(&mut self, key: &str) {
        let prefix = format!("--{key}=");
        let exact = format!("--{key}");
        let mut filtered = Vec::with_capacity(self.ghostty_cli_args.len());
        let mut skip_next = false;
        for arg in self.ghostty_cli_args.drain(..) {
            if skip_next {
                skip_next = false;
                continue;
            }
            if arg.starts_with(&prefix) {
                continue;
            }
            if arg == exact {
                skip_next = true;
                continue;
            }
            filtered.push(arg);
        }
        self.ghostty_cli_args = filtered;
    }

    fn restart_config_watcher(&mut self) {
        let cfg_path = Config::resolve_active_config_path(self.opts.config_path.as_deref());
        let proxy_cfg = self.proxy.clone();
        self._watcher = ConfigWatcher::start(cfg_path, move |updated| {
            let _ = proxy_cfg.send_event(AppEvent::ConfigReloaded(Box::new(updated)));
        })
        .ok();
    }

    pub(crate) fn apply_configured_font_family(&mut self, win_id: WindowId, family: String) {
        let family = family.trim().to_owned();
        self.config.font_family = family.clone();
        if family.is_empty() {
            self.config.font_family_fallbacks.clear();
        }
        self.strip_ghostty_cli_flag("font-family");
        let ids: Vec<WindowId> = self.window_order.clone();
        for wid in ids {
            self.apply_font_reconfigure(wid);
            self.request_redraw_win(wid);
        }

        let path = Config::resolve_writable_config_path(self.opts.config_path.as_deref());
        let existed = path.exists();
        let save_res = Config::persist_font_settings(&path, Some(&family), None);
        if !existed && save_res.is_ok() {
            self.restart_config_watcher();
        }

        let resolved = self
            .windows
            .get(&win_id)
            .and_then(|ws| ws.renderer.as_ref())
            .map(|r| r.atlas.font_family().to_owned());
        let msg = match save_res {
            Ok(()) => {
                if family.is_empty() {
                    "Font: Default (JetBrains Mono) (saved)".to_owned()
                } else if let Some(actual) = resolved
                    && !actual.eq_ignore_ascii_case(&family)
                    && !(family.eq_ignore_ascii_case("SF Mono")
                        && actual.eq_ignore_ascii_case(".SF NS Mono"))
                {
                    format!("Font '{family}' unavailable; using {actual} (saved)")
                } else {
                    format!("Font: {family} (saved)")
                }
            }
            Err(err) => format!("Font updated; save failed: {err}"),
        };
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.show_toast(msg, 2.2);
            ws.window.request_redraw();
        }
    }

    pub(crate) fn apply_configured_font_size(&mut self, win_id: WindowId, size: f32) {
        if !size.is_finite() {
            return;
        }
        let size = size.clamp(7.0, 72.0);
        self.config.font_size = size;
        self.default_font_size = size;
        self.strip_ghostty_cli_flag("font-size");
        let ids: Vec<WindowId> = self.window_order.clone();
        for wid in ids {
            if let Some(ws) = self.windows.get_mut(&wid) {
                ws.window_font_size = size;
            }
            self.apply_font_reconfigure(wid);
            self.request_redraw_win(wid);
        }

        let path = Config::resolve_writable_config_path(self.opts.config_path.as_deref());
        let existed = path.exists();
        let save_res = Config::persist_font_settings(&path, None, Some(size));
        if !existed && save_res.is_ok() {
            self.restart_config_watcher();
        }

        let formatted = Config::format_font_size(size);
        let msg = match save_res {
            Ok(()) => format!("Font size: {formatted} pt (saved)"),
            Err(err) => format!("Font size updated; save failed: {err}"),
        };
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.show_toast(msg, 2.2);
            ws.window.request_redraw();
        }
    }

    pub(crate) fn adjust_window_font_size(
        &mut self,
        win_id: WindowId,
        val: f32,
        absolute: bool,
    ) {
        let Some(ws) = self.windows.get_mut(&win_id) else {
            return;
        };
        let prev = ws.window_font_size;
        let next = if absolute { val } else { prev + val }.clamp(7.0, 72.0);
        if (next - prev).abs() > f32::EPSILON {
            ws.window_font_size = next;
            push_undo(ws, UndoEntry::FontSize { prev });
            self.apply_font_reconfigure(win_id);
        }
    }

    fn apply_font_reconfigure(&mut self, win_id: WindowId) {
        let font_family = self.config.font_family.clone();
        let cfg = self.config.clone();
        if let Some(ws) = self.windows.get_mut(&win_id) {
            let scale = ws.window.scale_factor() as f32;
            let focused = ws.focused;
            let font_size = ws.window_font_size;
            let step_resize = cfg.window_step_resize;
            if let Some(r) = &mut ws.renderer {
                r.atlas.reconfigure(&font_family, font_size, scale);
                let cell_h = r.atlas.metrics().cell_h;
                let opts = build_render_style_options(&cfg, scale, cell_h, focused);
                r.set_style_options(opts);
                let m = r.atlas.metrics();
                if step_resize {
                    let s = scale.max(0.5) as f64;
                    ws.window.set_resize_increments(Some(winit::dpi::LogicalSize::new(
                        (m.cell_w as f64 / s).max(1.0),
                        (m.cell_h as f64 / s).max(1.0),
                    )));
                } else {
                    ws.window.set_resize_increments(None::<winit::dpi::LogicalSize<f64>>);
                }
            }
        }
        self.sync_pane_grid_sizes(win_id);
    }

    pub(crate) fn request_redraw_win(&self, win_id: WindowId) {
        if let Some(ws) = self.windows.get(&win_id) {
            ws.window.request_redraw();
        }
    }

    fn collect_custom_shader_sources(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.config.custom_shader_paths.is_empty() {
            for p in &self.config.custom_shader_paths {
                let resolved = phantom_config::themes::resolve_path(p, None);
                if let Ok(src) = std::fs::read_to_string(&resolved) {
                    out.push(src);
                } else {
                    warn!("custom shader unreadable: {}", resolved.display());
                }
            }
        } else if let Some(p) = &self.config.custom_shader_path {
            let resolved = phantom_config::themes::resolve_path(p, None);
            if let Ok(src) = std::fs::read_to_string(&resolved) {
                out.push(src);
            }
        }
        out
    }

    fn update_system_dark_mode(&mut self, is_dark: bool) {
        if self.dark_mode == is_dark {
            return;
        }
        self.dark_mode = is_dark;
        if let Some(spec) = &self.theme_spec
            && spec.contains("dark:")
            && let Some(t) = resolve_theme(spec, None, is_dark)
        {
            self.config.theme = t;
            reapply_explicit_theme_overrides(&mut self.config);
        }
        for ws in self.windows.values_mut() {
            for pane in ws.panes.values_mut() {
                pane.terminal.color_scheme_dark = is_dark;
                sync_terminal_theme(&mut pane.terminal, &self.config);
            }
            ws.window.request_redraw();
        }
    }

    fn reload_config_from_disk(&mut self) {
        let mut new_cfg = Config::load_or_default(self.opts.config_path.as_deref());
        if !self.ghostty_cli_args.is_empty() {
            let _ = apply_ghostty_cli_args(&self.ghostty_cli_args, &mut new_cfg);
        }
        self.apply_reloaded_config(new_cfg);
    }

    fn apply_reloaded_config(&mut self, mut new_cfg: Config) {
        self.theme_spec = self.opts.theme_override.clone().or_else(|| {
            new_cfg
                .ghostty_options
                .get("theme")
                .and_then(|v| v.last().cloned())
        });
        if let Some(spec) = &self.theme_spec {
            if self.opts.theme_override.is_some() {
                if let Some(t) = resolve_theme(spec, None, self.dark_mode) {
                    new_cfg.theme = t;
                }
            } else if spec.contains("dark:")
                && let Some(t) = resolve_theme(spec, None, self.dark_mode)
            {
                new_cfg.theme = t;
                reapply_explicit_theme_overrides(&mut new_cfg);
            }
        }
        let font_changed = (new_cfg.font_size - self.default_font_size).abs() > f32::EPSILON;
        self.default_font_size = new_cfg.font_size;
        self.mouse_reporting_enabled = new_cfg.mouse_reporting;
        self.config = new_cfg;
        if self.exec_command.is_some() {
            self.config.quit_after_last_window_closed = true;
            self.config.quit_after_last_window_closed_delay_ms = None;
        }
        self.keybind_state.rebuild_from_config(&self.config);
        #[cfg(target_os = "macos")]
        {
            if let Some(menu) = &self.mac_menu {
                menu.sync_key_equivalents(&self.keybind_state, self.config.keybinds_cleared);
            }
            let globals = self.keybind_state.global_bindings();
            self.global_hotkeys.sync_bindings(&globals, &self.proxy);
        }
        if font_changed {
            for ws in self.windows.values_mut() {
                ws.window_font_size = self.config.font_size;
            }
        }
        self.sync_secure_input();
        self.apply_config_to_all_windows();
    }

    fn apply_config_to_all_windows(&mut self) {
        let ids: Vec<WindowId> = self.window_order.clone();
        for wid in ids {
            self.apply_config_to_window(wid);
        }
    }

    fn apply_config_to_window(&mut self, win_id: WindowId) {
        let shaders = self.collect_custom_shader_sources();
        let padding = self.current_padding();
        let cfg = self.config.clone();
        let dark_mode = self.dark_mode;
        let palette_entries: Vec<CustomPaletteEntry> = cfg
            .command_palette_entries
            .iter()
            .map(|e| CustomPaletteEntry {
                title: e.title.clone(),
                description: e.description.clone(),
                action: e.action.clone(),
            })
            .collect();

        let action_shortcuts = self
            .keybind_state
            .action_shortcuts_map(cfg!(target_os = "macos"), cfg.keybinds_cleared);

        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.show_tab_bar = cfg.window_show_tab_bar.clone();
            ws.ui.split_divider_color = cfg.split_divider_color;
            ws.ui.unfocused_split_opacity = cfg.unfocused_split_opacity;
            ws.ui.unfocused_split_fill = cfg.unfocused_split_fill;
            ws.ui.layout.split_preserve_zoom = cfg
                .split_preserve_zoom
                .iter()
                .any(|s| s.eq_ignore_ascii_case("navigation"));
            ws.ui.set_scrollbar_mode(&cfg.scrollbar);
            ws.ui.resize_overlay_mode = ResizeOverlayMode::parse(&cfg.resize_overlay);
            ws.ui.resize_overlay_position =
                ResizeOverlayPosition::parse(&cfg.resize_overlay_position);
            ws.ui.resize_overlay_duration_secs = (cfg.resize_overlay_duration_ms as f32) / 1000.0;
            ws.ui.progress_style = cfg.progress_style;
            ws.ui.link_previews = !matches!(
                cfg.link_previews.trim().to_ascii_lowercase().as_str(),
                "false" | "never"
            );
            ws.ui.padding_balance = cfg.window_padding_balance;
            ws.ui.asymmetric_padding = Some(padding);
            ws.ui.palette.set_custom_entries(palette_entries);
            ws.ui.palette.set_action_shortcuts(action_shortcuts);
            ws.ui.palette.show_all_entries = !cfg.command_palette_cleared;

            let cursor_style = map_cursor_shape(cfg.cursor_style);
            let gw_method = if cfg.grapheme_width_method.eq_ignore_ascii_case("legacy") {
                GraphemeWidthMethod::Legacy
            } else {
                GraphemeWidthMethod::Unicode
            };
            for pane in ws.panes.values_mut() {
                pane.terminal.screen_mut().cursor.style = cursor_style;
                pane.terminal.title_report_allowed = cfg.title_report;
                pane.terminal.enquiry_response = cfg.enquiry_response.clone();
                pane.terminal
                    .graphics
                    .set_max_storage_bytes(cfg.image_storage_limit as usize);
                pane.terminal.grapheme_width_method = gw_method;
                pane.terminal.color_scheme_dark = dark_mode;
                sync_terminal_theme(&mut pane.terminal, &cfg);
            }

            let transparent = cfg.opacity < 1.0 || cfg.background_blur;
            ws.window.set_transparent(transparent);
            ws.window.set_blur(cfg.background_blur);
            ws.window.set_theme(map_winit_theme(&cfg.window_theme));

            #[cfg(target_os = "macos")]
            {
                ws.window
                    .set_option_as_alt(parse_option_as_alt(&cfg.macos_option_as_alt));
                macos_menu::configure_window_style(
                    &ws.window,
                    &cfg.macos_titlebar_style,
                    cfg.macos_window_shadow,
                    &cfg.macos_window_buttons,
                );
                if matches!(cfg.macos_titlebar_style.as_str(), "transparent" | "tabs") {
                    let tb_bg = cfg
                        .window_titlebar_background
                        .unwrap_or(cfg.theme.background);
                    macos_menu::set_window_titlebar_bg(&ws.window, tb_bg, cfg.opacity as f64);
                }
                macos_menu::set_window_background_blur(
                    &ws.window,
                    &cfg.background_blur_style,
                    cfg.opacity,
                );
            }
            if let Some(title) = ws.window_title_override.as_deref().or(cfg.window_title.as_deref())
            {
                ws.window.set_title(title);
            }

            if let Some(r) = &mut ws.renderer {
                r.set_faint_opacity(cfg.faint_opacity);
                r.set_vsync(cfg.window_vsync);
                r.set_alpha_blending(AlphaBlending::from_ghostty_str(&cfg.alpha_blending));
                r.set_font_variations(cfg.font_variation.clone());
                let (mut sb, mut si, mut sbi) = (true, true, true);
                for tok in &cfg.font_synthetic_style {
                    match tok.trim().to_ascii_lowercase().as_str() {
                        "bold" => sb = true,
                        "no-bold" => sb = false,
                        "italic" => si = true,
                        "no-italic" => si = false,
                        "bold-italic" => sbi = true,
                        "no-bold-italic" => sbi = false,
                        "false" => {
                            sb = false;
                            si = false;
                            sbi = false;
                        }
                        "true" => {
                            sb = true;
                            si = true;
                            sbi = true;
                        }
                        _ => {}
                    }
                }
                r.set_synthetic_styles(sb, si, sbi);
                r.set_shader_focus(ws.focused);
                let _ = r.atlas.set_cell_adjust(
                    cfg.adjust_cell_width.px,
                    cfg.adjust_cell_width.percent,
                    cfg.adjust_cell_height.px,
                    cfg.adjust_cell_height.percent,
                    cfg.adjust_font_baseline.px,
                    cfg.adjust_font_baseline.percent,
                );
                let resolved_bg = cfg
                    .background_image
                    .as_deref()
                    .map(|p| phantom_config::themes::resolve_path(p, None))
                    .and_then(|p| p.to_str().map(str::to_owned));
                r.set_background_image(
                    resolved_bg.as_deref(),
                    cfg.background_image_opacity,
                    BackgroundImagePosition::from_ghostty_str(&cfg.background_image_position),
                    BackgroundImageFit::from_ghostty_str(&cfg.background_image_fit),
                    cfg.background_image_repeat,
                );
                if !shaders.is_empty() {
                    r.set_custom_shaders(&shaders);
                    ws.shader_enabled = true;
                } else if !ws.shader_enabled {
                    r.set_custom_shaders(&[]);
                }
            }
        }

        self.apply_font_reconfigure(win_id);
        self.sync_menu_checks(win_id);
        self.request_redraw_win(win_id);
    }

    pub(crate) fn maybe_toast_app_notification(&mut self, win_id: WindowId, kind: &str, msg: &str) {
        if self.config.app_notifications.iter().any(|n| n == kind)
            && let Some(ws) = self.windows.get_mut(&win_id)
        {
            ws.ui.show_toast(msg, 1.8);
            ws.window.request_redraw();
        }
    }

    fn should_confirm_close(&self, has_live_process: bool) -> bool {
        match self.config.confirm_close_surface.trim().to_ascii_lowercase().as_str() {
            "always" => true,
            "false" | "never" => false,
            _ => has_live_process,
        }
    }

    pub(crate) fn request_close_active_pane(
        &mut self,
        win_id: WindowId,
        event_loop: &ActiveEventLoop,
    ) {
        let (target, is_live) = match self.windows.get(&win_id) {
            Some(ws) => {
                let pid = ws.ui.layout.active_pane();
                let live = ws.panes.get(&pid).is_some_and(|p| p.backend.is_live());
                (pid, live)
            }
            None => return,
        };
        if self.should_confirm_close(is_live) {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.pending_close_pane = Some(target);
                ws.pending_close_tab_idx = None;
                ws.pending_close_window = false;
                ws.ui.show_confirm_dialog(ConfirmDialog::close_surface());
                ws.window.request_redraw();
            }
            return;
        }
        self.close_pane(win_id, target, true, event_loop);
    }

    pub(crate) fn request_close_active_tab(
        &mut self,
        win_id: WindowId,
        event_loop: &ActiveEventLoop,
    ) {
        let Some(idx) = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_tab) else {
            return;
        };
        self.request_close_tab_at(win_id, idx, event_loop);
    }

    pub(crate) fn request_close_tab_at(
        &mut self,
        win_id: WindowId,
        tab_idx: usize,
        event_loop: &ActiveEventLoop,
    ) {
        let is_live = self.windows.get(&win_id).is_some_and(|ws| {
            let Some(tab) = ws.ui.layout.tabs.get(tab_idx) else {
                return false;
            };
            let mut ids = Vec::new();
            tab.root.collect_panes(&mut ids);
            ids.iter()
                .any(|pid| ws.panes.get(pid).is_some_and(|p| p.backend.is_live()))
        });
        if self.should_confirm_close(is_live) {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.pending_close_pane = None;
                ws.pending_close_tab_idx = Some(tab_idx);
                ws.pending_close_window = false;
                ws.ui.show_confirm_dialog(ConfirmDialog::close_surface());
                ws.window.request_redraw();
            }
            return;
        }
        self.close_tab_at_now(win_id, tab_idx, event_loop);
    }

    pub(crate) fn request_close_window(&mut self, win_id: WindowId, event_loop: &ActiveEventLoop) {
        let is_live = self
            .windows
            .get(&win_id)
            .is_some_and(|ws| ws.panes.values().any(|p| p.backend.is_live()));
        if self.should_confirm_close(is_live) {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.pending_close_pane = None;
                ws.pending_close_tab_idx = None;
                ws.pending_close_window = true;
                ws.ui.show_confirm_dialog(ConfirmDialog::close_surface());
                ws.window.request_redraw();
            }
            return;
        }
        self.close_window_now(win_id, event_loop);
    }

    fn close_tab_at_now(
        &mut self,
        win_id: WindowId,
        tab_idx: usize,
        event_loop: &ActiveEventLoop,
    ) {
        let (removed, removed_tab_id, closed_was_active) = {
            let Some(ws) = self.windows.get_mut(&win_id) else {
                return;
            };
            let tab_id = ws.ui.layout.tabs.get(tab_idx).map(|t| t.id);
            let was_active = ws.ui.layout.active_tab == tab_idx;
            let removed = ws.ui.layout.close_tab_at(tab_idx);
            if removed.is_some()
                && let Some(tid) = tab_id
            {
                ws.custom_tab_titles.remove(&tid);
            }
            (removed, tab_id, was_active)
        };
        let _ = removed_tab_id;
        if let Some(pids) = removed {
            self.dispose_panes(win_id, &pids);
            self.sync_pane_grid_sizes(win_id);
            if closed_was_active
                && let Some(next) = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_pane())
            {
                self.on_active_pane_changed(win_id, None, next);
            } else {
                self.sync_menu_checks(win_id);
                self.request_redraw_win(win_id);
            }
        } else {
            self.close_window_now(win_id, event_loop);
        }
    }

    pub(crate) fn close_other_tabs_in(&mut self, win_id: WindowId) {
        if let Some(idx) = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_tab) {
            self.close_other_tabs_except(win_id, idx);
        }
    }

    pub(crate) fn close_other_tabs_except(&mut self, win_id: WindowId, keep_idx: usize) {
        let mut to_dispose = Vec::new();
        let mut next_active = None;
        if let Some(ws) = self.windows.get_mut(&win_id) {
            if ws.ui.layout.tabs.len() <= 1 || keep_idx >= ws.ui.layout.tabs.len() {
                return;
            }
            let keep = ws.ui.layout.tabs.remove(keep_idx);
            for tab in ws.ui.layout.tabs.drain(..) {
                ws.custom_tab_titles.remove(&tab.id);
                tab.root.collect_panes(&mut to_dispose);
            }
            next_active = Some(keep.active_pane);
            ws.ui.layout.tabs.push(keep);
            ws.ui.layout.active_tab = 0;
        }
        self.dispose_panes(win_id, &to_dispose);
        self.sync_pane_grid_sizes(win_id);
        if let Some(next) = next_active {
            self.on_active_pane_changed(win_id, None, next);
        } else {
            self.request_redraw_win(win_id);
        }
    }

    pub(crate) fn close_tabs_right_in(&mut self, win_id: WindowId) {
        if let Some(idx) = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_tab) {
            self.close_tabs_right_of(win_id, idx);
        }
    }

    pub(crate) fn close_tabs_right_of(&mut self, win_id: WindowId, anchor_idx: usize) {
        let mut to_dispose = Vec::new();
        let mut shifted_active = None;
        if let Some(ws) = self.windows.get_mut(&win_id) {
            let split_at = anchor_idx + 1;
            if split_at >= ws.ui.layout.tabs.len() {
                return;
            }
            for tab in ws.ui.layout.tabs.drain(split_at..) {
                ws.custom_tab_titles.remove(&tab.id);
                tab.root.collect_panes(&mut to_dispose);
            }
            if ws.ui.layout.active_tab >= ws.ui.layout.tabs.len() {
                ws.ui.layout.active_tab = ws.ui.layout.tabs.len() - 1;
                shifted_active = Some(ws.ui.layout.active_pane());
            }
        }
        self.dispose_panes(win_id, &to_dispose);
        self.sync_pane_grid_sizes(win_id);
        if let Some(next) = shifted_active {
            self.on_active_pane_changed(win_id, None, next);
        } else {
            self.request_redraw_win(win_id);
        }
    }

    pub(crate) fn rename_tab_at(&mut self, win_id: WindowId, tab_idx: usize) {
        if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(tab) = ws.ui.layout.tabs.get(tab_idx)
        {
            let current = tab.title.clone();
            ws.ui.palette.open = false;
            ws.ui.tab_context_menu = None;
            ws.ui.switcher.open_rename_tab_prompt(tab_idx, current);
            ws.overlay_scroll_accum = 0.0;
            ws.dragging_overlay_scrollbar = false;
            ws.window.request_redraw();
        }
    }

    pub(crate) fn prompt_window_title(&mut self, win_id: WindowId) {
        let cur = self
            .windows
            .get(&win_id)
            .and_then(|w| w.window_title_override.clone())
            .or_else(|| self.config.window_title.clone())
            .unwrap_or_else(|| "Phantom".to_owned());
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.palette.open = false;
            ws.ui.tab_context_menu = None;
            ws.ui.switcher.open_rename_window_prompt(cur);
            ws.overlay_scroll_accum = 0.0;
            ws.dragging_overlay_scrollbar = false;
            ws.window.request_redraw();
        }
    }

    fn execute_tab_context_action(
        &mut self,
        win_id: WindowId,
        tab_idx: usize,
        action: TabContextAction,
        event_loop: &ActiveEventLoop,
    ) {
        match action {
            TabContextAction::NewTabRight => {
                self.new_tab_at_in(win_id, Some(tab_idx + 1), Some(tab_idx));
            }
            TabContextAction::RenameTab => self.rename_tab_at(win_id, tab_idx),
            TabContextAction::MoveToNewWindow => {
                self.move_tab_at_to_new_window(win_id, tab_idx, None, event_loop);
            }
            TabContextAction::CloseTab => self.request_close_tab_at(win_id, tab_idx, event_loop),
            TabContextAction::CloseOtherTabs => self.close_other_tabs_except(win_id, tab_idx),
            TabContextAction::CloseTabsToRight => self.close_tabs_right_of(win_id, tab_idx),
        }
    }

    fn dispose_panes(&mut self, win_id: WindowId, pids: &[PaneId]) {
        for &pid in pids {
            self.pane_to_win.remove(&pid);
            self.remote_to_pane.retain(|_, &mut p| p != pid);
            if let Some(ws) = self.windows.get_mut(&win_id)
                && let Some(pane) = ws.panes.remove(&pid)
            {
                #[cfg(not(any(target_os = "ios", target_os = "android")))]
                if let PaneBackend::Local(pty) = pane.backend {
                    let _ = pty.kill();
                }
                #[cfg(any(target_os = "ios", target_os = "android"))]
                let _ = pane;
            }
        }
    }

    fn close_pane(
        &mut self,
        win_id: WindowId,
        target: PaneId,
        kill_process: bool,
        event_loop: &ActiveEventLoop,
    ) {
        let removed_pane = self
            .windows
            .get_mut(&win_id)
            .and_then(|ws| ws.panes.remove(&target));
        let Some(pane) = removed_pane else {
            return;
        };
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        if kill_process && let PaneBackend::Local(pty) = pane.backend {
            let _ = pty.kill();
        }
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let _ = (kill_process, pane);
        self.pane_to_win.remove(&target);
        self.remote_to_pane.retain(|_, &mut pid| pid != target);

        let mut prev_active = None;
        let mut next_active = None;
        let kept_window = if let Some(ws) = self.windows.get_mut(&win_id) {
            prev_active = Some(ws.ui.layout.active_pane());
            let kept = ws.ui.layout.close_pane(target);
            if kept {
                next_active = Some(ws.ui.layout.active_pane());
            }
            kept
        } else {
            false
        };
        if kept_window {
            self.sync_pane_grid_sizes(win_id);
            if let Some(next) = next_active
                && (prev_active == Some(target) || Some(next) != prev_active)
            {
                self.on_active_pane_changed(win_id, None, next);
            } else {
                if self.config.window_title.is_none()
                    && let Some(ws) = self.windows.get(&win_id)
                    && ws.window_title_override.is_none()
                    && let Some(active_pane) = ws.panes.get(&ws.ui.layout.active_pane())
                {
                    ws.window.set_title(&format_window_title(
                        &active_pane.terminal.title,
                        ws.bell_title_marker,
                    ));
                }
                self.sync_menu_checks(win_id);
                self.request_redraw_win(win_id);
            }
        } else {
            self.close_window_now(win_id, event_loop);
        }
    }

    fn close_window_now(&mut self, win_id: WindowId, event_loop: &ActiveEventLoop) {
        if self.windows.len() == 1 && self.windows.contains_key(&win_id) {
            self.persist_last_session_if_needed();
        }
        if let Some(mut ws) = self.windows.remove(&win_id) {
            for (pid, pane) in ws.panes.drain() {
                self.pane_to_win.remove(&pid);
                self.remote_to_pane.retain(|_, &mut p| p != pid);
                #[cfg(not(any(target_os = "ios", target_os = "android")))]
                if let PaneBackend::Local(pty) = pane.backend {
                    let _ = pty.kill();
                }
                #[cfg(any(target_os = "ios", target_os = "android"))]
                let _ = pane;
            }
            ws.renderer = None;
        }
        self.window_order.retain(|&id| id != win_id);
        if self.active_window == Some(win_id) {
            self.active_window = self.window_order.last().copied();
        }
        if self.windows.is_empty() && self.config.quit_after_last_window_closed {
            if let Some(delay_ms) = self.config.quit_after_last_window_closed_delay_ms
                && delay_ms > 0
            {
                let deadline = Instant::now() + Duration::from_millis(delay_ms);
                self.quit_deadline = Some(deadline);
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            } else {
                self.shutdown_and_exit(event_loop);
            }
        }
    }

    pub(crate) fn shutdown_and_exit(&mut self, event_loop: &ActiveEventLoop) {
        self.persist_last_session_if_needed();
        #[cfg(target_os = "macos")]
        if self.secure_input {
            macos_menu::set_secure_input(false);
            self.secure_input = false;
        }
        for (_, mut ws) in self.windows.drain() {
            for (_, pane) in ws.panes.drain() {
                #[cfg(not(any(target_os = "ios", target_os = "android")))]
                if let PaneBackend::Local(pty) = pane.backend {
                    let _ = pty.kill();
                }
                #[cfg(any(target_os = "ios", target_os = "android"))]
                let _ = pane;
            }
            ws.renderer = None;
        }
        self.window_order.clear();
        self.pane_to_win.clear();
        self.remote_to_pane.clear();
        self.active_window = None;
        if let Some(path) = self.ipc_socket_path.take() {
            let _ = std::fs::remove_file(path);
        }
        event_loop.exit();
    }

    pub(crate) fn capture_workspace_snapshot(&self) -> WorkspaceSnapshot {
        let mut windows = Vec::with_capacity(self.window_order.len());
        let mut active_window_index = 0usize;
        for &wid in &self.window_order {
            let Some(ws) = self.windows.get(&wid) else {
                continue;
            };
            if self.active_window == Some(wid) {
                active_window_index = windows.len();
            }
            let scale = ws.window.scale_factor();
            let maximized = ws.window.is_maximized();
            let (width, height) = if maximized {
                ws.saved_normal_size.unwrap_or_else(|| {
                    let l = ws.window.inner_size().to_logical::<f64>(scale);
                    (l.width, l.height)
                })
            } else {
                let l = ws.window.inner_size().to_logical::<f64>(scale);
                (l.width, l.height)
            };
            let pos = ws
                .window
                .outer_position()
                .ok()
                .map(|p| p.to_logical::<i32>(scale));
            let pane_capture = |pid: PaneId| -> SavedPane {
                match ws.panes.get(&pid) {
                    Some(pane) => {
                        let (kind, remote_session_id, ssh_profile, live_cwd, foreground_command) =
                            match &pane.backend {
                                PaneBackend::Remote { session_id } => {
                                    (SavedPaneKind::Remote, Some(*session_id), None, None, None)
                                }
                                PaneBackend::Ssh(_) => (
                                    SavedPaneKind::Ssh,
                                    None,
                                    pane.ssh_profile.clone(),
                                    None,
                                    None,
                                ),
                                #[cfg(not(any(target_os = "ios", target_os = "android")))]
                                PaneBackend::Local(pty) => (
                                    SavedPaneKind::Local,
                                    None,
                                    None,
                                    pty.foreground_cwd(),
                                    pty.foreground_command(),
                                ),
                                PaneBackend::Disconnected => {
                                    if pane.ssh_profile.is_some() {
                                        (
                                            SavedPaneKind::Ssh,
                                            None,
                                            pane.ssh_profile.clone(),
                                            None,
                                            None,
                                        )
                                    } else {
                                        (SavedPaneKind::Local, None, None, None, None)
                                    }
                                }
                            };
                        let cwd = live_cwd
                            .or_else(|| pane.terminal.cwd.as_deref().and_then(parse_osc7_cwd))
                            .or_else(|| pane.initial_cwd.clone())
                            .map(|p| p.to_string_lossy().into_owned());
                        let scrollback_vt = phantom_vt::formatter::format_scrollback_vt(
                            &pane.terminal,
                            MAX_SAVED_SCROLLBACK_LINES,
                            MAX_SAVED_VT_BYTES,
                        );
                        let content_vt_lz4 = encode_vt_blob(&scrollback_vt);
                        let alt_screen_vt_lz4 = phantom_vt::formatter::format_alt_screen_vt(
                            &pane.terminal,
                            MAX_SAVED_ALT_BYTES,
                        )
                        .and_then(|s| encode_vt_blob(&s));
                        SavedPane {
                            kind,
                            title: pane.terminal.title.clone(),
                            cwd,
                            readonly: pane.readonly,
                            remote_session_id,
                            foreground_command,
                            content_vt_lz4,
                            alt_screen_vt_lz4,
                            ssh_profile,
                        }
                    }
                    None => SavedPane {
                        kind: SavedPaneKind::Local,
                        title: String::new(),
                        cwd: None,
                        readonly: false,
                        remote_session_id: None,
                        foreground_command: None,
                        content_vt_lz4: None,
                        alt_screen_vt_lz4: None,
                        ssh_profile: None,
                    },
                }
            };
            let tabs = ws
                .ui
                .layout
                .tabs
                .iter()
                .map(|tab| {
                    let (nodes, active_pane_index, zoomed_pane_index) = encode_split_tree(
                        &tab.root,
                        tab.active_pane,
                        tab.zoomed_pane,
                        &pane_capture,
                    );
                    SavedTab {
                        title: tab.title.clone(),
                        custom_title: ws.custom_tab_titles.contains(&tab.id),
                        active_pane_index,
                        zoomed_pane_index,
                        nodes,
                    }
                })
                .collect();
            windows.push(SavedWindow {
                width: width.max(320.0),
                height: height.max(200.0),
                x: pos.map(|p| p.x),
                y: pos.map(|p| p.y),
                maximized,
                font_size: ws.window_font_size,
                opacity_override: ws.window_opacity_override,
                decorations_override: ws.decorations_override,
                float_on_top: ws.float_on_top,
                title_override: ws.window_title_override.clone(),
                active_tab: ws.ui.layout.active_tab,
                tabs,
            });
        }
        WorkspaceSnapshot {
            saved_at_unix_secs: now_unix_secs(),
            active_window_index,
            windows,
        }
    }

    fn has_pending_restore_prompt(&self) -> bool {
        self.windows
            .values()
            .any(|ws| ws.pending_restore_snapshot.is_some())
    }

    fn persist_last_session_if_needed(&self) {
        if self.windows.is_empty()
            || self.exec_command.is_some()
            || self.has_pending_restore_prompt()
            || self.config.window_save_state.eq_ignore_ascii_case("never")
        {
            return;
        }
        let mut store = load_store(&self.workspace_store_path);
        let snap = self.capture_workspace_snapshot();
        store.last_session =
            should_prompt_restore_for_mode(&snap, &self.config.window_save_state).then_some(snap);
        if let Err(e) = save_store_atomic(&self.workspace_store_path, &store) {
            warn!("failed to save last workspace session: {e}");
        }
    }

    fn clear_last_session_on_disk(&self) {
        let mut store = load_store(&self.workspace_store_path);
        if store.last_session.take().is_some()
            && let Err(e) = save_store_atomic(&self.workspace_store_path, &store)
        {
            warn!("failed to clear last workspace session: {e}");
        }
    }

    pub(crate) fn restore_workspace_snapshot(
        &mut self,
        snap: WorkspaceSnapshot,
        replace_win_id: Option<WindowId>,
        label: &str,
        event_loop: &ActiveEventLoop,
    ) {
        if snap.windows.is_empty() {
            if let Some(wid) = self.active_window
                && let Some(ws) = self.windows.get_mut(&wid)
            {
                ws.ui.show_toast("Workspace snapshot is empty", 2.0);
                ws.window.request_redraw();
            }
            return;
        }
        let summary = snap.summary_label();
        let active_idx = snap.active_window_index;
        let mut created = Vec::with_capacity(snap.windows.len());
        for saved_win in snap.windows {
            if let Some(wid) = self.create_window_internal(
                event_loop,
                None,
                WindowInitMode::Restored(saved_win),
                false,
            ) {
                created.push(wid);
            }
        }
        if created.is_empty() {
            return;
        }
        let focus_wid = created.get(active_idx).copied().unwrap_or(created[0]);
        if let Some(old_wid) = replace_win_id
            && !created.contains(&old_wid)
        {
            self.close_window_now(old_wid, event_loop);
        }
        self.active_window = Some(focus_wid);
        if let Some(ws) = self.windows.get_mut(&focus_wid) {
            ws.window.focus_window();
            ws.ui
                .show_toast(format!("Restored {label} ({summary})"), 2.4);
        }
        self.sync_menu_checks(focus_wid);
        self.request_redraw_win(focus_wid);
    }

    pub(crate) fn prompt_save_workspace_bundle(&mut self, win_id: WindowId) {
        let snap = self.capture_workspace_snapshot();
        if snap.windows.is_empty() {
            return;
        }
        let summary = snap.summary_label();
        let store = load_store(&self.workspace_store_path);
        let mut n = store.bundles.len() + 1;
        let default_name = loop {
            let candidate = format!("Workspace {n}");
            if find_bundle(&store, &candidate).is_none() {
                break candidate;
            }
            n += 1;
        };
        let existing = bundles_sorted_recent(&store)
            .into_iter()
            .map(|b| (b.name.clone(), b.snapshot.summary_label()))
            .collect();
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.palette.open = false;
            ws.ui.tab_context_menu = None;
            ws.ui
                .switcher
                .open_workspace_save_prompt(existing, default_name, summary);
            ws.overlay_scroll_accum = 0.0;
            ws.dragging_overlay_scrollbar = false;
            ws.window.request_redraw();
        }
    }

    pub(crate) fn save_workspace_bundle_named(&mut self, win_id: WindowId, name: &str) {
        let snap = self.capture_workspace_snapshot();
        if snap.windows.is_empty() {
            return;
        }
        let summary = snap.summary_label();
        let mut store = load_store(&self.workspace_store_path);
        let Some(saved_name) = upsert_bundle(&mut store, name, snap) else {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.ui.show_toast("Workspace name cannot be empty", 2.0);
                ws.window.request_redraw();
            }
            return;
        };
        let msg = match save_store_atomic(&self.workspace_store_path, &store) {
            Ok(()) => format!("Saved workspace \"{saved_name}\" ({summary})"),
            Err(e) => format!("Failed to save workspace: {e}"),
        };
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.show_toast(msg, 2.4);
            ws.window.request_redraw();
        }
    }

    pub(crate) fn open_workspace_bundle_picker(&mut self, win_id: WindowId) {
        let store = load_store(&self.workspace_store_path);
        let mut entries: Vec<SwitcherEntry> = bundles_sorted_recent(&store)
            .into_iter()
            .map(|b| SwitcherEntry {
                label: b.name.clone(),
                subtitle: b.snapshot.summary_label(),
                target: SwitcherTarget::RestoreWorkspaceBundle(b.name.clone()),
            })
            .collect();
        if let Some(last) = &store.last_session
            && should_prompt_restore_for_mode(last, &self.config.window_save_state)
        {
            entries.push(SwitcherEntry {
                label: "Previous Session (Auto-Saved)".into(),
                subtitle: last.summary_label(),
                target: SwitcherTarget::RestoreLastSession,
            });
        }
        if entries.is_empty() {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.ui.show_toast("No saved workspace bundles yet", 2.0);
                ws.window.request_redraw();
            }
            return;
        }
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.palette.open = false;
            ws.ui.switcher.open_with_prompt(
                "Restore Workspace Bundle: ",
                entries,
                0,
                false,
            );
            ws.overlay_scroll_accum = 0.0;
            ws.dragging_overlay_scrollbar = false;
            ws.window.request_redraw();
        }
    }

    pub(crate) fn restore_workspace_bundle_by_name(
        &mut self,
        win_id: WindowId,
        name: &str,
        event_loop: &ActiveEventLoop,
    ) {
        let store = load_store(&self.workspace_store_path);
        if let Some(bundle) = find_bundle(&store, name) {
            let label = format!("workspace \"{}\"", bundle.name);
            let snap = bundle.snapshot.clone();
            self.restore_workspace_snapshot(snap, None, &label, event_loop);
        } else if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui
                .show_toast(format!("Workspace \"{}\" not found", name.trim()), 2.0);
            ws.window.request_redraw();
        }
    }

    pub(crate) fn restore_last_session_from_disk(
        &mut self,
        win_id: WindowId,
        event_loop: &ActiveEventLoop,
    ) {
        let store = load_store(&self.workspace_store_path);
        if let Some(snap) = store.last_session {
            self.restore_workspace_snapshot(snap, None, "previous session", event_loop);
        } else if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.ui.show_toast("No previous session saved", 2.0);
            ws.window.request_redraw();
        }
    }

    pub(crate) fn sync_secure_input(&mut self) {
        let auto_active = if self.config.macos_auto_secure_input {
            self.active_window
                .and_then(|wid| self.windows.get(&wid))
                .filter(|ws| ws.focused)
                .and_then(|ws| ws.panes.get(&ws.ui.layout.active_pane()))
                .is_some_and(|pane| match &pane.backend {
                    #[cfg(not(any(target_os = "ios", target_os = "android")))]
                    PaneBackend::Local(pty) => pty.is_password_input_active(),
                    _ => false,
                })
        } else {
            false
        };
        let desired = self.manual_secure_input || auto_active;
        if self.secure_input != desired {
            self.secure_input = desired;
            #[cfg(target_os = "macos")]
            macos_menu::set_secure_input(desired);
            if let Some(wid) = self.active_window {
                self.sync_menu_checks(wid);
            }
        }
    }

    pub(crate) fn sync_menu_checks(&self, win_id: WindowId) {
        #[cfg(target_os = "macos")]
        if let (Some(menu), Some(ws)) = (&self.mac_menu, self.windows.get(&win_id)) {
            let active = ws.ui.layout.active_pane();
            let readonly = ws.panes.get(&active).is_some_and(|p| p.readonly);
            menu.sync_checks(
                self.secure_input,
                readonly,
                ws.ui.inspector_open,
                ws.float_on_top,
                ws.ui.layout.is_zoomed(),
            );
        }
        #[cfg(not(target_os = "macos"))]
        let _ = win_id;
    }

    pub(crate) fn refresh_inspector_lines(&mut self, win_id: WindowId) {
        let sync_online = self.sync_conn.is_some();
        let theme_name = self.config.theme.name.clone();
        let sec = self.secure_input;
        let tbl = self.keybind_state.active_table().unwrap_or("default").to_owned();
        let Some(ws) = self.windows.get_mut(&win_id) else {
            return;
        };
        if !ws.ui.inspector_open && !ws.ui.inspector.open {
            return;
        }
        let active = ws.ui.layout.active_pane();
        let mut screen_lines = Vec::new();
        let mut modes_lines = Vec::new();
        let mut vt_log = Vec::new();
        if let Some(pane) = ws.panes.get_mut(&active) {
            pane.terminal.inspector_recording = ws.ui.inspector.open;
            let s = pane.terminal.screen();
            let stats = pane.terminal.memory_stats();
            screen_lines.push(format!(
                "Pane #{} | {}x{} | Zoom: {}",
                active.0,
                pane.terminal.cols(),
                pane.terminal.rows(),
                ws.ui.layout.is_zoomed()
            ));
            screen_lines.push(format!(
                "Cursor ({}, {}) {:?} | RO: {}",
                s.cursor.col, s.cursor.row, s.cursor.style, pane.readonly
            ));
            if let Some(cell_info) = pane.terminal.inspect_cell(s.cursor.col, s.cursor.row) {
                screen_lines.push(format!("Cell: {cell_info}"));
            }
            screen_lines.push(format!(
                "Scroll: hot={} cold={} ({} KiB, {:.1}x)",
                stats.hot_rows,
                stats.cold_rows,
                stats.total_resident_bytes / 1024,
                stats.compression_ratio
            ));
            screen_lines.push(format!(
                "Images: {} (anim: {})",
                pane.terminal.graphics.images().len(),
                pane.terminal.graphics.has_active_animations(),
            ));
            screen_lines.push(format!("Title: {}", pane.terminal.title));
            modes_lines.extend(pane.terminal.modes_summary());
            modes_lines.push(format!(
                "Theme: {theme_name} | Table: {tbl}",
            ));
            modes_lines.push(format!(
                "Sync: {} | Secure: {sec}",
                if sync_online { "connected" } else { "offline" }
            ));
            vt_log = pane.terminal.vt_event_log.iter().rev().cloned().collect();
        }
        if let Some(r) = &ws.renderer {
            let m = r.atlas.metrics();
            screen_lines.push(format!(
                "GPU: {:.1}x{:.1}px | {:.1}pt | atlas {}",
                m.cell_w, m.cell_h, ws.window_font_size, r.atlas.mask_packer.size
            ));
            screen_lines.push(format!("Blend: {:?}", r.alpha_blending()));
        }
        ws.ui.inspector.screen_lines = screen_lines.clone();
        ws.ui.inspector.modes_lines = modes_lines;
        ws.ui.inspector.set_vt_log(vt_log);
        let mut legacy = screen_lines;
        legacy.push(format!(
            "Theme: {theme_name} | Table: {tbl} | Sync: {} | Secure: {sec}",
            if sync_online { "connected" } else { "offline" }
        ));
        ws.ui.inspector_lines = legacy;
    }

    pub(crate) fn paste_text_into_window(&mut self, win_id: WindowId, txt: &str) {
        if txt.is_empty() {
            return;
        }
        let open_overlay = self.windows.get(&win_id).map(|ws| {
            (
                ws.ui.palette.open,
                ws.ui.switcher.open,
                ws.ui.search_bar.open,
            )
        });
        if let Some((true, _, _)) = open_overlay {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.ui.palette.push_query(txt);
                ws.overlay_scroll_accum = 0.0;
                ws.window.request_redraw();
            }
            return;
        }
        if let Some((_, true, _)) = open_overlay {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.ui.switcher.push_query(txt);
                ws.overlay_scroll_accum = 0.0;
                ws.window.request_redraw();
            }
            return;
        }
        if let Some((_, _, true)) = open_overlay {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.ui.search_bar.push_query(txt);
            }
            self.refresh_search_matches(win_id);
            return;
        }
        let bracketed = self
            .active_pane_in(win_id)
            .is_some_and(|p| p.terminal.modes.bracketed_paste);
        if self.config.clipboard_paste_protection
            && is_unsafe_paste(txt, bracketed, self.config.clipboard_paste_bracketed_safe)
            && let Some(ws) = self.windows.get_mut(&win_id)
        {
            ws.pending_paste_text = Some(txt.to_owned());
            let preview: String = txt
                .chars()
                .take(80)
                .map(|c| if c == '\n' || c == '\r' { '↵' } else if c == '\x1b' { '␛' } else { c })
                .collect();
            ws.ui
                .show_confirm_dialog(ConfirmDialog::paste_protection(&preview));
            ws.window.request_redraw();
            return;
        }
        self.write_paste_raw(win_id, txt, bracketed);
    }

    fn write_paste_raw(&mut self, win_id: WindowId, txt: &str, bracketed: bool) {
        if bracketed {
            let safe = txt.replace("\x1b[201~", "");
            let mut payload = Vec::with_capacity(safe.len() + 12);
            payload.extend_from_slice(b"\x1b[200~");
            payload.extend_from_slice(safe.as_bytes());
            payload.extend_from_slice(b"\x1b[201~");
            self.write_to_active_pane(win_id, &payload);
        } else {
            self.write_to_active_pane(win_id, txt.as_bytes());
        }
    }

    pub(crate) fn select_all_in(&mut self, win_id: WindowId) {
        if let Some(pane) = self.active_pane_mut_in(win_id) {
            let rows = pane.terminal.rows() as usize;
            let cols = pane.terminal.cols();
            let base = pane.terminal.screen().viewport_base_abs_row();
            pane.terminal.selection = Some(Selection {
                start_abs_row: 0,
                start_col: 0,
                end_abs_row: base + rows.saturating_sub(1),
                end_col: cols.saturating_sub(1),
            });
        }
        self.request_redraw_win(win_id);
    }

    pub(crate) fn copy_selection_in(&mut self, win_id: WindowId) -> bool {
        self.copy_selection_formatted_in(win_id, "plain")
    }

    pub(crate) fn copy_selection_formatted_in(&mut self, win_id: WindowId, fmt: &str) -> bool {
        let trim = self.config.clipboard_trim_trailing_spaces;
        let clear = self.config.selection_clear_on_copy;
        let Some(p) = self.active_pane_mut_in(win_id) else {
            return false;
        };
        let Some(sel) = p.terminal.selection else {
            return false;
        };
        let kind = match fmt.trim().to_ascii_lowercase().as_str() {
            "vt" => phantom_vt::formatter::FormatKind::Vt,
            "html" => phantom_vt::formatter::FormatKind::Html,
            _ => phantom_vt::formatter::FormatKind::Plain,
        };
        let mut txt = phantom_vt::formatter::format_selection(&p.terminal, sel, kind);
        if trim && matches!(kind, phantom_vt::formatter::FormatKind::Plain) {
            txt = txt
                .lines()
                .map(str::trim_end)
                .collect::<Vec<_>>()
                .join("\n");
        }
        if txt.is_empty() {
            return false;
        }
        set_clipboard_text(&txt);
        if clear {
            p.terminal.selection = None;
        }
        self.maybe_toast_app_notification(win_id, "clipboard-copy", "Copied to clipboard");
        self.request_redraw_win(win_id);
        true
    }

    fn open_config_file(&self) {
        let path = Config::resolve_active_config_path(self.opts.config_path.as_deref());
        if !path.exists() {
            let _ = self.config.save_to_path(&path);
        }
        open_path_or_url(&path.display().to_string());
    }

    pub(crate) fn apply_undo_in(&mut self, win_id: WindowId, is_redo: bool) {
        let entry = self.windows.get_mut(&win_id).and_then(|ws| {
            if is_redo {
                ws.redo_stack.pop()
            } else {
                ws.undo_stack.pop()
            }
        });
        let Some(entry) = entry else {
            return;
        };
        let mut font_reconfig = false;
        let inverse = match entry {
            UndoEntry::TerminalTitle { pane_id, prev } => {
                let mut cur_title = String::new();
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    if let Some(pane) = ws.panes.get_mut(&pane_id) {
                        cur_title = pane.terminal.title.clone();
                        pane.terminal.title = prev.clone();
                    }
                    if pane_id == ws.ui.layout.active_pane() && ws.window_title_override.is_none() {
                        ws.window
                            .set_title(&format_window_title(&prev, ws.bell_title_marker));
                    }
                }
                UndoEntry::TerminalTitle {
                    pane_id,
                    prev: cur_title,
                }
            }
            UndoEntry::TabTitle { tab_idx, prev } => {
                let mut cur_title = String::new();
                if let Some(ws) = self.windows.get_mut(&win_id)
                    && let Some(tab) = ws.ui.layout.tabs.get_mut(tab_idx)
                {
                    cur_title = tab.title.clone();
                    tab.title = prev;
                }
                UndoEntry::TabTitle {
                    tab_idx,
                    prev: cur_title,
                }
            }
            UndoEntry::FontSize { prev } => {
                let cur = self
                    .windows
                    .get(&win_id)
                    .map(|w| w.window_font_size)
                    .unwrap_or(self.default_font_size);
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.window_font_size = prev;
                }
                font_reconfig = true;
                UndoEntry::FontSize { prev: cur }
            }
        };
        if let Some(ws) = self.windows.get_mut(&win_id) {
            if is_redo {
                ws.undo_stack.push(inverse);
            } else {
                ws.redo_stack.push(inverse);
            }
        }
        if font_reconfig {
            self.apply_font_reconfigure(win_id);
        }
        self.request_redraw_win(win_id);
    }

    pub(crate) fn toggle_fullscreen_in(&mut self, win_id: WindowId) {
        let non_native = self.config.macos_non_native_fullscreen.clone();
        if let Some(ws) = self.windows.get(&win_id) {
            if is_window_fullscreen(&ws.window) {
                map_fullscreen_exit(&ws.window);
            } else {
                map_fullscreen_enter(&non_native, &ws.window);
            }
        }
    }

    pub(crate) fn toggle_quick_terminal_in(&mut self, win_id: WindowId) {
        let pos = self.config.quick_terminal_position.clone();
        #[cfg(target_os = "macos")]
        let size_spec = self.config.quick_terminal_size.clone();
        #[cfg(target_os = "macos")]
        let space_beh = self.config.quick_terminal_space_behavior.clone();
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.quick_terminal = !ws.quick_terminal;
            let scale = ws.window.scale_factor();
            if ws.quick_terminal {
                let sz = ws.window.inner_size().to_logical::<f64>(scale);
                ws.saved_normal_size = Some((sz.width, sz.height));
                if let Ok(p) = ws.window.outer_position() {
                    let lp = p.to_logical::<i32>(scale);
                    ws.saved_normal_pos = Some((lp.x, lp.y));
                }
                ws.window.set_visible(true);
                #[cfg(target_os = "macos")]
                macos_menu::configure_quick_terminal_window(
                    &ws.window,
                    &pos,
                    &size_spec,
                    &space_beh,
                );
                #[cfg(not(target_os = "macos"))]
                apply_quick_terminal_geometry(&ws.window, &pos);
                let _ = &pos;
                ws.window.focus_window();
            } else {
                if let Some((w, h)) = ws.saved_normal_size.take() {
                    let _ = ws
                        .window
                        .request_inner_size(winit::dpi::LogicalSize::new(w, h));
                }
                if let Some((x, y)) = ws.saved_normal_pos.take() {
                    ws.window
                        .set_outer_position(winit::dpi::LogicalPosition::new(x, y));
                }
                if !ws.float_on_top {
                    ws.window.set_window_level(WindowLevel::Normal);
                }
            }
            ws.window.request_redraw();
        }
    }

    pub(crate) fn execute_menu_action_in(
        &mut self,
        win_id: WindowId,
        action: MenuAction,
        event_loop: &ActiveEventLoop,
    ) {
        match action {
            MenuAction::About => {
                #[cfg(target_os = "macos")]
                macos_menu::show_about_panel();
            }
            MenuAction::CheckForUpdates => {
                #[cfg(target_os = "macos")]
                macos_menu::show_info_alert(
                    "Phantom is up to date",
                    &format!(
                        "Phantom v{} is the latest local build.",
                        env!("CARGO_PKG_VERSION")
                    ),
                );
            }
            MenuAction::OpenConfig => self.open_config_file(),
            MenuAction::ReloadConfig => {
                self.execute_palette_action_in(win_id, PaletteAction::ReloadConfig, event_loop);
            }
            MenuAction::ToggleSecureInput => {
                self.manual_secure_input = !self.manual_secure_input;
                self.sync_secure_input();
                if self.config.macos_secure_input_indication
                    && let Some(ws) = self.windows.get_mut(&win_id)
                {
                    let msg = if self.manual_secure_input {
                        "Secure keyboard entry enabled"
                    } else {
                        "Secure keyboard entry disabled"
                    };
                    ws.ui.show_toast(msg, 1.8);
                }
                self.sync_menu_checks(win_id);
                self.request_redraw_win(win_id);
            }
            MenuAction::MakeDefaultTerminal => {
                #[cfg(target_os = "macos")]
                macos_menu::show_info_alert(
                    "Make Phantom the Default Terminal",
                    "Set Phantom.app as the handler for shell scripts / terminal URIs in Finder Get Info or System Settings.",
                );
            }
            MenuAction::Quit => self.shutdown_and_exit(event_loop),
            MenuAction::NewWindow => self.request_new_window(Some(win_id), None, event_loop),
            MenuAction::NewTab => self.new_tab_in(win_id),
            MenuAction::SplitRight => self.split_active_in(win_id, SplitAxis::Horizontal, false),
            MenuAction::SplitLeft => self.split_active_in(win_id, SplitAxis::Horizontal, true),
            MenuAction::SplitDown => self.split_active_in(win_id, SplitAxis::Vertical, false),
            MenuAction::SplitUp => self.split_active_in(win_id, SplitAxis::Vertical, true),
            MenuAction::Close => self.request_close_active_pane(win_id, event_loop),
            MenuAction::CloseTab => self.request_close_active_tab(win_id, event_loop),
            MenuAction::CloseWindow => self.request_close_window(win_id, event_loop),
            MenuAction::CloseAllWindows => {
                self.shutdown_and_exit(event_loop);
                return;
            }
            MenuAction::Undo => self.apply_undo_in(win_id, false),
            MenuAction::Redo => self.apply_undo_in(win_id, true),
            MenuAction::Copy => {
                let overlay_query = self.windows.get(&win_id).and_then(|ws| {
                    if ws.ui.palette.open {
                        Some(ws.ui.palette.query.clone())
                    } else if ws.ui.switcher.open {
                        Some(ws.ui.switcher.query.clone())
                    } else if ws.ui.search_bar.open {
                        Some(ws.ui.search_bar.query.clone())
                    } else {
                        None
                    }
                });
                if let Some(q) = overlay_query {
                    if !q.is_empty() {
                        set_clipboard_text(&q);
                    }
                } else {
                    let _ = self.copy_selection_in(win_id);
                }
            }
            MenuAction::Paste | MenuAction::PasteSelection => {
                if let Some(txt) = get_clipboard_text() {
                    self.paste_text_into_window(win_id, &txt);
                }
            }
            MenuAction::SelectAll => {
                let handled_overlay = self.windows.get_mut(&win_id).is_some_and(|ws| {
                    if ws.ui.palette.open {
                        ws.ui.palette.select_all_query();
                        true
                    } else if ws.ui.switcher.open {
                        ws.ui.switcher.select_all_query();
                        true
                    } else if ws.ui.search_bar.open {
                        ws.ui.search_bar.select_all_query();
                        true
                    } else {
                        false
                    }
                });
                if handled_overlay {
                    self.request_redraw_win(win_id);
                } else {
                    self.select_all_in(win_id);
                }
            }
            MenuAction::Find => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.search_bar.open_bar();
                }
            }
            MenuAction::FindNext => {
                if let Some(ws) = self.windows.get_mut(&win_id)
                    && let Some(m) = ws.ui.search_bar.step_next().cloned()
                {
                    let pid = ws.ui.layout.active_pane();
                    if let Some(p) = ws.panes.get_mut(&pid) {
                        let base = p.terminal.screen().viewport_base_abs_row();
                        p.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
                    }
                }
            }
            MenuAction::FindPrevious => {
                if let Some(ws) = self.windows.get_mut(&win_id)
                    && let Some(m) = ws.ui.search_bar.step_prev().cloned()
                {
                    let pid = ws.ui.layout.active_pane();
                    if let Some(p) = ws.panes.get_mut(&pid) {
                        let base = p.terminal.screen().viewport_base_abs_row();
                        p.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
                    }
                }
            }
            MenuAction::HideFindBar => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.search_bar.close_bar();
                }
            }
            MenuAction::UseSelectionForFind => {
                let sel = self
                    .active_pane_mut_in(win_id)
                    .and_then(|p| p.terminal.selected_text());
                if let Some(txt) = sel
                    && let Some(ws) = self.windows.get_mut(&win_id)
                {
                    ws.ui.search_bar.open_bar();
                    ws.ui.search_bar.query = txt;
                    self.refresh_search_matches(win_id);
                }
            }
            MenuAction::JumpToSelection => {
                if let Some(p) = self.active_pane_mut_in(win_id)
                    && let Some(sel) = p.terminal.selection
                {
                    let ((r0, _), _) = sel.normalized();
                    let base = p.terminal.screen().viewport_base_abs_row();
                    p.terminal.viewport_scroll = base.saturating_sub(r0);
                }
            }
            MenuAction::ClearScreen => {
                self.execute_palette_action_in(win_id, PaletteAction::ClearScreen, event_loop);
            }
            MenuAction::CommandPalette => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.palette.toggle();
                }
            }
            MenuAction::SessionSwitcher => {
                self.execute_palette_action_in(win_id, PaletteAction::SessionSwitcher, event_loop);
            }
            MenuAction::QuickTerminal => self.toggle_quick_terminal_in(win_id),
            MenuAction::IncreaseFontSize => self.adjust_window_font_size(win_id, 1.0, false),
            MenuAction::DecreaseFontSize => self.adjust_window_font_size(win_id, -1.0, false),
            MenuAction::ResetFontSize => {
                let def = self.default_font_size;
                self.adjust_window_font_size(win_id, def, true);
            }
            MenuAction::SelectFontFamily => self.open_font_family_picker(win_id),
            MenuAction::SetFontSize => self.open_font_size_picker(win_id),
            MenuAction::SaveWorkspaceBundle => self.prompt_save_workspace_bundle(win_id),
            MenuAction::RestoreWorkspaceBundle => self.open_workspace_bundle_picker(win_id),
            MenuAction::ChangeTerminalTitle => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let pid = ws.ui.layout.active_pane();
                    let current = ws
                        .panes
                        .get(&pid)
                        .map(|p| p.terminal.title.clone())
                        .unwrap_or_default();
                    ws.ui.palette.open = false;
                    ws.ui.tab_context_menu = None;
                    ws.ui.switcher.open_rename_terminal_prompt(pid, current);
                    ws.overlay_scroll_accum = 0.0;
                    ws.dragging_overlay_scrollbar = false;
                    ws.window.request_redraw();
                }
            }
            MenuAction::ChangeTabTitle => {
                if let Some(idx) = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_tab) {
                    self.rename_tab_at(win_id, idx);
                }
            }
            MenuAction::ToggleReadonly => {
                if let Some(p) = self.active_pane_mut_in(win_id) {
                    p.readonly = !p.readonly;
                }
            }
            MenuAction::ToggleInspector => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let next = !ws.ui.inspector.open;
                    ws.ui.inspector.open = next;
                    ws.ui.inspector_open = next;
                    let pid = ws.ui.layout.active_pane();
                    if let Some(pane) = ws.panes.get_mut(&pid) {
                        pane.terminal.inspector_recording = next;
                    }
                }
                self.refresh_inspector_lines(win_id);
            }
            MenuAction::ToggleFullScreen => self.toggle_fullscreen_in(win_id),
            MenuAction::ReturnToDefaultSize => {
                if let Some(ws) = self.windows.get(&win_id) {
                    let _ = ws.window.request_inner_size(winit::dpi::LogicalSize::new(
                        ws.default_window_size.0,
                        ws.default_window_size.1,
                    ));
                }
            }
            MenuAction::UseAsDefault => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let sz = ws
                        .window
                        .inner_size()
                        .to_logical::<f64>(ws.window.scale_factor());
                    ws.default_window_size = (sz.width.max(320.0), sz.height.max(200.0));
                }
            }
            MenuAction::ToggleFloatOnTop => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.float_on_top = !ws.float_on_top;
                    ws.window.set_window_level(if ws.float_on_top {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    });
                }
            }
            MenuAction::ToggleVisibility => {
                #[cfg(target_os = "macos")]
                macos_menu::toggle_visibility();
            }
            MenuAction::PreviousTab => {
                let mut changed = None;
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let prev = ws.ui.layout.active_pane();
                    ws.ui.layout.prev_tab();
                    let next = ws.ui.layout.active_pane();
                    if next != prev {
                        changed = Some((prev, next));
                    }
                }
                self.sync_pane_grid_sizes(win_id);
                if let Some((prev, next)) = changed {
                    self.on_active_pane_changed(win_id, Some(prev), next);
                }
            }
            MenuAction::NextTab => {
                let mut changed = None;
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let prev = ws.ui.layout.active_pane();
                    ws.ui.layout.next_tab();
                    let next = ws.ui.layout.active_pane();
                    if next != prev {
                        changed = Some((prev, next));
                    }
                }
                self.sync_pane_grid_sizes(win_id);
                if let Some((prev, next)) = changed {
                    self.on_active_pane_changed(win_id, Some(prev), next);
                }
            }
            MenuAction::ZoomSplit => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.layout.toggle_zoom_split();
                }
                self.sync_pane_grid_sizes(win_id);
            }
            MenuAction::EqualizeSplits => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.layout.equalize_splits();
                }
                self.sync_pane_grid_sizes(win_id);
            }
            MenuAction::SelectPrevSplit => {
                let mut changed = None;
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let prev = ws.ui.layout.active_pane();
                    if let Some(next) = ws.ui.layout.focus_cycle_split(-1)
                        && next != prev
                    {
                        changed = Some((prev, next));
                    }
                }
                if let Some((prev, next)) = changed {
                    self.on_active_pane_changed(win_id, Some(prev), next);
                }
                self.sync_pane_grid_sizes(win_id);
            }
            MenuAction::SelectNextSplit => {
                let mut changed = None;
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let prev = ws.ui.layout.active_pane();
                    if let Some(next) = ws.ui.layout.focus_cycle_split(1)
                        && next != prev
                    {
                        changed = Some((prev, next));
                    }
                }
                if let Some((prev, next)) = changed {
                    self.on_active_pane_changed(win_id, Some(prev), next);
                }
                self.sync_pane_grid_sizes(win_id);
            }
            MenuAction::SelectSplitAbove
            | MenuAction::SelectSplitBelow
            | MenuAction::SelectSplitLeft
            | MenuAction::SelectSplitRight => {
                let mut changed = None;
                if let Some(ws) = self.windows.get_mut(&win_id)
                    && let Some(r) = &ws.renderer
                {
                    let (vw, vh) = r.viewport_size();
                    let prev = ws.ui.layout.active_pane();
                    let dir = match action {
                        MenuAction::SelectSplitAbove => FocusDir::Up,
                        MenuAction::SelectSplitBelow => FocusDir::Down,
                        MenuAction::SelectSplitLeft => FocusDir::Left,
                        _ => FocusDir::Right,
                    };
                    if let Some(next) = ws.ui.layout.focus_direction(dir, vw as f32, vh as f32)
                        && next != prev
                    {
                        changed = Some((prev, next));
                    }
                }
                if let Some((prev, next)) = changed {
                    self.on_active_pane_changed(win_id, Some(prev), next);
                }
                self.sync_pane_grid_sizes(win_id);
            }
            MenuAction::ResizeSplitUp
            | MenuAction::ResizeSplitDown
            | MenuAction::ResizeSplitLeft
            | MenuAction::ResizeSplitRight => {
                let dir = match action {
                    MenuAction::ResizeSplitUp => FocusDir::Up,
                    MenuAction::ResizeSplitDown => FocusDir::Down,
                    MenuAction::ResizeSplitLeft => FocusDir::Left,
                    _ => FocusDir::Right,
                };
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.layout.resize_active_split(dir, 0.05);
                }
                self.sync_pane_grid_sizes(win_id);
            }
            MenuAction::Help => {
                #[cfg(target_os = "macos")]
                macos_menu::show_info_alert(
                    "Phantom Keyboard & Menu Guide",
                    "Cmd+T New Tab  |  Cmd+D Split Right  |  Cmd+Shift+D Split Down\n\
                     Cmd+Shift+P Command Palette  |  Cmd+Shift+K Session Switcher\n\
                     Cmd+F Find  |  Cmd+K Clear Screen  |  Cmd+Shift+Enter Zoom Split\n\
                     Cmd+Opt+I Inspector  |  Cmd+, Preferences  |  Cmd+Shift+, Reload Config",
                );
            }
        }
        if self.config.window_title.is_none()
            && let Some(ws) = self.windows.get(&win_id)
            && ws.window_title_override.is_none()
            && let Some(p) = ws.panes.get(&ws.ui.layout.active_pane())
        {
            ws.window
                .set_title(&format_window_title(&p.terminal.title, ws.bell_title_marker));
        }
        self.refresh_inspector_lines(win_id);
        self.sync_secure_input();
        self.sync_menu_checks(win_id);
        self.request_redraw_win(win_id);
    }

    pub(crate) fn refresh_search_matches(&mut self, win_id: WindowId) {
        if let Some(ws) = self.windows.get_mut(&win_id) {
            let pid = ws.ui.layout.active_pane();
            if let Some(pane) = ws.panes.get_mut(&pid) {
                let res = pane.terminal.search(
                    &ws.ui.search_bar.query,
                    ws.ui.search_bar.use_regex,
                    ws.ui.search_bar.case_insensitive,
                    1000,
                );
                ws.ui.search_bar.set_matches(res);
                if let Some(m) = ws.ui.search_bar.current_match().cloned() {
                    let base = pane.terminal.screen().viewport_base_abs_row();
                    pane.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
                }
            }
            ws.window.request_redraw();
        }
    }

    fn execute_confirm_dialog_result(
        &mut self,
        win_id: WindowId,
        hit: ConfirmDialogHit,
        event_loop: &ActiveEventLoop,
    ) {
        let (pending_pane, pending_tab_idx, pending_win, pending_paste, pending_restore) =
            match self.windows.get_mut(&win_id) {
                Some(ws) => (
                    ws.pending_close_pane.take(),
                    ws.pending_close_tab_idx.take(),
                    std::mem::take(&mut ws.pending_close_window),
                    ws.pending_paste_text.take(),
                    ws.pending_restore_snapshot.take(),
                ),
                None => return,
            };
        if hit != ConfirmDialogHit::Confirm {
            if pending_restore.is_some() {
                self.clear_last_session_on_disk();
            }
            self.request_redraw_win(win_id);
            return;
        }
        if let Some(snap) = pending_restore {
            self.clear_last_session_on_disk();
            self.restore_workspace_snapshot(snap, Some(win_id), "previous session", event_loop);
            return;
        }
        if let Some(txt) = pending_paste {
            let bracketed = self
                .active_pane_in(win_id)
                .is_some_and(|p| p.terminal.modes.bracketed_paste);
            self.write_paste_raw(win_id, &txt, bracketed);
        } else if pending_win {
            self.close_window_now(win_id, event_loop);
        } else if let Some(tab_idx) = pending_tab_idx {
            self.close_tab_at_now(win_id, tab_idx, event_loop);
        } else if let Some(pid) = pending_pane {
            self.close_pane(win_id, pid, true, event_loop);
        }
    }

    fn handle_overlay_key(
        &mut self,
        win_id: WindowId,
        mods: ModifiersState,
        event: &winit::event::KeyEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        let (has_confirm, has_tab_menu, has_overview, has_palette, has_switcher, has_search) =
            match self.windows.get(&win_id) {
                Some(ws) => (
                    ws.ui.confirm_dialog.is_some(),
                    ws.ui.tab_context_menu.is_some(),
                    ws.ui.tab_overview.open,
                    ws.ui.palette.open,
                    ws.ui.switcher.open,
                    ws.ui.search_bar.open,
                ),
                None => return false,
            };

        let primary = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.control_key()
        };
        let ctrl_emacs = cfg!(target_os = "macos")
            && mods.control_key()
            && !mods.super_key()
            && !mods.alt_key();
        let unmod_char = match key_without_modifiers_compat(event) {
            Key::Character(s) => Some(s.to_ascii_lowercase()),
            _ => match &event.logical_key {
                Key::Character(s) => Some(s.to_ascii_lowercase()),
                _ => None,
            },
        };
        let unmod_str = unmod_char.as_deref();

        if has_confirm {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        let _ = ws.ui.confirm_dialog_escape();
                    }
                    self.execute_confirm_dialog_result(win_id, ConfirmDialogHit::Cancel, event_loop);
                }
                Key::Named(NamedKey::Enter) => {
                    let hit = self
                        .windows
                        .get_mut(&win_id)
                        .and_then(|ws| ws.ui.confirm_dialog_enter())
                        .map(|(h, _)| h)
                        .unwrap_or(ConfirmDialogHit::Cancel);
                    self.execute_confirm_dialog_result(win_id, hit, event_loop);
                }
                Key::Named(NamedKey::Tab | NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                    if let Some(ws) = self.windows.get_mut(&win_id)
                        && let Some(d) = &mut ws.ui.confirm_dialog
                    {
                        d.toggle_selection();
                    }
                    self.request_redraw_win(win_id);
                }
                _ => {}
            }
            return true;
        }

        if has_tab_menu {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.close_tab_context_menu();
                    }
                    self.request_redraw_win(win_id);
                }
                Key::Named(NamedKey::ArrowUp) => {
                    if let Some(ws) = self.windows.get_mut(&win_id)
                        && ws.ui.move_tab_context_menu_selection(-1)
                    {
                        ws.window.request_redraw();
                    }
                }
                Key::Named(NamedKey::ArrowDown) => {
                    if let Some(ws) = self.windows.get_mut(&win_id)
                        && ws.ui.move_tab_context_menu_selection(1)
                    {
                        ws.window.request_redraw();
                    }
                }
                Key::Named(NamedKey::Enter) => {
                    let chosen = self
                        .windows
                        .get_mut(&win_id)
                        .and_then(|ws| ws.ui.activate_tab_context_menu_selection());
                    if let Some((tab_idx, action)) = chosen {
                        self.execute_tab_context_action(win_id, tab_idx, action, event_loop);
                    }
                }
                _ => {}
            }
            return true;
        }

        if has_overview {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.tab_overview.open = false;
                    }
                }
                Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft) => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.tab_overview_move(-1);
                    }
                }
                Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight) => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.tab_overview_move(1);
                    }
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        let _ = ws.ui.tab_overview_accept();
                    }
                    self.sync_pane_grid_sizes(win_id);
                }
                _ => {}
            }
            self.request_redraw_win(win_id);
            return true;
        }

        if has_palette {
            let mut accepted_cmd: Option<PaletteCommand> = None;
            let mut copy_query: Option<String> = None;
            let mut paste_into = false;
            if let Some(ws) = self.windows.get_mut(&win_id) {
                let unified =
                    ws.ui.palette.show_all_entries || !ws.ui.palette.custom_entries.is_empty();
                let visible = ws.ui.overlay_visible_rows();
                let close_shortcut = matches!(&event.logical_key, Key::Named(NamedKey::Escape))
                    || (ctrl_emacs && matches!(unmod_str, Some("c" | "g" | "[")))
                    || (primary && mods.shift_key() && unmod_str == Some("p"));
                if close_shortcut {
                    ws.ui.palette.open = false;
                    ws.ui.palette.query_selected_all = false;
                    ws.ime_preedit.clear();
                    ws.ime_cursor = None;
                    ws.window.set_ime_allowed(false);
                    ws.window.set_ime_allowed(true);
                    ws.overlay_scroll_accum = 0.0;
                    ws.dragging_overlay_scrollbar = false;
                } else if primary && !mods.shift_key() && !mods.alt_key() {
                    match &event.logical_key {
                        Key::Named(NamedKey::Backspace) => {
                            ws.ui.palette.clear_query();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Key::Named(NamedKey::ArrowUp) => {
                            if unified {
                                ws.ui.palette.jump_to_edge_items_in_view(false, visible);
                            } else {
                                ws.ui.palette.jump_to_edge_in_view(false, visible);
                            }
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            if unified {
                                ws.ui.palette.jump_to_edge_items_in_view(true, visible);
                            } else {
                                ws.ui.palette.jump_to_edge_in_view(true, visible);
                            }
                        }
                        _ => match unmod_str {
                            Some("a") => ws.ui.palette.select_all_query(),
                            Some("c") if !ws.ui.palette.query.is_empty() => {
                                copy_query = Some(ws.ui.palette.query.clone());
                            }
                            Some("x") if !ws.ui.palette.query.is_empty() => {
                                copy_query = Some(ws.ui.palette.query.clone());
                                ws.ui.palette.clear_query();
                                ws.overlay_scroll_accum = 0.0;
                            }
                            Some("v") => paste_into = true,
                            _ => {}
                        },
                    }
                } else if ctrl_emacs {
                    match unmod_str {
                        Some("n") => {
                            if unified {
                                ws.ui.palette.move_selection_items_in_view(1, visible);
                            } else {
                                ws.ui.palette.move_selection_in_view(1, visible);
                            }
                        }
                        Some("p") => {
                            if unified {
                                ws.ui.palette.move_selection_items_in_view(-1, visible);
                            } else {
                                ws.ui.palette.move_selection_in_view(-1, visible);
                            }
                        }
                        Some("u") => {
                            ws.ui.palette.clear_query();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Some("w") => {
                            ws.ui.palette.pop_query_word();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Some("h") => {
                            ws.ui.palette.pop_query();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Some("m" | "j") => {
                            accepted_cmd = if unified {
                                ws.ui.palette.accept_command()
                            } else {
                                ws.ui.palette.accept().map(PaletteCommand::Builtin)
                            };
                            ws.overlay_scroll_accum = 0.0;
                            ws.dragging_overlay_scrollbar = false;
                        }
                        _ => {}
                    }
                } else {
                    match &event.logical_key {
                        Key::Named(NamedKey::Home) => {
                            if unified {
                                ws.ui.palette.jump_to_edge_items_in_view(false, visible);
                            } else {
                                ws.ui.palette.jump_to_edge_in_view(false, visible);
                            }
                        }
                        Key::Named(NamedKey::End) => {
                            if unified {
                                ws.ui.palette.jump_to_edge_items_in_view(true, visible);
                            } else {
                                ws.ui.palette.jump_to_edge_in_view(true, visible);
                            }
                        }
                        Key::Named(NamedKey::ArrowUp) if mods.alt_key() => {
                            if unified {
                                ws.ui
                                    .palette
                                    .page_selection_items_in_view(-(visible as isize), visible);
                            } else {
                                ws.ui
                                    .palette
                                    .page_selection_in_view(-(visible as isize), visible);
                            }
                        }
                        Key::Named(NamedKey::ArrowDown) if mods.alt_key() => {
                            if unified {
                                ws.ui
                                    .palette
                                    .page_selection_items_in_view(visible as isize, visible);
                            } else {
                                ws.ui
                                    .palette
                                    .page_selection_in_view(visible as isize, visible);
                            }
                        }
                        Key::Named(NamedKey::ArrowUp) => {
                            if unified {
                                ws.ui.palette.move_selection_items_in_view(-1, visible);
                            } else {
                                ws.ui.palette.move_selection_in_view(-1, visible);
                            }
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            if unified {
                                ws.ui.palette.move_selection_items_in_view(1, visible);
                            } else {
                                ws.ui.palette.move_selection_in_view(1, visible);
                            }
                        }
                        Key::Named(NamedKey::Tab) => {
                            let delta = if mods.shift_key() { -1 } else { 1 };
                            if unified {
                                ws.ui.palette.move_selection_items_in_view(delta, visible);
                            } else {
                                ws.ui.palette.move_selection_in_view(delta, visible);
                            }
                        }
                        Key::Named(NamedKey::PageUp) => {
                            if unified {
                                ws.ui
                                    .palette
                                    .page_selection_items_in_view(-(visible as isize), visible);
                            } else {
                                ws.ui
                                    .palette
                                    .page_selection_in_view(-(visible as isize), visible);
                            }
                        }
                        Key::Named(NamedKey::PageDown) => {
                            if unified {
                                ws.ui
                                    .palette
                                    .page_selection_items_in_view(visible as isize, visible);
                            } else {
                                ws.ui
                                    .palette
                                    .page_selection_in_view(visible as isize, visible);
                            }
                        }
                        Key::Named(NamedKey::Enter) => {
                            accepted_cmd = if unified {
                                ws.ui.palette.accept_command()
                            } else {
                                ws.ui.palette.accept().map(PaletteCommand::Builtin)
                            };
                            ws.ime_preedit.clear();
                            ws.ime_cursor = None;
                            ws.window.set_ime_allowed(false);
                            ws.window.set_ime_allowed(true);
                            ws.overlay_scroll_accum = 0.0;
                            ws.dragging_overlay_scrollbar = false;
                        }
                        Key::Named(NamedKey::Backspace) => {
                            if ws.ime_preedit.is_empty() {
                                if mods.alt_key() {
                                    ws.ui.palette.pop_query_word();
                                } else {
                                    ws.ui.palette.pop_query();
                                }
                                ws.overlay_scroll_accum = 0.0;
                            }
                        }
                        Key::Named(NamedKey::Space)
                            if !mods.super_key() && !mods.control_key() =>
                        {
                            ws.ui.palette.push_query(" ");
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Key::Character(s)
                            if !mods.super_key()
                                && !mods.control_key()
                                && !s.chars().all(|c| c.is_control()) =>
                        {
                            ws.ui.palette.push_query(s);
                            ws.overlay_scroll_accum = 0.0;
                        }
                        _ => {}
                    }
                }
            }
            if let Some(q) = copy_query {
                set_clipboard_text(&q);
            }
            if paste_into
                && let Some(txt) = get_clipboard_text()
                && let Some(ws) = self.windows.get_mut(&win_id)
            {
                ws.ui.palette.push_query(&txt);
                ws.overlay_scroll_accum = 0.0;
            }
            if let Some(cmd) = accepted_cmd {
                self.execute_palette_command(win_id, cmd, event_loop);
            }
            self.request_redraw_win(win_id);
            return true;
        }

        if has_switcher {
            let mut accepted: Option<SwitcherTarget> = None;
            let mut copy_query: Option<String> = None;
            let mut paste_into = false;
            if let Some(ws) = self.windows.get_mut(&win_id) {
                let visible = ws.ui.overlay_visible_rows();
                let close_shortcut = matches!(&event.logical_key, Key::Named(NamedKey::Escape))
                    || (ctrl_emacs && matches!(unmod_str, Some("c" | "g" | "[")))
                    || (primary && mods.shift_key() && unmod_str == Some("k"));
                if close_shortcut {
                    ws.ui.switcher.open = false;
                    ws.ui.switcher.query_selected_all = false;
                    ws.ime_preedit.clear();
                    ws.ime_cursor = None;
                    ws.window.set_ime_allowed(false);
                    ws.window.set_ime_allowed(true);
                    ws.overlay_scroll_accum = 0.0;
                    ws.dragging_overlay_scrollbar = false;
                } else if primary && !mods.shift_key() && !mods.alt_key() {
                    match &event.logical_key {
                        Key::Named(NamedKey::Backspace) => {
                            ws.ui.switcher.clear_query();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Key::Named(NamedKey::ArrowUp) => {
                            ws.ui.switcher.jump_to_edge_in_view(false, visible);
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            ws.ui.switcher.jump_to_edge_in_view(true, visible);
                        }
                        _ => match unmod_str {
                            Some("a") => ws.ui.switcher.select_all_query(),
                            Some("c") if !ws.ui.switcher.query.is_empty() => {
                                copy_query = Some(ws.ui.switcher.query.clone());
                            }
                            Some("x") if !ws.ui.switcher.query.is_empty() => {
                                copy_query = Some(ws.ui.switcher.query.clone());
                                ws.ui.switcher.clear_query();
                                ws.overlay_scroll_accum = 0.0;
                            }
                            Some("v") => paste_into = true,
                            _ => {}
                        },
                    }
                } else if ctrl_emacs {
                    match unmod_str {
                        Some("n") => ws.ui.switcher.move_selection_in_view(1, visible),
                        Some("p") => ws.ui.switcher.move_selection_in_view(-1, visible),
                        Some("u") => {
                            ws.ui.switcher.clear_query();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Some("w") => {
                            ws.ui.switcher.pop_query_word();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Some("h") => {
                            ws.ui.switcher.pop_query();
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Some("m" | "j") => {
                            accepted = ws.ui.switcher.accept();
                            ws.overlay_scroll_accum = 0.0;
                            ws.dragging_overlay_scrollbar = false;
                        }
                        _ => {}
                    }
                } else {
                    match &event.logical_key {
                        Key::Named(NamedKey::Home) => {
                            ws.ui.switcher.jump_to_edge_in_view(false, visible);
                        }
                        Key::Named(NamedKey::End) => {
                            ws.ui.switcher.jump_to_edge_in_view(true, visible);
                        }
                        Key::Named(NamedKey::ArrowUp) if mods.alt_key() => {
                            ws.ui
                                .switcher
                                .page_selection_in_view(-(visible as isize), visible);
                        }
                        Key::Named(NamedKey::ArrowDown) if mods.alt_key() => {
                            ws.ui
                                .switcher
                                .page_selection_in_view(visible as isize, visible);
                        }
                        Key::Named(NamedKey::ArrowUp) => {
                            ws.ui.switcher.move_selection_in_view(-1, visible);
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            ws.ui.switcher.move_selection_in_view(1, visible);
                        }
                        Key::Named(NamedKey::Tab) => {
                            let delta = if mods.shift_key() { -1 } else { 1 };
                            ws.ui.switcher.move_selection_in_view(delta, visible);
                        }
                        Key::Named(NamedKey::PageUp) => {
                            ws.ui
                                .switcher
                                .page_selection_in_view(-(visible as isize), visible);
                        }
                        Key::Named(NamedKey::PageDown) => {
                            ws.ui
                                .switcher
                                .page_selection_in_view(visible as isize, visible);
                        }
                        Key::Named(NamedKey::Enter) => {
                            accepted = ws.ui.switcher.accept();
                            ws.overlay_scroll_accum = 0.0;
                            ws.dragging_overlay_scrollbar = false;
                        }
                        Key::Named(NamedKey::Backspace) => {
                            if ws.ime_preedit.is_empty() {
                                if mods.alt_key() {
                                    ws.ui.switcher.pop_query_word();
                                } else {
                                    ws.ui.switcher.pop_query();
                                }
                                ws.overlay_scroll_accum = 0.0;
                            }
                        }
                        Key::Named(NamedKey::Space)
                            if !mods.super_key() && !mods.control_key() =>
                        {
                            ws.ui.switcher.push_query(" ");
                            ws.overlay_scroll_accum = 0.0;
                        }
                        Key::Character(s)
                            if !mods.super_key()
                                && !mods.control_key()
                                && !s.chars().all(|c| c.is_control()) =>
                        {
                            ws.ui.switcher.push_query(s);
                            ws.overlay_scroll_accum = 0.0;
                        }
                        _ => {}
                    }
                }
            }
            if let Some(q) = copy_query {
                set_clipboard_text(&q);
            }
            if paste_into
                && let Some(txt) = get_clipboard_text()
                && let Some(ws) = self.windows.get_mut(&win_id)
            {
                ws.ui.switcher.push_query(&txt);
                ws.overlay_scroll_accum = 0.0;
            }
            if let Some(target) = accepted {
                self.execute_switcher_target(win_id, target, event_loop);
            }
            self.request_redraw_win(win_id);
            return true;
        }

        if has_search {
            let mut need_refresh = false;
            let mut copy_query: Option<String> = None;
            let mut paste_into = false;
            if let Some(ws) = self.windows.get_mut(&win_id) {
                let close_shortcut = matches!(&event.logical_key, Key::Named(NamedKey::Escape))
                    || (ctrl_emacs && matches!(unmod_str, Some("c" | "g" | "[")));
                if close_shortcut {
                    ws.ui.search_bar.close_bar();
                    ws.ime_preedit.clear();
                    ws.ime_cursor = None;
                    ws.window.set_ime_allowed(false);
                    ws.window.set_ime_allowed(true);
                } else if primary && !mods.shift_key() && !mods.alt_key() {
                    match &event.logical_key {
                        Key::Named(NamedKey::Backspace) => {
                            ws.ui.search_bar.clear_query();
                            need_refresh = true;
                        }
                        _ => match unmod_str {
                            Some("a") => ws.ui.search_bar.select_all_query(),
                            Some("c") if !ws.ui.search_bar.query.is_empty() => {
                                copy_query = Some(ws.ui.search_bar.query.clone());
                            }
                            Some("x") if !ws.ui.search_bar.query.is_empty() => {
                                copy_query = Some(ws.ui.search_bar.query.clone());
                                ws.ui.search_bar.clear_query();
                                need_refresh = true;
                            }
                            Some("v") => paste_into = true,
                            _ => {}
                        },
                    }
                } else if ctrl_emacs {
                    match unmod_str {
                        Some("u") => {
                            ws.ui.search_bar.clear_query();
                            need_refresh = true;
                        }
                        Some("w") => {
                            ws.ui.search_bar.pop_query_word();
                            need_refresh = true;
                        }
                        Some("h") => {
                            ws.ui.search_bar.pop_query();
                            need_refresh = true;
                        }
                        _ => {}
                    }
                } else {
                    match &event.logical_key {
                        Key::Named(NamedKey::Enter) => {
                            let step = if mods.shift_key() {
                                ws.ui.search_bar.step_prev().cloned()
                            } else {
                                ws.ui.search_bar.step_next().cloned()
                            };
                            if let Some(m) = step {
                                let pid = ws.ui.layout.active_pane();
                                if let Some(p) = ws.panes.get_mut(&pid) {
                                    let base = p.terminal.screen().viewport_base_abs_row();
                                    p.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
                                }
                            }
                        }
                        Key::Named(NamedKey::Backspace) => {
                            if ws.ime_preedit.is_empty() {
                                if mods.alt_key() {
                                    ws.ui.search_bar.pop_query_word();
                                } else {
                                    ws.ui.search_bar.pop_query();
                                }
                                need_refresh = true;
                            }
                        }
                        Key::Named(NamedKey::Space)
                            if !mods.super_key() && !mods.control_key() =>
                        {
                            ws.ui.search_bar.push_query(" ");
                            need_refresh = true;
                        }
                        Key::Character(s)
                            if !mods.super_key()
                                && !mods.control_key()
                                && !s.chars().all(|c| c.is_control()) =>
                        {
                            ws.ui.search_bar.push_query(s);
                            need_refresh = true;
                        }
                        _ => {}
                    }
                }
            }
            if let Some(q) = copy_query {
                set_clipboard_text(&q);
            }
            if paste_into
                && let Some(txt) = get_clipboard_text()
                && let Some(ws) = self.windows.get_mut(&win_id)
            {
                ws.ui.search_bar.push_query(&txt);
                need_refresh = true;
            }
            if need_refresh {
                self.refresh_search_matches(win_id);
            } else {
                self.request_redraw_win(win_id);
            }
            return true;
        }

        false
    }

    fn process_terminal_side_effects(&mut self, win_id: WindowId, pane_id: PaneId) {
        let mut osc52_write: Option<Vec<u8>> = None;
        let mut osc52_read_sel: Option<u8> = None;
        let mut notifications: Vec<(String, String)> = Vec::new();
        let mut bell_fired = false;
        let mut progress_update: Option<Option<ProgressState>> = None;
        let mut pointer_update: Option<Option<String>> = None;
        let mut cmd_finish_msg: Option<(String, bool)> = None;
        let mut sync_active = false;
        let custom_title = self.config.window_title.is_some();
        let mut active_title_update: Option<String> = None;
        let now = Instant::now();
        let finish_after = Duration::from_millis(self.config.notify_on_command_finish_after_ms);
        let abnormal_after = Duration::from_millis(self.config.abnormal_command_exit_runtime);

        if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(pane) = ws.panes.get_mut(&pane_id)
        {
            if self.config.scroll_to_bottom_on_output && !ws.selecting {
                pane.terminal.viewport_scroll = 0;
            }
            if let Some((_, bytes)) = pane.terminal.pending_clipboard.take() {
                osc52_write = Some(bytes);
            }
            if let Some(sel) = pane.terminal.pending_clipboard_read.take() {
                osc52_read_sel = Some(sel);
            }
            if !pane.terminal.pending_notifications.is_empty() {
                notifications = std::mem::take(&mut pane.terminal.pending_notifications);
            }
            if pane.terminal.bell_count != pane.last_bell_count {
                pane.last_bell_count = pane.terminal.bell_count;
                bell_fired = true;
            }
            if pane.terminal.pointer_shape != pane.last_pointer_shape {
                pane.last_pointer_shape = pane.terminal.pointer_shape.clone();
                pointer_update = Some(pane.terminal.pointer_shape.clone());
            }
            if self.config.progress_style {
                let mapped = pane.terminal.progress.and_then(|p| match p {
                    ProgressReport::Hidden => None,
                    ProgressReport::Normal(v) => Some(ProgressState::Normal(v)),
                    ProgressReport::Error(v) => Some(ProgressState::Error(v)),
                    ProgressReport::Indeterminate => Some(ProgressState::Indeterminate),
                    ProgressReport::Paused(v) => Some(ProgressState::Paused(v)),
                });
                progress_update = Some(mapped);
            }
            if let Some(last_block) = pane.terminal.prompts.blocks().last() {
                if last_block.output_start_row.is_some() && last_block.end_row.is_none() {
                    if pane.active_cmd_block_id != Some(last_block.id) {
                        pane.active_cmd_block_id = Some(last_block.id);
                        pane.active_cmd_started_at = Some(now);
                    }
                } else if last_block.end_row.is_some()
                    && last_block.id != pane.last_notified_cmd_id
                    && pane.active_cmd_block_id == Some(last_block.id)
                {
                    let elapsed = pane
                        .active_cmd_started_at
                        .map(|t| now.saturating_duration_since(t))
                        .unwrap_or_default();
                    pane.active_cmd_block_id = None;
                    pane.active_cmd_started_at = None;
                    pane.last_notified_cmd_id = last_block.id;
                    let exit = last_block.exit_code.unwrap_or(0);
                    if elapsed >= finish_after {
                        let abnormal = exit != 0 && elapsed >= abnormal_after;
                        let body = if abnormal {
                            format!("Command exited with status {exit} ({:.1}s)", elapsed.as_secs_f32())
                        } else {
                            format!("Command finished ({:.1}s)", elapsed.as_secs_f32())
                        };
                        cmd_finish_msg = Some((body, abnormal));
                    }
                }
            }
            sync_active = pane.terminal.modes.sync_output;
            let pane_title = pane.terminal.title.clone();
            if !pane_title.is_empty() {
                for tab in &mut ws.ui.layout.tabs {
                    if tab.active_pane == pane_id
                        && !ws.custom_tab_titles.contains(&tab.id)
                        && tab.title != pane_title
                    {
                        tab.title = pane_title.clone();
                    }
                }
            }
            if !custom_title
                && pane_id == ws.ui.layout.active_pane()
                && ws.window_title_override.is_none()
            {
                active_title_update = Some(pane_title);
            }
        }

        // Enforce OSC 52 clipboard write policy & byte limit.
        if let Some(raw_bytes) = osc52_write {
            let policy = self.config.clipboard_write.trim().to_ascii_lowercase();
            let decoded = base64_decode(&raw_bytes).unwrap_or(raw_bytes);
            if decoded.len() <= self.config.clipboard_write_limit_bytes
                && let Ok(text) = String::from_utf8(decoded)
            {
                let allowed = match policy.as_str() {
                    "allow" | "true" => true,
                    "ask" => {
                        #[cfg(target_os = "macos")]
                        {
                            macos_menu::confirm_clipboard_dialog(
                                "Allow clipboard write?",
                                "A terminal program requested to write text to your clipboard.",
                                &text,
                            )
                        }
                        #[cfg(not(target_os = "macos"))]
                        true
                    }
                    _ => false,
                };
                if allowed {
                    set_clipboard_text(&text);
                }
            }
        }

        // Enforce OSC 52 clipboard read policy.
        if let Some(sel) = osc52_read_sel {
            let policy = self.config.clipboard_read.trim().to_ascii_lowercase();
            let allow_read = match policy.as_str() {
                "allow" | "true" => true,
                "ask" => {
                    #[cfg(target_os = "macos")]
                    {
                        macos_menu::confirm_clipboard_dialog(
                            "Allow clipboard read?",
                            "A terminal program requested to read your clipboard.",
                            "",
                        )
                    }
                    #[cfg(not(target_os = "macos"))]
                    false
                }
                _ => false,
            };
            if allow_read
                && let Some(text) = get_clipboard_text()
            {
                let b64 = base64_encode(text.as_bytes());
                let reply = format!("\x1b]52;{};{b64}\x1b\\", sel as char);
                let sync_conn = self.sync_conn.as_ref();
                if let Some(ws) = self.windows.get(&win_id)
                    && let Some(pane) = ws.panes.get(&pane_id)
                {
                    Self::send_backend_bytes(&pane.backend, sync_conn, reply.as_bytes());
                }
            }
        }

        // Drain OSC 5522 Kitty Clipboard & tmux DCS 1000p events.
        let (kitty_cb_events, tmux_events) = if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(pane) = ws.panes.get_mut(&pane_id)
        {
            (
                std::mem::take(&mut pane.terminal.pending_kitty_clipboard),
                std::mem::take(&mut pane.terminal.pending_tmux_events),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        for ev in kitty_cb_events {
            use phantom_vt::protocols::KittyClipboardEvent;
            match ev {
                KittyClipboardEvent::WriteData { mime, data, .. }
                    if mime.as_deref().is_some_and(|m| m.starts_with("text/"))
                        && matches!(
                            self.config.clipboard_write.trim().to_ascii_lowercase().as_str(),
                            "allow" | "true"
                        )
                        && data.len() <= self.config.clipboard_write_limit_bytes =>
                {
                    if let Ok(s) = String::from_utf8(data) {
                        set_clipboard_text(&s);
                    }
                }
                KittyClipboardEvent::Read { id, .. }
                    if matches!(
                        self.config.clipboard_read.trim().to_ascii_lowercase().as_str(),
                        "allow" | "true"
                    ) =>
                {
                    if let Some(text) = get_clipboard_text() {
                        let b64 = base64_encode(text.as_bytes());
                        let id_part = id.map(|v| format!(";id={v}")).unwrap_or_default();
                        let reply = format!("\x1b]5522;type=rdata;mime=text/plain{id_part};{b64}\x1b\\");
                        let sync_conn = self.sync_conn.as_ref();
                        if let Some(ws) = self.windows.get(&win_id)
                            && let Some(pane) = ws.panes.get(&pane_id)
                        {
                            Self::send_backend_bytes(&pane.backend, sync_conn, reply.as_bytes());
                        }
                    }
                }
                _ => {}
            }
        }
        for tev in tmux_events {
            if let phantom_vt::tmux::TmuxEvent::WindowRenamed { name, .. } = tev
                && !custom_title
                && let Some(ws) = self.windows.get(&win_id)
            {
                ws.window
                    .set_title(&format_window_title(&name, ws.bell_title_marker));
            }
        }

        // OSC 9 / 777 desktop notifications.
        if !notifications.is_empty() && self.config.desktop_notifications {
            for (title, body) in notifications {
                let t = if title.is_empty() { "Phantom" } else { &title };
                send_desktop_notification(t, &body);
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.show_toast(format!("{t}: {body}"), 3.0);
                }
            }
        }

        if bell_fired {
            self.trigger_bell(win_id);
        }

        if let Some((body, _abnormal)) = cmd_finish_msg {
            let mode = self
                .config
                .notify_on_command_finish
                .trim()
                .to_ascii_lowercase();
            let unfocused = self.windows.get(&win_id).is_some_and(|w| !w.focused);
            let should_notify = mode == "always" || (mode == "unfocused" && unfocused);
            if should_notify {
                for act in &self.config.notify_on_command_finish_action.clone() {
                    if act == "bell" {
                        self.trigger_bell(win_id);
                    } else if act == "notify" {
                        if self.config.desktop_notifications {
                            send_desktop_notification("Phantom", &body);
                        }
                        if let Some(ws) = self.windows.get_mut(&win_id) {
                            ws.ui.show_toast(body.clone(), 3.0);
                        }
                    }
                }
            }
        }

        if let Some(ws) = self.windows.get_mut(&win_id) {
            if let Some(prog) = progress_update {
                ws.ui.progress = prog;
            }
            if let Some(ptr) = pointer_update {
                let icon = ptr
                    .as_deref()
                    .map(map_pointer_shape)
                    .unwrap_or(CursorIcon::Text);
                ws.window.set_cursor(icon);
            }
            if let Some(title) = active_title_update {
                ws.window
                    .set_title(&format_window_title(&title, ws.bell_title_marker));
            }
            if sync_active {
                if ws.sync_output_deadline.is_none() {
                    ws.sync_output_deadline = Some(now + SYNC_OUTPUT_TIMEOUT);
                }
            } else {
                ws.sync_output_deadline = None;
                ws.window.request_redraw();
            }
        }
    }

    fn trigger_bell(&mut self, win_id: WindowId) {
        let features = self.config.bell_features.clone();
        if features.iter().any(|f| f == "system") {
            #[cfg(target_os = "macos")]
            macos_menu::beep();
        }
        if features.iter().any(|f| f == "audio") {
            play_bell_audio(
                self.config.bell_audio_path.as_deref(),
                self.config.bell_audio_volume,
            );
        }
        if let Some(ws) = self.windows.get_mut(&win_id) {
            if features.iter().any(|f| f == "attention") {
                ws.window
                    .request_user_attention(Some(UserAttentionType::Informational));
            }
            if features.iter().any(|f| f == "title") {
                ws.bell_title_marker = true;
            }
            if features.iter().any(|f| f == "border") {
                ws.ui.show_toast("Bell", 0.9);
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for PhantomApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        if self.mac_menu.is_none() {
            self.mac_menu = macos_menu::install_menu_bar();
            if let Some(menu) = &self.mac_menu {
                menu.sync_key_equivalents(&self.keybind_state, self.config.keybinds_cleared);
            }
            let globals = self.keybind_state.global_bindings();
            self.global_hotkeys.sync_bindings(&globals, &self.proxy);
        }

        if !self.initial_window_created {
            self.initial_window_created = true;
            self.ipc_socket_path = ipc::start_ipc_server(self.proxy.clone());
            let force_open = matches!(
                self.startup_action.as_deref(),
                Some("new_window" | "new_tab" | "toggle_quick_terminal")
            );
            if self.config.initial_window || force_open {
                let wid = self.create_window_internal(event_loop, None, WindowInitMode::Fresh, true);
                if let (Some(wid), Some(action)) = (wid, self.startup_action.take()) {
                    if action == "toggle_quick_terminal" {
                        self.toggle_quick_terminal_in(wid);
                    }
                } else if let Some(wid) = wid
                    && self.exec_command.is_none()
                    && !self.config.window_save_state.eq_ignore_ascii_case("never")
                {
                    let store = load_store(&self.workspace_store_path);
                    if let Some(snap) = store.last_session
                        && should_prompt_restore_for_mode(&snap, &self.config.window_save_state)
                        && let Some(ws) = self.windows.get_mut(&wid)
                    {
                        ws.ui.confirm_dialog = Some(ConfirmDialog::restore_session(
                            snap.windows.len(),
                            snap.total_tabs(),
                            snap.total_panes(),
                        ));
                        ws.pending_restore_snapshot = Some(snap);
                        ws.window.request_redraw();
                    }
                }
            }
        } else {
            // Mobile resume: recreate GPU surfaces if dropped in `suspended`.
            let ids: Vec<WindowId> = self.window_order.clone();
            for wid in ids {
                let needs_renderer = self
                    .windows
                    .get(&wid)
                    .is_some_and(|ws| ws.renderer.is_none());
                if needs_renderer && let Some(ws) = self.windows.get_mut(&wid) {
                    let sz = ws.window.inner_size();
                    let scale = ws.window.scale_factor() as f32;
                    if let Ok(r) = Renderer::new(
                        ws.window.clone(),
                        sz.width,
                        sz.height,
                        &self.config.font_family,
                        ws.window_font_size,
                        scale,
                    ) {
                        ws.renderer = Some(r);
                    }
                    self.apply_config_to_window(wid);
                }
            }
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        for ws in self.windows.values_mut() {
            ws.renderer = None;
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::PtyData { pane_id, bytes } => {
                let Some(&win_id) = self.pane_to_win.get(&pane_id) else {
                    return;
                };
                let sync_conn = self.sync_conn.as_ref();
                if let Some(ws) = self.windows.get_mut(&win_id)
                    && let Some(pane) = ws.panes.get_mut(&pane_id)
                {
                    pane.terminal.feed(&bytes);
                    let replies = std::mem::take(&mut pane.terminal.pending_replies);
                    for reply in replies {
                        Self::send_backend_bytes(&pane.backend, sync_conn, &reply);
                    }
                }
                self.process_terminal_side_effects(win_id, pane_id);
                self.sync_secure_input();
            }
            AppEvent::PtyExited { pane_id } => {
                let Some(&win_id) = self.pane_to_win.get(&pane_id) else {
                    return;
                };
                if self.config.wait_after_command {
                    if let Some(ws) = self.windows.get_mut(&win_id)
                        && let Some(pane) = ws.panes.get_mut(&pane_id)
                    {
                        pane.backend = PaneBackend::Disconnected;
                        pane.terminal
                            .feed(b"\r\n[Process exited -- close pane to dismiss]\r\n");
                        ws.window.request_redraw();
                    }
                } else {
                    self.close_pane(win_id, pane_id, false, event_loop);
                }
            }
            AppEvent::ConfigReloaded(_new_cfg) => {
                let mut merged = Config::load_or_default(self.opts.config_path.as_deref());
                if !self.ghostty_cli_args.is_empty() {
                    let _ = apply_ghostty_cli_args(&self.ghostty_cli_args, &mut merged);
                }
                if let Some(spec) = self.opts.theme_override.as_deref().or_else(|| {
                    merged
                        .ghostty_options
                        .get("theme")
                        .and_then(|v| v.last().map(String::as_str))
                }) && (self.opts.theme_override.is_some() || spec.contains("dark:"))
                    && let Some(t) = resolve_theme(spec, None, self.dark_mode)
                {
                    merged.theme = t;
                    if self.opts.theme_override.is_none() {
                        reapply_explicit_theme_overrides(&mut merged);
                    }
                }
                if merged != self.config {
                    self.apply_reloaded_config(merged);
                    if let Some(wid) = self.active_window {
                        self.maybe_toast_app_notification(
                            wid,
                            "config-reload",
                            "Reloaded configuration",
                        );
                    }
                }
            }
            AppEvent::SyncConnected { conn } => {
                info!("Connected to phantomd sync daemon");
                self.sync_conn = Some(conn);
                let pending = std::mem::take(&mut self.pending_remote_attaches);
                for (wid, pid, sid) in pending {
                    if self
                        .windows
                        .get(&wid)
                        .is_some_and(|ws| ws.panes.contains_key(&pid))
                    {
                        self.attach_remote_session(wid, pid, sid);
                    }
                }
                if let (Some(sid), Some(wid)) = (self.opts.attach_session, self.active_window)
                    && let Some(pid) = self.windows.get(&wid).map(|w| w.ui.layout.active_pane())
                {
                    self.attach_remote_session(wid, pid, sid);
                }
                for ws in self.windows.values() {
                    ws.window.request_redraw();
                }
            }
            AppEvent::SyncIncoming(msg) => match msg {
                SyncMessage::StateSync { entries } => {
                    let applied = self.state_store.merge(entries);
                    let mut theme_changed = false;
                    for entry in applied {
                        if entry.namespace == Namespace::Theme
                            && entry.key == "active"
                            && let Some(bytes) = entry.value
                            && let Ok(name) = String::from_utf8(bytes)
                            && let Some(theme) = by_name(&name)
                        {
                            self.config.theme = theme;
                            theme_changed = true;
                        }
                    }
                    if theme_changed {
                        self.apply_config_to_all_windows();
                    }
                }
                SyncMessage::ListSessionsResp { sessions } => {
                    self.remote_sessions = sessions;
                }
                SyncMessage::SessionSnapshot {
                    session_id,
                    lz4_vt_snapshot,
                } => {
                    if let Some(&pid) = self.remote_to_pane.get(&session_id)
                        && let Some(&wid) = self.pane_to_win.get(&pid)
                        && let Some(ws) = self.windows.get_mut(&wid)
                        && let Some(pane) = ws.panes.get_mut(&pid)
                    {
                        let _ = pane.terminal.apply_snapshot(&lz4_vt_snapshot);
                        ws.window.request_redraw();
                    }
                }
                SyncMessage::PtyOutput {
                    session_id, bytes, ..
                } => {
                    if let Some(&pid) = self.remote_to_pane.get(&session_id)
                        && let Some(&wid) = self.pane_to_win.get(&pid)
                        && let Some(ws) = self.windows.get_mut(&wid)
                        && let Some(pane) = ws.panes.get_mut(&pid)
                    {
                        pane.terminal.feed(&bytes);
                        ws.window.request_redraw();
                    }
                }
                SyncMessage::SessionClosed { session_id, .. } => {
                    if let Some(&pid) = self.remote_to_pane.get(&session_id)
                        && let Some(&wid) = self.pane_to_win.get(&pid)
                        && let Some(ws) = self.windows.get_mut(&wid)
                        && let Some(pane) = ws.panes.get_mut(&pid)
                    {
                        pane.terminal.feed(b"\r\n[remote session exited]\r\n");
                        ws.window.request_redraw();
                    }
                }
                _ => {}
            },
            AppEvent::SyncDisconnected(reason) => {
                warn!("Sync connection closed: {reason}");
                self.sync_conn = None;
            }
            AppEvent::MenuAction(action) => {
                if let Some(wid) = self.active_window.or_else(|| self.window_order.last().copied())
                {
                    self.execute_menu_action_in(wid, action, event_loop);
                } else if matches!(action, MenuAction::NewWindow) {
                    self.request_new_window(None, None, event_loop);
                } else if matches!(action, MenuAction::Quit) {
                    self.shutdown_and_exit(event_loop);
                }
            }
            AppEvent::IpcAction(action) | AppEvent::GlobalHotkey(action) => {
                if let Some(wid) = self.active_window.or_else(|| self.window_order.last().copied())
                {
                    let _ = execute_ghostty_action(self, wid, &action, event_loop);
                } else if action == "new_window" || action == "toggle_quick_terminal" {
                    if let Some(wid) =
                        self.create_window_internal(event_loop, None, WindowInitMode::Fresh, false)
                        && action == "toggle_quick_terminal"
                    {
                        self.toggle_quick_terminal_in(wid);
                    }
                } else if action == "quit" {
                    self.shutdown_and_exit(event_loop);
                }
            }
            AppEvent::Redraw => {
                for ws in self.windows.values() {
                    ws.window.request_redraw();
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if !self.windows.contains_key(&window_id) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.request_close_window(window_id, event_loop),
            WindowEvent::Destroyed => self.close_window_now(window_id, event_loop),
            WindowEvent::Focused(f) => {
                let mut hide_quick = false;
                let sync_conn = self.sync_conn.as_ref();
                if let Some(ws) = self.windows.get_mut(&window_id) {
                    let changed = ws.focused != f;
                    ws.focused = f;
                    if let Some(r) = &mut ws.renderer {
                        r.set_shader_focus(f);
                    }
                    if f {
                        self.active_window = Some(window_id);
                        ws.bell_title_marker = false;
                    }
                    if changed {
                        let seq = if f { b"\x1b[I" } else { b"\x1b[O" };
                        let active_pid = ws.ui.layout.active_pane();
                        if let Some(pane) = ws.panes.get(&active_pid)
                            && pane.terminal.modes.focus_events
                        {
                            Self::send_backend_bytes(&pane.backend, sync_conn, seq);
                        }
                    }
                    if !f {
                        ws.modifiers = ModifiersState::empty();
                        ws.left_alt_down = false;
                        ws.right_alt_down = false;
                        ws.selecting = false;
                        ws.next_selection_autoscroll_at = None;
                        ws.dragging_scrollbar = None;
                        ws.dragging_overlay_scrollbar = false;
                        ws.dragging_tab = None;
                        ws.ui.tab_drag = None;
                        ws.ui.close_tab_context_menu();
                        ws.ui.hovered_tab = None;
                        ws.ui.hovered_tab_close = None;
                        ws.ui.hovered_new_tab = false;
                    }
                    if !f && ws.quick_terminal && self.config.quick_terminal_autohide {
                        hide_quick = true;
                    }
                }
                self.sync_secure_input();
                if hide_quick {
                    if let Some(ws) = self.windows.get_mut(&window_id) {
                        ws.quick_terminal = false;
                        ws.window.set_visible(false);
                    }
                } else {
                    self.cursor_blink_on = true;
                    if f {
                        self.next_blink_at = Instant::now() + Duration::from_millis(530);
                    }
                    self.apply_font_reconfigure(window_id);
                    if f {
                        self.update_ime_cursor_area(window_id);
                    }
                    self.sync_menu_checks(window_id);
                    self.request_redraw_win(window_id);
                }
            }
            WindowEvent::ThemeChanged(theme) => {
                self.update_system_dark_mode(matches!(theme, winit::window::Theme::Dark));
            }
            WindowEvent::Occluded(false) => self.request_redraw_win(window_id),
            WindowEvent::Resized(size) => {
                if let Some(ws) = self.windows.get_mut(&window_id) {
                    if let Some(r) = &mut ws.renderer {
                        r.resize(size.width, size.height);
                    }
                    ws.pending_resize_sync_at = Some(Instant::now() + RESIZE_SYNC_DEBOUNCE);
                    ws.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.apply_font_reconfigure(window_id);
                self.request_redraw_win(window_id);
            }
            WindowEvent::ModifiersChanged(m) => {
                if let Some(ws) = self.windows.get_mut(&window_id) {
                    #[cfg(target_os = "macos")]
                    let state = {
                        let raw = m.state();
                        let lsuper = m.lsuper_state() == ModifiersKeyState::Pressed;
                        let rsuper = m.rsuper_state() == ModifiersKeyState::Pressed;
                        let os_cmd =
                            raw.super_key() && !lsuper && !rsuper && macos_menu::is_command_key_active();
                        sanitize_macos_modifiers(raw, lsuper, rsuper, os_cmd)
                    };
                    #[cfg(not(target_os = "macos"))]
                    let state = m.state();
                    ws.modifiers = state;
                    if !state.alt_key() {
                        ws.left_alt_down = false;
                        ws.right_alt_down = false;
                    }
                }
            }
            WindowEvent::Ime(ime) => self.handle_ime_event(window_id, ime),
            WindowEvent::KeyboardInput { event, .. } => {
                self.handle_keyboard_input(window_id, &event, event_loop);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.handle_cursor_moved(window_id, position.x as f32, position.y as f32);
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(ws) = self.windows.get_mut(&window_id)
                    && ws.dragging_tab.is_none()
                {
                    let changed = ws.ui.hovered_tab.is_some()
                        || ws.ui.hovered_tab_close.is_some()
                        || ws.ui.hovered_new_tab;
                    if changed {
                        ws.ui.hovered_tab = None;
                        ws.ui.hovered_tab_close = None;
                        ws.ui.hovered_new_tab = false;
                        ws.window.request_redraw();
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.handle_mouse_input(window_id, state, button, event_loop);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.handle_mouse_wheel(window_id, delta);
            }
            WindowEvent::Touch(touch) => {
                self.handle_touch(window_id, touch);
            }
            WindowEvent::RedrawRequested => {
                self.render_window(window_id);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if let Some(deadline) = self.quit_deadline {
            if now >= deadline && self.windows.is_empty() {
                self.shutdown_and_exit(event_loop);
                return;
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            return;
        }

        let dt = now
            .saturating_duration_since(self.last_anim_tick)
            .as_secs_f32()
            .min(0.1);
        self.last_anim_tick = now;
        let mut animating = false;
        let mut earliest_deadline: Option<Instant> = None;
        let mut due_resize_wins = Vec::new();
        let mut due_autoscroll_wins = Vec::new();
        for (&wid, ws) in &mut self.windows {
            if let Some(rdl) = ws.pending_resize_sync_at {
                if now >= rdl {
                    ws.pending_resize_sync_at = None;
                    due_resize_wins.push(wid);
                } else {
                    earliest_deadline = Some(
                        earliest_deadline
                            .map(|d| d.min(rdl))
                            .unwrap_or(rdl),
                    );
                }
            }
            if ws.selecting
                && ws.focused
                && let Some(adl) = ws.next_selection_autoscroll_at
            {
                if now >= adl {
                    due_autoscroll_wins.push(wid);
                } else {
                    earliest_deadline = Some(
                        earliest_deadline
                            .map(|d| d.min(adl))
                            .unwrap_or(adl),
                    );
                }
            }
            if ws.ui.step_animations(dt) {
                ws.window.request_redraw();
                animating = true;
            }
            if ws.shader_enabled && self.config.custom_shader_animation {
                ws.window.request_redraw();
                animating = true;
            }
            let dt_ms = (dt * 1000.0).round() as u32;
            let mut kitty_anim = false;
            for pane in ws.panes.values_mut() {
                if pane.terminal.graphics.tick_animations(dt_ms) {
                    kitty_anim = true;
                } else if pane.terminal.graphics.has_active_animations() {
                    animating = true;
                }
            }
            if kitty_anim {
                ws.window.request_redraw();
                animating = true;
            }
            if let Some(sync_dl) = ws.sync_output_deadline {
                if now >= sync_dl {
                    ws.sync_output_deadline = None;
                    ws.window.request_redraw();
                } else {
                    earliest_deadline = Some(
                        earliest_deadline
                            .map(|d| d.min(sync_dl))
                            .unwrap_or(sync_dl),
                    );
                }
            }
        }
        for wid in due_resize_wins {
            self.sync_pane_grid_sizes(wid);
            self.request_redraw_win(wid);
        }
        for wid in due_autoscroll_wins {
            if let Some(next_dl) = self.step_selection_autoscroll(wid, now) {
                earliest_deadline = Some(
                    earliest_deadline
                        .map(|d| d.min(next_dl))
                        .unwrap_or(next_dl),
                );
            }
        }
        if animating {
            let next_tick = now + Duration::from_millis(16);
            earliest_deadline = Some(
                earliest_deadline
                    .map(|d| d.min(next_tick))
                    .unwrap_or(next_tick),
            );
        }

        let any_focused = self.windows.values().any(|w| w.focused);
        if self.config.cursor_blink && any_focused {
            if now >= self.next_blink_at {
                self.cursor_blink_on = !self.cursor_blink_on;
                self.next_blink_at = now + Duration::from_millis(530);
                for ws in self.windows.values() {
                    if ws.focused {
                        ws.window.request_redraw();
                    }
                }
            }
            earliest_deadline = Some(
                earliest_deadline
                    .map(|d| d.min(self.next_blink_at))
                    .unwrap_or(self.next_blink_at),
            );
        }

        if let Some(dl) = earliest_deadline {
            event_loop.set_control_flow(ControlFlow::WaitUntil(dl));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.persist_last_session_if_needed();
    }
}

impl PhantomApp {
    fn handle_ime_event(&mut self, win_id: WindowId, ime: Ime) {
        match ime {
            Ime::Enabled => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ime_preedit.clear();
                    ws.ime_cursor = None;
                }
            }
            Ime::Preedit(text, cursor) => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ime_preedit = text;
                    ws.ime_cursor = cursor;
                }
                self.update_ime_cursor_area(win_id);
                self.request_redraw_win(win_id);
            }
            Ime::Commit(text) => {
                let target = self.windows.get_mut(&win_id).map(|ws| {
                    ws.ime_preedit.clear();
                    ws.ime_cursor = None;
                    if ws.ui.palette.open {
                        ws.ui.palette.push_query(&text);
                        ws.overlay_scroll_accum = 0.0;
                        1
                    } else if ws.ui.switcher.open {
                        ws.ui.switcher.push_query(&text);
                        ws.overlay_scroll_accum = 0.0;
                        1
                    } else if ws.ui.search_bar.open {
                        ws.ui.search_bar.push_query(&text);
                        2
                    } else {
                        0
                    }
                });
                match target {
                    Some(0) => self.write_to_active_pane(win_id, text.as_bytes()),
                    Some(2) => self.refresh_search_matches(win_id),
                    _ => {}
                }
                self.update_ime_cursor_area(win_id);
                self.request_redraw_win(win_id);
            }
            Ime::Disabled => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ime_preedit.clear();
                    ws.ime_cursor = None;
                }
                self.request_redraw_win(win_id);
            }
        }
    }

    fn handle_keyboard_input(
        &mut self,
        win_id: WindowId,
        event: &winit::event::KeyEvent,
        event_loop: &ActiveEventLoop,
    ) {
        let kind = match event.state {
            ElementState::Pressed => {
                if event.repeat {
                    KeyEventKind::Repeat
                } else {
                    KeyEventKind::Press
                }
            }
            ElementState::Released => KeyEventKind::Release,
        };
        let (raw_mods, ime_active, has_overlay) = match self.windows.get(&win_id) {
            Some(ws) => (
                ws.modifiers,
                !ws.ime_preedit.is_empty(),
                ws.ui.confirm_dialog.is_some()
                    || ws.ui.tab_context_menu.is_some()
                    || ws.ui.tab_overview.open
                    || ws.ui.palette.open
                    || ws.ui.switcher.open
                    || ws.ui.search_bar.open,
            ),
            None => return,
        };
        let mods = self.keybind_state.apply_remaps(raw_mods);
        if let Some(ws) = self.windows.get_mut(&win_id)
            && ws.ui.inspector.open
        {
            let trig = format_ghostty_trigger(mods, &event.logical_key)
                .unwrap_or_else(|| format!("{:?}", event.logical_key));
            ws.ui
                .inspector
                .push_keyboard_event(format!("{kind:?} {trig}"));
        }
        if event.logical_key == Key::Named(NamedKey::Alt)
            && let Some(ws) = self.windows.get_mut(&win_id)
        {
            let down = event.state == ElementState::Pressed;
            match event.location {
                KeyLocation::Left => ws.left_alt_down = down,
                KeyLocation::Right => ws.right_alt_down = down,
                _ => {}
            }
        }

        if has_overlay {
            if matches!(kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                if self.handle_overlay_key(win_id, mods, event, event_loop) {
                    return;
                }
            } else {
                return;
            }
        }

        if kind == KeyEventKind::Press {
            if self.config.mouse_hide_while_typing
                && let Some(ws) = self.windows.get(&win_id)
            {
                ws.window.set_cursor_visible(false);
            }
            if self.try_dispatch_config_keybind(win_id, mods, event, event_loop) {
                return;
            }
            if !cfg!(target_os = "macos")
                && !self.config.keybinds_cleared
                && mods.control_key()
                && mods.shift_key()
                && let Key::Character(c) = &event.logical_key
            {
                let low = c.to_ascii_lowercase();
                let handled = match low.as_str() {
                    "t" => {
                        self.new_tab_in(win_id);
                        true
                    }
                    "w" => {
                        self.request_close_active_pane(win_id, event_loop);
                        true
                    }
                    "d" => {
                        self.split_active_in(win_id, SplitAxis::Vertical, false);
                        true
                    }
                    "p" => {
                        self.execute_menu_action_in(win_id, MenuAction::CommandPalette, event_loop);
                        true
                    }
                    "f" => {
                        self.execute_menu_action_in(win_id, MenuAction::Find, event_loop);
                        true
                    }
                    "k" => {
                        self.execute_palette_action_in(
                            win_id,
                            PaletteAction::SessionSwitcher,
                            event_loop,
                        );
                        true
                    }
                    "," | "<" => {
                        self.execute_palette_action_in(
                            win_id,
                            PaletteAction::ReloadConfig,
                            event_loop,
                        );
                        true
                    }
                    "q" => {
                        self.shutdown_and_exit(event_loop);
                        true
                    }
                    "c" => {
                        let _ = self.copy_selection_in(win_id);
                        true
                    }
                    "v" => {
                        if let Some(txt) = get_clipboard_text() {
                            self.paste_text_into_window(win_id, &txt);
                        }
                        true
                    }
                    "=" | "+" => {
                        self.adjust_window_font_size(win_id, 1.0, false);
                        true
                    }
                    "-" => {
                        self.adjust_window_font_size(win_id, -1.0, false);
                        true
                    }
                    "0" => {
                        let def = self.default_font_size;
                        self.adjust_window_font_size(win_id, def, true);
                        true
                    }
                    _ => false,
                };
                if handled {
                    return;
                }
            }
        }

        if ime_active && kind != KeyEventKind::Release {
            return;
        }

        // Prevent unbound Cmd+<key> on macOS from typing literal characters into non-Kitty PTYs.
        if cfg!(target_os = "macos") && mods.super_key() {
            let has_kitty = self
                .active_pane_in(win_id)
                .is_some_and(|p| !p.terminal.kitty_keyboard_flags().is_empty());
            if !has_kitty {
                return;
            }
        }

        // Determine macOS Option-as-Alt behavior for character input.
        let opt_as_alt = self.option_as_alt_applies(win_id);
        let alt_active = mods.alt_key() && opt_as_alt;

        if kind != KeyEventKind::Release
            && let Key::Character(s) = &event.logical_key
            && s.chars().count() > 1
            && !mods.control_key()
            && !alt_active
            && !mods.super_key()
        {
            let kitty_all = self.active_pane_in(win_id).is_some_and(|p| {
                p.terminal
                    .kitty_keyboard_flags()
                    .contains(KittyKeyboardFlags::REPORT_ALL_KEYS)
            });
            if !kitty_all {
                self.write_to_active_pane(win_id, s.as_bytes());
                return;
            }
        }

        if let Some(term_key) = winit_to_term_key(&event.logical_key) {
            let mut term_mods = winit_mods_to_term_mods(mods);
            if !opt_as_alt {
                term_mods.remove(KeyMods::ALT);
            }
            if let Some(ws) = self.windows.get_mut(&win_id) {
                if ws.ui.mobile_bar.ctrl_armed {
                    term_mods.insert(KeyMods::CTRL);
                    if kind == KeyEventKind::Press {
                        ws.ui.mobile_bar.ctrl_armed = false;
                    }
                }
                if ws.ui.mobile_bar.alt_armed {
                    term_mods.insert(KeyMods::ALT);
                    if kind == KeyEventKind::Press {
                        ws.ui.mobile_bar.alt_armed = false;
                    }
                }
            }
            let (kitty_flags, app_cursor) = self
                .active_pane_in(win_id)
                .map(|p| {
                    (
                        p.terminal.kitty_keyboard_flags(),
                        p.terminal.modes.app_cursor_keys,
                    )
                })
                .unwrap_or_default();
            let shifted_key = if term_mods.contains(KeyMods::SHIFT) {
                match &event.logical_key {
                    Key::Character(s) => s.chars().next(),
                    _ => None,
                }
            } else {
                None
            };
            let base_layout_key = match &event.logical_key {
                Key::Character(s) => s.chars().next().and_then(|c| c.to_lowercase().next()),
                _ => None,
            };
            let text_opt = event.text.as_deref();
            if let Some(bytes) = encode_key_event_full(
                term_key,
                term_mods,
                kind,
                kitty_flags,
                app_cursor,
                shifted_key,
                base_layout_key,
                text_opt,
            ) {
                self.write_to_active_pane(win_id, &bytes);
                self.sync_secure_input();
            }
        }
    }

    fn option_as_alt_applies(&self, win_id: WindowId) -> bool {
        if !cfg!(target_os = "macos") {
            return true;
        }
        match self.config.macos_option_as_alt.trim().to_ascii_lowercase().as_str() {
            "true" | "both" => true,
            "left" => self.windows.get(&win_id).is_some_and(|w| w.left_alt_down),
            "right" => self.windows.get(&win_id).is_some_and(|w| w.right_alt_down),
            _ => false,
        }
    }

    fn try_dispatch_config_keybind(
        &mut self,
        win_id: WindowId,
        mods: ModifiersState,
        event: &winit::event::KeyEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        let mut candidates: Vec<String> = Vec::with_capacity(4);
        let mut push_unique = |t: Option<String>| {
            if let Some(s) = t
                && !candidates.contains(&s)
            {
                candidates.push(s);
            }
        };
        push_unique(format_physical_trigger(mods, event.physical_key));
        push_unique(format_ghostty_trigger(mods, &event.logical_key));
        push_unique(format_ghostty_trigger(mods, &key_without_modifiers_compat(event)));
        if mods.shift_key()
            && matches!(
                &event.logical_key,
                Key::Character(s)
                    if s.chars().count() == 1
                        && !s.chars().next().is_some_and(char::is_alphanumeric)
            )
        {
            push_unique(format_ghostty_trigger(
                mods - ModifiersState::SHIFT,
                &event.logical_key,
            ));
        }
        let rule = match self.keybind_state.match_trigger_candidates(&candidates) {
            KeybindMatch::PendingSequence => return true,
            KeybindMatch::Rule(r) => r,
            KeybindMatch::None => return false,
        };
        if matches!(rule.action.as_str(), "unbind" | "ignore") {
            return !rule.unconsumed;
        }
        let handled = execute_ghostty_action(self, win_id, &rule.action, event_loop);
        if handled {
            for extra in &rule.chained_actions {
                let _ = execute_ghostty_action(self, win_id, extra, event_loop);
            }
        }
        if rule.performable && !handled {
            return false;
        }
        handled && !rule.unconsumed
    }

    fn should_report_mouse_for_pane(
        &self,
        win_id: WindowId,
        pane_id: PaneId,
        mods: ModifiersState,
    ) -> Option<(MouseTrackingMode, bool)> {
        if !self.config.mouse_reporting || !self.mouse_reporting_enabled {
            return None;
        }
        let pane = self.windows.get(&win_id)?.panes.get(&pane_id)?;
        let mode = pane.terminal.modes.mouse_mode;
        if mode == MouseTrackingMode::None {
            return None;
        }
        if mods.shift_key() {
            let capture = matches!(
                self.config
                    .mouse_shift_capture
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "true" | "always"
            );
            if !capture {
                return None;
            }
        }
        Some((mode, pane.terminal.modes.mouse_sgr))
    }

    fn should_report_mouse(&self, win_id: WindowId, mods: ModifiersState) -> Option<(MouseTrackingMode, bool)> {
        let active_pid = self.windows.get(&win_id)?.ui.layout.active_pane();
        self.should_report_mouse_for_pane(win_id, active_pid, mods)
    }

    fn execute_palette_command(
        &mut self,
        win_id: WindowId,
        cmd: PaletteCommand,
        event_loop: &ActiveEventLoop,
    ) {
        match cmd {
            PaletteCommand::Builtin(a) => self.execute_palette_action_in(win_id, a, event_loop),
            PaletteCommand::Ghostty { action, .. } => {
                let _ = execute_ghostty_action(self, win_id, action, event_loop);
            }
            PaletteCommand::Custom(entry) => {
                let _ = execute_ghostty_action(self, win_id, &entry.action, event_loop);
            }
        }
    }

    fn execute_switcher_target(
        &mut self,
        win_id: WindowId,
        target: SwitcherTarget,
        event_loop: &ActiveEventLoop,
    ) {
        let prev_pid = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_pane());
        match target {
            SwitcherTarget::FontFamily(family) => {
                self.apply_configured_font_family(win_id, family);
                return;
            }
            SwitcherTarget::FontSize(size) => {
                self.apply_configured_font_size(win_id, size);
                return;
            }
            SwitcherTarget::RestoreWorkspaceBundle(name) => {
                self.restore_workspace_bundle_by_name(win_id, &name, event_loop);
                return;
            }
            SwitcherTarget::RestoreLastSession => {
                self.restore_last_session_from_disk(win_id, event_loop);
                return;
            }
            SwitcherTarget::SaveWorkspaceBundle(name) => {
                self.save_workspace_bundle_named(win_id, &name);
                return;
            }
            SwitcherTarget::RenameTerminal { pane_id, title } => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    if let Some(p) = ws.panes.get_mut(&pane_id) {
                        let prev = p.terminal.title.clone();
                        p.terminal.title = title.clone();
                        push_undo(ws, UndoEntry::TerminalTitle { pane_id, prev });
                    }
                    if ws.window_title_override.is_none() && self.config.window_title.is_none() {
                        ws.window
                            .set_title(&format_window_title(&title, ws.bell_title_marker));
                    }
                }
                self.request_redraw_win(win_id);
                return;
            }
            SwitcherTarget::RenameTab { tab_idx, title } => {
                if let Some(ws) = self.windows.get_mut(&win_id)
                    && let Some(tab) = ws.ui.layout.tabs.get_mut(tab_idx)
                {
                    let prev = tab.title.clone();
                    let tab_id = tab.id;
                    tab.title = title;
                    ws.custom_tab_titles.insert(tab_id);
                    push_undo(ws, UndoEntry::TabTitle { tab_idx, prev });
                }
                self.request_redraw_win(win_id);
                return;
            }
            SwitcherTarget::RenameWindow(next) => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    if next.is_empty() {
                        ws.window_title_override = None;
                        if self.config.window_title.is_none()
                            && let Some(p) = ws.panes.get(&ws.ui.layout.active_pane())
                        {
                            ws.window.set_title(&format_window_title(
                                &p.terminal.title,
                                ws.bell_title_marker,
                            ));
                        }
                    } else {
                        ws.window.set_title(&next);
                        ws.window_title_override = Some(next);
                    }
                }
                self.request_redraw_win(win_id);
                return;
            }
            SwitcherTarget::LocalPane(pid) => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    for (tidx, tab) in ws.ui.layout.tabs.iter_mut().enumerate() {
                        let mut ids = Vec::new();
                        tab.root.collect_panes(&mut ids);
                        if ids.contains(&pid) {
                            tab.active_pane = pid;
                            ws.ui.layout.active_tab = tidx;
                            break;
                        }
                    }
                }
            }
            SwitcherTarget::RemoteSession(sess) => {
                let pid = self.alloc_pane_id();
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.layout.new_tab_with_id(pid, &sess.name, false);
                }
                self.spawn_local_pane(win_id, pid, false, None, None);
                self.attach_remote_session(win_id, pid, sess.session_id);
            }
            SwitcherTarget::SshHost(prof) => {
                let pid = self.alloc_pane_id();
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.layout.new_tab_with_id(pid, &prof.name, false);
                }
                self.spawn_ssh_pane(win_id, pid, prof);
            }
        }
        self.sync_pane_grid_sizes(win_id);
        if let Some(next) = self.windows.get(&win_id).map(|ws| ws.ui.layout.active_pane())
            && Some(next) != prev_pid
        {
            self.on_active_pane_changed(win_id, prev_pid, next);
        }
    }

    fn handle_cursor_moved(&mut self, win_id: WindowId, mx: f32, my: f32) {
        let (prev_sash, prev_sb, dragging_overlay_sb, overlay_open, selecting, mods, active_btn) =
            match self.windows.get_mut(&win_id) {
                Some(ws) => {
                    ws.mouse_pos = (mx, my);
                if let Some(r) = &mut ws.renderer {
                    let down = if ws.active_mouse_button.is_some() { 1.0 } else { 0.0 };
                    r.set_shader_mouse(mx, my, if down > 0.0 { mx } else { 0.0 }, if down > 0.0 { my } else { 0.0 });
                }
                    if self.config.mouse_hide_while_typing {
                        ws.window.set_cursor_visible(true);
                    }
                    (
                        ws.dragging_sash,
                        ws.dragging_scrollbar,
                        ws.dragging_overlay_scrollbar,
                        ws.ui.palette.open || ws.ui.switcher.open,
                        ws.selecting,
                        ws.modifiers,
                        ws.active_mouse_button,
                    )
                }
                None => return,
            };

        if dragging_overlay_sb {
            if let Some(ws) = self.windows.get_mut(&win_id)
                && let Some(target) = ws.ui.overlay_scrollbar_target(my)
            {
                let visible = ws.ui.overlay_visible_rows();
                if ws.ui.palette.open {
                    let unified =
                        ws.ui.palette.show_all_entries || !ws.ui.palette.custom_entries.is_empty();
                    ws.ui.palette.set_scroll_offset(target, unified, visible);
                } else if ws.ui.switcher.open {
                    ws.ui.switcher.set_scroll_offset(target, visible);
                }
                ws.window.request_redraw();
            }
            return;
        }

        if let Some(ws) = self.windows.get_mut(&win_id)
            && ws.ui.tab_context_menu.is_some()
        {
            if ws.ui.hover_tab_context_menu(mx, my) {
                ws.window.request_redraw();
            }
            return;
        }

        if overlay_open {
            if let Some(ws) = self.windows.get_mut(&win_id)
                && let Some(OverlayListHit::Item(idx)) = ws.ui.hit_test_overlay_list(mx, my)
            {
                let changed = if ws.ui.palette.open {
                    let c = ws.ui.palette.selected != idx;
                    ws.ui.palette.selected = idx;
                    c
                } else if ws.ui.switcher.open {
                    let c = ws.ui.switcher.selected != idx;
                    ws.ui.switcher.selected = idx;
                    c
                } else {
                    false
                };
                if changed {
                    ws.window.request_redraw();
                }
            }
            return;
        }

        if let Some(sash_idx) = prev_sash {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.ui.layout.set_split_ratio_at_sash(sash_idx, mx, my);
                ws.pending_resize_sync_at = Some(Instant::now() + RESIZE_SYNC_DEBOUNCE);
            }
            self.request_redraw_win(win_id);
            return;
        }

        if let Some(sb_pid) = prev_sb {
            if let Some(ws) = self.windows.get_mut(&win_id)
                && let Some(target) = ws.ui.scrollbar_target_for(sb_pid, my)
                && let Some(pane) = ws.panes.get_mut(&sb_pid)
            {
                let target = target.min(pane.terminal.max_scroll_offset());
                let changed = pane.terminal.viewport_scroll != target;
                let snapped = ws.ui.snap_scroll_spring(sb_pid);
                pane.terminal.viewport_scroll = target;
                if changed || snapped {
                    ws.window.request_redraw();
                }
            }
            return;
        }

        // Active Chrome-style tab drag (horizontal reorder + vertical tear-off detection).
        if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(mut drag) = ws.dragging_tab
        {
            let scale = ws.window.scale_factor() as f32;
            if !drag.dragging && (mx - drag.start_x).hypot(my - drag.start_y) >= 6.0 * scale {
                drag.dragging = true;
            }
            if drag.dragging {
                let detaching = ws
                    .ui
                    .tab_strip_rect()
                    .is_some_and(|(_, sy, _, sh)| tab_drag_is_detached(my, sy, sy + sh, scale));
                if !detaching
                    && let Some(target) = ws.ui.tab_drop_index(mx)
                    && target != drag.tab_idx
                    && target < ws.ui.layout.tabs.len()
                {
                    let old_idx = drag.tab_idx;
                    let old_x = ws.ui.tab_rect(old_idx).map(|r| r.0);
                    let new_x = ws.ui.tab_rect(target).map(|r| r.0);
                    let moved_to = ws.ui.layout.move_tab_to(old_idx, target);
                    drag.tab_idx = moved_to;
                    if let (Some(ox), Some(nx)) = (old_x, new_x) {
                        drag.start_x += nx - ox;
                    }
                }
                drag.detaching = detaching;
                ws.ui.tab_drag = Some(TabDragVisual {
                    tab_idx: drag.tab_idx,
                    offset_x: if detaching { 0.0 } else { mx - drag.start_x },
                    detaching,
                });
                ws.window.set_cursor(CursorIcon::Grabbing);
                ws.window.request_redraw();
            }
            ws.dragging_tab = Some(drag);
            return;
        }

        // Tab bar hover state (× button, tab pill, '+' button).
        if !selecting
            && prev_sash.is_none()
            && prev_sb.is_none()
            && let Some(ws) = self.windows.get_mut(&win_id)
        {
            let (next_tab, next_close, next_new) = match ws.ui.hit_test_tab_bar(mx, my) {
                Some(TabBarHit::Close(i)) => (Some(i), Some(i), false),
                Some(TabBarHit::Tab(i)) => (Some(i), None, false),
                Some(TabBarHit::NewTab) => (None, None, true),
                Some(TabBarHit::EmptyStrip) | None => (None, None, false),
            };
            let hover_changed = ws.ui.hovered_tab != next_tab
                || ws.ui.hovered_tab_close != next_close
                || ws.ui.hovered_new_tab != next_new;
            if hover_changed {
                ws.ui.hovered_tab = next_tab;
                ws.ui.hovered_tab_close = next_close;
                ws.ui.hovered_new_tab = next_new;
                ws.window.request_redraw();
            }
            if next_tab.is_some() || next_new {
                ws.window.set_cursor(CursorIcon::Pointer);
                return;
            }
            if hover_changed && ws.hovered_url.is_none() {
                ws.window.set_cursor(CursorIcon::Text);
            }
        }

        if !selecting
            && self.config.focus_follows_mouse
            && let Some(target) = self.pane_at(win_id, mx, my)
        {
            self.focus_pane_in(win_id, target);
        }

        if let Some((mode, sgr)) = self.should_report_mouse(win_id, mods) {
            let send_motion = match mode {
                MouseTrackingMode::AnyEvent => true,
                MouseTrackingMode::ButtonEvent => active_btn.is_some(),
                _ => false,
            };
            if send_motion
                && let Some((col, row, _)) =
                    self.hit_test_cell(win_id, mx, my, active_btn.is_some())
            {
                let btn = active_btn.unwrap_or(MouseButtonKind::None);
                if let Some(bytes) = encode_mouse_event(
                    btn,
                    col,
                    row,
                    active_btn.is_some(),
                    true,
                    winit_mods_to_term_mods(mods),
                    mode,
                    sgr,
                ) {
                    self.write_to_active_pane(win_id, &bytes);
                    return;
                }
            }
        }

        if selecting {
            if let Some((col, _, abs_row)) = self.hit_test_cell(win_id, mx, my, true)
                && let Some(pane) = self.active_pane_mut_in(win_id)
                && let Some(sel) = &mut pane.terminal.selection
            {
                sel.end_abs_row = abs_row;
                sel.end_col = col;
                self.request_redraw_win(win_id);
            }
            let arm_at = self.active_pane_autoscroll_lines(win_id).and_then(|(pid, lines)| {
                let pane = self.windows.get(&win_id)?.panes.get(&pid)?;
                let can_scroll = (lines > 0
                    && pane.terminal.viewport_scroll < pane.terminal.max_scroll_offset())
                    || (lines < 0 && pane.terminal.viewport_scroll > 0);
                if lines != 0 && can_scroll {
                    Some(Instant::now())
                } else {
                    None
                }
            });
            if let Some(ws) = self.windows.get_mut(&win_id) {
                match arm_at {
                    Some(now) => {
                        if ws.next_selection_autoscroll_at.is_none() {
                            ws.next_selection_autoscroll_at = Some(now);
                        }
                    }
                    None => ws.next_selection_autoscroll_at = None,
                }
            }
            return;
        }

        // Hover link detection (OSC 8 + plain URLs).
        let allow_osc8 = self.config.link_osc8;
        let allow_url = self.config.link_url;
        let custom_links = self.config.custom_links.clone();
        let cell_opt = self.hit_test_cell(win_id, mx, my, false);
        let (new_hid, new_url) = if let Some((col, row, _)) = cell_opt
            && (allow_osc8 || allow_url)
            && let Some(pane) = self.active_pane_mut_in(win_id)
        {
            detect_link_at_with_rules(
                &mut pane.terminal,
                col,
                row,
                allow_osc8,
                allow_url,
                &custom_links,
            )
        } else {
            (None, None)
        };
        if let Some(ws) = self.windows.get_mut(&win_id)
            && (ws.hovered_hyperlink_id != new_hid || ws.hovered_url != new_url)
        {
            ws.hovered_hyperlink_id = new_hid;
            ws.hovered_url = new_url.clone();
            ws.ui.hovered_url = new_url.clone();
            if new_url.is_some() {
                ws.window.set_cursor(CursorIcon::Pointer);
            } else {
                ws.window.set_cursor(CursorIcon::Text);
            }
            ws.window.request_redraw();
        }
    }

    fn handle_mouse_input(
        &mut self,
        win_id: WindowId,
        state: ElementState,
        button: MouseButton,
        event_loop: &ActiveEventLoop,
    ) {
        let (mx, my, mods) = match self.windows.get(&win_id) {
            Some(ws) => (ws.mouse_pos.0, ws.mouse_pos.1, ws.modifiers),
            None => return,
        };

        if state == ElementState::Released {
            let mut was_dragging_sash = false;
            let mut overlay_open = false;
            let mut had_reported_press = false;
            let mut finished_tab_drag = None;
            let was_selecting = self.windows.get_mut(&win_id).is_some_and(|ws| {
                was_dragging_sash = ws.dragging_sash.take().is_some();
                ws.dragging_scrollbar = None;
                ws.dragging_overlay_scrollbar = false;
                finished_tab_drag = ws.dragging_tab.take();
                if finished_tab_drag.is_some() {
                    ws.ui.tab_drag = None;
                    ws.window.set_cursor(CursorIcon::Text);
                    ws.window.request_redraw();
                }
                ws.next_selection_autoscroll_at = None;
                had_reported_press = ws.active_mouse_button.take().is_some();
                overlay_open = ws.ui.palette.open || ws.ui.switcher.open;
                std::mem::replace(&mut ws.selecting, false)
            });
            if let Some(drag) = finished_tab_drag {
                if drag.dragging && drag.detaching {
                    let src_origin = self.windows.get(&win_id).and_then(|ws| {
                        ws.window
                            .inner_position()
                            .or_else(|_| ws.window.outer_position())
                            .ok()
                    });
                    let src_tabs_len = self
                        .windows
                        .get(&win_id)
                        .map(|ws| ws.ui.layout.tabs.len())
                        .unwrap_or(0);
                    if let Some(origin) = src_origin {
                        let screen_x = origin.x as f64 + mx as f64;
                        let screen_y = origin.y as f64 + my as f64;
                        let mut candidates = Vec::new();
                        let mut cand_wids = Vec::new();
                        for &other_wid in self.window_order.iter().rev() {
                            if other_wid == win_id {
                                continue;
                            }
                            if let Some(ow) = self.windows.get(&other_wid)
                                && let Ok(op) = ow
                                    .window
                                    .inner_position()
                                    .or_else(|_| ow.window.outer_position())
                            {
                                let osz = ow.window.inner_size();
                                let oscale = ow.window.scale_factor();
                                let idx = cand_wids.len();
                                cand_wids.push(other_wid);
                                candidates.push((
                                    idx,
                                    op.x as f64,
                                    op.y as f64,
                                    osz.width as f64,
                                    72.0 * oscale,
                                ));
                            }
                        }
                        if let Some(ci) =
                            find_merge_target_window(screen_x, screen_y, &candidates)
                        {
                            let dst_win = cand_wids[ci];
                            let insert_idx = self
                                .windows
                                .get(&dst_win)
                                .map(|dst_ws| {
                                    let dx = candidates[ci].1;
                                    let local_x = (screen_x - dx) as f32;
                                    dst_ws
                                        .ui
                                        .tab_drop_index(local_x)
                                        .map(|i| {
                                            let mid = dst_ws
                                                .ui
                                                .tab_rect(i)
                                                .map(|r| r.0 + r.2 * 0.5)
                                                .unwrap_or(0.0);
                                            if local_x >= mid { i + 1 } else { i }
                                        })
                                        .unwrap_or(dst_ws.ui.layout.tabs.len())
                                })
                                .unwrap_or(0);
                            self.move_tab_to_existing_window(
                                win_id,
                                drag.tab_idx,
                                dst_win,
                                insert_idx,
                                event_loop,
                            );
                        } else if src_tabs_len > 1 {
                            self.move_tab_at_to_new_window(
                                win_id,
                                drag.tab_idx,
                                Some((screen_x, screen_y)),
                                event_loop,
                            );
                        }
                    }
                }
                return;
            }
            if was_dragging_sash {
                self.sync_pane_grid_sizes(win_id);
                self.request_redraw_win(win_id);
            }
            if overlay_open {
                return;
            }
            if had_reported_press
                && let Some((mode, sgr)) = self.should_report_mouse(win_id, mods)
                && let Some((col, row, _)) = self.hit_test_cell(win_id, mx, my, true)
                && let Some(btn) = map_mouse_button(button)
                && let Some(bytes) = encode_mouse_event(
                    btn,
                    col,
                    row,
                    false,
                    false,
                    winit_mods_to_term_mods(mods),
                    mode,
                    sgr,
                )
            {
                self.write_to_active_pane(win_id, &bytes);
                return;
            }
            if was_selecting && matches!(self.config.copy_on_select.as_str(), "true" | "clipboard") {
                let _ = self.copy_selection_in(win_id);
            }
            return;
        }

        // Right-click tab context menu clicks (consume all clicks while open).
        if let Some(hit) = self
            .windows
            .get(&win_id)
            .and_then(|ws| ws.ui.hit_test_tab_context_menu(mx, my))
        {
            match hit {
                TabContextMenuHit::Action { tab_idx, action } => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.close_tab_context_menu();
                    }
                    self.execute_tab_context_action(win_id, tab_idx, action, event_loop);
                }
                TabContextMenuHit::Ignored => {}
                TabContextMenuHit::Outside => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.close_tab_context_menu();
                        ws.window.request_redraw();
                    }
                }
            }
            return;
        }

        // Chrome-style tab bar middle-click close and right-click context menu.
        if button == MouseButton::Middle
            && let Some(TabBarHit::Tab(tab_idx) | TabBarHit::Close(tab_idx)) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_tab_bar(mx, my))
        {
            self.request_close_tab_at(win_id, tab_idx, event_loop);
            return;
        }
        if button == MouseButton::Right
            && let Some(TabBarHit::Tab(tab_idx) | TabBarHit::Close(tab_idx)) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_tab_bar(mx, my))
        {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.ui.open_tab_context_menu(tab_idx, mx, my);
                ws.window.request_redraw();
            }
            return;
        }

        // Confirm dialog clicks (do NOT dismiss on Outside per #10).
        if let Some(hit) = self
            .windows
            .get(&win_id)
            .and_then(|ws| ws.ui.hit_test_confirm_dialog(mx, my))
        {
            match hit {
                ConfirmDialogHit::Confirm => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.confirm_dialog = None;
                    }
                    self.execute_confirm_dialog_result(
                        win_id,
                        ConfirmDialogHit::Confirm,
                        event_loop,
                    );
                }
                ConfirmDialogHit::Cancel => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.confirm_dialog = None;
                    }
                    self.execute_confirm_dialog_result(
                        win_id,
                        ConfirmDialogHit::Cancel,
                        event_loop,
                    );
                }
                ConfirmDialogHit::Outside => {}
            }
            self.request_redraw_win(win_id);
            return;
        }

        // Command palette / session switcher clicks, scrollbar drag, and outside dismiss.
        let overlay_hit = self
            .windows
            .get(&win_id)
            .and_then(|ws| ws.ui.hit_test_overlay_list(mx, my));
        if let Some(hit) = overlay_hit {
            match hit {
                OverlayListHit::Scrollbar(target) if button == MouseButton::Left => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        let visible = ws.ui.overlay_visible_rows();
                        if ws.ui.palette.open {
                            let unified = ws.ui.palette.show_all_entries
                                || !ws.ui.palette.custom_entries.is_empty();
                            ws.ui.palette.set_scroll_offset(target, unified, visible);
                        } else if ws.ui.switcher.open {
                            ws.ui.switcher.set_scroll_offset(target, visible);
                        }
                        ws.dragging_overlay_scrollbar = true;
                        ws.window.request_redraw();
                    }
                }
                OverlayListHit::Item(idx) if button == MouseButton::Left => {
                    let mut accepted_cmd: Option<PaletteCommand> = None;
                    let mut accepted_target: Option<SwitcherTarget> = None;
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        if ws.ui.palette.open {
                            let unified = ws.ui.palette.show_all_entries
                                || !ws.ui.palette.custom_entries.is_empty();
                            ws.ui.palette.selected = idx;
                            accepted_cmd = if unified {
                                ws.ui.palette.accept_command()
                            } else {
                                ws.ui.palette.accept().map(PaletteCommand::Builtin)
                            };
                        } else if ws.ui.switcher.open {
                            ws.ui.switcher.selected = idx;
                            accepted_target = ws.ui.switcher.accept();
                        }
                        ws.overlay_scroll_accum = 0.0;
                        ws.dragging_overlay_scrollbar = false;
                    }
                    if let Some(cmd) = accepted_cmd {
                        self.execute_palette_command(win_id, cmd, event_loop);
                    } else if let Some(target) = accepted_target {
                        self.execute_switcher_target(win_id, target, event_loop);
                    }
                    self.request_redraw_win(win_id);
                }
                OverlayListHit::Card | OverlayListHit::Scrollbar(_) | OverlayListHit::Item(_) => {}
                OverlayListHit::Outside => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.palette.open = false;
                        ws.ui.switcher.open = false;
                        ws.overlay_scroll_accum = 0.0;
                        ws.dragging_overlay_scrollbar = false;
                        ws.window.request_redraw();
                    }
                }
            }
            return;
        }

        // Interactive 4-tab Terminal Inspector clicks.
        if button == MouseButton::Left
            && let Some(hit) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_inspector(mx, my))
        {
            match hit {
                InspectorHit::Tab(tab) => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.inspector.select_tab(tab);
                        ws.window.request_redraw();
                    }
                    return;
                }
                InspectorHit::Close => {
                    if let Some(ws) = self.windows.get_mut(&win_id) {
                        ws.ui.inspector.open = false;
                        ws.ui.inspector_open = false;
                        for pane in ws.panes.values_mut() {
                            pane.terminal.inspector_recording = false;
                        }
                        ws.window.request_redraw();
                    }
                    self.sync_menu_checks(win_id);
                    return;
                }
                InspectorHit::Panel => return,
                InspectorHit::Outside => {}
            }
        }

        if button == MouseButton::Left {
            // Tab overview click.
            if let Some(idx) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_tab_overview(mx, my))
            {
                let mut changed = None;
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let prev = ws.ui.layout.active_pane();
                    ws.ui.layout.select_tab(idx);
                    ws.ui.tab_overview.open = false;
                    let next = ws.ui.layout.active_pane();
                    if next != prev {
                        changed = Some((prev, next));
                    }
                }
                if let Some((prev, next)) = changed {
                    self.on_active_pane_changed(win_id, Some(prev), next);
                }
                self.sync_pane_grid_sizes(win_id);
                self.request_redraw_win(win_id);
                return;
            }
            // Search bar pill clicks.
            if let Some(hit) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_search_bar(mx, my))
            {
                match hit {
                    SearchBarHit::ToggleRegex => {
                        if let Some(ws) = self.windows.get_mut(&win_id) {
                            ws.ui.search_bar.toggle_regex();
                        }
                        self.refresh_search_matches(win_id);
                    }
                    SearchBarHit::ToggleCaseSensitive => {
                        if let Some(ws) = self.windows.get_mut(&win_id) {
                            ws.ui.search_bar.toggle_case_sensitive();
                        }
                        self.refresh_search_matches(win_id);
                    }
                    SearchBarHit::Input => {}
                }
                return;
            }
            // Chrome-style tab bar click (× close, tab select + drag start, '+' new tab, double-click empty strip).
            if let Some(tb_hit) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_tab_bar(mx, my))
            {
                match tb_hit {
                    TabBarHit::Close(tab_idx) => {
                        self.request_close_tab_at(win_id, tab_idx, event_loop);
                    }
                    TabBarHit::NewTab => {
                        self.new_tab_in(win_id);
                    }
                    TabBarHit::Tab(tab_idx) => {
                        let mut changed = None;
                        if let Some(ws) = self.windows.get_mut(&win_id) {
                            let prev = ws.ui.layout.active_pane();
                            ws.ui.layout.select_tab(tab_idx);
                            let next = ws.ui.layout.active_pane();
                            if next != prev {
                                changed = Some((prev, next));
                            }
                            ws.dragging_tab = Some(TabDragState {
                                tab_idx,
                                start_x: mx,
                                start_y: my,
                                dragging: false,
                                detaching: false,
                            });
                            ws.last_tab_strip_click = None;
                        }
                        if let Some((prev, next)) = changed {
                            self.on_active_pane_changed(win_id, Some(prev), next);
                        }
                        self.sync_pane_grid_sizes(win_id);
                        self.request_redraw_win(win_id);
                    }
                    TabBarHit::EmptyStrip => {
                        let now = Instant::now();
                        let interval_ms = if self.config.click_repeat_interval == 0 {
                            500
                        } else {
                            self.config.click_repeat_interval as u64
                        };
                        let is_double = if let Some(ws) = self.windows.get_mut(&win_id) {
                            let dbl = ws.last_tab_strip_click.is_some_and(|(t, (px, py))| {
                                now.duration_since(t) <= Duration::from_millis(interval_ms)
                                    && (px - mx).abs() < 6.0
                                    && (py - my).abs() < 6.0
                            });
                            ws.last_tab_strip_click = if dbl { None } else { Some((now, (mx, my))) };
                            dbl
                        } else {
                            false
                        };
                        if is_double {
                            self.new_tab_in(win_id);
                        }
                    }
                }
                return;
            }
            // Draggable split sash.
            if let Some(sash_idx) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_sash(mx, my))
            {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.dragging_sash = Some(sash_idx);
                }
                return;
            }
            // Draggable scrollbar.
            if let Some(sb_hit) = self
                .windows
                .get(&win_id)
                .and_then(|ws| ws.ui.hit_test_scrollbar(mx, my))
            {
                if let Some(ws) = self.windows.get_mut(&win_id)
                    && let Some(pane) = ws.panes.get_mut(&sb_hit.pane_id)
                {
                    let target = sb_hit
                        .target_viewport_scroll
                        .min(pane.terminal.max_scroll_offset());
                    pane.terminal.viewport_scroll = target;
                    ws.ui.snap_scroll_spring(sb_hit.pane_id);
                    ws.dragging_scrollbar = Some(sb_hit.pane_id);
                    ws.window.request_redraw();
                }
                return;
            }
            // MobileBar click.
            if self.try_handle_mobile_bar_click(win_id, mx, my) {
                return;
            }
        }

        // Transfer split focus before mouse reporting, URL open, or selection.
        // Consume Left clicks (and mouse-reporting Middle/Right clicks) used to switch panes.
        let clicked_pane = self.pane_at(win_id, mx, my);
        if let Some(target) = clicked_pane
            && self.focus_pane_in(win_id, target)
            && (button == MouseButton::Left
                || self.should_report_mouse_for_pane(win_id, target, mods).is_some())
        {
            return;
        }

        // Mouse protocol reporting to PTY.
        if let Some((mode, sgr)) = self.should_report_mouse(win_id, mods)
            && let Some((col, row, _)) = self.hit_test_cell(win_id, mx, my, false)
            && let Some(btn) = map_mouse_button(button)
            && let Some(bytes) = encode_mouse_event(
                btn,
                col,
                row,
                true,
                false,
                winit_mods_to_term_mods(mods),
                mode,
                sgr,
            )
        {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.active_mouse_button = Some(btn);
            }
            self.write_to_active_pane(win_id, &bytes);
            return;
        }

        // Middle / Right click actions.
        if button == MouseButton::Middle {
            self.execute_click_action(win_id, &self.config.middle_click_action.clone());
            return;
        }
        if button == MouseButton::Right {
            self.execute_click_action(win_id, &self.config.right_click_action.clone());
            return;
        }

        // Left click: open hovered URL on Cmd/Ctrl, Alt-click cursor_click_to_move, or selection.
        let open_mod = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.control_key()
        };
        if open_mod
            && let Some(url) = self.windows.get(&win_id).and_then(|w| w.hovered_url.clone())
        {
            open_path_or_url(&url);
            return;
        }

        let Some((col, row, abs_row)) = self.hit_test_cell(win_id, mx, my, false) else {
            return;
        };

        if mods.alt_key() && self.config.cursor_click_to_move {
            let cur_col = self
                .active_pane_in(win_id)
                .map(|p| p.terminal.screen().cursor.col)
                .unwrap_or(col);
            let diff = col as isize - cur_col as isize;
            if diff != 0 {
                let seq = if diff > 0 { "\x1b[C" } else { "\x1b[D" };
                let payload = seq.repeat(diff.unsigned_abs());
                self.write_to_active_pane(win_id, payload.as_bytes());
            }
            return;
        }

        let has_existing_sel = self
            .active_pane_in(win_id)
            .is_some_and(|p| p.terminal.selection.is_some());
        let shift_extend = mods.shift_key() && has_existing_sel;
        let interval_ms = if self.config.click_repeat_interval == 0 {
            500
        } else {
            self.config.click_repeat_interval as u64
        };
        let now = Instant::now();
        let click_count = if let Some(ws) = self.windows.get_mut(&win_id) {
            let near = (ws.last_click_pos.0 - mx).abs() < 6.0
                && (ws.last_click_pos.1 - my).abs() < 6.0;
            let within = ws
                .last_click_time
                .is_some_and(|t| now.duration_since(t) <= Duration::from_millis(interval_ms));
            ws.click_count = if shift_extend {
                1
            } else if near && within {
                (ws.click_count % 3) + 1
            } else {
                1
            };
            ws.last_click_time = Some(now);
            ws.last_click_pos = (mx, my);
            ws.click_count
        } else {
            1
        };

        let word_chars = self.config.selection_word_chars.clone();
        let mut keep_selecting = click_count == 1;
        if let Some(pane) = self.active_pane_mut_in(win_id) {
            let word_bounds = if click_count == 2 {
                let line = visible_row_text(&mut pane.terminal, row);
                word_bounds_at(&line, col as usize, &word_chars)
            } else {
                (col, col)
            };
            let max_col = pane.terminal.cols().saturating_sub(1);
            let (sel, next_selecting) = apply_selection_click(
                pane.terminal.selection,
                mods.shift_key(),
                click_count,
                abs_row,
                col,
                word_bounds,
                max_col,
            );
            pane.terminal.selection = Some(sel);
            keep_selecting = next_selecting;
        }
        if let Some(ws) = self.windows.get_mut(&win_id) {
            ws.selecting = keep_selecting;
            ws.next_selection_autoscroll_at = None;
        }
        self.request_redraw_win(win_id);
    }

    fn execute_click_action(&mut self, win_id: WindowId, action: &str) {
        match action.trim().to_ascii_lowercase().as_str() {
            "paste" | "paste-from-clipboard" => {
                if let Some(txt) = get_clipboard_text() {
                    self.paste_text_into_window(win_id, &txt);
                }
            }
            "paste-from-selection" => {
                if let Some(txt) = get_clipboard_text() {
                    self.paste_text_into_window(win_id, &txt);
                }
            }
            "copy" => {
                let _ = self.copy_selection_in(win_id);
            }
            "copy-or-paste" => {
                if !self.copy_selection_in(win_id)
                    && let Some(txt) = get_clipboard_text()
                {
                    self.paste_text_into_window(win_id, &txt);
                }
            }
            "ignore" => {}
            _ => {}
        }
    }

    fn try_handle_mobile_bar_click(&mut self, win_id: WindowId, mx: f32, my: f32) -> bool {
        let padding = self.current_padding();
        let padding_balance = self.config.window_padding_balance;
        let hit = if let Some(ws) = self.windows.get(&win_id)
            && ws.ui.mobile_bar.visible
            && let Some(r) = &ws.renderer
        {
            let (vw, vh) = r.viewport_size();
            let scale = ws.window.scale_factor() as f32;
            let m = r.atlas.metrics();
            let dl = ws.ui.build_draw_list_ex(
                vw as f32,
                vh as f32,
                scale,
                &self.config.theme,
                padding,
                Some((m.cell_w, m.cell_h)),
                padding_balance,
            );
            ws.ui
                .mobile_bar
                .hit_test(mx, my, vw as f32, dl.mobile_bar_y, scale)
        } else {
            return false;
        };
        let Some(k) = hit else {
            return false;
        };
        match k {
            MobileKey::CtrlToggle => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.mobile_bar.ctrl_armed = !ws.ui.mobile_bar.ctrl_armed;
                }
            }
            MobileKey::AltToggle => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.ui.mobile_bar.alt_armed = !ws.ui.mobile_bar.alt_armed;
                }
            }
            MobileKey::Paste => {
                if let Some(txt) = get_clipboard_text() {
                    self.write_to_active_pane(win_id, txt.as_bytes());
                }
            }
            other => {
                if let Some(bytes) = MobileBar::key_bytes(other) {
                    self.write_to_active_pane(win_id, bytes);
                }
            }
        }
        self.request_redraw_win(win_id);
        true
    }

    fn handle_mouse_wheel(&mut self, win_id: WindowId, delta: MouseScrollDelta) {
        if let Some(ws) = self.windows.get_mut(&win_id)
            && ws.ui.inspector.open
            && matches!(
                ws.ui.hit_test_inspector(ws.mouse_pos.0, ws.mouse_pos.1),
                Some(InspectorHit::Panel | InspectorHit::Tab(_) | InspectorHit::Close)
            )
        {
            let steps = match delta {
                MouseScrollDelta::LineDelta(_, y) => (-y * 2.0).round() as isize,
                MouseScrollDelta::PixelDelta(pos) => (-(pos.y as f32) / 18.0).round() as isize,
            };
            if steps != 0 {
                ws.ui.inspector_scroll(steps);
                ws.window.request_redraw();
            }
            return;
        }
        if let Some(ws) = self.windows.get_mut(&win_id)
            && (ws.ui.palette.open || ws.ui.switcher.open)
        {
            let scale = ws.window.scale_factor() as f32;
            let visible = ws.ui.overlay_visible_rows();
            // winit reports negative y for downward scrolling; positive steps advance scroll_offset.
            let steps = match delta {
                MouseScrollDelta::LineDelta(_, y) => {
                    let s = (-y * 2.0).round() as isize;
                    if s == 0 && y != 0.0 {
                        if y < 0.0 { 1 } else { -1 }
                    } else {
                        s
                    }
                }
                MouseScrollDelta::PixelDelta(pos) => {
                    let step_px = (24.0 * scale).max(16.0);
                    ws.overlay_scroll_accum -= pos.y as f32;
                    let s = (ws.overlay_scroll_accum / step_px).trunc() as isize;
                    ws.overlay_scroll_accum -= (s as f32) * step_px;
                    s
                }
            };
            if steps != 0 {
                let changed = if ws.ui.palette.open {
                    let unified =
                        ws.ui.palette.show_all_entries || !ws.ui.palette.custom_entries.is_empty();
                    if unified {
                        ws.ui.palette.scroll_items_by(steps, visible)
                    } else {
                        ws.ui.palette.scroll_by(steps, visible)
                    }
                } else {
                    ws.ui.switcher.scroll_by(steps, visible)
                };
                if !changed {
                    ws.overlay_scroll_accum = 0.0;
                }
                ws.window.request_redraw();
            }
            return;
        }
        // Mouse wheel over the tab bar switches tabs (Chrome-style).
        let tab_wheel_step = if let Some(ws) = self.windows.get_mut(&win_id)
            && ws.ui.tab_context_menu.is_none()
            && !ws.ui.palette.open
            && !ws.ui.switcher.open
            && ws.ui.layout.tabs.len() > 1
            && ws.ui.hit_test_tab_bar(ws.mouse_pos.0, ws.mouse_pos.1).is_some()
        {
            let scale = ws.window.scale_factor() as f32;
            let step = match delta {
                MouseScrollDelta::LineDelta(_, y) => {
                    if y > 0.0 {
                        -1isize
                    } else if y < 0.0 {
                        1isize
                    } else {
                        0
                    }
                }
                MouseScrollDelta::PixelDelta(pos) => {
                    let thresh = (24.0 * scale).max(16.0);
                    ws.tab_wheel_accum += pos.y as f32;
                    let s = (ws.tab_wheel_accum / thresh).trunc() as isize;
                    ws.tab_wheel_accum -= (s as f32) * thresh;
                    -s
                }
            };
            Some(step)
        } else {
            None
        };
        if let Some(step) = tab_wheel_step {
            if step != 0 {
                let mut changed = None;
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    let prev = ws.ui.layout.active_pane();
                    if step < 0 {
                        ws.ui.layout.prev_tab();
                    } else {
                        ws.ui.layout.next_tab();
                    }
                    let next = ws.ui.layout.active_pane();
                    if next != prev {
                        changed = Some((prev, next));
                    }
                }
                self.sync_pane_grid_sizes(win_id);
                if let Some((prev, next)) = changed {
                    self.on_active_pane_changed(win_id, Some(prev), next);
                }
            }
            return;
        }
        let (mx, my, mods, active_pid, selecting) = match self.windows.get(&win_id) {
            Some(ws) => (
                ws.mouse_pos.0,
                ws.mouse_pos.1,
                ws.modifiers,
                ws.ui.layout.active_pane(),
                ws.selecting,
            ),
            None => return,
        };
        let mult = self.config.mouse_scroll_multiplier.clamp(0.1, 20.0);
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => (y * mult).round() as isize,
            MouseScrollDelta::PixelDelta(pos) => {
                ((pos.y as f32 / 14.0) * (mult / 3.0)).round() as isize
            }
        };
        if lines == 0 {
            return;
        }
        let target_pid = self.pane_at(win_id, mx, my).unwrap_or(active_pid);
        if let Some((mode, sgr)) = self.should_report_mouse_for_pane(win_id, target_pid, mods)
            && let Some((col, row, _)) = self.hit_test_cell_in_pane(win_id, target_pid, mx, my, false)
        {
            let btn = if lines > 0 {
                MouseButtonKind::WheelUp
            } else {
                MouseButtonKind::WheelDown
            };
            if let Some(bytes) = encode_mouse_event(
                btn,
                col,
                row,
                true,
                false,
                winit_mods_to_term_mods(mods),
                mode,
                sgr,
            ) {
                for _ in 0..lines.unsigned_abs().min(5) {
                    self.write_to_pane(win_id, target_pid, &bytes);
                }
                return;
            }
        }
        let mut extend_sel = false;
        if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(pane) = ws.panes.get_mut(&target_pid)
        {
            let before = pane.terminal.viewport_scroll;
            let max_scroll = pane.terminal.max_scroll_offset();
            pane.terminal.scroll_viewport(lines);
            let after = pane.terminal.viewport_scroll;
            if selecting && target_pid == active_pid {
                let snapped = ws.ui.snap_scroll_spring(target_pid);
                if after != before {
                    extend_sel = true;
                } else if snapped {
                    ws.window.request_redraw();
                }
            } else {
                let cur_offset = ws.ui.scroll_offset_for(target_pid);
                if let Some(next_offset) = next_smooth_scroll_offset(
                    cur_offset,
                    self.config.smooth_scroll,
                    before,
                    after,
                    max_scroll,
                ) {
                    let sp = ws
                        .ui
                        .scroll_springs
                        .entry(target_pid)
                        .or_insert_with(|| Spring::new(0.0, 28.0));
                    sp.value = next_offset;
                    sp.set_target(0.0);
                    ws.window.request_redraw();
                } else {
                    let snapped = ws.ui.snap_scroll_spring(target_pid);
                    if after != before || snapped {
                        ws.window.request_redraw();
                    }
                }
            }
        }
        if extend_sel {
            if let Some((col, _, abs_row)) =
                self.hit_test_cell_in_pane(win_id, target_pid, mx, my, true)
                && let Some(ws) = self.windows.get_mut(&win_id)
                && let Some(pane) = ws.panes.get_mut(&target_pid)
                && let Some(sel) = &mut pane.terminal.selection
            {
                sel.end_abs_row = abs_row;
                sel.end_col = col;
            }
            self.request_redraw_win(win_id);
        }
    }

    fn handle_touch(&mut self, win_id: WindowId, touch: winit::event::Touch) {
        let Some(ws) = self.windows.get_mut(&win_id) else {
            return;
        };
        match touch.phase {
            TouchPhase::Started => {
                ws.last_touch_y = Some(touch.location.y as f32);
                ws.window.set_ime_allowed(true);
            }
            TouchPhase::Moved => {
                let cur_y = touch.location.y as f32;
                if let Some(prev) = ws.last_touch_y {
                    let lines = ((cur_y - prev) / 22.0) as isize;
                    if lines != 0 {
                        let pid = ws.ui.layout.active_pane();
                        if let Some(pane) = ws.panes.get_mut(&pid) {
                            pane.terminal.scroll_viewport(lines);
                            ws.ui.snap_scroll_spring(pid);
                            ws.last_touch_y = Some(cur_y);
                            ws.window.request_redraw();
                        }
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => ws.last_touch_y = None,
        }
    }

    fn active_ime_anchor(
        &self,
        win_id: WindowId,
        pane_viewports: Option<&[phantom_ui::layout::PaneViewport]>,
    ) -> Option<(f32, f32, f32, f32)> {
        let ws = self.windows.get(&win_id)?;
        let r = ws.renderer.as_ref()?;
        let (vw, vh) = r.viewport_size();
        let vw = vw as f32;
        let vh = vh as f32;
        let scale = ws.window.scale_factor() as f32;
        let tab_h = if ws.ui.layout.tabs.len() > 1 || ws.ui.mobile_bar.visible {
            32.0 * scale
        } else {
            0.0
        };
        let content_y = ws.ui.safe_insets.top + tab_h + self.config.padding_top * scale;
        if ws.ui.palette.open || ws.ui.switcher.open {
            let pw = (540.0 * scale).min(vw * 0.9);
            let px = (vw - pw) * 0.5;
            let py = content_y + 28.0 * scale;
            let header_text_len = if ws.ui.palette.open {
                "> ".len() + ws.ui.palette.query.chars().count()
            } else {
                ws.ui.switcher.header_prefix().chars().count()
                    + ws.ui.switcher.query.chars().count()
            };
            let offset_x = (header_text_len as f32 * 8.4 * scale).min((pw - 48.0 * scale).max(0.0));
            return Some((
                px + 14.0 * scale + offset_x,
                py + 10.0 * scale,
                120.0 * scale,
                22.0 * scale,
            ));
        }
        if ws.ui.search_bar.open {
            let bw = (380.0 * scale).min(vw * 0.85);
            let bx = vw - ws.ui.safe_insets.right - bw - 14.0 * scale;
            let offset_x = (ws.ui.search_bar.query.chars().count() as f32 * 7.8 * scale)
                .min((bw - 140.0 * scale).max(0.0));
            return Some((
                bx + 86.0 * scale + offset_x,
                content_y + 15.0 * scale,
                120.0 * scale,
                22.0 * scale,
            ));
        }
        let metrics = r.atlas.metrics();
        let owned;
        let vps = match pane_viewports {
            Some(v) => v,
            None => {
                let mobile_h = ws.ui.mobile_bar.height_px(scale);
                let cx = ws.ui.safe_insets.left + self.config.padding_left * scale;
                let cw = (vw
                    - ws.ui.safe_insets.left
                    - ws.ui.safe_insets.right
                    - (self.config.padding_left + self.config.padding_right) * scale)
                    .max(1.0);
                let ch = (vh
                    - ws.ui.safe_insets.top
                    - ws.ui.safe_insets.bottom
                    - tab_h
                    - mobile_h
                    - (self.config.padding_top + self.config.padding_bottom) * scale)
                    .max(1.0);
                owned = ws
                    .ui
                    .layout
                    .compute_active_layout(cx, content_y, cw, ch, 2.0 * scale)
                    .0;
                &owned
            }
        };
        let vp = vps.iter().find(|v| v.focused)?;
        let pane = ws.panes.get(&vp.pane_id)?;
        let cur = pane.terminal.screen().cursor;
        Some((
            vp.x + (cur.col as f32) * metrics.cell_w,
            vp.y + (cur.row as f32) * metrics.cell_h - ws.ui.scroll_offset_for(vp.pane_id),
            metrics.cell_w,
            metrics.cell_h,
        ))
    }

    fn sync_ime_cursor_area(
        &mut self,
        win_id: WindowId,
        pane_viewports: Option<&[phantom_ui::layout::PaneViewport]>,
    ) {
        let Some((x, y, w, h)) = self.active_ime_anchor(win_id, pane_viewports) else {
            return;
        };
        if let Some(ws) = self.windows.get_mut(&win_id) {
            let area = (
                x.round().max(0.0) as i32,
                y.round().max(0.0) as i32,
                w.round().max(1.0) as u32,
                h.round().max(1.0) as u32,
            );
            if ws.last_ime_area != Some(area) {
                ws.last_ime_area = Some(area);
                ws.window.set_ime_cursor_area(
                    winit::dpi::PhysicalPosition::new(area.0, area.1),
                    winit::dpi::PhysicalSize::new(area.2, area.3),
                );
            }
        }
    }

    fn update_ime_cursor_area(&mut self, win_id: WindowId) {
        self.sync_ime_cursor_area(win_id, None);
    }

    fn pane_at(&self, win_id: WindowId, x: f32, y: f32) -> Option<PaneId> {
        let ws = self.windows.get(&win_id)?;
        let r = ws.renderer.as_ref()?;
        let (vw, vh) = r.viewport_size();
        let scale = ws.window.scale_factor() as f32;
        let m = r.atlas.metrics();
        let dl = ws.ui.build_draw_list_ex(
            vw as f32,
            vh as f32,
            scale,
            &self.config.theme,
            self.current_padding(),
            Some((m.cell_w, m.cell_h)),
            self.config.window_padding_balance,
        );
        dl.pane_viewports
            .iter()
            .find(|p| x >= p.x && x <= p.x + p.w && y >= p.y && y <= p.y + p.h)
            .map(|p| p.pane_id)
    }

    pub(crate) fn on_active_pane_changed(
        &mut self,
        win_id: WindowId,
        prev_pid: Option<PaneId>,
        new_pid: PaneId,
    ) {
        let sync_conn = self.sync_conn.as_ref();
        let update_title = self.config.window_title.is_none();
        if let Some(ws) = self.windows.get_mut(&win_id) {
            if ws.focused {
                if let Some(prev) = prev_pid
                    && prev != new_pid
                    && let Some(prev_pane) = ws.panes.get(&prev)
                    && prev_pane.terminal.modes.focus_events
                {
                    Self::send_backend_bytes(&prev_pane.backend, sync_conn, b"\x1b[O");
                }
                if let Some(new_pane) = ws.panes.get(&new_pid)
                    && new_pane.terminal.modes.focus_events
                {
                    Self::send_backend_bytes(&new_pane.backend, sync_conn, b"\x1b[I");
                }
            }
            ws.hovered_hyperlink_id = None;
            ws.hovered_url = None;
            ws.ui.hovered_url = None;
            ws.window.set_cursor(CursorIcon::Text);
            if update_title
                && ws.window_title_override.is_none()
                && let Some(new_pane) = ws.panes.get(&new_pid)
            {
                ws.window.set_title(&format_window_title(
                    &new_pane.terminal.title,
                    ws.bell_title_marker,
                ));
            }
        }
        self.cursor_blink_on = true;
        self.next_blink_at = Instant::now() + Duration::from_millis(530);
        self.update_ime_cursor_area(win_id);
        self.refresh_inspector_lines(win_id);
        self.sync_secure_input();
        self.sync_menu_checks(win_id);
        self.request_redraw_win(win_id);
    }

    fn focus_pane_in(&mut self, win_id: WindowId, target: PaneId) -> bool {
        let prev = {
            let Some(ws) = self.windows.get_mut(&win_id) else {
                return false;
            };
            let prev = ws.ui.layout.active_pane();
            if prev == target {
                return false;
            }
            ws.ui.layout.active_tab_mut().active_pane = target;
            prev
        };
        self.on_active_pane_changed(win_id, Some(prev), target);
        true
    }

    fn hit_test_cell_in_pane(
        &self,
        win_id: WindowId,
        pane_id: PaneId,
        x: f32,
        y: f32,
        clamp: bool,
    ) -> Option<(u16, u16, usize)> {
        let ws = self.windows.get(&win_id)?;
        let r = ws.renderer.as_ref()?;
        let (vw, vh) = r.viewport_size();
        let scale = ws.window.scale_factor() as f32;
        let metrics = r.atlas.metrics();
        let dl = ws.ui.build_draw_list_ex(
            vw as f32,
            vh as f32,
            scale,
            &self.config.theme,
            self.current_padding(),
            Some((metrics.cell_w, metrics.cell_h)),
            self.config.window_padding_balance,
        );
        let vp = dl.pane_viewports.iter().find(|p| p.pane_id == pane_id)?;
        if !clamp && (x < vp.x || x >= vp.x + vp.w || y < vp.y || y >= vp.y + vp.h) {
            return None;
        }
        let pane = ws.panes.get(&vp.pane_id)?;
        let col = (((x - vp.x).max(0.0) / metrics.cell_w).floor() as u16)
            .min(pane.terminal.cols().saturating_sub(1));
        let row = (((y - vp.y).max(0.0) / metrics.cell_h).floor() as u16)
            .min(pane.terminal.rows().saturating_sub(1));
        let base = pane
            .terminal
            .screen()
            .viewport_base_abs_row()
            .saturating_sub(pane.terminal.viewport_scroll);
        Some((col, row, base + row as usize))
    }

    fn active_pane_autoscroll_lines(&self, win_id: WindowId) -> Option<(PaneId, isize)> {
        let ws = self.windows.get(&win_id)?;
        let r = ws.renderer.as_ref()?;
        let (vw, vh) = r.viewport_size();
        let scale = ws.window.scale_factor() as f32;
        let metrics = r.atlas.metrics();
        let dl = ws.ui.build_draw_list_ex(
            vw as f32,
            vh as f32,
            scale,
            &self.config.theme,
            self.current_padding(),
            Some((metrics.cell_w, metrics.cell_h)),
            self.config.window_padding_balance,
        );
        let active_pid = ws.ui.layout.active_pane();
        let vp = dl.pane_viewports.iter().find(|p| p.pane_id == active_pid)?;
        let pane = ws.panes.get(&active_pid)?;
        let grid_bottom = (vp.y + pane.terminal.rows() as f32 * metrics.cell_h).min(vp.y + vp.h);
        let lines = selection_autoscroll_lines(
            ws.mouse_pos.1,
            vp.y,
            grid_bottom,
            vh as f32,
            metrics.cell_h,
            scale,
        );
        Some((active_pid, lines))
    }

    fn step_selection_autoscroll(&mut self, win_id: WindowId, now: Instant) -> Option<Instant> {
        let (mx, my) = match self.windows.get(&win_id) {
            Some(ws) if ws.selecting && ws.focused => ws.mouse_pos,
            Some(_) => {
                if let Some(ws) = self.windows.get_mut(&win_id) {
                    ws.next_selection_autoscroll_at = None;
                }
                return None;
            }
            None => return None,
        };
        let Some((pid, lines)) = self.active_pane_autoscroll_lines(win_id) else {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.next_selection_autoscroll_at = None;
            }
            return None;
        };
        if lines == 0 {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.next_selection_autoscroll_at = None;
            }
            return None;
        }
        let (scrolled, snapped) = if let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(pane) = ws.panes.get_mut(&pid)
        {
            let before = pane.terminal.viewport_scroll;
            pane.terminal.scroll_viewport(lines);
            let after = pane.terminal.viewport_scroll;
            let snapped = ws.ui.snap_scroll_spring(pid);
            (after != before, snapped)
        } else {
            return None;
        };
        let mut sel_changed = false;
        if let Some((col, _, abs_row)) = self.hit_test_cell_in_pane(win_id, pid, mx, my, true)
            && let Some(ws) = self.windows.get_mut(&win_id)
            && let Some(pane) = ws.panes.get_mut(&pid)
            && let Some(sel) = &mut pane.terminal.selection
        {
            sel_changed = sel.end_abs_row != abs_row || sel.end_col != col;
            sel.end_abs_row = abs_row;
            sel.end_col = col;
        }
        if scrolled {
            let next = now + Duration::from_millis(35);
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.next_selection_autoscroll_at = Some(next);
                ws.window.request_redraw();
            }
            Some(next)
        } else {
            if let Some(ws) = self.windows.get_mut(&win_id) {
                ws.next_selection_autoscroll_at = None;
                if snapped || sel_changed {
                    ws.window.request_redraw();
                }
            }
            None
        }
    }

    fn hit_test_cell(
        &self,
        win_id: WindowId,
        x: f32,
        y: f32,
        clamp: bool,
    ) -> Option<(u16, u16, usize)> {
        let active_pid = self.windows.get(&win_id)?.ui.layout.active_pane();
        self.hit_test_cell_in_pane(win_id, active_pid, x, y, clamp)
    }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    fn resolve_working_dir(&self) -> Option<PathBuf> {
        let raw = self.config.working_directory.as_deref()?.trim();
        if raw.eq_ignore_ascii_case("home") {
            return dirs::home_dir();
        }
        if raw.is_empty() || raw.eq_ignore_ascii_case("inherit") {
            return None;
        }
        let path = phantom_config::themes::resolve_path(raw, None);
        path.is_dir().then_some(path)
    }

    fn render_window(&mut self, win_id: WindowId) {
        self.refresh_inspector_lines(win_id);
        let padding = self.current_padding();
        let padding_balance = self.config.window_padding_balance;
        let cfg_opacity = self.config.opacity;
        let theme = self.config.theme.clone();
        let cursor_blink = self.config.cursor_blink;
        let cursor_blink_on = self.cursor_blink_on;
        let time_secs = self.start_time.elapsed().as_secs_f32();
        let now = Instant::now();

        // Defer rendering while DEC 2026 synchronized output is active (within 200ms timeout).
        if let Some(ws) = self.windows.get(&win_id)
            && let Some(dl) = ws.sync_output_deadline
            && now < dl
        {
            return;
        }

        let Some(ws) = self.windows.get_mut(&win_id) else {
            return;
        };
        if let Ok(insets) = GLOBAL_MOBILE_INSETS.lock() {
            ws.ui.safe_insets = phantom_ui::SafeInsets {
                top: insets.0,
                bottom: insets.1,
                left: insets.2,
                right: insets.3,
            };
        }
        let scrolls: Vec<PaneScrollInfo> = ws
            .panes
            .iter()
            .map(|(&pid, ps)| PaneScrollInfo {
                pane_id: pid,
                total_rows: ps.terminal.screen().ring.total_rows(),
                visible_rows: ps.terminal.rows() as usize,
                viewport_scroll: ps.terminal.viewport_scroll,
            })
            .collect();
        ws.ui.set_pane_scrolls(scrolls);

        let Some((vw, vh, cell_size)) = ws.renderer.as_ref().map(|r| {
            let (w, h) = r.viewport_size();
            let m = r.atlas.metrics();
            (w, h, (m.cell_w, m.cell_h))
        }) else {
            return;
        };
        let scale = ws.window.scale_factor() as f32;
        ws.ui.cell_size = Some(cell_size);
        let mut draw_list = ws.ui.build_draw_list_ex(
            vw as f32,
            vh as f32,
            scale,
            &theme,
            padding,
            Some(cell_size),
            padding_balance,
        );
        let vps_copy = draw_list.pane_viewports.clone();
        let focused = ws.focused;
        let ime_preedit = ws.ime_preedit.clone();
        let is_overlay =
            ws.ui.palette.open || ws.ui.switcher.open || ws.ui.search_bar.open;
        let win_font_size = ws.window_font_size;
        let win_opacity = ws.window_opacity_override.unwrap_or(cfg_opacity);
        let active_pid = ws.ui.layout.active_pane();
        let hovered_hid = ws.hovered_hyperlink_id;
        let search_ranges: Vec<SearchHighlightRange> = if ws.ui.search_bar.open {
            ws.ui
                .search_bar
                .matches
                .iter()
                .enumerate()
                .map(|(idx, m)| SearchHighlightRange {
                    abs_row: m.abs_row,
                    start_col: m.start_col,
                    end_col: m.end_col,
                    selected: idx == ws.ui.search_bar.selected,
                })
                .collect()
        } else {
            Vec::new()
        };

        let ime_anchor = self.active_ime_anchor(win_id, Some(&vps_copy));
        if focused {
            self.sync_ime_cursor_area(win_id, Some(&vps_copy));
        }

        let Some(ws) = self.windows.get_mut(&win_id) else {
            return;
        };
        let Some(renderer) = &mut ws.renderer else {
            return;
        };

        if !ime_preedit.is_empty()
            && let Some((ax, ay, _aw, ah)) = ime_anchor
        {
            let px_size = if is_overlay {
                13.0 * scale
            } else {
                (win_font_size * scale).max(8.0)
            };
            let pad_x = 4.0 * scale;
            let mut text_w = 0.0f32;
            for ch in ime_preedit.chars() {
                text_w += renderer.atlas.measure_advance(ch, px_size);
            }
            let box_w = (text_w + pad_x * 2.0).max(20.0 * scale);
            let box_h = ah.max(px_size * 1.35);
            let box_y = ay;
            let box_x = ax.min(((vw as f32) - box_w - 4.0 * scale).max(0.0));
            draw_list.rects.push(UiRectInstance {
                rect: [box_x, box_y, box_w, box_h],
                fill_rgba: theme.ui_surface.to_rgba_u32(255),
                border_rgba: theme.ui_border.to_rgba_u32(255),
                radius_px: 4.0 * scale,
                border_width: 1.0,
            });
            draw_list.rects.push(UiRectInstance {
                rect: [box_x, box_y + box_h - 2.0 * scale, box_w, 2.0 * scale],
                fill_rgba: theme.accent.to_rgba_u32(255),
                border_rgba: 0,
                radius_px: 0.0,
                border_width: 0.0,
            });
            draw_list.text_runs.push(UiTextRun {
                x: box_x + pad_x,
                y: box_y + (box_h - px_size) * 0.35,
                text: ime_preedit,
                px_size,
                rgba: theme.foreground.to_rgba_u32(255),
            });
        }

        let mut pane_list: Vec<(PaneId, PaneState)> = ws.panes.drain().collect();
        let mut views: Vec<PaneRenderView<'_>> =
            Vec::with_capacity(draw_list.pane_viewports.len());
        let mut extras: Vec<PaneRenderExtras> =
            Vec::with_capacity(draw_list.pane_viewports.len());
        for (id, ps) in &mut pane_list {
            if let Some(vp) = draw_list.pane_viewports.iter().find(|v| v.pane_id == *id) {
                let scroll_px = ws.ui.scroll_offset_for(vp.pane_id);
                let is_active = *id == active_pid;
                views.push(PaneRenderView {
                    x: vp.x,
                    y: vp.y,
                    w: vp.w,
                    h: vp.h,
                    terminal: &mut ps.terminal,
                    scroll_pixel_offset: scroll_px,
                });
                extras.push(PaneRenderExtras {
                    search_matches: if is_active {
                        search_ranges.clone()
                    } else {
                        Vec::new()
                    },
                    hovered_hyperlink_id: if is_active { hovered_hid } else { None },
                    use_clear_bg_override: false,
                    focused: focused && is_active,
                });
            }
        }
        renderer.render_frame_ex(
            &mut views,
            &extras,
            &draw_list.rects,
            &draw_list.text_runs,
            &theme,
            win_opacity,
            time_secs,
            !cursor_blink || cursor_blink_on || !focused,
        );
        drop(views);
        for (id, ps) in pane_list {
            ws.panes.insert(id, ps);
        }
    }
}

pub fn format_window_title(title: &str, bell_marker: bool) -> String {
    let prefix = if bell_marker { "🔔 " } else { "" };
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed == "Phantom" {
        format!("{prefix}Phantom")
    } else {
        format!("{prefix}{trimmed}")
    }
}

fn reapply_explicit_theme_overrides(cfg: &mut Config) {
    let mut snippet = String::new();
    for key in [
        "background",
        "foreground",
        "cursor-color",
        "cursor-text",
        "selection-background",
        "selection-foreground",
        "bold-color",
        "palette",
    ] {
        if let Some(vals) = cfg.ghostty_options.get(key) {
            for val in vals {
                snippet.push_str(key);
                snippet.push_str(" = ");
                snippet.push_str(val);
                snippet.push('\n');
            }
        }
    }
    if !snippet.is_empty() {
        apply_ghostty_config_str(&snippet, cfg);
    }
}

fn map_winit_theme(spec: &str) -> Option<winit::window::Theme> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "dark" => Some(winit::window::Theme::Dark),
        "light" => Some(winit::window::Theme::Light),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn parse_option_as_alt(val: &str) -> OptionAsAlt {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "both" => OptionAsAlt::Both,
        "left" => OptionAsAlt::OnlyLeft,
        "right" => OptionAsAlt::OnlyRight,
        _ => OptionAsAlt::None,
    }
}

fn map_cursor_shape(shape: CursorShape) -> phantom_vt::CursorStyle {
    match shape {
        CursorShape::Block => phantom_vt::CursorStyle::Block,
        CursorShape::Underline => phantom_vt::CursorStyle::Underline,
        CursorShape::Bar => phantom_vt::CursorStyle::Bar,
    }
}

fn map_mouse_button(button: MouseButton) -> Option<MouseButtonKind> {
    match button {
        MouseButton::Left => Some(MouseButtonKind::Left),
        MouseButton::Middle => Some(MouseButtonKind::Middle),
        MouseButton::Right => Some(MouseButtonKind::Right),
        _ => None,
    }
}

fn winit_mods_to_term_mods(m: ModifiersState) -> KeyMods {
    let mut out = KeyMods::empty();
    if m.shift_key() {
        out.insert(KeyMods::SHIFT);
    }
    if m.alt_key() {
        out.insert(KeyMods::ALT);
    }
    if m.control_key() {
        out.insert(KeyMods::CTRL);
    }
    if m.super_key() {
        out.insert(KeyMods::SUPER);
    }
    out
}

fn winit_to_term_key(key: &Key) -> Option<TermKey> {
    match key {
        Key::Named(n) => match n {
            NamedKey::Enter => Some(TermKey::Enter),
            NamedKey::Tab => Some(TermKey::Tab),
            NamedKey::Backspace => Some(TermKey::Backspace),
            NamedKey::Escape => Some(TermKey::Escape),
            NamedKey::ArrowUp => Some(TermKey::Up),
            NamedKey::ArrowDown => Some(TermKey::Down),
            NamedKey::ArrowRight => Some(TermKey::Right),
            NamedKey::ArrowLeft => Some(TermKey::Left),
            NamedKey::Home => Some(TermKey::Home),
            NamedKey::End => Some(TermKey::End),
            NamedKey::PageUp => Some(TermKey::PageUp),
            NamedKey::PageDown => Some(TermKey::PageDown),
            NamedKey::Insert => Some(TermKey::Insert),
            NamedKey::Delete => Some(TermKey::Delete),
            NamedKey::Space => Some(TermKey::Char(' ')),
            NamedKey::F1 => Some(TermKey::F(1)),
            NamedKey::F2 => Some(TermKey::F(2)),
            NamedKey::F3 => Some(TermKey::F(3)),
            NamedKey::F4 => Some(TermKey::F(4)),
            NamedKey::F5 => Some(TermKey::F(5)),
            NamedKey::F6 => Some(TermKey::F(6)),
            NamedKey::F7 => Some(TermKey::F(7)),
            NamedKey::F8 => Some(TermKey::F(8)),
            NamedKey::F9 => Some(TermKey::F(9)),
            NamedKey::F10 => Some(TermKey::F(10)),
            NamedKey::F11 => Some(TermKey::F(11)),
            NamedKey::F12 => Some(TermKey::F(12)),
            _ => None,
        },
        Key::Character(s) => s.chars().next().map(TermKey::Char),
        _ => None,
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn set_clipboard_text(text: &str) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_owned());
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn set_clipboard_text(_text: &str) {}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn get_clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn get_clipboard_text() -> Option<String> {
    None
}
