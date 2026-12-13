#[cfg(target_os = "macos")]
mod macos_menu;
pub mod menu;

use std::collections::HashMap;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::io::Read;
use std::path::PathBuf;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use menu::MenuAction;
use phantom_config::themes::{builtin_themes, by_name};
use phantom_config::watcher::ConfigWatcher;
use phantom_config::{Config, CursorShape, SshProfile};
use phantom_gpu::{PaneRenderView, Renderer, UiRectInstance, UiTextRun};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use phantom_pty::{LocalPty, SpawnOptions};
use phantom_ssh::known_hosts::HostKeyPolicy;
use phantom_ssh::{SshAuthMethod, SshClient, SshShellEvent, SshWriteCmd};
use phantom_sync::{
    DeviceIdentity, Namespace, PeerTrust, SessionSummary, StateStore, SyncClientConn, SyncMessage,
    connect_quic, connect_ws, smart_connect,
};
use phantom_ui::UiState;
use phantom_ui::anim::Spring;
use phantom_ui::layout::{FocusDir, PaneId, SplitAxis};
use phantom_ui::mobile_bar::{MobileBar, MobileKey};
use phantom_ui::palette::PaletteAction;
use phantom_ui::switcher::{SwitcherEntry, SwitcherTarget};
use phantom_vt::protocols::{KeyEventKind, KeyMods, TermKey, encode_key_event};
use phantom_vt::{Selection, Terminal};
use tokio::sync::mpsc as tokio_mpsc;
use tracing::{info, warn};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
#[cfg(target_os = "macos")]
use winit::platform::macos::{OptionAsAlt, WindowAttributesExtMacOS, WindowExtMacOS};
use winit::window::{Fullscreen, Window, WindowId, WindowLevel};

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
const WINDOW_ICON_RGBA: &[u8] = include_bytes!("../../../assets/icons/window_icon_64.rgba");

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

#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    pub config_path: Option<PathBuf>,
    pub theme_override: Option<String>,
    pub connect_addr: Option<String>,
    pub attach_session: Option<u64>,
    pub ssh_profile: Option<String>,
    pub shell_override: Option<String>,
}

pub fn format_effective_config(
    config_path: Option<&std::path::Path>,
    theme_override: Option<&str>,
) -> String {
    let mut cfg = Config::load_or_default(config_path);
    if let Some(name) = theme_override
        && let Some(t) = phantom_config::themes::resolve_theme(name, None, true)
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
    Redraw,
}

enum PaneBackend {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    Local(Arc<LocalPty>),
    Remote {
        session_id: u64,
    },
    Ssh(tokio_mpsc::UnboundedSender<SshWriteCmd>),
    Disconnected,
}

#[derive(Clone, Debug)]
enum UndoEntry {
    #[cfg(target_os = "macos")]
    TerminalTitle {
        pane_id: PaneId,
        prev: String,
    },
    #[cfg(target_os = "macos")]
    TabTitle {
        tab_idx: usize,
        prev: String,
    },
    FontSize {
        prev: f32,
    },
}

struct PaneState {
    terminal: Terminal,
    backend: PaneBackend,
    last_cols: u16,
    last_rows: u16,
    readonly: bool,
}

pub struct PhantomApp {
    opts: LaunchOptions,
    config: Config,
    default_font_size: f32,
    ui: UiState,
    panes: HashMap<PaneId, PaneState>,
    remote_to_pane: HashMap<u64, PaneId>,
    remote_sessions: Vec<SessionSummary>,
    sync_conn: Option<SyncClientConn>,
    state_store: StateStore,
    identity: DeviceIdentity,
    runtime: tokio::runtime::Runtime,
    proxy: EventLoopProxy<AppEvent>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    _watcher: Option<ConfigWatcher>,
    modifiers: ModifiersState,
    mouse_pos: (f32, f32),
    selecting: bool,
    focused: bool,
    shader_enabled: bool,
    start_time: Instant,
    last_frame_time: Instant,
    next_blink_at: Instant,
    cursor_blink_on: bool,
    last_touch_y: Option<f32>,
    ime_preedit: String,
    ime_cursor: Option<(usize, usize)>,
    last_ime_area: Option<(i32, i32, u32, u32)>,
    secure_input: bool,
    float_on_top: bool,
    quick_terminal: bool,
    saved_normal_size: Option<(f64, f64)>,
    default_window_size: (f64, f64),
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    #[cfg(target_os = "macos")]
    mac_menu: Option<macos_menu::MacMenuState>,
}

impl PhantomApp {
    pub fn run_with_event_loop(
        event_loop: EventLoop<AppEvent>,
        opts: LaunchOptions,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let proxy = event_loop.create_proxy();
        let lock = GLOBAL_PROXY.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = lock.lock() {
            *g = Some(proxy.clone());
        }
        let mut app = Self::new(opts, proxy);
        event_loop.run_app(&mut app)?;
        Ok(())
    }

    pub fn new(opts: LaunchOptions, proxy: EventLoopProxy<AppEvent>) -> Self {
        let mut config = Config::load_or_default(opts.config_path.as_deref());
        if !config.ghostty_unknown_keys.is_empty() {
            warn!(
                "Ignoring unknown Ghostty config key(s): {}",
                config.ghostty_unknown_keys.join(", ")
            );
        }
        if let Some(name) = &opts.theme_override
            && let Some(t) = phantom_config::themes::resolve_theme(name, None, true)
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

        let ui = UiState::default();
        let default_font_size = config.font_size;
        let init_w = if config.window_width > 0 {
            (config.window_width as f64 * (config.font_size as f64 * 0.62)
                + (config.padding_x as f64) * 2.0)
                .max(360.0)
        } else {
            1180.0
        };
        let init_h = if config.window_height > 0 {
            (config.window_height as f64 * (config.font_size as f64 * 1.35)
                + (config.padding_y as f64) * 2.0)
                .max(240.0)
        } else {
            760.0
        };
        let mut app = Self {
            opts,
            config,
            default_font_size,
            ui,
            panes: HashMap::new(),
            remote_to_pane: HashMap::new(),
            remote_sessions: Vec::new(),
            sync_conn: None,
            state_store,
            identity,
            runtime,
            proxy,
            window: None,
            renderer: None,
            _watcher: watcher,
            modifiers: ModifiersState::empty(),
            mouse_pos: (0.0, 0.0),
            selecting: false,
            focused: true,
            shader_enabled: false,
            start_time: Instant::now(),
            last_frame_time: Instant::now(),
            next_blink_at: Instant::now() + Duration::from_millis(530),
            cursor_blink_on: true,
            last_touch_y: None,
            ime_preedit: String::new(),
            ime_cursor: None,
            last_ime_area: None,
            secure_input: false,
            float_on_top: false,
            quick_terminal: false,
            saved_normal_size: None,
            default_window_size: (init_w, init_h),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            #[cfg(target_os = "macos")]
            mac_menu: None,
        };

        let first_pane = app.ui.layout.active_pane();
        app.spawn_initial_pane(first_pane);

        if app.config.sync.enabled {
            app.connect_sync_daemon();
        }

        app
    }

    fn spawn_initial_pane(&mut self, pane_id: PaneId) {
        if let Some(ssh_name) = self.opts.ssh_profile.clone()
            && let Some(profile) = self
                .config
                .ssh_profiles
                .iter()
                .find(|p| p.name == ssh_name)
                .cloned()
        {
            self.spawn_ssh_pane(pane_id, profile);
            return;
        }
        self.spawn_local_pane(pane_id);
    }

    fn spawn_local_pane(&mut self, pane_id: PaneId) {
        let cols = 100;
        let rows = 30;
        let mut terminal = Terminal::with_scrollback(
            cols,
            rows,
            self.config.hot_scrollback_lines,
            self.config.scrollback_lines,
        );
        terminal.screen_mut().cursor.style = map_cursor_shape(self.config.cursor_style);

        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        let backend = {
            let cmd_spec = if self.panes.is_empty() {
                self.config
                    .initial_command
                    .as_deref()
                    .or(self.opts.shell_override.as_deref())
                    .or(self.config.shell.as_deref())
            } else {
                self.opts
                    .shell_override
                    .as_deref()
                    .or(self.config.shell.as_deref())
            };
            let parts = cmd_spec.map(parse_command_line).unwrap_or_default();
            let exe = parts.first().cloned();
            let args: Vec<String> = parts.into_iter().skip(1).collect();
            let wd = self.resolve_working_dir();
            let spawn_opts = SpawnOptions {
                working_directory: wd.as_deref(),
                term: self.config.term.as_deref(),
            };
            match LocalPty::spawn_with_options(
                exe.as_deref(),
                &args,
                cols,
                rows,
                &self.config.env,
                self.config.shell_integration,
                spawn_opts,
            ) {
                Ok((pty, mut reader)) => {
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
            }
        };

        #[cfg(any(target_os = "ios", target_os = "android"))]
        let backend = {
            terminal.feed(
                "\r\nPhantom Mobile — Tap Cmd/Switcher to attach to a paired phantomd host or SSH profile.\r\n".as_bytes(),
            );
            PaneBackend::Disconnected
        };

        self.panes.insert(
            pane_id,
            PaneState {
                terminal,
                backend,
                last_cols: cols,
                last_rows: rows,
                readonly: false,
            },
        );
    }

    fn spawn_ssh_pane(&mut self, pane_id: PaneId, profile: SshProfile) {
        let cols = 100;
        let rows = 30;
        let mut terminal = Terminal::new(cols, rows);
        terminal.screen_mut().cursor.style = map_cursor_shape(self.config.cursor_style);
        terminal.feed(
            format!(
                "Connecting via SSH to {}@{}:{}...\r\n",
                profile.user, profile.host, profile.port
            )
            .as_bytes(),
        );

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

        self.panes.insert(
            pane_id,
            PaneState {
                terminal,
                backend: PaneBackend::Ssh(tx_in),
                last_cols: cols,
                last_rows: rows,
                readonly: false,
            },
        );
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

    fn attach_remote_session(&mut self, pane_id: PaneId, session_id: u64) {
        let Some(conn) = &self.sync_conn else {
            return;
        };
        let (cols, rows) = self
            .panes
            .get(&pane_id)
            .map(|p| (p.last_cols, p.last_rows))
            .unwrap_or((100, 30));
        self.remote_to_pane.insert(session_id, pane_id);
        if let Some(p) = self.panes.get_mut(&pane_id) {
            p.backend = PaneBackend::Remote { session_id };
        }
        let _ = conn.send(SyncMessage::AttachSession {
            session_id,
            cols,
            rows,
        });
    }

    fn write_to_active_pane(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let pane_id = self.ui.layout.active_pane();
        let Some(pane) = self.panes.get_mut(&pane_id) else {
            return;
        };
        if pane.readonly {
            return;
        }
        if self.config.selection_clear_on_typing {
            pane.terminal.selection = None;
        }
        if self.config.scroll_to_bottom_on_keystroke {
            pane.terminal.viewport_scroll = 0;
            if let Some(sp) = self.ui.scroll_springs.get_mut(&pane_id) {
                sp.snap(0.0);
            }
        }
        Self::send_backend_bytes(&pane.backend, self.sync_conn.as_ref(), bytes);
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

    fn sync_pane_grid_sizes(&mut self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let (vp_w, vp_h) = renderer.viewport_size();
        let metrics = renderer.atlas.metrics();
        let scale = self
            .window
            .as_ref()
            .map(|w| w.scale_factor() as f32)
            .unwrap_or(1.0);
        let draw_list = self.ui.build_draw_list(
            vp_w as f32,
            vp_h as f32,
            scale,
            &self.config.theme,
            self.config.padding_x,
            self.config.padding_y,
        );

        for vp in draw_list.pane_viewports {
            let cols = ((vp.w / metrics.cell_w).floor() as u16).max(4);
            let rows = ((vp.h / metrics.cell_h).floor() as u16).max(2);
            if let Some(pane) = self.panes.get_mut(&vp.pane_id)
                && (pane.last_cols != cols || pane.last_rows != rows)
            {
                pane.last_cols = cols;
                pane.last_rows = rows;
                pane.terminal.resize(cols, rows);
                match &pane.backend {
                    #[cfg(not(any(target_os = "ios", target_os = "android")))]
                    PaneBackend::Local(pty) => {
                        let _ = pty.resize(cols, rows);
                    }
                    PaneBackend::Remote { session_id } => {
                        if let Some(conn) = &self.sync_conn {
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

    fn execute_action(&mut self, action: PaletteAction, event_loop: &ActiveEventLoop) {
        match action {
            PaletteAction::NewTab => {
                let new_id = self.ui.layout.new_tab("Shell");
                self.spawn_local_pane(new_id);
                self.sync_pane_grid_sizes();
            }
            PaletteAction::ClosePane => {
                let target = self.ui.layout.active_pane();
                self.close_pane(target, true, event_loop);
            }
            PaletteAction::SplitHorizontal => {
                let new_id = self.ui.layout.split_active(SplitAxis::Horizontal);
                self.spawn_local_pane(new_id);
                self.sync_pane_grid_sizes();
            }
            PaletteAction::SplitVertical => {
                let new_id = self.ui.layout.split_active(SplitAxis::Vertical);
                self.spawn_local_pane(new_id);
                self.sync_pane_grid_sizes();
            }
            PaletteAction::NextTheme => {
                let themes = builtin_themes();
                let pos = themes
                    .iter()
                    .position(|t| t.name == self.config.theme.name)
                    .unwrap_or(0);
                let next = themes[(pos + 1) % themes.len()].clone();
                self.config.theme = next.clone();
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
                self.config = Config::load_or_default(self.opts.config_path.as_deref());
                self.default_font_size = self.config.font_size;
                self.apply_config_to_ui_and_renderer();
            }
            PaletteAction::SearchScrollback => {
                self.ui.search_bar.open_bar();
            }
            PaletteAction::ClearScreen => {
                let pane_id = self.ui.layout.active_pane();
                if let Some(pane) = self.panes.get_mut(&pane_id) {
                    pane.terminal.feed(b"\x1b[3J\x1b[2J\x1b[H");
                    pane.terminal.viewport_scroll = 0;
                }
            }
            PaletteAction::SessionSwitcher => {
                let mut entries = Vec::new();
                for tab in &self.ui.layout.tabs {
                    let mut pane_ids = Vec::new();
                    tab.root.collect_panes(&mut pane_ids);
                    for pid in pane_ids {
                        let title = self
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
                if let Some(conn) = &self.sync_conn {
                    let _ = conn.send(SyncMessage::ListSessionsReq);
                }
                self.ui.switcher.open_with(entries);
            }
            PaletteAction::ToggleCustomShader => {
                self.shader_enabled = !self.shader_enabled;
                if let Some(r) = &mut self.renderer {
                    if let Some(path) = &self.config.custom_shader_path {
                        if self.shader_enabled {
                            if let Ok(src) = std::fs::read_to_string(path) {
                                r.set_custom_shader(Some(&src));
                            } else {
                                r.enable_default_post_shader(true);
                            }
                        } else {
                            r.set_custom_shader(None);
                        }
                    } else {
                        r.enable_default_post_shader(self.shader_enabled);
                    }
                }
            }
            PaletteAction::ToggleMobileBar => {
                self.ui.mobile_bar.visible = !self.ui.mobile_bar.visible;
                self.sync_pane_grid_sizes();
            }
            PaletteAction::ZoomIn => {
                self.config.font_size = (self.config.font_size + 1.0).min(48.0);
                self.apply_font_reconfigure();
            }
            PaletteAction::ZoomOut => {
                self.config.font_size = (self.config.font_size - 1.0).max(7.0);
                self.apply_font_reconfigure();
            }
            PaletteAction::ResetZoom => {
                self.config.font_size = self.default_font_size;
                self.apply_font_reconfigure();
            }
            PaletteAction::JumpPrevPrompt => {
                let pane_id = self.ui.layout.active_pane();
                if let Some(pane) = self.panes.get_mut(&pane_id) {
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
                let pane_id = self.ui.layout.active_pane();
                if let Some(pane) = self.panes.get_mut(&pane_id) {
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
        self.request_redraw();
    }

    fn apply_font_reconfigure(&mut self) {
        let scale = self
            .window
            .as_ref()
            .map(|w| w.scale_factor() as f32)
            .unwrap_or(1.0);
        if let Some(r) = &mut self.renderer {
            r.atlas
                .reconfigure(&self.config.font_family, self.config.font_size, scale);
        }
        self.sync_pane_grid_sizes();
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn active_ime_anchor(
        &self,
        pane_viewports: Option<&[phantom_ui::layout::PaneViewport]>,
    ) -> Option<(f32, f32, f32, f32)> {
        let r = self.renderer.as_ref()?;
        let (vw, vh) = r.viewport_size();
        let vw = vw as f32;
        let vh = vh as f32;
        let scale = self
            .window
            .as_ref()
            .map(|w| w.scale_factor() as f32)
            .unwrap_or(1.0);
        let tab_h = if self.ui.layout.tabs.len() > 1 || self.ui.mobile_bar.visible {
            32.0 * scale
        } else {
            0.0
        };
        let content_y = self.ui.safe_insets.top + tab_h + self.config.padding_y * scale;

        if self.ui.palette.open || self.ui.switcher.open {
            let pw = (540.0 * scale).min(vw * 0.9);
            let px = (vw - pw) * 0.5;
            let py = content_y + 28.0 * scale;
            return Some((
                px + 14.0 * scale,
                py + 10.0 * scale,
                180.0 * scale,
                22.0 * scale,
            ));
        }
        if self.ui.search_bar.open {
            let bw = (360.0 * scale).min(vw * 0.85);
            let bx = vw - self.ui.safe_insets.right - bw - 14.0 * scale;
            let by = content_y + 8.0 * scale;
            return Some((
                bx + 12.0 * scale,
                by + 10.0 * scale,
                180.0 * scale,
                22.0 * scale,
            ));
        }

        let metrics = r.atlas.metrics();
        let compute_owned;
        let vps = match pane_viewports {
            Some(existing) => existing,
            None => {
                let mobile_h = self.ui.mobile_bar.height_px(scale);
                let content_x = self.ui.safe_insets.left + self.config.padding_x * scale;
                let content_w = (vw
                    - self.ui.safe_insets.left
                    - self.ui.safe_insets.right
                    - 2.0 * self.config.padding_x * scale)
                    .max(1.0);
                let content_h = (vh
                    - self.ui.safe_insets.top
                    - self.ui.safe_insets.bottom
                    - tab_h
                    - mobile_h
                    - 2.0 * self.config.padding_y * scale)
                    .max(1.0);
                compute_owned = self
                    .ui
                    .layout
                    .compute_active_layout(content_x, content_y, content_w, content_h, 2.0 * scale)
                    .0;
                &compute_owned
            }
        };
        let vp = vps.iter().find(|v| v.focused)?;
        let pane = self.panes.get(&vp.pane_id)?;
        let cur = pane.terminal.screen().cursor;
        let x = vp.x + (cur.col as f32) * metrics.cell_w;
        let y = vp.y + (cur.row as f32) * metrics.cell_h - self.ui.scroll_offset_for(vp.pane_id);
        Some((x, y, metrics.cell_w, metrics.cell_h))
    }

    fn sync_ime_cursor_area(
        &mut self,
        pane_viewports: Option<&[phantom_ui::layout::PaneViewport]>,
    ) {
        let Some((x, y, w, h)) = self.active_ime_anchor(pane_viewports) else {
            return;
        };
        let Some(win) = &self.window else {
            return;
        };
        let area = (
            x.round().max(0.0) as i32,
            y.round().max(0.0) as i32,
            w.round().max(1.0) as u32,
            h.round().max(1.0) as u32,
        );
        if self.last_ime_area != Some(area) {
            self.last_ime_area = Some(area);
            win.set_ime_cursor_area(
                winit::dpi::PhysicalPosition::new(area.0, area.1),
                winit::dpi::PhysicalSize::new(area.2, area.3),
            );
        }
    }

    fn update_ime_cursor_area(&mut self) {
        self.sync_ime_cursor_area(None);
    }

    fn close_pane(&mut self, target: PaneId, kill_process: bool, event_loop: &ActiveEventLoop) {
        let Some(pane) = self.panes.remove(&target) else {
            return;
        };
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        if kill_process && let PaneBackend::Local(pty) = pane.backend {
            let _ = pty.kill();
        }
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let _ = (kill_process, pane);
        self.remote_to_pane.retain(|_, &mut pid| pid != target);

        if self.ui.layout.close_pane(target) {
            self.sync_pane_grid_sizes();
            let active = self.ui.layout.active_pane();
            if let (Some(win), Some(active_pane)) = (&self.window, self.panes.get(&active)) {
                win.set_title(&format!("Phantom — {}", active_pane.terminal.title));
            }
            self.sync_menu_checks();
            self.request_redraw();
        } else {
            self.shutdown_and_exit(event_loop);
        }
    }

    fn shutdown_and_exit(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        if self.secure_input {
            macos_menu::set_secure_input(false);
            self.secure_input = false;
        }
        for (_, pane) in self.panes.drain() {
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            if let PaneBackend::Local(pty) = pane.backend {
                let _ = pty.kill();
            }
            #[cfg(any(target_os = "ios", target_os = "android"))]
            let _ = pane;
        }
        self.remote_to_pane.clear();
        self.renderer = None;
        self.window = None;
        event_loop.exit();
    }

    fn sync_menu_checks(&self) {
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.mac_menu {
            let active = self.ui.layout.active_pane();
            let readonly = self.panes.get(&active).is_some_and(|p| p.readonly);
            menu.sync_checks(
                self.secure_input,
                readonly,
                self.ui.inspector_open,
                self.float_on_top,
                self.ui.layout.is_zoomed(),
            );
        }
    }

    fn refresh_inspector_lines(&mut self) {
        if !self.ui.inspector_open {
            return;
        }
        let active = self.ui.layout.active_pane();
        let mut lines = Vec::new();
        if let Some(pane) = self.panes.get(&active) {
            let s = pane.terminal.screen();
            let stats = pane.terminal.memory_stats();
            lines.push(format!(
                "Pane #{} | Grid {}x{} | Zoom: {}",
                active.0,
                pane.terminal.cols(),
                pane.terminal.rows(),
                self.ui.layout.is_zoomed()
            ));
            lines.push(format!(
                "Cursor ({}, {}) | Style {:?} | Readonly: {}",
                s.cursor.col, s.cursor.row, s.cursor.style, pane.readonly
            ));
            lines.push(format!(
                "Modes: alt={} bracketed_paste={} app_cursor={}",
                pane.terminal.using_alt,
                pane.terminal.modes.bracketed_paste,
                pane.terminal.modes.app_cursor_keys
            ));
            lines.push(format!(
                "Scrollback: hot={} cold={} ({} KiB, {:.1}x LZ4)",
                stats.hot_rows,
                stats.cold_rows,
                stats.total_resident_bytes / 1024,
                stats.compression_ratio
            ));
        }
        if let Some(r) = &self.renderer {
            let m = r.atlas.metrics();
            lines.push(format!(
                "GPU: cell {:.1}x{:.1}px | font {:.1}pt | atlas {}px",
                m.cell_w, m.cell_h, self.config.font_size, r.atlas.mask_packer.size
            ));
        }
        lines.push(format!(
            "Theme: {} | Sync: {} | SecureInput: {}",
            self.config.theme.name,
            if self.sync_conn.is_some() {
                "connected"
            } else {
                "offline"
            },
            self.secure_input
        ));
        self.ui.inspector_lines = lines;
    }

    fn paste_text_into_active(&mut self, txt: &str) {
        if txt.is_empty() {
            return;
        }
        if self.ui.palette.open {
            self.ui.palette.query.push_str(txt);
            self.ui.palette.selected = 0;
            self.request_redraw();
            return;
        }
        if self.ui.switcher.open {
            self.ui.switcher.query.push_str(txt);
            self.ui.switcher.selected = 0;
            self.request_redraw();
            return;
        }
        if self.ui.search_bar.open {
            self.ui.search_bar.query.push_str(txt);
            self.refresh_search_matches();
            self.request_redraw();
            return;
        }
        let bracketed = self
            .panes
            .get(&self.ui.layout.active_pane())
            .is_some_and(|p| p.terminal.modes.bracketed_paste);
        if bracketed {
            let mut payload = Vec::with_capacity(txt.len() + 12);
            payload.extend_from_slice(b"\x1b[200~");
            payload.extend_from_slice(txt.as_bytes());
            payload.extend_from_slice(b"\x1b[201~");
            self.write_to_active_pane(&payload);
        } else {
            self.write_to_active_pane(txt.as_bytes());
        }
    }

    fn select_all_active(&mut self) {
        let active = self.ui.layout.active_pane();
        if let Some(pane) = self.panes.get_mut(&active) {
            let rows = pane.terminal.rows() as usize;
            let cols = pane.terminal.cols();
            let base = pane.terminal.screen().viewport_base_abs_row();
            pane.terminal.selection = Some(Selection {
                start_abs_row: 0,
                start_col: 0,
                end_abs_row: base + rows.saturating_sub(1),
                end_col: cols.saturating_sub(1),
            });
            self.request_redraw();
        }
    }

    fn open_config_file(&self) {
        let path = Config::resolve_active_config_path(self.opts.config_path.as_deref());
        if !path.exists() {
            let _ = self.config.save_to_path(&path);
        }
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(&path).spawn();
        #[cfg(target_os = "linux")]
        let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
        #[cfg(target_os = "windows")]
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(&path)
            .spawn();
    }

    fn apply_undo(&mut self, is_redo: bool) {
        let entry = if is_redo {
            self.redo_stack.pop()
        } else {
            self.undo_stack.pop()
        };
        let Some(entry) = entry else {
            return;
        };
        let inverse = match entry {
            #[cfg(target_os = "macos")]
            UndoEntry::TerminalTitle { pane_id, prev } => {
                let mut cur_title = String::new();
                if let Some(pane) = self.panes.get_mut(&pane_id) {
                    cur_title = pane.terminal.title.clone();
                    pane.terminal.title = prev.clone();
                }
                if pane_id == self.ui.layout.active_pane()
                    && let Some(win) = &self.window
                {
                    win.set_title(&format!("Phantom — {prev}"));
                }
                UndoEntry::TerminalTitle {
                    pane_id,
                    prev: cur_title,
                }
            }
            #[cfg(target_os = "macos")]
            UndoEntry::TabTitle { tab_idx, prev } => {
                let mut cur_title = String::new();
                if let Some(tab) = self.ui.layout.tabs.get_mut(tab_idx) {
                    cur_title = tab.title.clone();
                    tab.title = prev;
                }
                UndoEntry::TabTitle {
                    tab_idx,
                    prev: cur_title,
                }
            }
            UndoEntry::FontSize { prev } => {
                let cur = self.config.font_size;
                self.config.font_size = prev;
                self.apply_font_reconfigure();
                UndoEntry::FontSize { prev: cur }
            }
        };
        if is_redo {
            self.undo_stack.push(inverse);
        } else {
            self.redo_stack.push(inverse);
        }
        self.request_redraw();
    }

    fn execute_menu_action(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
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
                self.execute_action(PaletteAction::ReloadConfig, event_loop)
            }
            MenuAction::ToggleSecureInput => {
                self.secure_input = !self.secure_input;
                #[cfg(target_os = "macos")]
                macos_menu::set_secure_input(self.secure_input);
                self.sync_menu_checks();
                self.request_redraw();
            }
            MenuAction::MakeDefaultTerminal => {
                #[cfg(target_os = "macos")]
                macos_menu::show_info_alert(
                    "Make Phantom the Default Terminal",
                    "Set Phantom.app as the handler for shell scripts / terminal URIs in Finder Get Info or System Settings.",
                );
            }
            MenuAction::Quit => self.shutdown_and_exit(event_loop),

            MenuAction::NewWindow => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
            }
            MenuAction::NewTab => self.execute_action(PaletteAction::NewTab, event_loop),
            MenuAction::SplitRight => {
                let new_id = self
                    .ui
                    .layout
                    .split_active_dir(SplitAxis::Horizontal, false);
                self.spawn_local_pane(new_id);
                self.sync_pane_grid_sizes();
            }
            MenuAction::SplitLeft => {
                let new_id = self.ui.layout.split_active_dir(SplitAxis::Horizontal, true);
                self.spawn_local_pane(new_id);
                self.sync_pane_grid_sizes();
            }
            MenuAction::SplitDown => {
                let new_id = self.ui.layout.split_active_dir(SplitAxis::Vertical, false);
                self.spawn_local_pane(new_id);
                self.sync_pane_grid_sizes();
            }
            MenuAction::SplitUp => {
                let new_id = self.ui.layout.split_active_dir(SplitAxis::Vertical, true);
                self.spawn_local_pane(new_id);
                self.sync_pane_grid_sizes();
            }
            MenuAction::Close => self.execute_action(PaletteAction::ClosePane, event_loop),
            MenuAction::CloseTab => {
                if let Some(removed) = self.ui.layout.close_active_tab() {
                    for pid in removed {
                        self.remote_to_pane.retain(|_, &mut p| p != pid);
                        if let Some(pane) = self.panes.remove(&pid) {
                            #[cfg(not(any(target_os = "ios", target_os = "android")))]
                            if let PaneBackend::Local(pty) = pane.backend {
                                let _ = pty.kill();
                            }
                            #[cfg(any(target_os = "ios", target_os = "android"))]
                            let _ = pane;
                        }
                    }
                    self.sync_pane_grid_sizes();
                } else {
                    self.shutdown_and_exit(event_loop);
                    return;
                }
            }
            MenuAction::CloseWindow | MenuAction::CloseAllWindows => {
                self.shutdown_and_exit(event_loop);
                return;
            }

            MenuAction::Undo => self.apply_undo(false),
            MenuAction::Redo => self.apply_undo(true),
            MenuAction::Copy => {
                self.copy_selection_from_active();
            }
            MenuAction::Paste | MenuAction::PasteSelection => {
                if let Some(txt) = get_clipboard_text() {
                    self.paste_text_into_active(&txt);
                }
            }
            MenuAction::SelectAll => self.select_all_active(),
            MenuAction::Find => self.ui.search_bar.open_bar(),
            MenuAction::FindNext => {
                if let Some(m) = self.ui.search_bar.step_next().cloned() {
                    let pid = self.ui.layout.active_pane();
                    if let Some(p) = self.panes.get_mut(&pid) {
                        let base = p.terminal.screen().viewport_base_abs_row();
                        p.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
                    }
                }
            }
            MenuAction::FindPrevious => {
                if let Some(m) = self.ui.search_bar.step_prev().cloned() {
                    let pid = self.ui.layout.active_pane();
                    if let Some(p) = self.panes.get_mut(&pid) {
                        let base = p.terminal.screen().viewport_base_abs_row();
                        p.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
                    }
                }
            }
            MenuAction::HideFindBar => self.ui.search_bar.close_bar(),
            MenuAction::UseSelectionForFind => {
                let pid = self.ui.layout.active_pane();
                if let Some(txt) = self
                    .panes
                    .get_mut(&pid)
                    .and_then(|p| p.terminal.selected_text())
                {
                    self.ui.search_bar.open_bar();
                    self.ui.search_bar.query = txt;
                    self.refresh_search_matches();
                }
            }
            MenuAction::JumpToSelection => {
                let pid = self.ui.layout.active_pane();
                if let Some(p) = self.panes.get_mut(&pid)
                    && let Some(sel) = p.terminal.selection
                {
                    let ((r0, _), _) = sel.normalized();
                    let base = p.terminal.screen().viewport_base_abs_row();
                    p.terminal.viewport_scroll = base.saturating_sub(r0);
                }
            }
            MenuAction::ClearScreen => self.execute_action(PaletteAction::ClearScreen, event_loop),

            MenuAction::CommandPalette => self.ui.palette.toggle(),
            MenuAction::SessionSwitcher => {
                self.execute_action(PaletteAction::SessionSwitcher, event_loop);
            }
            MenuAction::QuickTerminal => {
                self.quick_terminal = !self.quick_terminal;
                if let Some(win) = &self.window {
                    let scale = win.scale_factor();
                    if self.quick_terminal {
                        let sz = win.inner_size().to_logical::<f64>(scale);
                        self.saved_normal_size = Some((sz.width, sz.height));
                        let _ = win.request_inner_size(winit::dpi::LogicalSize::new(
                            sz.width.max(1180.0),
                            420.0,
                        ));
                        win.set_window_level(WindowLevel::AlwaysOnTop);
                    } else {
                        if let Some((w, h)) = self.saved_normal_size.take() {
                            let _ = win.request_inner_size(winit::dpi::LogicalSize::new(w, h));
                        }
                        if !self.float_on_top {
                            win.set_window_level(WindowLevel::Normal);
                        }
                    }
                }
            }
            MenuAction::IncreaseFontSize => {
                let prev = self.config.font_size;
                self.execute_action(PaletteAction::ZoomIn, event_loop);
                if (self.config.font_size - prev).abs() > f32::EPSILON {
                    self.undo_stack.push(UndoEntry::FontSize { prev });
                    self.redo_stack.clear();
                }
            }
            MenuAction::DecreaseFontSize => {
                let prev = self.config.font_size;
                self.execute_action(PaletteAction::ZoomOut, event_loop);
                if (self.config.font_size - prev).abs() > f32::EPSILON {
                    self.undo_stack.push(UndoEntry::FontSize { prev });
                    self.redo_stack.clear();
                }
            }
            MenuAction::ResetFontSize => {
                let prev = self.config.font_size;
                self.execute_action(PaletteAction::ResetZoom, event_loop);
                if (self.config.font_size - prev).abs() > f32::EPSILON {
                    self.undo_stack.push(UndoEntry::FontSize { prev });
                    self.redo_stack.clear();
                }
            }
            MenuAction::ChangeTerminalTitle => {
                let pid = self.ui.layout.active_pane();
                let current = self
                    .panes
                    .get(&pid)
                    .map(|p| p.terminal.title.clone())
                    .unwrap_or_default();
                #[cfg(target_os = "macos")]
                if let Some(next) = macos_menu::prompt_text_dialog(
                    "Change Terminal Title",
                    "Enter a new title for the active terminal:",
                    &current,
                ) {
                    if let Some(p) = self.panes.get_mut(&pid) {
                        self.undo_stack.push(UndoEntry::TerminalTitle {
                            pane_id: pid,
                            prev: p.terminal.title.clone(),
                        });
                        self.redo_stack.clear();
                        p.terminal.title = next.clone();
                    }
                    if let Some(win) = &self.window {
                        win.set_title(&format!("Phantom — {next}"));
                    }
                }
                #[cfg(not(target_os = "macos"))]
                let _ = current;
            }
            MenuAction::ChangeTabTitle => {
                let tab_idx = self.ui.layout.active_tab;
                let current = self.ui.layout.active_tab().title.clone();
                #[cfg(target_os = "macos")]
                if let Some(next) = macos_menu::prompt_text_dialog(
                    "Change Tab Title",
                    "Enter a new title for the active tab:",
                    &current,
                ) && let Some(tab) = self.ui.layout.tabs.get_mut(tab_idx)
                {
                    self.undo_stack.push(UndoEntry::TabTitle {
                        tab_idx,
                        prev: tab.title.clone(),
                    });
                    self.redo_stack.clear();
                    tab.title = next;
                }
                #[cfg(not(target_os = "macos"))]
                let _ = (tab_idx, current);
            }
            MenuAction::ToggleReadonly => {
                let pid = self.ui.layout.active_pane();
                if let Some(p) = self.panes.get_mut(&pid) {
                    p.readonly = !p.readonly;
                }
            }
            MenuAction::ToggleInspector => {
                self.ui.inspector_open = !self.ui.inspector_open;
                self.refresh_inspector_lines();
            }
            MenuAction::ToggleFullScreen => {
                if let Some(win) = &self.window {
                    if win.fullscreen().is_some() {
                        win.set_fullscreen(None);
                    } else {
                        win.set_fullscreen(Some(Fullscreen::Borderless(None)));
                    }
                }
            }

            MenuAction::ReturnToDefaultSize => {
                if let Some(win) = &self.window {
                    let _ = win.request_inner_size(winit::dpi::LogicalSize::new(
                        self.default_window_size.0,
                        self.default_window_size.1,
                    ));
                }
            }
            MenuAction::UseAsDefault => {
                if let Some(win) = &self.window {
                    let sz = win.inner_size().to_logical::<f64>(win.scale_factor());
                    self.default_window_size = (sz.width.max(320.0), sz.height.max(200.0));
                }
            }
            MenuAction::ToggleFloatOnTop => {
                self.float_on_top = !self.float_on_top;
                if let Some(win) = &self.window {
                    win.set_window_level(if self.float_on_top {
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
                self.ui.layout.prev_tab();
                self.sync_pane_grid_sizes();
            }
            MenuAction::NextTab => {
                self.ui.layout.next_tab();
                self.sync_pane_grid_sizes();
            }
            MenuAction::ZoomSplit => {
                self.ui.layout.toggle_zoom_split();
                self.sync_pane_grid_sizes();
            }
            MenuAction::EqualizeSplits => {
                self.ui.layout.equalize_splits();
                self.sync_pane_grid_sizes();
            }
            MenuAction::SelectPrevSplit => {
                self.ui.layout.focus_cycle_split(-1);
                self.sync_pane_grid_sizes();
            }
            MenuAction::SelectNextSplit => {
                self.ui.layout.focus_cycle_split(1);
                self.sync_pane_grid_sizes();
            }
            MenuAction::SelectSplitAbove
            | MenuAction::SelectSplitBelow
            | MenuAction::SelectSplitLeft
            | MenuAction::SelectSplitRight => {
                if let Some(r) = &self.renderer {
                    let (vw, vh) = r.viewport_size();
                    let dir = match action {
                        MenuAction::SelectSplitAbove => FocusDir::Up,
                        MenuAction::SelectSplitBelow => FocusDir::Down,
                        MenuAction::SelectSplitLeft => FocusDir::Left,
                        _ => FocusDir::Right,
                    };
                    self.ui.layout.focus_direction(dir, vw as f32, vh as f32);
                    self.sync_pane_grid_sizes();
                }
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
                self.ui.layout.resize_active_split(dir, 0.05);
                self.sync_pane_grid_sizes();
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
        let active = self.ui.layout.active_pane();
        if self.config.window_title.is_none()
            && let (Some(win), Some(active_pane)) = (&self.window, self.panes.get(&active))
        {
            win.set_title(&format!("Phantom — {}", active_pane.terminal.title));
        }
        self.refresh_inspector_lines();
        self.sync_menu_checks();
        self.request_redraw();
    }

    fn refresh_search_matches(&mut self) {
        let pane_id = self.ui.layout.active_pane();
        let Some(pane) = self.panes.get_mut(&pane_id) else {
            return;
        };
        let res = pane.terminal.search(
            &self.ui.search_bar.query,
            self.ui.search_bar.use_regex,
            self.ui.search_bar.case_insensitive,
            1000,
        );
        self.ui.search_bar.set_matches(res);
        if let Some(m) = self.ui.search_bar.current_match().cloned() {
            let base = pane.terminal.screen().viewport_base_abs_row();
            pane.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
            pane.terminal.selection = Some(Selection {
                start_abs_row: m.abs_row,
                start_col: m.start_col,
                end_abs_row: m.abs_row,
                end_col: m.end_col.saturating_sub(1),
            });
        }
    }

    fn handle_overlay_key(
        &mut self,
        event: &winit::event::KeyEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        if self.ui.palette.open {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.ui.palette.open = false;
                }
                Key::Named(NamedKey::ArrowUp) => self.ui.palette.move_selection(-1),
                Key::Named(NamedKey::ArrowDown) => self.ui.palette.move_selection(1),
                Key::Named(NamedKey::Enter) => {
                    if let Some(action) = self.ui.palette.accept() {
                        self.execute_action(action, event_loop);
                    }
                }
                Key::Named(NamedKey::Backspace) => {
                    self.ui.palette.query.pop();
                    self.ui.palette.selected = 0;
                }
                Key::Character(s) => {
                    self.ui.palette.query.push_str(s);
                    self.ui.palette.selected = 0;
                }
                _ => {}
            }
            self.request_redraw();
            return true;
        }

        if self.ui.switcher.open {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.ui.switcher.open = false;
                }
                Key::Named(NamedKey::ArrowUp) => self.ui.switcher.move_selection(-1),
                Key::Named(NamedKey::ArrowDown) => self.ui.switcher.move_selection(1),
                Key::Named(NamedKey::Enter) => {
                    if let Some(target) = self.ui.switcher.accept() {
                        match target {
                            SwitcherTarget::LocalPane(pid) => {
                                for (tidx, tab) in self.ui.layout.tabs.iter_mut().enumerate() {
                                    let mut ids = Vec::new();
                                    tab.root.collect_panes(&mut ids);
                                    if ids.contains(&pid) {
                                        tab.active_pane = pid;
                                        self.ui.layout.active_tab = tidx;
                                        break;
                                    }
                                }
                            }
                            SwitcherTarget::RemoteSession(sess) => {
                                let pid = self.ui.layout.new_tab(&sess.name);
                                self.spawn_local_pane(pid);
                                self.attach_remote_session(pid, sess.session_id);
                            }
                            SwitcherTarget::SshHost(prof) => {
                                let pid = self.ui.layout.new_tab(&prof.name);
                                self.spawn_ssh_pane(pid, prof);
                            }
                        }
                        self.sync_pane_grid_sizes();
                    }
                }
                Key::Named(NamedKey::Backspace) => {
                    self.ui.switcher.query.pop();
                    self.ui.switcher.selected = 0;
                }
                Key::Character(s) => {
                    self.ui.switcher.query.push_str(s);
                    self.ui.switcher.selected = 0;
                }
                _ => {}
            }
            self.request_redraw();
            return true;
        }

        if self.ui.search_bar.open {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.ui.search_bar.close_bar();
                }
                Key::Named(NamedKey::Enter) => {
                    let step = if self.modifiers.shift_key() {
                        self.ui.search_bar.step_prev().cloned()
                    } else {
                        self.ui.search_bar.step_next().cloned()
                    };
                    if let Some(m) = step {
                        let pid = self.ui.layout.active_pane();
                        if let Some(p) = self.panes.get_mut(&pid) {
                            let base = p.terminal.screen().viewport_base_abs_row();
                            p.terminal.viewport_scroll = base.saturating_sub(m.abs_row);
                        }
                    }
                }
                Key::Named(NamedKey::Backspace) => {
                    self.ui.search_bar.query.pop();
                    self.refresh_search_matches();
                }
                Key::Character(s) => {
                    self.ui.search_bar.query.push_str(s);
                    self.refresh_search_matches();
                }
                _ => {}
            }
            self.request_redraw();
            return true;
        }

        false
    }
}

impl ApplicationHandler<AppEvent> for PhantomApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let init_title = self.config.window_title.as_deref().unwrap_or("Phantom");
            #[allow(unused_mut)]
            let mut attrs = Window::default_attributes()
                .with_title(init_title)
                .with_decorations(!matches!(
                    self.config.window_decoration.as_str(),
                    "none" | "false"
                ))
                .with_maximized(self.config.maximize)
                .with_inner_size(winit::dpi::LogicalSize::new(
                    self.default_window_size.0,
                    self.default_window_size.1,
                ));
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
            if let Ok(win) = event_loop.create_window(attrs) {
                win.set_ime_allowed(true);
                if let (Some(px), Some(py)) =
                    (self.config.window_position_x, self.config.window_position_y)
                {
                    win.set_outer_position(winit::dpi::LogicalPosition::new(px, py));
                }
                if self.config.fullscreen {
                    win.set_fullscreen(Some(Fullscreen::Borderless(None)));
                }
                let win = Arc::new(win);
                self.window = Some(win.clone());
            }
        }
        #[cfg(target_os = "macos")]
        if self.mac_menu.is_none() {
            self.mac_menu = macos_menu::install_menu_bar();
            self.sync_menu_checks();
        }
        if self.renderer.is_none()
            && let Some(win) = self.window.clone()
        {
            let sz = win.inner_size();
            let scale = win.scale_factor() as f32;
            match Renderer::new(
                win.clone(),
                sz.width,
                sz.height,
                &self.config.font_family,
                self.config.font_size,
                scale,
            ) {
                Ok(mut r) => {
                    if self.shader_enabled {
                        r.enable_default_post_shader(true);
                    }
                    self.renderer = Some(r);
                    self.apply_config_to_ui_and_renderer();
                    if (self.config.window_width > 0 || self.config.window_height > 0)
                        && let Some(renderer) = &self.renderer
                    {
                        let m = renderer.atlas.metrics();
                        let s = win.scale_factor();
                        let target_w = if self.config.window_width > 0 {
                            (self.config.window_width as f64) * (m.cell_w as f64 / s)
                                + (self.config.padding_x as f64) * 2.0
                        } else {
                            self.default_window_size.0
                        };
                        let target_h = if self.config.window_height > 0 {
                            (self.config.window_height as f64) * (m.cell_h as f64 / s)
                                + (self.config.padding_y as f64) * 2.0
                        } else {
                            self.default_window_size.1
                        };
                        self.default_window_size = (target_w.max(320.0), target_h.max(200.0));
                        let _ = win.request_inner_size(winit::dpi::LogicalSize::new(
                            self.default_window_size.0,
                            self.default_window_size.1,
                        ));
                    }
                    self.sync_pane_grid_sizes();
                    win.request_redraw();
                }
                Err(e) => {
                    warn!("wgpu init failed: {e}");
                }
            }
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        // Release GPU surface on mobile background transition while keeping terminal & sync state alive.
        self.renderer = None;
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::PtyData { pane_id, bytes } => {
                let custom_title = self.config.window_title.is_some();
                let scroll_output = self.config.scroll_to_bottom_on_output;
                if let Some(pane) = self.panes.get_mut(&pane_id) {
                    pane.terminal.feed(&bytes);
                    let replies = std::mem::take(&mut pane.terminal.pending_replies);
                    for reply in replies {
                        Self::send_backend_bytes(&pane.backend, self.sync_conn.as_ref(), &reply);
                    }
                    if scroll_output {
                        pane.terminal.viewport_scroll = 0;
                    }
                    if !custom_title && let Some(win) = &self.window {
                        let active = self.ui.layout.active_pane();
                        if pane_id == active {
                            win.set_title(&format!("Phantom — {}", pane.terminal.title));
                        }
                    }
                    self.request_redraw();
                }
            }
            AppEvent::PtyExited { pane_id } => {
                if self.config.wait_after_command {
                    if let Some(pane) = self.panes.get_mut(&pane_id) {
                        pane.backend = PaneBackend::Disconnected;
                        pane.terminal
                            .feed(b"\r\n[Process exited -- close pane to dismiss]\r\n");
                        self.request_redraw();
                    }
                } else {
                    self.close_pane(pane_id, false, event_loop);
                }
            }
            AppEvent::ConfigReloaded(new_cfg) => {
                self.default_font_size = new_cfg.font_size;
                self.config = *new_cfg;
                self.apply_config_to_ui_and_renderer();
                self.request_redraw();
            }
            AppEvent::SyncConnected { conn } => {
                info!("Connected to phantomd sync daemon");
                self.sync_conn = Some(conn);
                if let Some(sid) = self.opts.attach_session {
                    let active = self.ui.layout.active_pane();
                    self.attach_remote_session(active, sid);
                }
                self.request_redraw();
            }
            AppEvent::SyncIncoming(msg) => match msg {
                SyncMessage::StateSync { entries } => {
                    let applied = self.state_store.merge(entries);
                    for entry in applied {
                        if entry.namespace == Namespace::Theme
                            && entry.key == "active"
                            && let Some(bytes) = entry.value
                            && let Ok(name) = String::from_utf8(bytes)
                            && let Some(theme) = by_name(&name)
                        {
                            self.config.theme = theme;
                        }
                    }
                    self.request_redraw();
                }
                SyncMessage::ListSessionsResp { sessions } => {
                    self.remote_sessions = sessions;
                    self.request_redraw();
                }
                SyncMessage::SessionSnapshot {
                    session_id,
                    lz4_vt_snapshot,
                } => {
                    if let Some(&pid) = self.remote_to_pane.get(&session_id)
                        && let Some(pane) = self.panes.get_mut(&pid)
                    {
                        let _ = pane.terminal.apply_snapshot(&lz4_vt_snapshot);
                        self.request_redraw();
                    }
                }
                SyncMessage::PtyOutput {
                    session_id, bytes, ..
                } => {
                    if let Some(&pid) = self.remote_to_pane.get(&session_id)
                        && let Some(pane) = self.panes.get_mut(&pid)
                    {
                        pane.terminal.feed(&bytes);
                        self.request_redraw();
                    }
                }
                SyncMessage::SessionClosed { session_id, .. } => {
                    if let Some(&pid) = self.remote_to_pane.get(&session_id)
                        && let Some(pane) = self.panes.get_mut(&pid)
                    {
                        pane.terminal.feed(b"\r\n[remote session exited]\r\n");
                        self.request_redraw();
                    }
                }
                _ => {}
            },
            AppEvent::SyncDisconnected(reason) => {
                warn!("Sync connection closed: {reason}");
                self.sync_conn = None;
            }
            AppEvent::MenuAction(action) => {
                self.execute_menu_action(action, event_loop);
            }
            AppEvent::Redraw => {
                self.request_redraw();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => self.shutdown_and_exit(event_loop),
            WindowEvent::Focused(f) => {
                self.focused = f;
                self.cursor_blink_on = true;
                if f {
                    self.update_ime_cursor_area();
                }
                self.request_redraw();
            }
            WindowEvent::Occluded(false) => {
                self.request_redraw();
            }
            WindowEvent::Resized(size) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(size.width, size.height);
                }
                self.sync_pane_grid_sizes();
                self.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.apply_font_reconfigure();
                self.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Enabled => {
                    self.ime_preedit.clear();
                    self.ime_cursor = None;
                }
                Ime::Preedit(text, cursor) => {
                    self.ime_preedit = text;
                    self.ime_cursor = cursor;
                    self.update_ime_cursor_area();
                    self.request_redraw();
                }
                Ime::Commit(text) => {
                    self.ime_preedit.clear();
                    self.ime_cursor = None;
                    if self.ui.palette.open {
                        self.ui.palette.query.push_str(&text);
                        self.ui.palette.selected = 0;
                    } else if self.ui.switcher.open {
                        self.ui.switcher.query.push_str(&text);
                        self.ui.switcher.selected = 0;
                    } else if self.ui.search_bar.open {
                        self.ui.search_bar.query.push_str(&text);
                        self.refresh_search_matches();
                    } else {
                        self.write_to_active_pane(text.as_bytes());
                    }
                    self.update_ime_cursor_area();
                    self.request_redraw();
                }
                Ime::Disabled => {
                    self.ime_preedit.clear();
                    self.ime_cursor = None;
                    self.request_redraw();
                }
            },
            WindowEvent::KeyboardInput { event, .. } => {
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

                if kind == KeyEventKind::Press {
                    if self.config.mouse_hide_while_typing
                        && let Some(win) = &self.window
                    {
                        win.set_cursor_visible(false);
                    }

                    if self.try_dispatch_config_keybind(&event, event_loop) {
                        return;
                    }

                    let cmd = if cfg!(target_os = "macos") {
                        self.modifiers.super_key()
                    } else {
                        self.modifiers.control_key() && self.modifiers.shift_key()
                    };

                    if cmd && !self.config.keybinds_cleared {
                        #[cfg(not(target_os = "macos"))]
                        if let Key::Character(c) = &event.logical_key {
                            let low = c.to_ascii_lowercase();
                            match low.as_str() {
                                "t" => {
                                    self.execute_action(PaletteAction::NewTab, event_loop);
                                    return;
                                }
                                "w" => {
                                    self.execute_action(PaletteAction::ClosePane, event_loop);
                                    return;
                                }
                                "d" => {
                                    let act = if self.modifiers.shift_key() {
                                        PaletteAction::SplitVertical
                                    } else {
                                        PaletteAction::SplitHorizontal
                                    };
                                    self.execute_action(act, event_loop);
                                    return;
                                }
                                "p" if self.modifiers.shift_key() => {
                                    self.ui.palette.toggle();
                                    self.request_redraw();
                                    return;
                                }
                                "f" => {
                                    self.ui.search_bar.open_bar();
                                    self.request_redraw();
                                    return;
                                }
                                "k" => {
                                    let act = if self.modifiers.shift_key() {
                                        PaletteAction::SessionSwitcher
                                    } else {
                                        PaletteAction::ClearScreen
                                    };
                                    self.execute_action(act, event_loop);
                                    return;
                                }
                                "," | "<" if self.modifiers.shift_key() => {
                                    self.execute_action(PaletteAction::ReloadConfig, event_loop);
                                    return;
                                }
                                "q" => {
                                    self.shutdown_and_exit(event_loop);
                                    return;
                                }
                                "c" => {
                                    self.copy_selection_from_active();
                                    return;
                                }
                                "v" => {
                                    if let Some(txt) = get_clipboard_text() {
                                        self.paste_text_into_active(&txt);
                                    }
                                    return;
                                }
                                "=" | "+" => {
                                    self.execute_action(PaletteAction::ZoomIn, event_loop);
                                    return;
                                }
                                "-" => {
                                    self.execute_action(PaletteAction::ZoomOut, event_loop);
                                    return;
                                }
                                "0" => {
                                    self.execute_action(PaletteAction::ResetZoom, event_loop);
                                    return;
                                }
                                _ => {}
                            }
                        }
                        if let Key::Character(c) = &event.logical_key {
                            match c.as_str() {
                                "+" => {
                                    self.execute_action(PaletteAction::ZoomIn, event_loop);
                                    return;
                                }
                                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" => {
                                    if let Ok(n) = c.parse::<usize>() {
                                        self.ui.layout.select_tab(n - 1);
                                        self.sync_pane_grid_sizes();
                                        self.sync_menu_checks();
                                        self.request_redraw();
                                        return;
                                    }
                                }
                                "9" => {
                                    let last = self.ui.layout.tabs.len().saturating_sub(1);
                                    self.ui.layout.select_tab(last);
                                    self.sync_pane_grid_sizes();
                                    self.sync_menu_checks();
                                    self.request_redraw();
                                    return;
                                }
                                _ => {}
                            }
                        } else if matches!(event.logical_key, Key::Named(NamedKey::ArrowUp))
                            && !self.modifiers.alt_key()
                            && !self.modifiers.control_key()
                        {
                            self.execute_action(PaletteAction::JumpPrevPrompt, event_loop);
                            return;
                        } else if matches!(event.logical_key, Key::Named(NamedKey::ArrowDown))
                            && !self.modifiers.alt_key()
                            && !self.modifiers.control_key()
                        {
                            self.execute_action(PaletteAction::JumpNextPrompt, event_loop);
                            return;
                        } else if matches!(event.logical_key, Key::Named(NamedKey::Enter))
                            && !self.modifiers.shift_key()
                        {
                            self.execute_menu_action(MenuAction::ToggleFullScreen, event_loop);
                            return;
                        }
                    }

                    if !self.ime_preedit.is_empty() && !cmd {
                        return;
                    }

                    if self.handle_overlay_key(&event, event_loop) {
                        return;
                    }
                }

                if !self.ime_preedit.is_empty() && kind != KeyEventKind::Release {
                    return;
                }

                if kind != KeyEventKind::Release
                    && let Key::Character(s) = &event.logical_key
                    && s.chars().count() > 1
                    && !self.modifiers.control_key()
                    && !self.modifiers.alt_key()
                    && !self.modifiers.super_key()
                    && !self.ui.mobile_bar.ctrl_armed
                    && !self.ui.mobile_bar.alt_armed
                {
                    let kitty_forces_csi_u = self
                        .panes
                        .get(&self.ui.layout.active_pane())
                        .is_some_and(|p| {
                            p.terminal.kitty_keyboard_flags().contains(
                                phantom_vt::protocols::KittyKeyboardFlags::REPORT_ALL_KEYS,
                            )
                        });
                    if !kitty_forces_csi_u {
                        self.write_to_active_pane(s.as_bytes());
                        return;
                    }
                }

                if let Some(term_key) = winit_to_term_key(&event.logical_key) {
                    let mut mods = winit_mods_to_term_mods(self.modifiers);
                    if self.ui.mobile_bar.ctrl_armed {
                        mods.insert(KeyMods::CTRL);
                        if kind == KeyEventKind::Press {
                            self.ui.mobile_bar.ctrl_armed = false;
                        }
                    }
                    if self.ui.mobile_bar.alt_armed {
                        mods.insert(KeyMods::ALT);
                        if kind == KeyEventKind::Press {
                            self.ui.mobile_bar.alt_armed = false;
                        }
                    }

                    let (kitty_flags, app_cursor) = self
                        .panes
                        .get(&self.ui.layout.active_pane())
                        .map(|p| {
                            (
                                p.terminal.kitty_keyboard_flags(),
                                p.terminal.modes.app_cursor_keys,
                            )
                        })
                        .unwrap_or_default();
                    if let Some(bytes) =
                        encode_key_event(term_key, mods, kind, kitty_flags, app_cursor)
                    {
                        self.write_to_active_pane(&bytes);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_pos = (position.x as f32, position.y as f32);
                if self.config.mouse_hide_while_typing
                    && let Some(win) = &self.window
                {
                    win.set_cursor_visible(true);
                }
                if !self.selecting && self.config.focus_follows_mouse {
                    let prev_pane = self.ui.layout.active_pane();
                    self.focus_pane_at(self.mouse_pos.0, self.mouse_pos.1);
                    if self.ui.layout.active_pane() != prev_pane {
                        self.request_redraw();
                    }
                }
                if self.selecting
                    && let Some((col, row, abs_row)) =
                        self.hit_test_cell(self.mouse_pos.0, self.mouse_pos.1)
                {
                    let pid = self.ui.layout.active_pane();
                    if let Some(pane) = self.panes.get_mut(&pid) {
                        let _ = row;
                        if let Some(sel) = &mut pane.terminal.selection {
                            sel.end_abs_row = abs_row;
                            sel.end_col = col;
                            self.request_redraw();
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if state == ElementState::Pressed {
                    let (mx, my) = self.mouse_pos;
                    // Check MobileBar tap if visible
                    if self.ui.mobile_bar.visible
                        && let Some(r) = &self.renderer
                    {
                        let (vw, vh) = r.viewport_size();
                        let scale = self
                            .window
                            .as_ref()
                            .map(|w| w.scale_factor() as f32)
                            .unwrap_or(1.0);
                        let dl = self.ui.build_draw_list(
                            vw as f32,
                            vh as f32,
                            scale,
                            &self.config.theme,
                            self.config.padding_x,
                            self.config.padding_y,
                        );
                        if let Some(k) =
                            self.ui
                                .mobile_bar
                                .hit_test(mx, my, vw as f32, dl.mobile_bar_y, scale)
                        {
                            match k {
                                MobileKey::CtrlToggle => {
                                    self.ui.mobile_bar.ctrl_armed = !self.ui.mobile_bar.ctrl_armed
                                }
                                MobileKey::AltToggle => {
                                    self.ui.mobile_bar.alt_armed = !self.ui.mobile_bar.alt_armed
                                }
                                MobileKey::Paste => {
                                    if let Some(txt) = get_clipboard_text() {
                                        self.write_to_active_pane(txt.as_bytes());
                                    }
                                }
                                other => {
                                    if let Some(bytes) = MobileBar::key_bytes(other) {
                                        self.write_to_active_pane(bytes);
                                    }
                                }
                            }
                            self.request_redraw();
                            return;
                        }
                    }

                    // Focus clicked pane & start text selection
                    self.focus_pane_at(mx, my);
                    if let Some((col, _, abs_row)) = self.hit_test_cell(mx, my) {
                        let pid = self.ui.layout.active_pane();
                        if let Some(pane) = self.panes.get_mut(&pid) {
                            pane.terminal.selection = Some(Selection {
                                start_abs_row: abs_row,
                                start_col: col,
                                end_abs_row: abs_row,
                                end_col: col,
                            });
                            self.selecting = true;
                            self.request_redraw();
                        }
                    }
                } else {
                    self.selecting = false;
                    if matches!(self.config.copy_on_select.as_str(), "true" | "clipboard") {
                        self.copy_selection_from_active();
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let mult = self.config.mouse_scroll_multiplier.clamp(0.1, 20.0);
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => (y * mult).round() as isize,
                    MouseScrollDelta::PixelDelta(pos) => {
                        ((pos.y as f32 / 14.0) * (mult / 3.0)).round() as isize
                    }
                };
                if lines != 0 {
                    let pid = self.ui.layout.active_pane();
                    if let Some(pane) = self.panes.get_mut(&pid) {
                        pane.terminal.scroll_viewport(lines);
                        let sp = self
                            .ui
                            .scroll_springs
                            .entry(pid)
                            .or_insert_with(|| Spring::new(0.0, 28.0));
                        if self.config.smooth_scroll {
                            sp.value += (lines as f32) * 8.0;
                            sp.set_target(0.0);
                        }
                        self.request_redraw();
                    }
                }
            }
            WindowEvent::Touch(touch) => match touch.phase {
                TouchPhase::Started => {
                    self.last_touch_y = Some(touch.location.y as f32);
                    if let Some(win) = &self.window {
                        win.set_ime_allowed(true);
                    }
                }
                TouchPhase::Moved => {
                    let cur_y = touch.location.y as f32;
                    if let Some(prev) = self.last_touch_y {
                        let dy = cur_y - prev;
                        let lines = (dy / 22.0) as isize;
                        if lines != 0 {
                            let pid = self.ui.layout.active_pane();
                            if let Some(pane) = self.panes.get_mut(&pid) {
                                pane.terminal.scroll_viewport(lines);
                                self.last_touch_y = Some(cur_y);
                                self.request_redraw();
                            }
                        }
                    }
                }
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    self.last_touch_y = None;
                }
            },
            WindowEvent::RedrawRequested => {
                self.refresh_inspector_lines();
                if let Ok(insets) = GLOBAL_MOBILE_INSETS.lock() {
                    self.ui.safe_insets = phantom_ui::SafeInsets {
                        top: insets.0,
                        bottom: insets.1,
                        left: insets.2,
                        right: insets.3,
                    };
                }
                let now = Instant::now();
                let dt = (now - self.last_frame_time).as_secs_f32();
                self.last_frame_time = now;
                let _anim = self.ui.step_animations(dt);

                let scale = self
                    .window
                    .as_ref()
                    .map(|w| w.scale_factor() as f32)
                    .unwrap_or(1.0);
                let Some((vw, vh)) = self.renderer.as_ref().map(|r| r.viewport_size()) else {
                    return;
                };
                let mut draw_list = self.ui.build_draw_list(
                    vw as f32,
                    vh as f32,
                    scale,
                    &self.config.theme,
                    self.config.padding_x,
                    self.config.padding_y,
                );
                let ime_anchor = self.active_ime_anchor(Some(&draw_list.pane_viewports));
                if self.focused {
                    self.sync_ime_cursor_area(Some(&draw_list.pane_viewports));
                }
                let Some(renderer) = &mut self.renderer else {
                    return;
                };
                if !self.ime_preedit.is_empty()
                    && let Some((ax, ay, _aw, ah)) = ime_anchor
                {
                    let is_overlay =
                        self.ui.palette.open || self.ui.switcher.open || self.ui.search_bar.open;
                    let px_size = if is_overlay {
                        13.0 * scale
                    } else {
                        (self.config.font_size * scale).max(8.0)
                    };
                    let pad_x = 4.0 * scale;
                    let mut text_w = 0.0f32;
                    for ch in self.ime_preedit.chars() {
                        text_w += renderer.atlas.measure_advance(ch, px_size);
                    }
                    let box_w = (text_w + pad_x * 2.0).max(20.0 * scale);
                    let box_h = ah.max(px_size * 1.35);
                    let box_y = if is_overlay { ay + 24.0 * scale } else { ay };
                    let box_x = ax.min(((vw as f32) - box_w - 4.0 * scale).max(0.0));
                    draw_list.rects.push(UiRectInstance {
                        rect: [box_x, box_y, box_w, box_h],
                        fill_rgba: self.config.theme.ui_surface.to_rgba_u32(250),
                        border_rgba: self.config.theme.ui_border.to_rgba_u32(255),
                        radius_px: 4.0 * scale,
                        border_width: 1.0,
                    });
                    draw_list.rects.push(UiRectInstance {
                        rect: [box_x, box_y + box_h - 2.0 * scale, box_w, 2.0 * scale],
                        fill_rgba: self.config.theme.accent.to_rgba_u32(255),
                        border_rgba: 0,
                        radius_px: 0.0,
                        border_width: 0.0,
                    });
                    draw_list.text_runs.push(UiTextRun {
                        x: box_x + pad_x,
                        y: box_y + (box_h - px_size) * 0.35,
                        text: self.ime_preedit.clone(),
                        px_size,
                        rgba: self.config.theme.foreground.to_rgba_u32(255),
                    });
                }

                let mut views: Vec<PaneRenderView<'_>> =
                    Vec::with_capacity(draw_list.pane_viewports.len());
                // Collect pane pointers safely via mutable disjoint map extraction or single active lookup.
                let mut pane_list: Vec<(PaneId, PaneState)> = self.panes.drain().collect();
                for (id, ps) in &mut pane_list {
                    if let Some(vp) = draw_list.pane_viewports.iter().find(|v| v.pane_id == *id) {
                        let scroll_px = self.ui.scroll_offset_for(vp.pane_id);
                        views.push(PaneRenderView {
                            x: vp.x,
                            y: vp.y,
                            w: vp.w,
                            h: vp.h,
                            terminal: &mut ps.terminal,
                            scroll_pixel_offset: scroll_px,
                        });
                    }
                }
                let time_secs = self.start_time.elapsed().as_secs_f32();
                renderer.render_frame(
                    &mut views,
                    &draw_list.rects,
                    &draw_list.text_runs,
                    &self.config.theme,
                    self.config.opacity,
                    time_secs,
                    !self.config.cursor_blink || self.cursor_blink_on || !self.focused,
                );
                drop(views);
                for (id, ps) in pane_list {
                    self.panes.insert(id, ps);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = (now - self.last_frame_time).as_secs_f32();
        if self.ui.step_animations(dt) {
            self.request_redraw();
            event_loop.set_control_flow(ControlFlow::Poll);
            return;
        }

        if self.config.cursor_blink && self.focused {
            if now >= self.next_blink_at {
                self.cursor_blink_on = !self.cursor_blink_on;
                self.next_blink_at = now + Duration::from_millis(530);
                self.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_blink_at));
        } else {
            // Strict 0.0% CPU sleep when quiescent.
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

impl PhantomApp {
    fn focus_pane_at(&mut self, x: f32, y: f32) {
        let Some(r) = &self.renderer else {
            return;
        };
        let (vw, vh) = r.viewport_size();
        let scale = self
            .window
            .as_ref()
            .map(|w| w.scale_factor() as f32)
            .unwrap_or(1.0);
        let dl = self.ui.build_draw_list(
            vw as f32,
            vh as f32,
            scale,
            &self.config.theme,
            self.config.padding_x,
            self.config.padding_y,
        );
        if let Some(vp) = dl
            .pane_viewports
            .iter()
            .find(|p| x >= p.x && x <= p.x + p.w && y >= p.y && y <= p.y + p.h)
        {
            self.ui.layout.active_tab_mut().active_pane = vp.pane_id;
        }
    }

    fn hit_test_cell(&self, x: f32, y: f32) -> Option<(u16, u16, usize)> {
        let r = self.renderer.as_ref()?;
        let (vw, vh) = r.viewport_size();
        let scale = self
            .window
            .as_ref()
            .map(|w| w.scale_factor() as f32)
            .unwrap_or(1.0);
        let metrics = r.atlas.metrics();
        let dl = self.ui.build_draw_list(
            vw as f32,
            vh as f32,
            scale,
            &self.config.theme,
            self.config.padding_x,
            self.config.padding_y,
        );
        let vp = dl.pane_viewports.iter().find(|p| p.focused)?;
        let col = (((x - vp.x).max(0.0) / metrics.cell_w).floor() as u16).min(
            self.panes
                .get(&vp.pane_id)?
                .terminal
                .cols()
                .saturating_sub(1),
        );
        let row = (((y - vp.y).max(0.0) / metrics.cell_h).floor() as u16).min(
            self.panes
                .get(&vp.pane_id)?
                .terminal
                .rows()
                .saturating_sub(1),
        );
        let pane = self.panes.get(&vp.pane_id)?;
        let base = pane
            .terminal
            .screen()
            .viewport_base_abs_row()
            .saturating_sub(pane.terminal.viewport_scroll);
        Some((col, row, base + row as usize))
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

    fn copy_selection_from_active(&mut self) {
        let trim = self.config.clipboard_trim_trailing_spaces;
        let clear = self.config.selection_clear_on_copy;
        let pid = self.ui.layout.active_pane();
        let Some(p) = self.panes.get_mut(&pid) else {
            return;
        };
        let Some(mut txt) = p.terminal.selected_text() else {
            return;
        };
        if trim {
            txt = txt
                .lines()
                .map(str::trim_end)
                .collect::<Vec<_>>()
                .join("\n");
        }
        if !txt.is_empty() {
            set_clipboard_text(&txt);
        }
        if clear {
            p.terminal.selection = None;
            self.request_redraw();
        }
    }

    fn apply_config_to_ui_and_renderer(&mut self) {
        self.ui.show_tab_bar = self.config.window_show_tab_bar.clone();
        self.ui.split_divider_color = self.config.split_divider_color;
        self.ui.unfocused_split_opacity = self.config.unfocused_split_opacity;
        self.ui.unfocused_split_fill = self.config.unfocused_split_fill;

        let cursor_style = map_cursor_shape(self.config.cursor_style);
        for pane in self.panes.values_mut() {
            pane.terminal.screen_mut().cursor.style = cursor_style;
        }

        #[cfg(target_os = "macos")]
        if let Some(win) = &self.window {
            win.set_has_shadow(self.config.macos_window_shadow);
            win.set_option_as_alt(parse_option_as_alt(&self.config.macos_option_as_alt));
        }

        if let Some(title) = &self.config.window_title
            && let Some(win) = &self.window
        {
            win.set_title(title);
        }

        let mut adjusted = false;
        if let Some(r) = &mut self.renderer {
            r.set_faint_opacity(self.config.faint_opacity);
            r.set_vsync(self.config.window_vsync);
            adjusted = r.atlas.set_cell_adjust(
                self.config.adjust_cell_width.px,
                self.config.adjust_cell_width.percent,
                self.config.adjust_cell_height.px,
                self.config.adjust_cell_height.percent,
                self.config.adjust_font_baseline.px,
                self.config.adjust_font_baseline.percent,
            );
            if let Some(path) = &self.config.custom_shader_path {
                if let Ok(src) = std::fs::read_to_string(path) {
                    r.set_custom_shader(Some(&src));
                    self.shader_enabled = true;
                }
            } else if !self.shader_enabled {
                r.set_custom_shader(None);
            }
        }
        self.apply_font_reconfigure();
        if adjusted {
            self.sync_pane_grid_sizes();
        }
        self.sync_menu_checks();
    }

    fn try_dispatch_config_keybind(
        &mut self,
        event: &winit::event::KeyEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        if self.config.keybind_rules.is_empty() {
            return false;
        }
        let Some(trigger) = format_ghostty_trigger(self.modifiers, &event.logical_key) else {
            return false;
        };
        let Some(rule) = self
            .config
            .keybind_rules
            .iter()
            .rev()
            .find(|r| r.trigger == trigger)
            .cloned()
        else {
            return false;
        };
        if matches!(rule.action.as_str(), "unbind" | "ignore") {
            return !rule.unconsumed;
        }
        let handled = self.execute_ghostty_action(&rule.action, event_loop);
        handled && !rule.unconsumed
    }

    fn execute_ghostty_action(&mut self, action: &str, event_loop: &ActiveEventLoop) -> bool {
        let (cmd, arg) = action
            .split_once(':')
            .map(|(c, a)| (c.trim(), a.trim()))
            .unwrap_or((action.trim(), ""));

        match cmd {
            "new_window" => self.execute_menu_action(MenuAction::NewWindow, event_loop),
            "new_tab" => self.execute_menu_action(MenuAction::NewTab, event_loop),
            "new_split" => match arg {
                "down" => self.execute_menu_action(MenuAction::SplitDown, event_loop),
                "left" => self.execute_menu_action(MenuAction::SplitLeft, event_loop),
                "up" => self.execute_menu_action(MenuAction::SplitUp, event_loop),
                _ => self.execute_menu_action(MenuAction::SplitRight, event_loop),
            },
            "close_surface" => self.execute_menu_action(MenuAction::Close, event_loop),
            "close_tab" => self.execute_menu_action(MenuAction::CloseTab, event_loop),
            "close_window" => self.execute_menu_action(MenuAction::CloseWindow, event_loop),
            "close_all_windows" => {
                self.execute_menu_action(MenuAction::CloseAllWindows, event_loop)
            }
            "toggle_split_zoom" => self.execute_menu_action(MenuAction::ZoomSplit, event_loop),
            "equalize_splits" => self.execute_menu_action(MenuAction::EqualizeSplits, event_loop),
            "goto_split" => match arg {
                "previous" => self.execute_menu_action(MenuAction::SelectPrevSplit, event_loop),
                "next" => self.execute_menu_action(MenuAction::SelectNextSplit, event_loop),
                "up" | "top" => self.execute_menu_action(MenuAction::SelectSplitAbove, event_loop),
                "down" | "bottom" => {
                    self.execute_menu_action(MenuAction::SelectSplitBelow, event_loop)
                }
                "left" => self.execute_menu_action(MenuAction::SelectSplitLeft, event_loop),
                "right" => self.execute_menu_action(MenuAction::SelectSplitRight, event_loop),
                _ => return false,
            },
            "resize_split" => {
                let dir_name = arg.split(',').next().unwrap_or("").trim();
                match dir_name {
                    "up" => self.execute_menu_action(MenuAction::ResizeSplitUp, event_loop),
                    "down" => self.execute_menu_action(MenuAction::ResizeSplitDown, event_loop),
                    "left" => self.execute_menu_action(MenuAction::ResizeSplitLeft, event_loop),
                    "right" => self.execute_menu_action(MenuAction::ResizeSplitRight, event_loop),
                    _ => return false,
                }
            }
            "previous_tab" => self.execute_menu_action(MenuAction::PreviousTab, event_loop),
            "next_tab" => self.execute_menu_action(MenuAction::NextTab, event_loop),
            "last_tab" => {
                let last = self.ui.layout.tabs.len().saturating_sub(1);
                self.ui.layout.select_tab(last);
                self.sync_pane_grid_sizes();
                self.sync_menu_checks();
                self.request_redraw();
            }
            "goto_tab" => {
                if let Ok(n) = arg.parse::<usize>()
                    && n > 0
                {
                    let idx = (n - 1).min(self.ui.layout.tabs.len().saturating_sub(1));
                    self.ui.layout.select_tab(idx);
                    self.sync_pane_grid_sizes();
                    self.sync_menu_checks();
                    self.request_redraw();
                }
            }
            "increase_font_size" => {
                self.execute_menu_action(MenuAction::IncreaseFontSize, event_loop)
            }
            "decrease_font_size" => {
                self.execute_menu_action(MenuAction::DecreaseFontSize, event_loop)
            }
            "reset_font_size" => self.execute_menu_action(MenuAction::ResetFontSize, event_loop),
            "copy_to_clipboard" => self.execute_menu_action(MenuAction::Copy, event_loop),
            "paste_from_clipboard" => self.execute_menu_action(MenuAction::Paste, event_loop),
            "paste_from_selection" => {
                self.execute_menu_action(MenuAction::PasteSelection, event_loop)
            }
            "select_all" => self.execute_menu_action(MenuAction::SelectAll, event_loop),
            "clear_screen" => self.execute_menu_action(MenuAction::ClearScreen, event_loop),
            "start_search" => self.execute_menu_action(MenuAction::Find, event_loop),
            "end_search" => self.execute_menu_action(MenuAction::HideFindBar, event_loop),
            "navigate_search" => match arg {
                "previous" => self.execute_menu_action(MenuAction::FindPrevious, event_loop),
                _ => self.execute_menu_action(MenuAction::FindNext, event_loop),
            },
            "search_selection" => {
                self.execute_menu_action(MenuAction::UseSelectionForFind, event_loop)
            }
            "scroll_to_selection" => {
                self.execute_menu_action(MenuAction::JumpToSelection, event_loop)
            }
            "scroll_to_top" => {
                let pid = self.ui.layout.active_pane();
                if let Some(p) = self.panes.get_mut(&pid) {
                    let max_scroll = p.terminal.screen().viewport_base_abs_row();
                    p.terminal.viewport_scroll = max_scroll;
                    self.request_redraw();
                }
            }
            "scroll_to_bottom" => {
                let pid = self.ui.layout.active_pane();
                if let Some(p) = self.panes.get_mut(&pid) {
                    p.terminal.viewport_scroll = 0;
                    self.request_redraw();
                }
            }
            "scroll_page_up" => {
                let pid = self.ui.layout.active_pane();
                if let Some(p) = self.panes.get_mut(&pid) {
                    let rows = p.terminal.rows().max(1) as isize;
                    p.terminal.scroll_viewport(rows);
                    self.request_redraw();
                }
            }
            "scroll_page_down" => {
                let pid = self.ui.layout.active_pane();
                if let Some(p) = self.panes.get_mut(&pid) {
                    let rows = p.terminal.rows().max(1) as isize;
                    p.terminal.scroll_viewport(-rows);
                    self.request_redraw();
                }
            }
            "jump_to_prompt" => {
                if arg.starts_with('-') {
                    self.execute_action(PaletteAction::JumpPrevPrompt, event_loop);
                } else {
                    self.execute_action(PaletteAction::JumpNextPrompt, event_loop);
                }
            }
            "toggle_command_palette" => {
                self.execute_menu_action(MenuAction::CommandPalette, event_loop)
            }
            "session_switcher" => self.execute_menu_action(MenuAction::SessionSwitcher, event_loop),
            "toggle_quick_terminal" => {
                self.execute_menu_action(MenuAction::QuickTerminal, event_loop)
            }
            "toggle_fullscreen" => {
                self.execute_menu_action(MenuAction::ToggleFullScreen, event_loop)
            }
            "toggle_window_float_on_top" => {
                self.execute_menu_action(MenuAction::ToggleFloatOnTop, event_loop)
            }
            "toggle_visibility" => {
                self.execute_menu_action(MenuAction::ToggleVisibility, event_loop)
            }
            "toggle_readonly" => self.execute_menu_action(MenuAction::ToggleReadonly, event_loop),
            "toggle_secure_input" => {
                self.execute_menu_action(MenuAction::ToggleSecureInput, event_loop)
            }
            "inspector" => self.execute_menu_action(MenuAction::ToggleInspector, event_loop),
            "open_config" => self.execute_menu_action(MenuAction::OpenConfig, event_loop),
            "reload_config" => self.execute_menu_action(MenuAction::ReloadConfig, event_loop),
            "reset_window_size" => {
                self.execute_menu_action(MenuAction::ReturnToDefaultSize, event_loop)
            }
            "undo" => self.execute_menu_action(MenuAction::Undo, event_loop),
            "redo" => self.execute_menu_action(MenuAction::Redo, event_loop),
            "quit" => self.execute_menu_action(MenuAction::Quit, event_loop),
            "text" => self.write_to_active_pane(arg.as_bytes()),
            "esc" => {
                let mut buf = vec![0x1b];
                buf.extend_from_slice(arg.as_bytes());
                self.write_to_active_pane(&buf);
            }
            "csi" => {
                let mut buf = b"\x1b[".to_vec();
                buf.extend_from_slice(arg.as_bytes());
                self.write_to_active_pane(&buf);
            }
            _ => return false,
        }
        true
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

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn parse_command_line(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

fn format_ghostty_trigger(mods: ModifiersState, key: &Key) -> Option<String> {
    let key_name = match key {
        Key::Named(n) => match n {
            NamedKey::Enter => "enter".into(),
            NamedKey::Tab => "tab".into(),
            NamedKey::Backspace => "backspace".into(),
            NamedKey::Escape => "escape".into(),
            NamedKey::Space => "space".into(),
            NamedKey::ArrowUp => "up".into(),
            NamedKey::ArrowDown => "down".into(),
            NamedKey::ArrowLeft => "left".into(),
            NamedKey::ArrowRight => "right".into(),
            NamedKey::Home => "home".into(),
            NamedKey::End => "end".into(),
            NamedKey::PageUp => "page_up".into(),
            NamedKey::PageDown => "page_down".into(),
            NamedKey::Delete => "delete".into(),
            NamedKey::F1 => "f1".into(),
            NamedKey::F2 => "f2".into(),
            NamedKey::F3 => "f3".into(),
            NamedKey::F4 => "f4".into(),
            NamedKey::F5 => "f5".into(),
            NamedKey::F6 => "f6".into(),
            NamedKey::F7 => "f7".into(),
            NamedKey::F8 => "f8".into(),
            NamedKey::F9 => "f9".into(),
            NamedKey::F10 => "f10".into(),
            NamedKey::F11 => "f11".into(),
            NamedKey::F12 => "f12".into(),
            _ => return None,
        },
        Key::Character(s) => s.to_ascii_lowercase(),
        _ => return None,
    };
    let mut out = String::new();
    if mods.control_key() {
        out.push_str("ctrl+");
    }
    if mods.alt_key() {
        out.push_str("alt+");
    }
    if mods.shift_key() {
        out.push_str("shift+");
    }
    if mods.super_key() {
        out.push_str("super+");
    }
    out.push_str(&key_name);
    Some(out)
}

fn map_cursor_shape(shape: CursorShape) -> phantom_vt::CursorStyle {
    match shape {
        CursorShape::Block => phantom_vt::CursorStyle::Block,
        CursorShape::Underline => phantom_vt::CursorStyle::Underline,
        CursorShape::Bar => phantom_vt::CursorStyle::Bar,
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
fn set_clipboard_text(text: &str) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_owned());
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn set_clipboard_text(_text: &str) {}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn get_clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn get_clipboard_text() -> Option<String> {
    None
}
