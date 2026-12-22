use std::ffi::{CString, c_void};
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, sel};
use objc2_app_kit::{
    NSAlert, NSAlternateKeyMask, NSApplication, NSColor, NSCommandKeyMask, NSControlKeyMask,
    NSControlStateValueOff, NSControlStateValueOn, NSEventModifierFlags, NSMenu, NSMenuItem,
    NSScreen, NSShiftKeyMask, NSTextField, NSTitlebarSeparatorStyle, NSToolbar, NSView,
    NSWindowButton, NSWindowCollectionBehavior, NSWindowStyleMask, NSWindowToolbarStyle,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::keybinds::KeybindState;
use crate::menu::MenuAction;
use crate::{AppEvent, dispatch_menu_action};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
        num_types: u32,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        hot_key_code: u32,
        hot_key_modifiers: u32,
        hot_key_id: EventHotKeyID,
        target: *mut c_void,
        options: u32,
        out_ref: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(hot_key_ref: *mut c_void) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        desired_type: u32,
        out_actual_type: *mut u32,
        buffer_size: usize,
        out_actual_size: *mut usize,
        data: *mut c_void,
    ) -> i32;
}

unsafe extern "C" {
    fn NSBeep();
    fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    fn CGEventSourceFlagsState(state_id: i32) -> u64;
}

const K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION: i32 = 0;
const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM: i32 = 1;
const K_VK_COMMAND: u16 = 0x37;
const K_VK_RIGHT_COMMAND: u16 = 0x36;
const NX_DEVICE_CMD_MASK: u64 = 0x0000_0008 | 0x0000_0010;

/// Returns true if a real Command modifier key is active in macOS HID or combined
/// session state (physical L/R Cmd, remapped modifier keys via device L/R masks,
/// or automation that actually presses kVK_Command). Returns false for stale
/// `kCGEventFlagMaskCommand` (`0x100000`) flags left latched by `CGEventPost`.
pub fn is_command_key_active() -> bool {
    unsafe {
        CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, K_VK_COMMAND)
            || CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, K_VK_RIGHT_COMMAND)
            || CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, K_VK_COMMAND)
            || CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, K_VK_RIGHT_COMMAND)
            || (CGEventSourceFlagsState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM) & NX_DEVICE_CMD_MASK) != 0
            || (CGEventSourceFlagsState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION) & NX_DEVICE_CMD_MASK) != 0
    }
}

const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const PHANTOM_HK_SIG: u32 = u32::from_be_bytes(*b"PHNT");

const CARBON_CMD_KEY: u32 = 1 << 8;
const CARBON_SHIFT_KEY: u32 = 1 << 9;
const CARBON_OPTION_KEY: u32 = 1 << 11;
const CARBON_CONTROL_KEY: u32 = 1 << 12;

type HotkeyEntry = (u32, String, EventLoopProxy<AppEvent>);

static HOTKEY_ACTIONS: std::sync::OnceLock<Mutex<Vec<HotkeyEntry>>> = std::sync::OnceLock::new();
static HOTKEY_HANDLER_INSTALLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

unsafe extern "C" fn carbon_hotkey_callback(
    _next: *mut c_void,
    event: *mut c_void,
    _user_data: *mut c_void,
) -> i32 {
    let mut hk_id = EventHotKeyID { signature: 0, id: 0 };
    let status = unsafe {
        GetEventParameter(
            event,
            K_EVENT_PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOT_KEY_ID,
            std::ptr::null_mut(),
            std::mem::size_of::<EventHotKeyID>(),
            std::ptr::null_mut(),
            (&mut hk_id as *mut EventHotKeyID).cast(),
        )
    };
    if status == 0
        && hk_id.signature == PHANTOM_HK_SIG
        && let Some(lock) = HOTKEY_ACTIONS.get()
        && let Ok(guard) = lock.lock()
        && let Some((_, action, proxy)) = guard.iter().find(|(id, _, _)| *id == hk_id.id)
    {
        let _ = proxy.send_event(AppEvent::GlobalHotkey(action.clone()));
    }
    0
}

/// Manages system-wide Carbon global hotkeys (`keybind = global:...`) on macOS
/// without requiring Accessibility permissions.
pub struct GlobalHotkeyManager {
    registered: Vec<*mut c_void>,
}

unsafe impl Send for GlobalHotkeyManager {}

impl Default for GlobalHotkeyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalHotkeyManager {
    pub fn new() -> Self {
        Self {
            registered: Vec::new(),
        }
    }

    pub fn sync_bindings(
        &mut self,
        bindings: &[(String, String)],
        proxy: &EventLoopProxy<AppEvent>,
    ) {
        self.clear();
        if bindings.is_empty() {
            return;
        }
        unsafe {
            if !HOTKEY_HANDLER_INSTALLED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let spec = EventTypeSpec {
                    event_class: K_EVENT_CLASS_KEYBOARD,
                    event_kind: K_EVENT_HOT_KEY_PRESSED,
                };
                let mut handler_ref: *mut c_void = std::ptr::null_mut();
                let _ = InstallEventHandler(
                    GetApplicationEventTarget(),
                    carbon_hotkey_callback,
                    1,
                    &spec,
                    std::ptr::null_mut(),
                    &mut handler_ref,
                );
            }
            let lock = HOTKEY_ACTIONS.get_or_init(|| Mutex::new(Vec::new()));
            let mut map = lock.lock().unwrap_or_else(|e| e.into_inner());
            map.clear();
            let mut next_id = 1u32;
            for (trigger, action) in bindings {
                let Some((vk, mods)) = parse_carbon_hotkey(trigger) else {
                    continue;
                };
                let mut hk_ref: *mut c_void = std::ptr::null_mut();
                let hk_id = EventHotKeyID {
                    signature: PHANTOM_HK_SIG,
                    id: next_id,
                };
                let st = RegisterEventHotKey(
                    vk,
                    mods,
                    hk_id,
                    GetApplicationEventTarget(),
                    0,
                    &mut hk_ref,
                );
                if st == 0 && !hk_ref.is_null() {
                    self.registered.push(hk_ref);
                    map.push((next_id, action.clone(), proxy.clone()));
                    next_id += 1;
                }
            }
        }
    }

    pub fn clear(&mut self) {
        for hk_ref in self.registered.drain(..) {
            unsafe {
                let _ = UnregisterEventHotKey(hk_ref);
            }
        }
        if let Some(lock) = HOTKEY_ACTIONS.get()
            && let Ok(mut map) = lock.lock()
        {
            map.clear();
        }
    }
}

impl Drop for GlobalHotkeyManager {
    fn drop(&mut self) {
        self.clear();
    }
}

fn parse_carbon_hotkey(normalized_trigger: &str) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    let mut rest = normalized_trigger.trim_start_matches("physical:");
    let key = loop {
        if rest == "+" {
            break "+";
        }
        if let Some(idx) = rest.find('+') {
            let head = &rest[..idx];
            if head.is_empty() {
                break "+";
            }
            match head {
                "super" | "cmd" | "command" => mods |= CARBON_CMD_KEY,
                "shift" => mods |= CARBON_SHIFT_KEY,
                "alt" | "opt" | "option" => mods |= CARBON_OPTION_KEY,
                "ctrl" | "control" => mods |= CARBON_CONTROL_KEY,
                _ => return None,
            }
            rest = &rest[idx + 1..];
        } else {
            break rest;
        }
    };
    let vk: u32 = match key {
        "a" => 0x00,
        "s" => 0x01,
        "d" => 0x02,
        "f" => 0x03,
        "h" => 0x04,
        "g" => 0x05,
        "z" => 0x06,
        "x" => 0x07,
        "c" => 0x08,
        "v" => 0x09,
        "b" => 0x0B,
        "q" => 0x0C,
        "w" => 0x0D,
        "e" => 0x0E,
        "r" => 0x0F,
        "y" => 0x10,
        "t" => 0x11,
        "1" => 0x12,
        "2" => 0x13,
        "3" => 0x14,
        "4" => 0x15,
        "6" => 0x16,
        "5" => 0x17,
        "=" => 0x18,
        "9" => 0x19,
        "7" => 0x1A,
        "-" => 0x1B,
        "8" => 0x1C,
        "0" => 0x1D,
        "]" => 0x1E,
        "o" => 0x1F,
        "u" => 0x20,
        "[" => 0x21,
        "i" => 0x22,
        "p" => 0x23,
        "enter" => 0x24,
        "l" => 0x25,
        "j" => 0x26,
        "'" => 0x27,
        "k" => 0x28,
        ";" => 0x29,
        "\\" => 0x2A,
        "," => 0x2B,
        "/" => 0x2C,
        "n" => 0x2D,
        "m" => 0x2E,
        "." => 0x2F,
        "tab" => 0x30,
        "space" => 0x31,
        "grave_accent" | "`" => 0x32,
        "backspace" => 0x33,
        "escape" => 0x35,
        "f1" => 0x7A,
        "f2" => 0x78,
        "f3" => 0x63,
        "f4" => 0x76,
        "f5" => 0x60,
        "f6" => 0x61,
        "f7" => 0x62,
        "f8" => 0x64,
        "f9" => 0x65,
        "f10" => 0x6D,
        "f11" => 0x67,
        "f12" => 0x6F,
        "left" => 0x7B,
        "right" => 0x7C,
        "down" => 0x7D,
        "up" => 0x7E,
        _ => return None,
    };
    Some((vk, mods))
}

fn ns_window_from_winit(window: &winit::window::Window) -> Option<Retained<objc2_app_kit::NSWindow>> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view_ptr = appkit.ns_view.as_ptr() as *mut NSView;
    if view_ptr.is_null() {
        return None;
    }
    unsafe { (*view_ptr).window() }
}

/// Configures behind-window transparency and blur radius via lazy `dlsym`
/// `CGSSetWindowBackgroundBlurRadius`. Does NOT add an `NSVisualEffectView`
/// subview because winit's `contentView` hosts the `CAMetalLayer` directly.
pub fn set_window_background_blur(
    window: &winit::window::Window,
    blur_style: &str,
    opacity: f32,
) {
    let Some(ns_window) = ns_window_from_winit(window) else {
        return;
    };
    let style = blur_style.trim().to_ascii_lowercase();
    let radius = if opacity >= 1.0 || matches!(style.as_str(), "" | "false" | "0") {
        0
    } else if style == "true" {
        20
    } else if style == "macos-glass-regular" {
        30
    } else if style == "macos-glass-clear" {
        12
    } else {
        style.parse::<i32>().unwrap_or(0).clamp(0, 255)
    };
    unsafe {
        let transparent = opacity < 1.0;
        ns_window.setOpaque(!transparent);
        if transparent {
            ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
        }

        // Optional private blur radius via dlsym (never hard-linked).
        if let Ok(sym) = CString::new("CGSSetWindowBackgroundBlurRadius")
            && let Ok(conn_sym) = CString::new("CGSMainConnectionID")
        {
            let set_fn_ptr = dlsym(RTLD_DEFAULT, sym.as_ptr());
            let conn_fn_ptr = dlsym(RTLD_DEFAULT, conn_sym.as_ptr());
            if !set_fn_ptr.is_null() && !conn_fn_ptr.is_null() {
                let main_conn: unsafe extern "C" fn() -> u32 = std::mem::transmute(conn_fn_ptr);
                let set_blur: unsafe extern "C" fn(u32, isize, i32) -> i32 =
                    std::mem::transmute(set_fn_ptr);
                let win_num = ns_window.windowNumber();
                let _ = set_blur(main_conn(), win_num, radius);
            }
        }
    }
}

/// Applies Ghostty v1.4.0 `macos-titlebar-style`, `macos-window-shadow`, and
/// `macos-window-buttons` onto the native `NSWindow`.
pub fn configure_window_style(
    window: &winit::window::Window,
    titlebar_style: &str,
    show_shadow: bool,
    buttons_mode: &str,
) {
    let Some(ns_window) = ns_window_from_winit(window) else {
        return;
    };
    unsafe {
        ns_window.setHasShadow(show_shadow);
        let style = titlebar_style.trim().to_ascii_lowercase();
        let mut mask = ns_window.styleMask();
        match style.as_str() {
            "hidden" => {
                mask |= NSWindowStyleMask::FullSizeContentView;
                ns_window.setStyleMask(mask);
                ns_window.setTitlebarAppearsTransparent(true);
            }
            "transparent" | "tabs" => {
                // Keep Metal viewport strictly below native titlebar & traffic lights.
                mask.remove(NSWindowStyleMask::FullSizeContentView);
                ns_window.setStyleMask(mask);
                ns_window.setTitlebarAppearsTransparent(true);
                ns_window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
                ns_window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
            }
            _ => {
                mask.remove(NSWindowStyleMask::FullSizeContentView);
                ns_window.setStyleMask(mask);
                ns_window.setTitlebarAppearsTransparent(false);
            }
        }
        let hide_buttons = matches!(
            buttons_mode.trim().to_ascii_lowercase().as_str(),
            "hidden"
        ) || style == "hidden";
        for btn in [
            NSWindowButton::NSWindowCloseButton,
            NSWindowButton::NSWindowMiniaturizeButton,
            NSWindowButton::NSWindowZoomButton,
        ] {
            if let Some(b) = ns_window.standardWindowButton(btn) {
                b.setHidden(hide_buttons);
            }
        }
    }
}

/// Configures a Quick Terminal `NSWindow` using Ghostty v1.4.0 `QuickTerminalPosition`
/// and `QuickTerminalSize` geometry against `NSScreen::mainScreen().visibleFrame()`.
pub fn configure_quick_terminal_window(
    window: &winit::window::Window,
    position: &str,
    size_spec: &str,
    space_behavior: &str,
) {
    let Some(ns_window) = ns_window_from_winit(window) else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    unsafe {
        // NSFloatingWindowLevel == 3
        ns_window.setLevel(3);
        let beh = if space_behavior.eq_ignore_ascii_case("move") {
            NSWindowCollectionBehavior::MoveToActiveSpace
                | NSWindowCollectionBehavior::FullScreenAuxiliary
        } else {
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
        };
        ns_window.setCollectionBehavior(beh);

        if let Some(screen) = NSScreen::mainScreen(mtm) {
            let vf = screen.visibleFrame();
            let (primary, secondary) = parse_quick_size_spec(size_spec);
            let pos = position.trim().to_ascii_lowercase();
            let resolve = |opt: Option<(f64, bool)>, parent: f64, fallback: f64| -> f64 {
                match opt {
                    Some((v, true)) => (parent * v / 100.0).clamp(160.0, parent),
                    Some((v, false)) => v.clamp(160.0, parent),
                    None => fallback,
                }
            };
            let (w, h, x, y) = match pos.as_str() {
                "left" => {
                    let w = resolve(primary, vf.size.width, 400.0);
                    let h = resolve(secondary, vf.size.height, vf.size.height);
                    (w, h, vf.origin.x, vf.origin.y + (vf.size.height - h) * 0.5)
                }
                "right" => {
                    let w = resolve(primary, vf.size.width, 400.0);
                    let h = resolve(secondary, vf.size.height, vf.size.height);
                    (
                        w,
                        h,
                        vf.origin.x + vf.size.width - w,
                        vf.origin.y + (vf.size.height - h) * 0.5,
                    )
                }
                "bottom" => {
                    let w = resolve(secondary, vf.size.width, vf.size.width);
                    let h = resolve(primary, vf.size.height, 400.0);
                    (w, h, vf.origin.x + (vf.size.width - w) * 0.5, vf.origin.y)
                }
                "center" => {
                    let (def_w, def_h) = if vf.size.width >= vf.size.height {
                        (800.0, 400.0)
                    } else {
                        (400.0, 800.0)
                    };
                    let w = resolve(primary, vf.size.width, def_w);
                    let h = resolve(secondary, vf.size.height, def_h);
                    (
                        w,
                        h,
                        vf.origin.x + (vf.size.width - w) * 0.5,
                        vf.origin.y + (vf.size.height - h) * 0.5,
                    )
                }
                _ => {
                    // "top" default
                    let w = resolve(secondary, vf.size.width, vf.size.width);
                    let h = resolve(primary, vf.size.height, 400.0);
                    (
                        w,
                        h,
                        vf.origin.x + (vf.size.width - w) * 0.5,
                        vf.origin.y + vf.size.height - h,
                    )
                }
            };
            ns_window.setFrame_display(
                NSRect::new(NSPoint::new(x.round(), y.round()), NSSize::new(w.round(), h.round())),
                true,
            );
        }
    }
}

type QuickDim = Option<(f64, bool)>;

fn parse_quick_size_spec(spec: &str) -> (QuickDim, QuickDim) {
    let parse_one = |s: &str| -> Option<(f64, bool)> {
        let t = s.trim();
        if let Some(p) = t.strip_suffix('%') {
            p.trim().parse::<f64>().ok().map(|v| (v, true))
        } else if let Some(px) = t.strip_suffix("px") {
            px.trim().parse::<f64>().ok().map(|v| (v, false))
        } else {
            None
        }
    };
    let mut parts = spec.split(',').filter(|s| !s.trim().is_empty());
    (parts.next().and_then(parse_one), parts.next().and_then(parse_one))
}

/// Shows a native macOS `NSAlert` confirmation dialog for clipboard read/write/paste protection.
pub fn confirm_clipboard_dialog(title: &str, message: &str, preview: &str) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    unsafe {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        let info = if preview.is_empty() {
            message.to_owned()
        } else {
            let trimmed: String = preview.chars().take(240).collect();
            format!("{message}\n\n{trimmed}")
        };
        alert.setInformativeText(&NSString::from_str(&info));
        alert.addButtonWithTitle(&NSString::from_str("Allow"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        // NSAlertFirstButtonReturn == 1000
        alert.runModal() == 1000
    }
}

pub fn beep() {
    unsafe {
        NSBeep();
    }
}

pub fn set_window_titlebar_bg(
    window: &winit::window::Window,
    rgb: phantom_config::themes::RgbColor,
    alpha: f64,
) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    unsafe {
        let view_ptr = appkit.ns_view.as_ptr() as *mut NSView;
        if view_ptr.is_null() {
            return;
        }
        let view = &*view_ptr;
        if let Some(ns_window) = view.window() {
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(
                rgb.r as f64 / 255.0,
                rgb.g as f64 / 255.0,
                rgb.b as f64 / 255.0,
                alpha.clamp(0.0, 1.0),
            );
            ns_window.setBackgroundColor(Some(&color));
            // Attach an empty compact toolbar on macOS so bare transparent titlebars keep native double-click zoom.
            if ns_window.toolbar().is_none()
                && let Some(mtm) = MainThreadMarker::new()
            {
                let id = NSString::from_str("PhantomTitlebarToolbar");
                let tb = NSToolbar::initWithIdentifier(mtm.alloc(), &id);
                ns_window.setToolbar(Some(&tb));
                ns_window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
                ns_window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
            }
        }
    }
}

declare_class!(
    struct PhantomMenuTarget;

    unsafe impl ClassType for PhantomMenuTarget {
        type Super = NSObject;
        type Mutability = objc2::mutability::MainThreadOnly;
        const NAME: &'static str = "PhantomMenuTarget";
    }

    impl DeclaredClass for PhantomMenuTarget {
        type Ivars = ();
    }

    unsafe impl NSObjectProtocol for PhantomMenuTarget {}

    unsafe impl PhantomMenuTarget {
        #[method(onMenuItem:)]
        fn on_menu_item(&self, sender: &NSMenuItem) {
            let tag = unsafe { sender.tag() };
            if let Some(action) = MenuAction::from_tag(tag) {
                dispatch_menu_action(action);
            }
        }
    }
);

impl PhantomMenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let alloc = mtm.alloc::<Self>();
        unsafe { msg_send_id![alloc, init] }
    }
}

pub struct MacMenuState {
    _target: Retained<PhantomMenuTarget>,
    action_items: Vec<(MenuAction, Retained<NSMenuItem>)>,
    secure_input_item: Retained<NSMenuItem>,
    readonly_item: Retained<NSMenuItem>,
    inspector_item: Retained<NSMenuItem>,
    float_on_top_item: Retained<NSMenuItem>,
    zoom_split_item: Retained<NSMenuItem>,
}

impl MacMenuState {
    pub fn sync_checks(
        &self,
        secure_input: bool,
        readonly: bool,
        inspector: bool,
        float_on_top: bool,
        zoom_split: bool,
    ) {
        let state = |on: bool| {
            if on {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            }
        };
        unsafe {
            self.secure_input_item.setState(state(secure_input));
            self.readonly_item.setState(state(readonly));
            self.inspector_item.setState(state(inspector));
            self.float_on_top_item.setState(state(float_on_top));
            self.zoom_split_item.setState(state(zoom_split));
        }
    }

    pub fn sync_key_equivalents(&self, keybinds: &KeybindState, keybinds_cleared: bool) {
        for (action, item) in &self.action_items {
            if let Some(ghostty_action) = menu_action_to_ghostty_action(*action) {
                if let Some(trigger) = keybinds.active_super_trigger_for_action(ghostty_action)
                    && let Some((key_eq, mods)) = parse_menu_key_equivalent(&trigger)
                {
                    let ns_key = NSString::from_str(&key_eq);
                    unsafe {
                        item.setKeyEquivalent(&ns_key);
                    }
                    item.setKeyEquivalentModifierMask(mods);
                } else {
                    let empty = NSString::from_str("");
                    unsafe {
                        item.setKeyEquivalent(&empty);
                    }
                    item.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
                }
            } else {
                let default_shortcut = match action {
                    MenuAction::SessionSwitcher => Some(("k", NSCommandKeyMask | NSShiftKeyMask, "shift+super+k")),
                    MenuAction::Help => Some(("?", NSCommandKeyMask, "super+?")),
                    _ => None,
                };
                if let Some((key_eq, mods, norm)) = default_shortcut {
                    if keybinds_cleared || keybinds.is_trigger_bound(norm) {
                        let empty = NSString::from_str("");
                        unsafe {
                            item.setKeyEquivalent(&empty);
                        }
                        item.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
                    } else {
                        let ns_key = NSString::from_str(key_eq);
                        unsafe {
                            item.setKeyEquivalent(&ns_key);
                        }
                        item.setKeyEquivalentModifierMask(mods);
                    }
                }
            }
        }
    }
}

fn menu_action_to_ghostty_action(action: MenuAction) -> Option<&'static str> {
    match action {
        MenuAction::OpenConfig => Some("open_config:os_open"),
        MenuAction::ReloadConfig => Some("reload_config"),
        MenuAction::ToggleSecureInput => Some("toggle_secure_input"),
        MenuAction::Quit => Some("quit"),
        MenuAction::NewWindow => Some("new_window"),
        MenuAction::NewTab => Some("new_tab"),
        MenuAction::SplitRight => Some("new_split:right"),
        MenuAction::SplitDown => Some("new_split:down"),
        MenuAction::SplitLeft => Some("new_split:left"),
        MenuAction::SplitUp => Some("new_split:up"),
        MenuAction::Close => Some("close_surface"),
        MenuAction::CloseTab => Some("close_tab:this"),
        MenuAction::CloseWindow => Some("close_window"),
        MenuAction::CloseAllWindows => Some("close_all_windows"),
        MenuAction::Undo => Some("undo"),
        MenuAction::Redo => Some("redo"),
        MenuAction::Copy => Some("copy_to_clipboard:mixed"),
        MenuAction::Paste => Some("paste_from_clipboard"),
        MenuAction::PasteSelection => Some("paste_from_selection"),
        MenuAction::SelectAll => Some("select_all"),
        MenuAction::Find => Some("start_search"),
        MenuAction::FindNext => Some("navigate_search:next"),
        MenuAction::FindPrevious => Some("navigate_search:previous"),
        MenuAction::HideFindBar => Some("end_search"),
        MenuAction::UseSelectionForFind => Some("search_selection"),
        MenuAction::JumpToSelection => Some("scroll_to_selection"),
        MenuAction::ClearScreen => Some("clear_screen"),
        MenuAction::CommandPalette => Some("toggle_command_palette"),
        MenuAction::QuickTerminal => Some("toggle_quick_terminal"),
        MenuAction::IncreaseFontSize => Some("increase_font_size:1"),
        MenuAction::DecreaseFontSize => Some("decrease_font_size:1"),
        MenuAction::ResetFontSize => Some("reset_font_size"),
        MenuAction::SelectFontFamily => Some("prompt_font_family"),
        MenuAction::SetFontSize => Some("prompt_font_size"),
        MenuAction::ChangeTerminalTitle => Some("prompt_surface_title"),
        MenuAction::ChangeTabTitle => Some("prompt_tab_title"),
        MenuAction::ToggleReadonly => Some("toggle_readonly"),
        MenuAction::ToggleInspector => Some("inspector:toggle"),
        MenuAction::ToggleFullScreen => Some("toggle_fullscreen"),
        MenuAction::ReturnToDefaultSize => Some("reset_window_size"),
        MenuAction::ToggleFloatOnTop => Some("toggle_window_float_on_top"),
        MenuAction::ToggleVisibility => Some("toggle_visibility"),
        MenuAction::PreviousTab => Some("previous_tab"),
        MenuAction::NextTab => Some("next_tab"),
        MenuAction::ZoomSplit => Some("toggle_split_zoom"),
        MenuAction::EqualizeSplits => Some("equalize_splits"),
        MenuAction::SelectPrevSplit => Some("goto_split:previous"),
        MenuAction::SelectNextSplit => Some("goto_split:next"),
        MenuAction::SelectSplitAbove => Some("goto_split:up"),
        MenuAction::SelectSplitBelow => Some("goto_split:down"),
        MenuAction::SelectSplitLeft => Some("goto_split:left"),
        MenuAction::SelectSplitRight => Some("goto_split:right"),
        MenuAction::ResizeSplitUp => Some("resize_split:up,10"),
        MenuAction::ResizeSplitDown => Some("resize_split:down,10"),
        MenuAction::ResizeSplitLeft => Some("resize_split:left,10"),
        MenuAction::ResizeSplitRight => Some("resize_split:right,10"),
        MenuAction::About
        | MenuAction::CheckForUpdates
        | MenuAction::MakeDefaultTerminal
        | MenuAction::SessionSwitcher
        | MenuAction::UseAsDefault
        | MenuAction::Help => None,
    }
}

fn parse_menu_key_equivalent(normalized_trigger: &str) -> Option<(String, NSEventModifierFlags)> {
    let mut mods = NSEventModifierFlags::empty();
    let mut rest = normalized_trigger;
    let key_part = loop {
        if rest == "+" {
            break "+";
        }
        if let Some(idx) = rest.find('+') {
            let head = &rest[..idx];
            if head.is_empty() {
                break "+";
            }
            match head {
                "super" => mods |= NSCommandKeyMask,
                "shift" => mods |= NSShiftKeyMask,
                "alt" => mods |= NSAlternateKeyMask,
                "ctrl" => mods |= NSControlKeyMask,
                _ => return None,
            }
            rest = &rest[idx + 1..];
        } else {
            break rest;
        }
    };
    let key_eq = match key_part {
        "up" => "\u{F700}".to_owned(),
        "down" => "\u{F701}".to_owned(),
        "left" => "\u{F702}".to_owned(),
        "right" => "\u{F703}".to_owned(),
        "enter" => "\r".to_owned(),
        "tab" => "\t".to_owned(),
        "escape" => "\u{1B}".to_owned(),
        "backspace" => "\u{7F}".to_owned(),
        "space" => " ".to_owned(),
        s if s.chars().count() == 1 => s.to_owned(),
        _ => return None,
    };
    Some((key_eq, mods))
}

fn new_menu(mtm: MainThreadMarker, title: &str) -> Retained<NSMenu> {
    let ns_title = NSString::from_str(title);
    unsafe { NSMenu::initWithTitle(mtm.alloc(), &ns_title) }
}

fn make_action_item(
    mtm: MainThreadMarker,
    target: &PhantomMenuTarget,
    title: &str,
    action: MenuAction,
    key_equiv: &str,
    mods: NSEventModifierFlags,
) -> Retained<NSMenuItem> {
    let ns_title = NSString::from_str(title);
    let ns_key = NSString::from_str(key_equiv);
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &ns_title,
            Some(sel!(onMenuItem:)),
            &ns_key,
        )
    };
    item.setKeyEquivalentModifierMask(mods);
    unsafe {
        let obj: &AnyObject = &*(target as *const PhantomMenuTarget as *const AnyObject);
        item.setTarget(Some(obj));
        item.setTag(action as isize);
    }
    item
}

fn make_selector_item(
    mtm: MainThreadMarker,
    title: &str,
    sel_ref: objc2::runtime::Sel,
    key_equiv: &str,
    mods: NSEventModifierFlags,
) -> Retained<NSMenuItem> {
    let ns_title = NSString::from_str(title);
    let ns_key = NSString::from_str(key_equiv);
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &ns_title,
            Some(sel_ref),
            &ns_key,
        )
    };
    item.setKeyEquivalentModifierMask(mods);
    item
}

fn make_submenu_item(mtm: MainThreadMarker, title: &str, submenu: &NSMenu) -> Retained<NSMenuItem> {
    let ns_title = NSString::from_str(title);
    let empty = NSString::from_str("");
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &ns_title, None, &empty)
    };
    item.setSubmenu(Some(submenu));
    item
}

pub fn install_menu_bar() -> Option<MacMenuState> {
    let mtm = MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    let target = PhantomMenuTarget::new(mtm);

    let main_menu = new_menu(mtm, "Main Menu");
    let cmd = NSCommandKeyMask;
    let cmd_shift = NSCommandKeyMask | NSShiftKeyMask;
    let cmd_opt = NSCommandKeyMask | NSAlternateKeyMask;
    let cmd_opt_shift = NSCommandKeyMask | NSAlternateKeyMask | NSShiftKeyMask;
    let cmd_ctrl = NSCommandKeyMask | NSControlKeyMask;
    let empty_mod = NSEventModifierFlags::empty();

    let up_key = "\u{F700}";
    let down_key = "\u{F701}";
    let left_key = "\u{F702}";
    let right_key = "\u{F703}";

    // 1. Phantom application menu
    let app_menu = new_menu(mtm, "Phantom");
    app_menu.addItem(&make_action_item(
        mtm,
        &target,
        "About Phantom",
        MenuAction::About,
        "",
        empty_mod,
    ));
    app_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Check for Updates...",
        MenuAction::CheckForUpdates,
        "",
        empty_mod,
    ));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Preferences...",
        MenuAction::OpenConfig,
        ",",
        cmd,
    ));
    app_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Reload Configuration",
        MenuAction::ReloadConfig,
        ",",
        cmd_shift,
    ));
    let secure_input_item = make_action_item(
        mtm,
        &target,
        "Secure Keyboard Entry",
        MenuAction::ToggleSecureInput,
        "",
        empty_mod,
    );
    app_menu.addItem(&secure_input_item);
    app_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Make Phantom the Default Terminal",
        MenuAction::MakeDefaultTerminal,
        "",
        empty_mod,
    ));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let services_menu = new_menu(mtm, "Services");
    app_menu.addItem(&make_submenu_item(mtm, "Services", &services_menu));
    unsafe {
        app.setServicesMenu(Some(&services_menu));
    }
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&make_selector_item(
        mtm,
        "Hide Phantom",
        sel!(hide:),
        "h",
        cmd,
    ));
    app_menu.addItem(&make_selector_item(
        mtm,
        "Hide Others",
        sel!(hideOtherApplications:),
        "h",
        cmd_opt,
    ));
    app_menu.addItem(&make_selector_item(
        mtm,
        "Show All",
        sel!(unhideAllApplications:),
        "",
        empty_mod,
    ));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Quit Phantom",
        MenuAction::Quit,
        "q",
        cmd,
    ));
    main_menu.addItem(&make_submenu_item(mtm, "Phantom", &app_menu));

    // 2. File menu
    let file_menu = new_menu(mtm, "File");
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "New Window",
        MenuAction::NewWindow,
        "n",
        cmd,
    ));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "New Tab",
        MenuAction::NewTab,
        "t",
        cmd,
    ));
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Split Right",
        MenuAction::SplitRight,
        "d",
        cmd,
    ));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Split Down",
        MenuAction::SplitDown,
        "d",
        cmd_shift,
    ));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Split Left",
        MenuAction::SplitLeft,
        "",
        empty_mod,
    ));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Split Up",
        MenuAction::SplitUp,
        "",
        empty_mod,
    ));
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Close",
        MenuAction::Close,
        "w",
        cmd,
    ));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Close Tab",
        MenuAction::CloseTab,
        "w",
        cmd_opt,
    ));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Close Window",
        MenuAction::CloseWindow,
        "w",
        cmd_shift,
    ));
    file_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Close All Windows",
        MenuAction::CloseAllWindows,
        "w",
        cmd_opt_shift,
    ));
    main_menu.addItem(&make_submenu_item(mtm, "File", &file_menu));

    // 3. Edit menu
    let edit_menu = new_menu(mtm, "Edit");
    edit_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Undo",
        MenuAction::Undo,
        "z",
        cmd,
    ));
    edit_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Redo",
        MenuAction::Redo,
        "z",
        cmd_shift,
    ));
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    edit_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Copy",
        MenuAction::Copy,
        "c",
        cmd,
    ));
    edit_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Paste",
        MenuAction::Paste,
        "v",
        cmd,
    ));
    edit_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Paste Selection",
        MenuAction::PasteSelection,
        "v",
        cmd_shift,
    ));
    edit_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select All",
        MenuAction::SelectAll,
        "a",
        cmd,
    ));
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));

    let find_menu = new_menu(mtm, "Find");
    find_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Find...",
        MenuAction::Find,
        "f",
        cmd,
    ));
    find_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Find Next",
        MenuAction::FindNext,
        "g",
        cmd,
    ));
    find_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Find Previous",
        MenuAction::FindPrevious,
        "g",
        cmd_shift,
    ));
    find_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Hide Find Bar",
        MenuAction::HideFindBar,
        "f",
        cmd_shift,
    ));
    find_menu.addItem(&NSMenuItem::separatorItem(mtm));
    find_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Use Selection for Find",
        MenuAction::UseSelectionForFind,
        "e",
        cmd,
    ));
    find_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Jump to Selection",
        MenuAction::JumpToSelection,
        "j",
        cmd,
    ));
    edit_menu.addItem(&make_submenu_item(mtm, "Find", &find_menu));

    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    edit_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Clear Screen",
        MenuAction::ClearScreen,
        "k",
        cmd,
    ));
    main_menu.addItem(&make_submenu_item(mtm, "Edit", &edit_menu));

    // 4. View menu
    let view_menu = new_menu(mtm, "View");
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Command Palette",
        MenuAction::CommandPalette,
        "p",
        cmd_shift,
    ));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Session & SSH Switcher",
        MenuAction::SessionSwitcher,
        "k",
        cmd_shift,
    ));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Quick Terminal",
        MenuAction::QuickTerminal,
        "",
        empty_mod,
    ));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Increase Font Size",
        MenuAction::IncreaseFontSize,
        "=",
        cmd,
    ));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Decrease Font Size",
        MenuAction::DecreaseFontSize,
        "-",
        cmd,
    ));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Reset Font Size",
        MenuAction::ResetFontSize,
        "0",
        cmd,
    ));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Font Family...",
        MenuAction::SelectFontFamily,
        "",
        empty_mod,
    ));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Set Font Size...",
        MenuAction::SetFontSize,
        "",
        empty_mod,
    ));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Change Terminal Title...",
        MenuAction::ChangeTerminalTitle,
        "",
        empty_mod,
    ));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Change Tab Title...",
        MenuAction::ChangeTabTitle,
        "",
        empty_mod,
    ));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let readonly_item = make_action_item(
        mtm,
        &target,
        "Terminal Read-only",
        MenuAction::ToggleReadonly,
        "",
        empty_mod,
    );
    view_menu.addItem(&readonly_item);
    let inspector_item = make_action_item(
        mtm,
        &target,
        "Terminal Inspector",
        MenuAction::ToggleInspector,
        "i",
        cmd_opt,
    );
    view_menu.addItem(&inspector_item);
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    view_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Toggle Full Screen",
        MenuAction::ToggleFullScreen,
        "f",
        cmd_ctrl,
    ));
    main_menu.addItem(&make_submenu_item(mtm, "View", &view_menu));

    // 5. Window menu
    let window_menu = new_menu(mtm, "Window");
    window_menu.addItem(&make_selector_item(
        mtm,
        "Minimize",
        sel!(performMiniaturize:),
        "m",
        cmd,
    ));
    window_menu.addItem(&make_selector_item(
        mtm,
        "Zoom",
        sel!(performZoom:),
        "",
        empty_mod,
    ));
    window_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Return To Default Size",
        MenuAction::ReturnToDefaultSize,
        "",
        empty_mod,
    ));
    window_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Use as Default",
        MenuAction::UseAsDefault,
        "",
        empty_mod,
    ));
    window_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let float_on_top_item = make_action_item(
        mtm,
        &target,
        "Float on Top",
        MenuAction::ToggleFloatOnTop,
        "",
        empty_mod,
    );
    window_menu.addItem(&float_on_top_item);
    window_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Show/Hide All Terminals",
        MenuAction::ToggleVisibility,
        "",
        empty_mod,
    ));
    window_menu.addItem(&NSMenuItem::separatorItem(mtm));
    window_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Previous Tab",
        MenuAction::PreviousTab,
        "[",
        cmd_shift,
    ));
    window_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Next Tab",
        MenuAction::NextTab,
        "]",
        cmd_shift,
    ));
    window_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let zoom_split_item = make_action_item(
        mtm,
        &target,
        "Zoom Split",
        MenuAction::ZoomSplit,
        "\r",
        cmd_shift,
    );
    window_menu.addItem(&zoom_split_item);
    window_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Equalize Splits",
        MenuAction::EqualizeSplits,
        "=",
        cmd_ctrl,
    ));

    let select_split_menu = new_menu(mtm, "Select Split");
    select_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Previous Split",
        MenuAction::SelectPrevSplit,
        "[",
        cmd,
    ));
    select_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Next Split",
        MenuAction::SelectNextSplit,
        "]",
        cmd,
    ));
    select_split_menu.addItem(&NSMenuItem::separatorItem(mtm));
    select_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Split Above",
        MenuAction::SelectSplitAbove,
        up_key,
        cmd_opt,
    ));
    select_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Split Below",
        MenuAction::SelectSplitBelow,
        down_key,
        cmd_opt,
    ));
    select_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Split Left",
        MenuAction::SelectSplitLeft,
        left_key,
        cmd_opt,
    ));
    select_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Select Split Right",
        MenuAction::SelectSplitRight,
        right_key,
        cmd_opt,
    ));
    window_menu.addItem(&make_submenu_item(mtm, "Select Split", &select_split_menu));

    let resize_split_menu = new_menu(mtm, "Resize Split");
    resize_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Move Divider Up",
        MenuAction::ResizeSplitUp,
        up_key,
        cmd_ctrl,
    ));
    resize_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Move Divider Down",
        MenuAction::ResizeSplitDown,
        down_key,
        cmd_ctrl,
    ));
    resize_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Move Divider Left",
        MenuAction::ResizeSplitLeft,
        left_key,
        cmd_ctrl,
    ));
    resize_split_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Move Divider Right",
        MenuAction::ResizeSplitRight,
        right_key,
        cmd_ctrl,
    ));
    window_menu.addItem(&make_submenu_item(mtm, "Resize Split", &resize_split_menu));

    window_menu.addItem(&NSMenuItem::separatorItem(mtm));
    window_menu.addItem(&make_selector_item(
        mtm,
        "Bring All to Front",
        sel!(arrangeInFront:),
        "",
        empty_mod,
    ));
    main_menu.addItem(&make_submenu_item(mtm, "Window", &window_menu));
    unsafe {
        app.setWindowsMenu(Some(&window_menu));
    }

    // 6. Help menu
    let help_menu = new_menu(mtm, "Help");
    help_menu.addItem(&make_action_item(
        mtm,
        &target,
        "Phantom Help",
        MenuAction::Help,
        "?",
        cmd,
    ));
    main_menu.addItem(&make_submenu_item(mtm, "Help", &help_menu));
    unsafe {
        app.setHelpMenu(Some(&help_menu));
    }

    app.setMainMenu(Some(&main_menu));

    let mut action_items = Vec::new();
    for menu in [&app_menu, &file_menu, &edit_menu, &find_menu, &view_menu, &window_menu, &select_split_menu, &resize_split_menu, &help_menu] {
        unsafe {
            let count = menu.numberOfItems();
            for idx in 0..count {
                if let Some(item) = menu.itemAtIndex(idx) {
                    let tag = item.tag();
                    if let Some(action) = MenuAction::from_tag(tag) {
                        action_items.push((action, item));
                    }
                }
            }
        }
    }

    Some(MacMenuState {
        _target: target,
        action_items,
        secure_input_item,
        readonly_item,
        inspector_item,
        float_on_top_item,
        zoom_split_item,
    })
}

pub fn show_about_panel() {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        unsafe {
            app.orderFrontStandardAboutPanel(None);
        }
    }
}

pub fn set_secure_input(enabled: bool) {
    unsafe {
        if enabled {
            let _ = EnableSecureEventInput();
        } else {
            let _ = DisableSecureEventInput();
        }
    }
}

pub fn toggle_visibility() {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        unsafe {
            if app.isHidden() {
                app.unhideWithoutActivation();
            } else {
                app.hide(None);
            }
        }
    }
}

pub fn show_info_alert(title: &str, message: &str) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    unsafe {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        let _ = alert.runModal();
    }
}

pub fn prompt_text_dialog(title: &str, message: &str, initial: &str) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    unsafe {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));

        let field = NSTextField::initWithFrame(
            mtm.alloc(),
            NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(280.0, 24.0),
            ),
        );
        field.setStringValue(&NSString::from_str(initial));
        alert.setAccessoryView(Some(&field));
        if let Some(win) = NSApplication::sharedApplication(mtm).keyWindow() {
            win.makeFirstResponder(Some(&field));
        }

        // NSAlertFirstButtonReturn == 1000
        let resp = alert.runModal();
        if resp == 1000 {
            Some(field.stringValue().to_string())
        } else {
            None
        }
    }
}
