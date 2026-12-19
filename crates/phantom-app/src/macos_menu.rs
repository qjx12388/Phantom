use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, sel};
use objc2_app_kit::{
    NSAlert, NSAlternateKeyMask, NSApplication, NSColor, NSCommandKeyMask, NSControlKeyMask,
    NSControlStateValueOff, NSControlStateValueOn, NSEventModifierFlags, NSMenu, NSMenuItem,
    NSShiftKeyMask, NSTextField, NSTitlebarSeparatorStyle, NSToolbar, NSView,
    NSWindowToolbarStyle,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSRect, NSString};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::dispatch_menu_action;
use crate::keybinds::KeybindState;
use crate::menu::MenuAction;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
}

unsafe extern "C" {
    fn NSBeep();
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
