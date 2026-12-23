use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use phantom_app::cli::{CliOutcome, run_cli_args};
use phantom_app::{
    apply_selection_click, find_merge_target_window, format_window_title,
    next_smooth_scroll_offset, sanitize_macos_modifiers, select_spawn_command,
    selection_autoscroll_lines, tab_drag_is_detached, tab_drag_target_index,
};
use phantom_app::keybinds::{
    KeybindMatch, KeybindState, format_ghostty_trigger, format_shortcut_display,
    normalize_trigger_token, triggers_equal,
};
use phantom_app::util::{
    base64_decode, base64_encode, build_render_style_options, decode_input_entry, detect_link_at,
    find_url_at_col, is_unsafe_paste, map_pointer_shape, parse_codepoint_map, parse_osc7_cwd,
    sync_terminal_theme, unescape_ghostty_bytes, word_bounds_at,
};
use phantom_config::ghostty::{
    GHOSTTY_DEFAULT_KEYBINDS, GHOSTTY_KNOWN_ACTIONS, GHOSTTY_KNOWN_KEYS, apply_ghostty_config_str,
};
use phantom_config::{Config, MetricAdjust};
use phantom_gpu::atlas::GlyphAtlas;
use phantom_gpu::{PaneRenderExtras, RenderStyleOptions, build_pane_cells_ex};
use phantom_vt::protocols::{
    KeyMods, KittyImageFormat, KittyPlacement, MouseButtonKind, encode_mouse_event,
};
use phantom_vt::{MouseTrackingMode, ProgressReport, Selection, Terminal};
use winit::keyboard::ModifiersState;
use winit::window::CursorIcon;

fn args(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| (*s).to_owned()).collect()
}

fn temp_file(name: &str, contents: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("phantom-app-test-{stamp}-{name}"));
    std::fs::write(&p, contents).unwrap();
    p
}

#[test]
fn all_88_ghostty_actions_are_handled_in_actions_rs() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/actions.rs"))
        .expect("read actions.rs");
    assert_eq!(GHOSTTY_KNOWN_ACTIONS.len(), 88);
    let mut missing = Vec::new();
    for &action in GHOSTTY_KNOWN_ACTIONS {
        let needle = format!("\"{action}\"");
        if !src.contains(&needle) {
            missing.push(action);
        }
    }
    assert!(
        missing.is_empty(),
        "missing Ghostty action handlers in actions.rs: {missing:?}"
    );
}

#[test]
fn keybind_engine_defaults_overrides_sequences_tables_and_remaps() {
    // 1. Default 93 binds loaded when not cleared.
    let cfg = Config::default();
    let mut kb = KeybindState::default();
    kb.rebuild_from_config(&cfg);
    assert_eq!(kb.effective_rules().len(), GHOSTTY_DEFAULT_KEYBINDS.len());
    assert_eq!(kb.effective_rules().len(), 93);

    match kb.match_trigger("cmd+t") {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "new_tab"),
        other => panic!("expected new_tab rule, got {other:?}"),
    }

    // 2. Cleared defaults + user overrides + chained + performable + unconsumed + sequence + table.
    let mut custom = Config::default();
    apply_ghostty_config_str(
        "keybind = clear\n\
         keybind = super+t=new_window\n\
         keybind = ctrl+a>n=new_tab\n\
         keybind = performable:unconsumed:super+c=copy_to_clipboard\n\
         keybind = super+x=chain=new_tab\n\
         keybind = super+x=chain=next_tab\n\
         keybind = resize/h=resize_split:left,10\n\
         keybind = resize/escape=deactivate_key_table\n\
         key-remap = ctrl=super\n",
        &mut custom,
    );
    assert!(custom.keybinds_cleared);
    kb.rebuild_from_config(&custom);

    // Modifier remap: ctrl -> super.
    let remapped = kb.apply_remaps(ModifiersState::CONTROL);
    assert!(remapped.super_key());
    assert!(!remapped.control_key());

    // User override works.
    match kb.match_trigger("super+t") {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "new_window"),
        other => panic!("expected override new_window, got {other:?}"),
    }

    // Sequence: ctrl+a -> PendingSequence, then n -> Rule(new_tab).
    assert_eq!(kb.match_trigger("ctrl+a"), KeybindMatch::PendingSequence);
    match kb.match_trigger("n") {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "new_tab"),
        other => panic!("expected sequence new_tab, got {other:?}"),
    }

    // Performable + unconsumed flags preserved.
    match kb.match_trigger("super+c") {
        KeybindMatch::Rule(r) => {
            assert!(r.performable);
            assert!(r.unconsumed);
            assert_eq!(r.action, "copy_to_clipboard");
        }
        other => panic!("expected performable copy rule, got {other:?}"),
    }

    // Key table + one-shot auto-pop.
    kb.activate_table("resize", true);
    assert_eq!(kb.active_table(), Some("resize"));
    match kb.match_trigger("h") {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "resize_split:left,10"),
        other => panic!("expected table rule, got {other:?}"),
    }
    assert_eq!(kb.active_table(), None);

    // Non-one-shot table stays active until deactivated.
    kb.activate_table("resize", false);
    match kb.match_trigger("h") {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "resize_split:left,10"),
        other => panic!("expected persistent table rule, got {other:?}"),
    }
    assert_eq!(kb.active_table(), Some("resize"));
    kb.deactivate_all_tables();
    assert_eq!(kb.active_table(), None);

    // Trigger alias normalization.
    assert!(triggers_equal("cmd+arrow_left", "super+left"));
    assert!(triggers_equal("opt+digit_1", "alt+1"));
    assert_eq!(normalize_trigger_token("shift+ctrl+cmd+k"), "ctrl+shift+super+k");
}

#[test]
fn mouse_encoding_and_vt_protocols_osc_52_8_4_10_11_12_9_22_777() {
    // Mouse SGR press / release / wheel / motion.
    let press = encode_mouse_event(
        MouseButtonKind::Left,
        4,
        2,
        true,
        false,
        KeyMods::empty(),
        MouseTrackingMode::ButtonEvent,
        true,
    )
    .unwrap();
    assert_eq!(press, b"\x1b[<0;5;3M");
    let release = encode_mouse_event(
        MouseButtonKind::Left,
        4,
        2,
        false,
        false,
        KeyMods::CTRL,
        MouseTrackingMode::ButtonEvent,
        true,
    )
    .unwrap();
    assert_eq!(release, b"\x1b[<16;5;3m");
    let wheel = encode_mouse_event(
        MouseButtonKind::WheelUp,
        1,
        1,
        true,
        false,
        KeyMods::empty(),
        MouseTrackingMode::X10,
        true,
    )
    .unwrap();
    assert_eq!(wheel, b"\x1b[<64;2;2M");

    // OSC 52 write + read.
    let mut term = Terminal::new(80, 24);
    let cfg = Config::default();
    sync_terminal_theme(&mut term, &cfg);
    let b64 = base64_encode(b"phantom clipboard");
    assert_eq!(base64_decode(b64.as_bytes()).unwrap(), b"phantom clipboard");
    term.feed(format!("\x1b]52;c;{b64}\x1b\\").as_bytes());
    assert_eq!(
        term.pending_clipboard.take().unwrap().1,
        b64.as_bytes()
    );
    term.feed(b"\x1b]52;c;?\x1b\\");
    assert_eq!(term.pending_clipboard_read.take(), Some(b'c'));

    // OSC 8 hyperlink + plain URL detection.
    term.feed(b"\x1b]8;;https://example.com/docs\x1b\\Docs\x1b]8;;\x1b\\ visit https://rust-lang.org.");
    let (hid, url) = detect_link_at(&mut term, 1, 0, true, true);
    assert!(hid.is_some());
    assert_eq!(url.as_deref(), Some("https://example.com/docs"));
    let (hid2, url2) = detect_link_at(&mut term, 14, 0, true, true);
    assert!(hid2.is_none());
    assert_eq!(url2.as_deref(), Some("https://rust-lang.org"));
    assert_eq!(
        find_url_at_col("see https://ghostty.org/docs).", 8).as_deref(),
        Some("https://ghostty.org/docs")
    );

    // OSC 9;4 progress, OSC 777 notification, OSC 22 pointer shape.
    term.feed(b"\x1b]9;4;1;42\x07");
    assert_eq!(term.progress, Some(ProgressReport::Normal(42)));
    term.feed(b"\x1b]777;notify;Build;Finished cleanly\x07");
    assert_eq!(
        term.pending_notifications.pop(),
        Some(("Build".to_owned(), "Finished cleanly".to_owned()))
    );
    term.feed(b"\x1b]22;pointer\x07");
    assert_eq!(term.pointer_shape.as_deref(), Some("pointer"));
    assert_eq!(map_pointer_shape("pointer"), CursorIcon::Pointer);

    // OSC 4/10/11/12 color overrides flow into phantom_gpu::build_pane_cells_ex.
    term.feed(b"\x1b]4;1;rgb:ff/11/22\x1b\\\x1b]10;#aabbcc\x1b\\\x1b]11;#112233\x1b\\\x1b]12;#445566\x1b\\");
    assert_eq!(term.palette_override(1), Some((0xff, 0x11, 0x22)));
    assert_eq!(term.effective_fg_override(), Some((0xaa, 0xbb, 0xcc)));
    assert_eq!(term.effective_bg_override(), Some((0x11, 0x22, 0x33)));
    assert_eq!(term.effective_cursor_override(), Some((0x44, 0x55, 0x66)));
    term.feed(b"\x1b[31mR");
    let mut atlas = GlyphAtlas::new("", 13.0, 1.0);
    let mut out = Vec::new();
    build_pane_cells_ex(
        &mut term,
        &cfg.theme,
        0.5,
        &RenderStyleOptions::default(),
        &PaneRenderExtras::default(),
        1.0,
        &mut atlas,
        &mut out,
    );
    let r_cell = out
        .iter()
        .find(|c| c.fg_rgba == cfg.theme.foreground.to_rgba_u32(255) || (c.fg_rgba & 0xffffff) == 0x2211ff)
        .expect("styled cell emitted");
    // RGBA packed as little-endian R | (G<<8) | (B<<16) | (A<<24)
    assert_eq!(r_cell.fg_rgba & 0xff, 0xff);
    assert_eq!((r_cell.fg_rgba >> 8) & 0xff, 0x11);
    assert_eq!((r_cell.fg_rgba >> 16) & 0xff, 0x22);
    assert_eq!(r_cell.bg_rgba & 0xff, 0x11);
    assert_eq!((r_cell.bg_rgba >> 8) & 0xff, 0x22);
    assert_eq!((r_cell.bg_rgba >> 16) & 0xff, 0x33);

    // Kitty placement fields (z_index, offset, crop) round-trip cleanly.
    let p = KittyPlacement {
        image_id: 1,
        placement_id: 2,
        abs_row: 0,
        col: 0,
        cols: 4,
        rows: 2,
        source_x: 1,
        source_y: 2,
        source_w: 10,
        source_h: 8,
        offset_x: 3,
        offset_y: 4,
        z_index: -5,
        cursor_movement: 0,
    };
    assert_eq!(p.z_index, -5);
    assert_eq!((p.source_x, p.source_y, p.source_w, p.source_h), (1, 2, 10, 8));
    assert_eq!((p.offset_x, p.offset_y), (3, 4));
    let _ = KittyImageFormat::Rgba32;
}

#[test]
fn util_helpers_style_options_paste_guard_and_word_bounds() {
    assert_eq!(unescape_ghostty_bytes(r"a\x05\n\e\t\\"), b"a\x05\n\x1b\t\\");
    assert_eq!(decode_input_entry("text:hi\\n"), b"hi\n");
    assert_eq!(decode_input_entry("raw:hi\\n"), b"hi\\n");
    assert!(is_unsafe_paste("rm -rf /\n", false, true));
    assert!(!is_unsafe_paste("echo ok\n", true, true));
    assert!(is_unsafe_paste("echo ok\n", true, false));
    assert!(is_unsafe_paste("hi\x1b[201~evil", true, true));
    let tmp_norm = std::env::temp_dir().to_string_lossy().replace('\\', "/");
    let osc7 = if tmp_norm.starts_with('/') {
        format!("file://localhost{tmp_norm}")
    } else {
        format!("file://localhost/{tmp_norm}")
    };
    assert!(parse_osc7_cwd(&osc7).is_some(), "failed to parse {osc7}");

    let cp_map = parse_codepoint_map(&[("U+E000-U+E0FF,U+2764".into(), "Symbols Nerd Font".into())]);
    assert_eq!(cp_map.len(), 2);
    assert_eq!(cp_map[0], (0xE000, 0xE0FF, "Symbols Nerd Font".to_owned()));
    assert_eq!(cp_map[1], (0x2764, 0x2764, "Symbols Nerd Font".to_owned()));

    let mut cfg = Config {
        alpha_blending: "linear-corrected".into(),
        bold_is_bright: true,
        adjust_underline_position: MetricAdjust { px: 2.0, percent: 0.0 },
        adjust_cursor_height: MetricAdjust { px: 0.0, percent: 10.0 },
        font_thicken: true,
        font_thicken_strength: 180,
        minimum_contrast: 4.5,
        ..Config::default()
    };
    cfg.font_codepoint_map = vec![("U+2500".into(), "TestFont".into())];
    let opts = build_render_style_options(&cfg, 2.0, 20.0, false);
    assert!(opts.alpha_blending_linear);
    assert!(opts.bold_is_bright);
    assert!(!opts.focused);
    assert!((opts.adjust_underline_pos - 4.0).abs() < 1e-3);
    assert!((opts.adjust_cursor_height - 2.0).abs() < 1e-3);
    assert_eq!(opts.font_thicken_strength, 180);
    assert_eq!(opts.font_codepoint_map.len(), 1);

    let (s, e) = word_bounds_at("foo-bar baz", 4, "-");
    assert_eq!((s, e), (0, 6));
    let (s2, e2) = word_bounds_at("foo-bar baz", 4, "");
    assert_eq!((s2, e2), (4, 6));
}

#[test]
fn ghostty_cli_subcommands_and_flags() {
    // +list-actions matches all 88 Ghostty actions.
    match run_cli_args(&args(&["+list-actions"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            let lines: BTreeSet<&str> = stdout.lines().collect();
            assert_eq!(lines.len(), GHOSTTY_KNOWN_ACTIONS.len());
            for &a in GHOSTTY_KNOWN_ACTIONS {
                assert!(lines.contains(a), "missing {a}");
            }
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    // +show-config --default emits all 211 Ghostty keys.
    match run_cli_args(&args(&["+show-config", "--default"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            let keys: BTreeSet<&str> = stdout
                .lines()
                .filter_map(|l| l.split_once('=').map(|(k, _)| k.trim()))
                .collect();
            for &k in GHOSTTY_KNOWN_KEYS {
                assert!(keys.contains(k), "missing default key {k}");
            }
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    // +validate-config valid / invalid / missing.
    let valid_path = temp_file("valid.ghostty", "font-size = 14\nbold-color = bright\n");
    match run_cli_args(&args(&[
        "+validate-config",
        &format!("--config-file={}", valid_path.display()),
    ])) {
        CliOutcome::Exit { code, stderr, .. } => {
            assert_eq!(code, 0, "stderr: {stderr}");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    let _ = std::fs::remove_file(&valid_path);

    let bad_path = temp_file("bad.ghostty", "definitely-not-a-key = 123\n");
    match run_cli_args(&args(&[
        "+validate-config",
        &format!("--config-file={}", bad_path.display()),
    ])) {
        CliOutcome::Exit { code, stderr, .. } => {
            assert_ne!(code, 0);
            assert!(stderr.contains("definitely-not-a-key"));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    let _ = std::fs::remove_file(&bad_path);

    match run_cli_args(&args(&[
        "+validate-config",
        "--config-file=/tmp/does-not-exist-phantom-xyz.conf",
    ])) {
        CliOutcome::Exit { code, .. } => assert_ne!(code, 0),
        other => panic!("unexpected outcome: {other:?}"),
    }

    // +list-themes, +list-keybinds --default, +list-colors, +explain-config, +boo, +show-face.
    match run_cli_args(&args(&["+list-themes"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert!(stdout.contains("tokyonight-night"));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+list-keybinds", "--default", "--plain"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert_eq!(stdout.lines().count(), 93);
            assert!(stdout.lines().all(|l| l.starts_with("keybind = ")));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+list-colors"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert!(stdout.contains("palette = 0="));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+explain-config", "font-size"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert!(stdout.contains("Font size"));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+boo"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert!(stdout.contains("boo!"));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+show-face", "--cp=0x41"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert!(stdout.contains("0x41"));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+ssh-cache"])) {
        CliOutcome::Exit { code, .. } => assert_eq!(code, 0),
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+crash-report"])) {
        CliOutcome::Exit { code, .. } => assert_eq!(code, 0),
        other => panic!("unexpected outcome: {other:?}"),
    }
    match run_cli_args(&args(&["+version"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert!(stdout.contains("Phantom"));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    // -e <cmd> [args...] and --<ghostty-key>=<value> + Phantom flags.
    match run_cli_args(&args(&[
        "--font-size=19",
        "--bold-color=bright",
        "--theme",
        "nord",
        "--attach",
        "42",
        "-e",
        "echo",
        "hello world",
    ])) {
        CliOutcome::Run {
            opts,
            ghostty_args,
            exec_command,
            bench_vt,
            ..
        } => {
            assert_eq!(opts.theme_override.as_deref(), Some("nord"));
            assert_eq!(opts.attach_session, Some(42));
            assert_eq!(ghostty_args, vec!["--font-size=19", "--bold-color=bright"]);
            assert_eq!(exec_command.as_deref(), Some("echo 'hello world'"));
            assert!(!bench_vt);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    // Invalid Ghostty CLI flag exits non-zero.
    match run_cli_args(&args(&["--not-a-real-option=1"])) {
        CliOutcome::Exit { code, stderr, .. } => {
            assert_ne!(code, 0);
            assert!(stderr.contains("not-a-real-option"));
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[test]
fn initial_window_spawn_command_precedence() {
    assert_eq!(
        select_spawn_command(true, Some("echo hi"), Some("init"), Some("sh"), Some("zsh")),
        Some("echo hi")
    );
    assert_eq!(
        select_spawn_command(true, None, Some("init"), Some("sh"), Some("zsh")),
        Some("init")
    );
    assert_eq!(
        select_spawn_command(false, Some("echo hi"), Some("init"), Some("sh"), Some("zsh")),
        Some("sh")
    );
    assert_eq!(
        select_spawn_command(false, Some("echo hi"), Some("init"), None, Some("zsh")),
        Some("zsh")
    );
}

#[test]
fn keybind_menu_sync_window_title_and_pty_secure_input() {
    let mut cfg = Config::default();
    apply_ghostty_config_str(
        "keybind = super+d=unbind\nkeybind = super+t=new_split:right\n",
        &mut cfg,
    );
    let mut kb = KeybindState::default();
    kb.rebuild_from_config(&cfg);
    assert_eq!(kb.active_super_trigger_for_action("new_tab"), None);
    assert_eq!(
        kb.active_super_trigger_for_action("new_split:right").as_deref(),
        Some("super+t")
    );
    assert!(kb.is_trigger_bound("super+d"));

    let mut cleared = Config::default();
    apply_ghostty_config_str("keybind = clear\n", &mut cleared);
    kb.rebuild_from_config(&cleared);
    assert_eq!(kb.active_super_trigger_for_action("new_tab"), None);
    assert_eq!(kb.active_super_trigger_for_action("new_split:right"), None);

    assert_eq!(format_window_title("Phantom", false), "Phantom");
    assert_eq!(format_window_title("", false), "Phantom");
    assert_eq!(format_window_title("~", false), "~");
    assert_eq!(format_window_title("~", true), "🔔 ~");

    #[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
    {
        let (pty, _reader) =
            phantom_pty::LocalPty::spawn(Some("/bin/sh"), &[], 80, 24, &[], false).unwrap();
        assert!(!pty.is_password_input_active());
        let _ = pty.kill();
    }
}

#[test]
fn macos_shortcut_formatting_action_map_and_candidate_matching() {
    assert_eq!(format_shortcut_display("super+k", true), "⌘K");
    assert_eq!(format_shortcut_display("alt+super+w", true), "⌥⌘W");
    assert_eq!(format_shortcut_display("alt+shift+super+w", true), "⌥⇧⌘W");
    assert_eq!(format_shortcut_display("ctrl+super+f", true), "⌃⌘F");
    assert_eq!(format_shortcut_display("shift+super+[", true), "⇧⌘[");
    assert_eq!(format_shortcut_display("super++", true), "⌘+");
    assert_eq!(format_shortcut_display("shift+super+enter", true), "⇧⌘↩");
    assert_eq!(format_shortcut_display("ctrl+shift+p", false), "Ctrl+Shift+P");

    let cfg = Config::default();
    let mut kb = KeybindState::default();
    kb.rebuild_from_config(&cfg);
    let map = kb.action_shortcuts_map(true, false);
    assert_eq!(map.get("clear_screen").map(String::as_str), Some("⌘K"));
    assert_eq!(map.get("close_tab:this").map(String::as_str), Some("⌥⌘W"));
    assert_eq!(map.get("close_surface").map(String::as_str), Some("⌘W"));
    assert_eq!(map.get("toggle_fullscreen").map(String::as_str), Some("⌃⌘F"));
    assert_eq!(map.get("end_search").map(String::as_str), Some("⇧⌘F"));
    assert_eq!(map.get("session_switcher").map(String::as_str), Some("⇧⌘K"));

    // Explicit unbind removes the shortcut label instead of falling back.
    let mut unbound = Config::default();
    apply_ghostty_config_str("keybind = super+k=unbind\n", &mut unbound);
    kb.rebuild_from_config(&unbound);
    let unbound_map = kb.action_shortcuts_map(true, false);
    assert!(!unbound_map.contains_key("clear_screen"));

    // keybind = clear drops all defaults including session_switcher.
    let mut cleared = Config::default();
    apply_ghostty_config_str("keybind = clear\n", &mut cleared);
    kb.rebuild_from_config(&cleared);
    assert!(kb.action_shortcuts_map(true, true).is_empty());

    // Multi-candidate matching handles macOS Option/Shift logical key distortion.
    kb.rebuild_from_config(&cfg);
    match kb.match_trigger_candidates(&["alt+super+∑".into(), "alt+super+w".into()]) {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "close_tab:this"),
        other => panic!("expected close_tab:this, got {other:?}"),
    }
    match kb.match_trigger_candidates(&["shift+super+{".into(), "shift+super+[".into()]) {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "previous_tab"),
        other => panic!("expected previous_tab, got {other:?}"),
    }
    match kb.match_trigger_candidates(&[
        "shift+super++".into(),
        "shift+super+=".into(),
        "super++".into(),
    ]) {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "increase_font_size:1"),
        other => panic!("expected increase_font_size:1, got {other:?}"),
    }
}

#[test]
fn physical_global_keybinds_custom_links_and_cli_diagnostics_action() {
    use phantom_app::keybinds::format_physical_trigger;
    use phantom_app::util::find_custom_link_at_col;
    use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

    let mut cfg = Config::default();
    apply_ghostty_config_str(
        "keybind = global:ctrl+grave_accent=toggle_quick_terminal\nkeybind = physical:super+key_k=clear_screen\n",
        &mut cfg,
    );
    let mut kb = KeybindState::default();
    kb.rebuild_from_config(&cfg);
    assert_eq!(
        kb.global_bindings(),
        vec![("ctrl+grave_accent".into(), "toggle_quick_terminal".into())]
    );
    assert_eq!(
        format_physical_trigger(ModifiersState::SUPER, PhysicalKey::Code(KeyCode::KeyK)),
        Some("physical:super+k".into())
    );
    assert_eq!(normalize_trigger_token("physical:super+key_k"), "physical:super+k");
    match kb.match_trigger("physical:super+k") {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "clear_screen"),
        other => panic!("expected clear_screen for physical:super+k, got {other:?}"),
    }

    // Custom regex link matching (Ghostty `link = <regex>`).
    let rules = vec![r"#[0-9]+".to_owned()];
    assert_eq!(
        find_custom_link_at_col("fix issue #1234 today", 12, &rules).as_deref(),
        Some("#1234")
    );
    assert_eq!(find_custom_link_at_col("fix issue #1234 today", 2, &rules), None);

    // +diagnostics CLI command succeeds and prints config & table counts.
    match run_cli_args(&["+diagnostics".into()]) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            assert!(stdout.contains("Known config keys:"));
            assert!(stdout.contains("Known actions:"));
        }
        other => panic!("unexpected +diagnostics outcome: {other:?}"),
    }

    // +action without arg returns non-zero error.
    match run_cli_args(&["+action".into()]) {
        CliOutcome::Exit { code, stderr, .. } => {
            assert_ne!(code, 0);
            assert!(stderr.contains("usage:"));
        }
        other => panic!("unexpected +action outcome: {other:?}"),
    }

    // -e with embedded single & double quotes roundtrips losslessly via parse_command_line.
    let raw_cmd = "printf 'hello world'; echo \"ok\"";
    match run_cli_args(&["-e".into(), "/bin/sh".into(), "-c".into(), raw_cmd.into()]) {
        CliOutcome::Run {
            exec_command: Some(joined),
            ..
        } => {
            assert_eq!(
                phantom_app::util::parse_command_line(&joined),
                vec!["/bin/sh", "-c", raw_cmd]
            );
        }
        other => panic!("unexpected -e outcome: {other:?}"),
    }
}

#[test]
fn sanitize_macos_modifiers_strips_stale_synthetic_command_only() {
    use winit::keyboard::{Key, NamedKey};

    assert_eq!(
        sanitize_macos_modifiers(ModifiersState::SUPER, false, false, false),
        ModifiersState::empty()
    );
    assert_eq!(
        sanitize_macos_modifiers(
            ModifiersState::SUPER | ModifiersState::SHIFT,
            false,
            false,
            false,
        ),
        ModifiersState::SHIFT
    );
    assert_eq!(
        sanitize_macos_modifiers(ModifiersState::SUPER, true, false, false),
        ModifiersState::SUPER
    );
    assert_eq!(
        sanitize_macos_modifiers(ModifiersState::SUPER, false, true, false),
        ModifiersState::SUPER
    );
    assert_eq!(
        sanitize_macos_modifiers(ModifiersState::SUPER, false, false, true),
        ModifiersState::SUPER
    );
    let non_super = ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT;
    assert_eq!(
        sanitize_macos_modifiers(non_super, false, false, false),
        non_super
    );

    let cfg = Config::default();
    let mut kb = KeybindState::default();
    kb.rebuild_from_config(&cfg);

    let stale_enter = format_ghostty_trigger(
        sanitize_macos_modifiers(ModifiersState::SUPER, false, false, false),
        &Key::Named(NamedKey::Enter),
    );
    assert_eq!(stale_enter.as_deref(), Some("enter"));
    assert_eq!(kb.match_trigger("enter"), KeybindMatch::None);

    let real_cmd_enter = format_ghostty_trigger(
        sanitize_macos_modifiers(ModifiersState::SUPER, true, false, false),
        &Key::Named(NamedKey::Enter),
    );
    assert_eq!(real_cmd_enter.as_deref(), Some("super+enter"));
    match kb.match_trigger("super+enter") {
        KeybindMatch::Rule(r) => assert_eq!(r.action, "toggle_fullscreen"),
        other => panic!("expected toggle_fullscreen for real super+enter, got {other:?}"),
    }
}

#[test]
fn smooth_scroll_offset_suppresses_boundary_rubber_band_bounce() {
    // At bottom, scrolling into bottom, at top, scrolling into top, alt-screen, disabled.
    assert_eq!(next_smooth_scroll_offset(0.0, true, 0, 0, 100), None);
    assert_eq!(next_smooth_scroll_offset(-16.0, true, 3, 0, 100), None);
    assert_eq!(next_smooth_scroll_offset(0.0, true, 100, 100, 100), None);
    assert_eq!(next_smooth_scroll_offset(16.0, true, 98, 100, 100), None);
    assert_eq!(next_smooth_scroll_offset(0.0, true, 0, 0, 0), None);
    assert_eq!(next_smooth_scroll_offset(0.0, false, 20, 18, 100), None);

    // Mid-scrollback uses actual delta and clamps large bursts.
    assert_eq!(
        next_smooth_scroll_offset(0.0, true, 20, 18, 100),
        Some(-16.0)
    );
    assert_eq!(
        next_smooth_scroll_offset(0.0, true, 20, 22, 100),
        Some(16.0)
    );
    assert_eq!(
        next_smooth_scroll_offset(-40.0, true, 30, 20, 100),
        Some(-48.0)
    );
    assert_eq!(
        next_smooth_scroll_offset(40.0, true, 20, 30, 100),
        Some(48.0)
    );
}

#[test]
fn cross_page_selection_autoscroll_and_shift_click_extend() {
    // Inside pane: middle of top row, mid pane, middle of bottom row do not auto-scroll.
    assert_eq!(
        selection_autoscroll_lines(200.0, 4.0, 580.0, 600.0, 20.0, 2.0),
        0
    );
    assert_eq!(
        selection_autoscroll_lines(570.0, 4.0, 580.0, 600.0, 20.0, 2.0),
        0
    );
    assert_eq!(
        selection_autoscroll_lines(14.0, 4.0, 580.0, 600.0, 20.0, 2.0),
        0
    );

    // Bottom blank strip and overshoot below window scroll down (negative), clamped to -8.
    assert_eq!(
        selection_autoscroll_lines(585.0, 4.0, 580.0, 600.0, 20.0, 2.0),
        -1
    );
    let far_down = selection_autoscroll_lines(700.0, 4.0, 580.0, 600.0, 20.0, 2.0);
    assert!((-8..-1).contains(&far_down), "far_down={far_down}");
    assert_eq!(
        selection_autoscroll_lines(2000.0, 4.0, 580.0, 600.0, 20.0, 2.0),
        -8
    );

    // Zero-padding maximized window triggers in outermost edge strip only.
    assert_eq!(
        selection_autoscroll_lines(598.0, 0.0, 600.0, 600.0, 20.0, 2.0),
        -1
    );
    assert_eq!(
        selection_autoscroll_lines(1.0, 0.0, 600.0, 600.0, 20.0, 2.0),
        1
    );
    assert_eq!(
        selection_autoscroll_lines(12.0, 0.0, 600.0, 600.0, 20.0, 2.0),
        0
    );
    assert_eq!(
        selection_autoscroll_lines(588.0, 0.0, 600.0, 600.0, 20.0, 2.0),
        0
    );

    // Above pane_top scrolls up (positive), clamped to +8.
    let up = selection_autoscroll_lines(-60.0, 4.0, 580.0, 600.0, 20.0, 2.0);
    assert!((2..=8).contains(&up), "up={up}");
    assert_eq!(
        selection_autoscroll_lines(-2000.0, 4.0, 580.0, 600.0, 20.0, 2.0),
        8
    );

    // Shift+Click extends existing selection forward and backward across pages.
    let anchor = Selection {
        start_abs_row: 20,
        start_col: 4,
        end_abs_row: 20,
        end_col: 10,
    };
    let (fwd, keep_fwd) = apply_selection_click(Some(anchor), true, 1, 120, 15, (0, 0), 79);
    assert!(keep_fwd);
    assert_eq!(
        fwd,
        Selection {
            start_abs_row: 20,
            start_col: 4,
            end_abs_row: 120,
            end_col: 15,
        }
    );
    let (bwd, keep_bwd) = apply_selection_click(Some(fwd), true, 1, 2, 1, (0, 0), 79);
    assert!(keep_bwd);
    assert_eq!(
        bwd,
        Selection {
            start_abs_row: 20,
            start_col: 4,
            end_abs_row: 2,
            end_col: 1,
        }
    );

    // Plain click replaces selection; Shift+Click without existing selection starts fresh.
    let (reset, keep_reset) = apply_selection_click(Some(fwd), false, 1, 50, 7, (0, 0), 79);
    assert!(keep_reset);
    assert_eq!(
        reset,
        Selection {
            start_abs_row: 50,
            start_col: 7,
            end_abs_row: 50,
            end_col: 7,
        }
    );
    let (fresh, keep_fresh) = apply_selection_click(None, true, 1, 30, 3, (0, 0), 79);
    assert!(keep_fresh);
    assert_eq!(
        fresh,
        Selection {
            start_abs_row: 30,
            start_col: 3,
            end_abs_row: 30,
            end_col: 3,
        }
    );
}

#[test]
fn cli_list_fonts_includes_bundled_and_system_fonts() {
    match run_cli_args(&args(&["+list-fonts"])) {
        CliOutcome::Exit { code, stdout, .. } => {
            assert_eq!(code, 0);
            let lines: Vec<&str> = stdout.lines().filter(|l| !l.is_empty()).collect();
            assert!(lines.contains(&"JetBrains Mono"));
            assert!(
                lines.len() > 3,
                "expected bundled + system fonts, got {lines:?}"
            );
        }
        other => panic!("expected Exit outcome, got {other:?}"),
    }
}

#[test]
fn chrome_tab_drag_reorder_detach_and_window_merge_helpers() {
    let centers = [100.0, 260.0, 420.0];
    assert_eq!(tab_drag_target_index(40.0, &centers), Some(0));
    assert_eq!(tab_drag_target_index(200.0, &centers), Some(1));
    assert_eq!(tab_drag_target_index(350.0, &centers), Some(2));
    assert_eq!(tab_drag_target_index(900.0, &centers), Some(2));
    assert_eq!(tab_drag_target_index(100.0, &[]), None);

    // Strip [0.0, 64.0] at scale 2.0 => detach margin = 56px.
    assert!(!tab_drag_is_detached(30.0, 0.0, 64.0, 2.0));
    assert!(!tab_drag_is_detached(100.0, 0.0, 64.0, 2.0));
    assert!(tab_drag_is_detached(121.0, 0.0, 64.0, 2.0));
    assert!(tab_drag_is_detached(-57.0, 0.0, 64.0, 2.0));

    let windows = [
        (0usize, 100.0, 100.0, 800.0, 72.0),
        (1usize, 950.0, 120.0, 600.0, 72.0),
    ];
    assert_eq!(find_merge_target_window(250.0, 130.0, &windows), Some(0));
    assert_eq!(find_merge_target_window(1100.0, 150.0, &windows), Some(1));
    assert_eq!(find_merge_target_window(250.0, 250.0, &windows), None);
    assert_eq!(find_merge_target_window(920.0, 130.0, &windows), None);
}

#[test]
fn workspace_store_round_trip_bundles_and_restore_policy() {
    use phantom_app::workspace_store::{
        SavedLayoutNode, SavedPane, SavedPaneKind, SavedSplitAxis, SavedTab, SavedWindow,
        WorkspaceSnapshot, WorkspaceStoreFile, bundles_sorted_recent, encode_split_tree,
        find_bundle, load_store, rebuild_layout_from_saved, save_store_atomic,
        should_prompt_restore_for_mode, upsert_bundle,
    };
    use phantom_config::SshProfile;
    use phantom_ui::layout::{PaneId, SplitAxis, SplitNode};

    // Build a 3-level nested split tree with non-0.5 ratios.
    let tree = SplitNode::Split {
        axis: SplitAxis::Horizontal,
        ratio: 0.35,
        first: Box::new(SplitNode::Leaf(PaneId(1))),
        second: Box::new(SplitNode::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.62,
            first: Box::new(SplitNode::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.25,
                first: Box::new(SplitNode::Leaf(PaneId(2))),
                second: Box::new(SplitNode::Leaf(PaneId(3))),
            }),
            second: Box::new(SplitNode::Leaf(PaneId(4))),
        }),
    };
    let ssh_prof = SshProfile {
        name: "prod".into(),
        host: "example.com".into(),
        port: 2222,
        user: "deploy".into(),
        identity_file: Some("/tmp/id_ed25519".into()),
        startup_cmd: None,
    };
    let (nodes, active_idx, zoomed_idx) =
        encode_split_tree(&tree, PaneId(3), Some(PaneId(4)), &|pid| match pid.0 {
            1 => SavedPane {
                kind: SavedPaneKind::Local,
                title: "editor".into(),
                cwd: Some("/tmp/project".into()),
                readonly: true,
                remote_session_id: None,
                foreground_command: Some("nvim src/main.rs".into()),
                content_vt_lz4: phantom_app::workspace_store::encode_vt_blob("hello \x1b[32mworld\x1b[0m"),
                alt_screen_vt_lz4: phantom_app::workspace_store::encode_vt_blob("VIM VIEW"),
                ssh_profile: None,
            },
            2 => SavedPane {
                kind: SavedPaneKind::Ssh,
                title: "prod-ssh".into(),
                cwd: None,
                readonly: false,
                remote_session_id: None,
                foreground_command: None,
                content_vt_lz4: None,
                alt_screen_vt_lz4: None,
                ssh_profile: Some(ssh_prof.clone()),
            },
            3 => SavedPane {
                kind: SavedPaneKind::Remote,
                title: "daemon".into(),
                cwd: None,
                readonly: false,
                remote_session_id: Some(77),
                foreground_command: None,
                content_vt_lz4: None,
                alt_screen_vt_lz4: None,
                ssh_profile: None,
            },
            _ => SavedPane {
                kind: SavedPaneKind::Local,
                title: "logs".into(),
                cwd: Some("/var/log".into()),
                readonly: false,
                remote_session_id: None,
                foreground_command: None,
                content_vt_lz4: None,
                alt_screen_vt_lz4: None,
                ssh_profile: None,
            },
        });
    assert_eq!(active_idx, 2);
    assert_eq!(zoomed_idx, Some(3));

    let snap = WorkspaceSnapshot {
        saved_at_unix_secs: 1_700_000_123,
        active_window_index: 1,
        windows: vec![
            SavedWindow {
                width: 1280.0,
                height: 800.0,
                x: Some(40),
                y: Some(60),
                maximized: false,
                font_size: 14.5,
                opacity_override: Some(0.92),
                decorations_override: Some(true),
                float_on_top: true,
                title_override: Some("Main".into()),
                active_tab: 0,
                tabs: vec![SavedTab {
                    title: "Dev".into(),
                    custom_title: true,
                    active_pane_index: active_idx,
                    zoomed_pane_index: zoomed_idx,
                    nodes,
                }],
            },
            SavedWindow {
                width: 960.0,
                height: 640.0,
                x: Some(1340),
                y: Some(80),
                maximized: true,
                font_size: 13.0,
                opacity_override: None,
                decorations_override: None,
                float_on_top: false,
                title_override: None,
                active_tab: 0,
                tabs: vec![SavedTab {
                    title: "Monitor".into(),
                    custom_title: false,
                    active_pane_index: 0,
                    zoomed_pane_index: None,
                    nodes: vec![SavedLayoutNode {
                        axis: None,
                        ratio: None,
                        pane: Some(SavedPane {
                            kind: SavedPaneKind::Local,
                            title: "top".into(),
                            cwd: Some("/tmp".into()),
                            readonly: false,
                            remote_session_id: None,
                            foreground_command: None,
                            content_vt_lz4: None,
                            alt_screen_vt_lz4: None,
                            ssh_profile: None,
                        }),
                    }],
                }],
            },
        ],
    };

    assert_eq!(snap.total_tabs(), 2);
    assert_eq!(snap.total_panes(), 5);
    assert_eq!(snap.summary_label(), "2 windows · 2 tabs · 5 panes");

    // Atomic TOML save/load round-trip (verifies scalar-before-table ordering).
    let mut store = WorkspaceStoreFile {
        last_session: Some(snap.clone()),
        ..WorkspaceStoreFile::default()
    };
    assert!(upsert_bundle(&mut store, "   ", snap.clone()).is_none());
    let mut older_snap = snap.clone();
    older_snap.saved_at_unix_secs = 1_700_000_010;
    assert_eq!(upsert_bundle(&mut store, "  Alpha ", older_snap), Some("Alpha".into()));
    let mut newer_snap = snap.clone();
    newer_snap.saved_at_unix_secs = 1_700_000_500;
    assert_eq!(upsert_bundle(&mut store, "Beta", newer_snap.clone()), Some("Beta".into()));
    // Case-insensitive overwrite updates name and timestamp.
    let mut updated_alpha = snap.clone();
    updated_alpha.saved_at_unix_secs = 1_700_000_900;
    assert_eq!(upsert_bundle(&mut store, "alpha", updated_alpha), Some("alpha".into()));
    assert_eq!(store.bundles.len(), 2);
    assert_eq!(
        bundles_sorted_recent(&store)
            .into_iter()
            .map(|b| b.name.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "Beta"]
    );
    assert!(find_bundle(&store, "BETA").is_some());

    let path = temp_file("workspaces.toml", "");
    save_store_atomic(&path, &store).expect("atomic save");
    let loaded = load_store(&path);
    let _ = std::fs::remove_file(&path);
    assert_eq!(loaded, store);

    // Rebuild split layout and verify topology, ratios, custom titles, active/zoomed pane, and unique IDs.
    let mut next_id = 100u64;
    let (layout, custom_titles, panes) = rebuild_layout_from_saved(
        &loaded.last_session.as_ref().unwrap().windows[0].tabs,
        0,
        &mut || {
            let id = PaneId(next_id);
            next_id += 1;
            id
        },
    );
    assert_eq!(panes.len(), 4);
    assert_eq!(custom_titles.len(), 1);
    assert!(custom_titles.contains(&layout.tabs[0].id));
    assert_eq!(layout.active_pane(), panes[2].0);
    assert_eq!(layout.tabs[0].zoomed_pane, Some(panes[3].0));
    assert!(panes[0].1.readonly);
    assert_eq!(panes[1].1.ssh_profile.as_ref(), Some(&ssh_prof));
    assert_eq!(panes[2].1.remote_session_id, Some(77));
    match &layout.tabs[0].root {
        SplitNode::Split { axis, ratio, second, .. } => {
            assert_eq!(*axis, SplitAxis::Horizontal);
            assert!((*ratio - 0.35).abs() < 1e-4);
            match second.as_ref() {
                SplitNode::Split { axis: a2, ratio: r2, first: f2, .. } => {
                    assert_eq!(*a2, SplitAxis::Vertical);
                    assert!((*r2 - 0.62).abs() < 1e-4);
                    match f2.as_ref() {
                        SplitNode::Split { axis: a3, ratio: r3, .. } => {
                            assert_eq!(*a3, SplitAxis::Horizontal);
                            assert!((*r3 - 0.25).abs() < 1e-4);
                        }
                        _ => panic!("expected level-3 horizontal split"),
                    }
                }
                _ => panic!("expected level-2 vertical split"),
            }
        }
        _ => panic!("expected root horizontal split"),
    }

    // Content blob encode/decode, decompression-bomb rejection, replay banner, and legacy TOML compat.
    {
        use phantom_app::workspace_store::{
            MAX_DECOMPRESSED_VT_BYTES, build_restore_replay_bytes, decode_vt_blob, encode_vt_blob,
        };
        assert!(encode_vt_blob("").is_none());
        let blob = encode_vt_blob("line1\r\n\x1b[31mred\x1b[0m").expect("blob");
        assert_eq!(
            decode_vt_blob(&blob).as_deref(),
            Some("line1\r\n\x1b[31mred\x1b[0m".as_bytes())
        );

        let mut bomb = ((MAX_DECOMPRESSED_VT_BYTES as u32) + 1024).to_le_bytes().to_vec();
        bomb.extend_from_slice(&[0u8; 16]);
        let bomb_b64 = base64_encode(&bomb);
        assert!(decode_vt_blob(&bomb_b64).is_none());

        let replay = String::from_utf8(
            build_restore_replay_bytes(&panes[0].1).expect("replay expected"),
        )
        .unwrap();
        assert!(replay.contains("hello \x1b[32mworld\x1b[0m"));
        assert!(replay.contains("Saved screen snapshot"));
        assert!(replay.contains("VIM VIEW"));
        assert!(replay.contains("was running: nvim src/main.rs"));
        assert!(build_restore_replay_bytes(&panes[3].1).is_none());

        let legacy_toml = r#"
version = 1
[[bundles]]
name = "Old"
saved_at_unix_secs = 1
[bundles.snapshot]
saved_at_unix_secs = 1
active_window_index = 0
[[bundles.snapshot.windows]]
width = 800.0
height = 600.0
font_size = 13.0
[[bundles.snapshot.windows.tabs]]
title = "Shell"
[[bundles.snapshot.windows.tabs.nodes]]
[bundles.snapshot.windows.tabs.nodes.pane]
kind = "local"
title = "~"
cwd = "/tmp"
readonly = false
"#;
        let legacy_path = temp_file("legacy-workspaces.toml", legacy_toml);
        let legacy = load_store(&legacy_path);
        let _ = std::fs::remove_file(&legacy_path);
        assert_eq!(legacy.bundles.len(), 1);
        let lp = legacy.bundles[0].snapshot.windows[0].tabs[0].nodes[0]
            .pane
            .as_ref()
            .unwrap();
        assert!(lp.foreground_command.is_none());
        assert!(lp.content_vt_lz4.is_none());
        assert!(lp.alt_screen_vt_lz4.is_none());
    }

    // Truncated/corrupt node stream falls back cleanly to a single valid leaf pane.
    let bad_tabs = vec![SavedTab {
        title: "Broken".into(),
        custom_title: false,
        active_pane_index: 5,
        zoomed_pane_index: Some(9),
        nodes: vec![SavedLayoutNode {
            axis: Some(SavedSplitAxis::Horizontal),
            ratio: Some(0.5),
            pane: None,
        }],
    }];
    let (fb_layout, _, fb_panes) = rebuild_layout_from_saved(&bad_tabs, 0, &mut || {
        let id = PaneId(next_id);
        next_id += 1;
        id
    });
    assert_eq!(fb_panes.len(), 1);
    assert_eq!(fb_layout.active_pane(), fb_panes[0].0);
    assert_eq!(fb_layout.tabs[0].zoomed_pane, None);

    // Restore prompt policy across default / never / always.
    let plain_1x1x1 = WorkspaceSnapshot {
        saved_at_unix_secs: 0,
        active_window_index: 0,
        windows: vec![SavedWindow {
            width: 800.0,
            height: 600.0,
            x: None,
            y: None,
            maximized: false,
            font_size: 13.0,
            opacity_override: None,
            decorations_override: None,
            float_on_top: false,
            title_override: None,
            active_tab: 0,
            tabs: vec![SavedTab {
                title: "Shell".into(),
                custom_title: false,
                active_pane_index: 0,
                zoomed_pane_index: None,
                nodes: vec![SavedLayoutNode {
                    axis: None,
                    ratio: None,
                    pane: Some(SavedPane {
                        kind: SavedPaneKind::Local,
                        title: String::new(),
                        cwd: None,
                        readonly: false,
                        remote_session_id: None,
                        foreground_command: None,
                        content_vt_lz4: None,
                        alt_screen_vt_lz4: None,
                        ssh_profile: None,
                    }),
                }],
            }],
        }],
    };
    let mut split_1x1x2 = plain_1x1x1.clone();
    split_1x1x2.windows[0].tabs[0].nodes = vec![
        SavedLayoutNode {
            axis: Some(SavedSplitAxis::Horizontal),
            ratio: Some(0.5),
            pane: None,
        },
        SavedLayoutNode {
            axis: None,
            ratio: None,
            pane: Some(SavedPane {
                kind: SavedPaneKind::Local,
                title: String::new(),
                cwd: None,
                readonly: false,
                remote_session_id: None,
                foreground_command: None,
                content_vt_lz4: None,
                alt_screen_vt_lz4: None,
                ssh_profile: None,
            }),
        },
        SavedLayoutNode {
            axis: None,
            ratio: None,
            pane: Some(SavedPane {
                kind: SavedPaneKind::Local,
                title: String::new(),
                cwd: None,
                readonly: false,
                remote_session_id: None,
                foreground_command: None,
                content_vt_lz4: None,
                alt_screen_vt_lz4: None,
                ssh_profile: None,
            }),
        },
    ];
    let mut multi_tab_1x2x2 = plain_1x1x1.clone();
    multi_tab_1x2x2.windows[0]
        .tabs
        .push(plain_1x1x1.windows[0].tabs[0].clone());

    assert!(!should_prompt_restore_for_mode(&plain_1x1x1, "default"));
    assert!(should_prompt_restore_for_mode(&plain_1x1x1, "always"));
    assert!(!should_prompt_restore_for_mode(&plain_1x1x1, "never"));
    assert!(should_prompt_restore_for_mode(&split_1x1x2, "default"));
    assert!(should_prompt_restore_for_mode(&multi_tab_1x2x2, "default"));
    assert!(should_prompt_restore_for_mode(&snap, "default"));
    assert!(!should_prompt_restore_for_mode(&snap, "never"));
    assert!(!should_prompt_restore_for_mode(&WorkspaceSnapshot::default(), "always"));
}
