use phantom_config::ghostty::{
    GHOSTTY_DEFAULT_KEYBINDS, GHOSTTY_KNOWN_ACTIONS, GHOSTTY_KNOWN_KEYS, apply_ghostty_cli_args,
    apply_ghostty_config_str, explain_ghostty_key, format_ghostty_default_config,
    is_known_ghostty_action, validate_config_file, validate_ghostty_config_str,
};
use phantom_config::themes::{
    RgbColor, builtin_themes, catppuccin_mocha, list_available_themes, resolve_theme,
};
use phantom_config::{Config, CursorShape};

#[test]
fn default_config_matches_ghostty_defaults() {
    let cfg = Config::default();
    assert_eq!(cfg.font_family, "");
    let expected_size = if cfg!(target_os = "macos") {
        13.0
    } else {
        12.0
    };
    assert_eq!(cfg.font_size, expected_size);
    assert_eq!(cfg.theme.name, "ghostty");
    assert_eq!(cfg.theme.background, RgbColor::new(0x28, 0x2c, 0x34));
    assert_eq!(cfg.theme.foreground, RgbColor::new(0xff, 0xff, 0xff));
    assert_eq!(cfg.theme.cursor, RgbColor::new(0xff, 0xff, 0xff));

    let expected_palette = [
        "#1d1f21", "#cc6666", "#b5bd68", "#f0c674", "#81a2be", "#b294bb", "#8abeb7", "#c5c8c6",
        "#666666", "#d54e53", "#b9ca4a", "#e7c547", "#7aa6da", "#c397d8", "#70c0b1", "#eaeaea",
    ];
    for (idx, hex) in expected_palette.iter().enumerate() {
        assert_eq!(cfg.theme.palette[idx].to_hex(), *hex, "palette[{idx}]");
    }

    assert_eq!(cfg.padding_x, 2.0);
    assert_eq!(cfg.padding_y, 2.0);
    assert_eq!(cfg.cursor_style, CursorShape::Block);
    assert!(cfg.cursor_blink);
    assert_eq!(cfg.opacity, 1.0);
    assert!(cfg.shell_integration);

    assert_eq!(
        cfg.keybindings.get("cmd+k").map(String::as_str),
        Some("clear_screen")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+shift+k").map(String::as_str),
        Some("session_switcher")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+shift+,").map(String::as_str),
        Some("reload_config")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+q").map(String::as_str),
        Some("quit")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+shift+p").map(String::as_str),
        Some("toggle_command_palette")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+w").map(String::as_str),
        Some("close_surface")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+d").map(String::as_str),
        Some("new_split:right")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+shift+d").map(String::as_str),
        Some("new_split:down")
    );
    assert_eq!(
        cfg.keybindings.get("cmd+f").map(String::as_str),
        Some("start_search")
    );
}

#[test]
fn ghostty_config_importer_maps_colors_and_font() {
    let raw = r##"
# Ghostty sample config
font-family = "Fira Code"
font-size = 15.5
theme = catppuccin-mocha
background = #101218
foreground = #e0e8ff
palette = 1=#ff3355
cursor-style = bar
cursor-style-blink = false
background-opacity = 0.92
custom-shader = shaders/crt.wgsl
window-padding-x = 4,8
window-padding-y = 6,10
shell-integration = none
command = /bin/zsh
"##;
    let mut cfg = Config::default();
    apply_ghostty_config_str(raw, &mut cfg);
    assert_eq!(cfg.font_family, "Fira Code");
    assert_eq!(cfg.font_size, 15.5);
    assert_eq!(cfg.theme.name, "catppuccin-mocha");
    assert_eq!(cfg.theme.background, RgbColor::new(0x10, 0x12, 0x18));
    assert_eq!(cfg.theme.foreground, RgbColor::new(0xe0, 0xe8, 0xff));
    assert_eq!(cfg.theme.palette[1], RgbColor::new(0xff, 0x33, 0x55));
    assert_eq!(cfg.cursor_style, CursorShape::Bar);
    assert!(!cfg.cursor_blink);
    assert!((cfg.opacity - 0.92).abs() < 1e-5);
    assert_eq!(cfg.custom_shader_path.as_deref(), Some("shaders/crt.wgsl"));
    assert_eq!(cfg.padding_x, 4.0);
    assert_eq!(cfg.padding_y, 6.0);
    assert!(!cfg.shell_integration);
    assert_eq!(cfg.shell.as_deref(), Some("/bin/zsh"));

    let mut cfg2 = Config::default();
    apply_ghostty_config_str("theme = TokyoNight Night\n", &mut cfg2);
    assert_eq!(
        cfg2.theme.name.to_ascii_lowercase().replace([' ', '_'], "-"),
        "tokyonight-night"
    );
    assert_eq!(cfg2.theme.background, RgbColor::new(0x1a, 0x1b, 0x26));
    assert_eq!(
        cfg2.theme.selection_fg,
        Some(RgbColor::new(0xc0, 0xca, 0xf5))
    );
    assert_eq!(
        cfg2.theme.cursor_text,
        Some(RgbColor::new(0x1a, 0x1b, 0x26))
    );
}

#[test]
fn minimal_toml_named_theme_resolves_full_palette() {
    let dir = std::env::temp_dir().join(format!("phantom-theme-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("config.toml");
    std::fs::write(&path, "[theme]\nname = \"catppuccin-mocha\"\n").unwrap();

    let cfg = Config::load_from_path(&path).unwrap();
    assert_eq!(cfg.theme, catppuccin_mocha());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn toml_roundtrip_and_hot_reload() {
    let dir = std::env::temp_dir().join(format!("phantom-cfg-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("config.toml");

    let mut cfg = Config {
        font_size: 16.0,
        ..Default::default()
    };
    cfg.save_to_path(&path).unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let _watcher = phantom_config::watcher::ConfigWatcher::start(path.clone(), move |updated| {
        let _ = tx.send(updated);
    })
    .unwrap();

    std::thread::sleep(std::time::Duration::from_millis(250));
    cfg.font_size = 18.0;
    cfg.save_to_path(&path).unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut saw_18 = false;
    while std::time::Instant::now() < deadline {
        if let Ok(reloaded) = rx.recv_timeout(std::time::Duration::from_millis(500))
            && (reloaded.font_size - 18.0).abs() < f32::EPSILON
        {
            saw_18 = true;
            break;
        }
    }
    assert!(
        saw_18,
        "watcher should emit updated config with font_size=18.0"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn all_211_ghostty_keys_are_recognized_and_unknown_reported() {
    assert_eq!(GHOSTTY_KNOWN_KEYS.len(), 211);
    let mut cfg = Config::default();
    let mut all_lines = String::new();
    for key in GHOSTTY_KNOWN_KEYS {
        all_lines.push_str(key);
        all_lines.push_str(" = \n");
    }
    all_lines.push_str("scrollback-limit = 4096\n");
    apply_ghostty_config_str(&all_lines, &mut cfg);
    assert!(
        cfg.ghostty_unknown_keys.is_empty(),
        "unexpected unknown keys: {:?}",
        cfg.ghostty_unknown_keys
    );
    assert_eq!(cfg.scrollback_lines, 4096);

    apply_ghostty_config_str("not-a-real-option = 1\n", &mut cfg);
    assert_eq!(cfg.ghostty_unknown_keys, vec!["not-a-real-option"]);
}

#[test]
fn ghostty_native_file_includes_cycles_and_optional_work() {
    let dir = std::env::temp_dir().join(format!("phantom-inc-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let sub = dir.join("sub.conf");
    let main = dir.join("config");
    std::fs::write(
        &sub,
        format!(
            "background = #112233\nfont-size = 17\nconfig-file = {}\n",
            main.display()
        ),
    )
    .unwrap();
    std::fs::write(
        &main,
        "font-family = Menlo\nconfig-file = sub.conf\nconfig-file = ?missing.conf\n",
    )
    .unwrap();

    let cfg = Config::load_from_path(&main).unwrap();
    assert_eq!(cfg.font_family, "Menlo");
    assert_eq!(cfg.theme.background, RgbColor::new(0x11, 0x22, 0x33));
    assert_eq!(cfg.font_size, 17.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ghostty_adaptive_external_theme_and_256_palette_precedence_work() {
    let dir = std::env::temp_dir().join(format!("phantom-ext-theme-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let custom_theme = dir.join("my-theme");
    std::fs::write(
        &custom_theme,
        "background = #121314\nforeground = #ddeeff\ncursor-text = #010203\nselection-foreground = #fefefe\nbold-color = #ffaa00\npalette = 200=#123456\n",
    )
    .unwrap();

    let mut cfg_light = Config::default();
    apply_ghostty_config_str(
        "window-theme = light\ntheme = dark:catppuccin-mocha,light:nord\n",
        &mut cfg_light,
    );
    assert_eq!(cfg_light.theme.name, "nord");

    let cfg_path = dir.join("config.ghostty");
    std::fs::write(
        &cfg_path,
        "theme = my-theme\nbackground = #223344\npalette = 201=#abcdef\n",
    )
    .unwrap();
    let cfg = Config::load_from_path(&cfg_path).unwrap();
    assert_eq!(cfg.theme.name, "my-theme");
    assert_eq!(cfg.theme.background, RgbColor::new(0x22, 0x33, 0x44));
    assert_eq!(cfg.theme.cursor_text, Some(RgbColor::new(0x01, 0x02, 0x03)));
    assert_eq!(
        cfg.theme.selection_fg,
        Some(RgbColor::new(0xfe, 0xfe, 0xfe))
    );
    assert_eq!(cfg.theme.bold_color, Some(RgbColor::new(0xff, 0xaa, 0x00)));
    assert_eq!(
        cfg.theme.palette_color(200),
        Some(RgbColor::new(0x12, 0x34, 0x56))
    );
    assert_eq!(
        cfg.theme.palette_color(201),
        Some(RgbColor::new(0xab, 0xcd, 0xef))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ghostty_keybinds_env_metrics_window_and_behavior_options_parse() {
    let raw = r#"
keybind = clear
keybind = super+shift+x=new_split:left
keybind = global:unconsumed:ctrl+alt+t=new_tab
keybind = super+d=unbind
env = FOO=bar
env = BAZ=qux
env = FOO=baz
adjust-cell-height = 10%
adjust-cell-width = -2
window-width = 120
window-height = 40
window-show-tab-bar = always
macos-option-as-alt = left
unfocused-split-opacity = 0.65
split-divider-color = #f7768e
copy-on-select = clipboard
mouse-scroll-multiplier = precision:1,discrete:5
scroll-to-bottom = no-keystroke,output
"#;
    let mut cfg = Config::default();
    apply_ghostty_config_str(raw, &mut cfg);

    assert!(cfg.keybinds_cleared);
    assert_eq!(
        cfg.keybindings.get("shift+super+x").map(String::as_str),
        Some("new_split:left")
    );
    assert!(!cfg.keybindings.contains_key("super+d"));
    let g = cfg
        .keybind_rules
        .iter()
        .find(|r| r.trigger == "ctrl+alt+t")
        .unwrap();
    assert!(g.global && g.unconsumed && g.action == "new_tab");

    assert_eq!(
        cfg.env,
        vec![("BAZ".into(), "qux".into()), ("FOO".into(), "baz".into())]
    );
    assert_eq!(cfg.adjust_cell_height.percent, 10.0);
    assert_eq!(cfg.adjust_cell_width.px, -2.0);
    assert_eq!(cfg.window_width, 120);
    assert_eq!(cfg.window_height, 40);
    assert_eq!(cfg.window_show_tab_bar, "always");
    assert_eq!(cfg.macos_option_as_alt, "left");
    assert!((cfg.unfocused_split_opacity - 0.65).abs() < 1e-5);
    assert_eq!(
        cfg.split_divider_color,
        Some(RgbColor::new(0xf7, 0x76, 0x8e))
    );
    assert_eq!(cfg.copy_on_select, "clipboard");
    assert!((cfg.mouse_scroll_multiplier - 5.0).abs() < 1e-5);
    assert!(!cfg.scroll_to_bottom_on_keystroke);
    assert!(cfg.scroll_to_bottom_on_output);
}

#[test]
fn ghostty_syntax_config_hot_reload_works() {
    let dir = std::env::temp_dir().join(format!("phantom-gcfg-watch-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("config");
    std::fs::write(&path, "font-size = 14\nwindow-show-tab-bar = auto\n").unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let _watcher = phantom_config::watcher::ConfigWatcher::start(path.clone(), move |updated| {
        let _ = tx.send(updated);
    })
    .unwrap();

    std::thread::sleep(std::time::Duration::from_millis(250));
    std::fs::write(&path, "font-size = 19\nwindow-show-tab-bar = always\n").unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut saw_19 = false;
    while std::time::Instant::now() < deadline {
        if let Ok(reloaded) = rx.recv_timeout(std::time::Duration::from_millis(500))
            && (reloaded.font_size - 19.0).abs() < f32::EPSILON
            && reloaded.window_show_tab_bar == "always"
        {
            saw_19 = true;
            break;
        }
    }
    assert!(
        saw_19,
        "watcher should emit updated Ghostty config with font-size=19"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ghostty_fonts_and_text_options_parse_into_typed_fields() {
    let raw = r#"
font-family-bold = JetBrains Mono Bold
font-family-italic = Victor Mono Italic
font-family-bold-italic = Victor Mono Bold Italic
font-style = Regular
font-style-bold = Heavy
font-style-italic = false
font-style-bold-italic = Bold Oblique
font-synthetic-style = no-italic
font-variation = wght=550
font-variation-bold = wght=750
font-variation-italic = slnt=-10
font-variation-bold-italic = wdth=90
font-codepoint-map = U+E000-U+F8FF=Symbols Nerd Font
clipboard-codepoint-map = U+2500=U+002D
font-shaping-break = no-cursor
alpha-blending = linear
adjust-underline-position = 2
adjust-underline-thickness = 15%
adjust-strikethrough-position = -1
adjust-strikethrough-thickness = 10%
adjust-overline-position = 3
adjust-overline-thickness = 5%
adjust-cursor-thickness = 2
adjust-cursor-height = 10%
adjust-box-thickness = 1
adjust-icon-height = -5%
grapheme-width-method = legacy
freetype-load-flags = no-autohint,monochrome
"#;
    assert!(validate_ghostty_config_str(raw).is_empty());
    let mut cfg = Config::default();
    apply_ghostty_config_str(raw, &mut cfg);

    assert_eq!(cfg.font_family_bold.as_deref(), Some("JetBrains Mono Bold"));
    assert_eq!(cfg.font_family_italic.as_deref(), Some("Victor Mono Italic"));
    assert_eq!(
        cfg.font_family_bold_italic.as_deref(),
        Some("Victor Mono Bold Italic")
    );
    assert_eq!(cfg.font_style, "Regular");
    assert_eq!(cfg.font_style_bold, "Heavy");
    assert_eq!(cfg.font_style_italic, "false");
    assert_eq!(cfg.font_style_bold_italic, "Bold Oblique");
    assert_eq!(cfg.font_synthetic_style, vec!["bold", "bold-italic"]);
    assert_eq!(cfg.font_variation, vec![("wght".into(), 550.0)]);
    assert_eq!(cfg.font_variation_bold, vec![("wght".into(), 750.0)]);
    assert_eq!(cfg.font_variation_italic, vec![("slnt".into(), -10.0)]);
    assert_eq!(cfg.font_variation_bold_italic, vec![("wdth".into(), 90.0)]);
    assert_eq!(
        cfg.font_codepoint_map,
        vec![("U+E000-U+F8FF".into(), "Symbols Nerd Font".into())]
    );
    assert_eq!(
        cfg.clipboard_codepoint_map,
        vec![("U+2500".into(), "U+002D".into())]
    );
    assert!(cfg.font_shaping_break.is_empty());
    assert_eq!(cfg.alpha_blending, "linear");
    assert_eq!(cfg.adjust_underline_position.px, 2.0);
    assert_eq!(cfg.adjust_underline_thickness.percent, 15.0);
    assert_eq!(cfg.adjust_strikethrough_position.px, -1.0);
    assert_eq!(cfg.adjust_strikethrough_thickness.percent, 10.0);
    assert_eq!(cfg.adjust_overline_position.px, 3.0);
    assert_eq!(cfg.adjust_overline_thickness.percent, 5.0);
    assert_eq!(cfg.adjust_cursor_thickness.px, 2.0);
    assert_eq!(cfg.adjust_cursor_height.percent, 10.0);
    assert_eq!(cfg.adjust_box_thickness.px, 1.0);
    assert_eq!(cfg.adjust_icon_height.percent, -5.0);
    assert_eq!(cfg.grapheme_width_method, "legacy");
    assert_eq!(cfg.freetype_load_flags, vec!["hinting", "monochrome", "light"]);
}

#[test]
fn ghostty_colors_padding_window_mouse_clipboard_quick_terminal_parse() {
    let raw = r#"
bold-color = bright
background-image = /tmp/wall.png
background-image-opacity = 0.4
background-image-position = bottom-right
background-image-fit = cover
background-image-repeat = true
background-opacity-cells = true
palette-generate = true
palette-harmonious = true
selection-word-chars =  	-_
window-padding-x = 4,12
window-padding-y = 6,14
window-padding-color = extend-always
window-inherit-working-directory = false
tab-inherit-working-directory = false
split-inherit-working-directory = false
window-inherit-font-size = false
window-subtitle = working-directory
window-colorspace = display-p3
window-save-state = always
window-step-resize = true
window-new-tab-position = end
window-titlebar-background = #102030
window-titlebar-foreground = #f0e0d0
drag-handle = never
resize-overlay = always
resize-overlay-position = top-left
resize-overlay-duration = 1s 250ms
initial-window = false
undo-timeout = 2m
quit-after-last-window-closed-delay = 250ms
split-preserve-zoom = navigation
scrollbar = never
cursor-click-to-move = false
mouse-shift-capture = always
right-click-action = copy-or-paste
middle-click-action = clipboard-paste
click-repeat-interval = 400
clipboard-read = allow
clipboard-write = deny
clipboard-write-limit-bytes = unlimited
clipboard-paste-bracketed-safe = false
link-url = false
link-osc8 = false
link-previews = osc8
quick-terminal-position = bottom
quick-terminal-screen = mouse
quick-terminal-animation-duration = 0.35
quick-terminal-autohide = false
quick-terminal-space-behavior = remain
quick-terminal-keyboard-interactivity = exclusive
"#;
    assert_eq!(validate_ghostty_config_str(raw), Vec::<String>::new());
    let mut cfg = Config::default();
    apply_ghostty_config_str(raw, &mut cfg);

    assert!(cfg.bold_is_bright);
    assert_eq!(cfg.theme.bold_color, None);
    assert_eq!(cfg.background_image.as_deref(), Some("/tmp/wall.png"));
    assert!((cfg.background_image_opacity - 0.4).abs() < 1e-5);
    assert_eq!(cfg.background_image_position, "bottom-right");
    assert_eq!(cfg.background_image_fit, "cover");
    assert!(cfg.background_image_repeat);
    assert!(cfg.background_opacity_cells);
    assert!(cfg.palette_generate);
    assert!(cfg.palette_harmonious);
    assert_eq!(cfg.selection_word_chars, " \t-_");

    assert_eq!(cfg.padding_left, 4.0);
    assert_eq!(cfg.padding_right, 12.0);
    assert_eq!(cfg.padding_x, 4.0);
    assert_eq!(cfg.padding_top, 6.0);
    assert_eq!(cfg.padding_bottom, 14.0);
    assert_eq!(cfg.padding_y, 6.0);
    assert_eq!(cfg.window_padding_color, "extend-always");
    assert!(!cfg.window_inherit_working_directory);
    assert!(!cfg.tab_inherit_working_directory);
    assert!(!cfg.split_inherit_working_directory);
    assert!(!cfg.window_inherit_font_size);
    assert_eq!(cfg.window_subtitle, "working-directory");
    assert_eq!(cfg.window_colorspace, "display-p3");
    assert_eq!(cfg.window_save_state, "always");
    assert!(cfg.window_step_resize);
    assert_eq!(cfg.window_new_tab_position, "end");
    assert_eq!(
        cfg.window_titlebar_background,
        Some(RgbColor::new(0x10, 0x20, 0x30))
    );
    assert_eq!(
        cfg.window_titlebar_foreground,
        Some(RgbColor::new(0xf0, 0xe0, 0xd0))
    );
    assert_eq!(cfg.drag_handle, "never");
    assert_eq!(cfg.resize_overlay, "always");
    assert_eq!(cfg.resize_overlay_position, "top-left");
    assert_eq!(cfg.resize_overlay_duration_ms, 1250);
    assert!(!cfg.initial_window);
    assert_eq!(cfg.undo_timeout_ms, 120_000);
    assert_eq!(cfg.quit_after_last_window_closed_delay_ms, Some(1000));
    assert_eq!(cfg.split_preserve_zoom, vec!["navigation"]);
    assert_eq!(cfg.scrollbar, "never");

    assert!(!cfg.cursor_click_to_move);
    assert_eq!(cfg.mouse_shift_capture, "always");
    assert_eq!(cfg.right_click_action, "copy-or-paste");
    assert_eq!(cfg.middle_click_action, "clipboard-paste");
    assert_eq!(cfg.click_repeat_interval, 400);
    assert_eq!(cfg.clipboard_read, "allow");
    assert_eq!(cfg.clipboard_write, "deny");
    assert_eq!(cfg.clipboard_write_limit_bytes, usize::MAX);
    assert!(!cfg.clipboard_paste_bracketed_safe);
    assert!(!cfg.link_url);
    assert!(!cfg.link_osc8);
    assert_eq!(cfg.link_previews, "osc8");

    assert_eq!(cfg.quick_terminal_position, "bottom");
    assert_eq!(cfg.quick_terminal_screen, "mouse");
    assert!((cfg.quick_terminal_animation_duration - 0.35).abs() < 1e-5);
    assert!(!cfg.quick_terminal_autohide);
    assert_eq!(cfg.quick_terminal_space_behavior, "remain");
    assert_eq!(cfg.quick_terminal_keyboard_interactivity, "exclusive");

    // Switching bold-color from `bright` to explicit hex clears bold_is_bright.
    apply_ghostty_config_str("bold-color = #ffcc00\n", &mut cfg);
    assert!(!cfg.bold_is_bright);
    assert_eq!(cfg.theme.bold_color, Some(RgbColor::new(0xff, 0xcc, 0x00)));
}

#[test]
fn ghostty_vt_bell_shaders_macos_and_palette_entries_parse() {
    let raw = r#"
shell-integration-features = sudo,no-title,ssh-env
command-palette-entry = clear
command-palette-entry = title:"Split Right, Now",description:"Open split:right",action:new_split:right
osc-color-report-format = 8-bit
vt-kam-allowed = true
vt-window-resize-allowed = true
vt-xt-checksum-report = true
vt-xt-checksum-extension = no-negate,full
custom-shader = shaders/a.glsl
custom-shader = shaders/b.glsl
bell-features = audio,border,no-title
bell-audio-path = /tmp/ding.wav
bell-audio-volume = 0.75
app-notifications = no-config-reload
desktop-notifications = false
progress-style = false
enquiry-response = PHANTOM
notify-on-command-finish = unfocused
notify-on-command-finish-action = no-bell,notify
notify-on-command-finish-after = 10s
abnormal-command-exit-runtime = 500
input = raw:echo hi\n
title-report = true
image-storage-limit = 64000000
macos-titlebar-proxy-icon = hidden
macos-dock-drop-behavior = new-window
macos-hidden = always
macos-secure-input-indication = false
macos-icon = custom-style
macos-custom-icon = /tmp/icon.icns
macos-icon-frame = chrome
macos-icon-ghost-color = #abcdef
macos-icon-screen-color = #111111,#222222,#333333
macos-shortcuts = allow
"#;
    assert_eq!(validate_ghostty_config_str(raw), Vec::<String>::new());
    let mut cfg = Config::default();
    apply_ghostty_config_str(raw, &mut cfg);

    assert_eq!(
        cfg.shell_integration_features,
        vec!["cursor", "sudo", "ssh-env", "path"]
    );
    assert!(cfg.command_palette_cleared);
    assert_eq!(cfg.command_palette_entries.len(), 1);
    assert_eq!(cfg.command_palette_entries[0].title, "Split Right, Now");
    assert_eq!(
        cfg.command_palette_entries[0].description,
        "Open split:right"
    );
    assert_eq!(cfg.command_palette_entries[0].action, "new_split:right");
    assert_eq!(cfg.osc_color_report_format, "8-bit");
    assert!(cfg.vt_kam_allowed);
    assert!(cfg.vt_window_resize_allowed);
    assert!(cfg.vt_xt_checksum_report);
    assert_eq!(cfg.vt_xt_checksum_extension, vec!["attributes", "trim", "full"]);
    assert_eq!(
        cfg.custom_shader_paths,
        vec!["shaders/a.glsl", "shaders/b.glsl"]
    );
    assert_eq!(cfg.custom_shader_path.as_deref(), Some("shaders/b.glsl"));
    assert_eq!(cfg.bell_features, vec!["audio", "attention", "border"]);
    assert_eq!(cfg.bell_audio_path.as_deref(), Some("/tmp/ding.wav"));
    assert!((cfg.bell_audio_volume - 0.75).abs() < 1e-5);
    assert_eq!(cfg.app_notifications, vec!["clipboard-copy"]);
    assert!(!cfg.desktop_notifications);
    assert!(!cfg.progress_style);
    assert_eq!(cfg.enquiry_response, "PHANTOM");
    assert_eq!(cfg.notify_on_command_finish, "unfocused");
    assert_eq!(cfg.notify_on_command_finish_action, vec!["notify"]);
    assert_eq!(cfg.notify_on_command_finish_after_ms, 10_000);
    assert_eq!(cfg.abnormal_command_exit_runtime, 500);
    assert_eq!(cfg.input, vec!["raw:echo hi\\n"]);
    assert!(cfg.title_report);
    assert_eq!(cfg.image_storage_limit, 64_000_000);
    assert_eq!(cfg.macos_titlebar_proxy_icon, "hidden");
    assert_eq!(cfg.macos_dock_drop_behavior, "new-window");
    assert_eq!(cfg.macos_hidden, "always");
    assert!(!cfg.macos_secure_input_indication);
    assert_eq!(cfg.macos_icon, "custom-style");
    assert_eq!(cfg.macos_custom_icon.as_deref(), Some("/tmp/icon.icns"));
    assert_eq!(cfg.macos_icon_frame, "chrome");
    assert_eq!(
        cfg.macos_icon_ghost_color,
        Some(RgbColor::new(0xab, 0xcd, 0xef))
    );
    assert_eq!(
        cfg.macos_icon_screen_color,
        vec![
            RgbColor::new(0x11, 0x11, 0x11),
            RgbColor::new(0x22, 0x22, 0x22),
            RgbColor::new(0x33, 0x33, 0x33),
        ]
    );
    assert_eq!(cfg.macos_shortcuts, "allow");

    // Empty custom-shader clears both stacked list and single synced field.
    apply_ghostty_config_str("custom-shader = \n", &mut cfg);
    assert!(cfg.custom_shader_paths.is_empty());
    assert_eq!(cfg.custom_shader_path, None);
}

#[test]
fn ghostty_keybinds_sequences_tables_prefixes_remaps_and_actions() {
    assert_eq!(GHOSTTY_KNOWN_ACTIONS.len(), 88);
    assert!(is_known_ghostty_action("new_split:right"));
    assert!(is_known_ghostty_action("activate_key_table:resize"));
    assert!(is_known_ghostty_action("end_key_sequence"));
    assert!(!is_known_ghostty_action("definitely_not_an_action"));

    let raw = r#"
keybind = clear
keybind = ctrl+a>n=new_tab
keybind = chain=toggle_fullscreen
keybind = all:performable:ctrl+c=copy_to_clipboard
keybind = local:ctrl+l=clear_screen
keybind = resize/h=resize_split:left,10
keybind = resize/j=resize_split:down,10
keybind = super+/=toggle_command_palette
keybind = super+>=increase_font_size:1
key-remap = ctrl=super
key-remap = left_alt=right_ctrl
"#;
    assert_eq!(validate_ghostty_config_str(raw), Vec::<String>::new());
    let mut cfg = Config::default();
    apply_ghostty_config_str(raw, &mut cfg);

    let seq = cfg
        .keybind_rules
        .iter()
        .find(|r| r.trigger == "ctrl+a>n")
        .unwrap();
    assert_eq!(seq.sequence, vec!["ctrl+a", "n"]);
    assert_eq!(seq.action, "new_tab");
    assert_eq!(seq.chained_actions, vec!["toggle_fullscreen"]);
    assert_eq!(seq.key_table, None);

    let all_rule = cfg
        .keybind_rules
        .iter()
        .find(|r| r.trigger == "ctrl+c")
        .unwrap();
    assert!(all_rule.all && !all_rule.global && all_rule.performable);

    let local_rule = cfg
        .keybind_rules
        .iter()
        .find(|r| r.trigger == "ctrl+l")
        .unwrap();
    assert!(!local_rule.all && !local_rule.global);

    let tbl_rule = cfg
        .keybind_rules
        .iter()
        .find(|r| r.key_table.as_deref() == Some("resize") && r.trigger == "h")
        .unwrap();
    assert_eq!(tbl_rule.action, "resize_split:left,10");
    assert!(!cfg.keybindings.contains_key("h"));

    let slash = cfg
        .keybind_rules
        .iter()
        .find(|r| r.trigger == "super+/")
        .unwrap();
    assert_eq!(slash.key_table, None);
    assert_eq!(slash.action, "toggle_command_palette");

    let gt = cfg
        .keybind_rules
        .iter()
        .find(|r| r.trigger == "super+>")
        .unwrap();
    assert_eq!(gt.sequence, vec!["super+>"]);

    assert_eq!(
        cfg.key_remaps,
        vec![
            ("ctrl".into(), "super".into()),
            ("left_alt".into(), "right_ctrl".into()),
        ]
    );

    // Clearing a key table drops only rules in that table.
    apply_ghostty_config_str("keybind = resize/\n", &mut cfg);
    assert!(
        !cfg.keybind_rules
            .iter()
            .any(|r| r.key_table.as_deref() == Some("resize"))
    );
    assert!(cfg.keybind_rules.iter().any(|r| r.trigger == "ctrl+a>n"));

    // All 93 Ghostty default keybinds parse and validate cleanly.
    let joined_defaults = GHOSTTY_DEFAULT_KEYBINDS
        .iter()
        .map(|kb| format!("keybind = {kb}\n"))
        .collect::<String>();
    assert_eq!(GHOSTTY_DEFAULT_KEYBINDS.len(), 93);
    assert_eq!(
        validate_ghostty_config_str(&joined_defaults),
        Vec::<String>::new()
    );
    let mut def_kb_cfg = Config::default();
    apply_ghostty_config_str(&joined_defaults, &mut def_kb_cfg);
    assert!(def_kb_cfg.keybind_rules.iter().any(|r| {
        r.trigger == "super+=" && r.action == "increase_font_size:1"
    }));
    assert!(def_kb_cfg.keybind_rules.iter().any(|r| {
        r.trigger == "ctrl+super+=" && r.action == "equalize_splits"
    }));
    assert!(def_kb_cfg.keybind_rules.iter().any(|r| {
        r.trigger == "super++" && r.action == "increase_font_size:1"
    }));
}

#[test]
fn ghostty_cli_args_validation_introspection_and_docs() {
    // Default config output contains all 211 keys and passes validation cleanly.
    let defaults = format_ghostty_default_config();
    assert_eq!(validate_ghostty_config_str(&defaults), Vec::<String>::new());
    for key in GHOSTTY_KNOWN_KEYS {
        assert!(
            defaults.lines().any(|l| l.starts_with(&format!("{key} = "))),
            "default output missing key '{key}'"
        );
        assert!(
            explain_ghostty_key(key).is_some(),
            "missing docs for key '{key}'"
        );
    }
    assert!(explain_ghostty_key("scrollback-limit").is_some());
    assert!(explain_ghostty_key("no-such-key").is_none());

    // Exact parity check against Ghostty 1.4.0 when installed on macOS.
    let ghostty_bin = std::path::Path::new("/Applications/Ghostty.app/Contents/MacOS/ghostty");
    if cfg!(target_os = "macos") && ghostty_bin.exists() {
        let out = std::process::Command::new(ghostty_bin)
            .args(["+show-config", "--default"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let expected = String::from_utf8(out.stdout).unwrap();
        assert_eq!(defaults, expected);
    }

    // format_ghostty_changes_only returns empty for default config and only changed fields otherwise.
    let def_cfg = Config::default();
    assert_eq!(def_cfg.format_ghostty_changes_only(), "");

    let mut cfg = Config::default();
    let args = vec![
        "+show-config".to_string(),
        "--font-family=JetBrains Mono".to_string(),
        "--font-family=Symbols Nerd Font".to_string(),
        "--font-size=16".to_string(),
        "--window-padding-x=4,8".to_string(),
        "--bold-color=bright".to_string(),
        "--custom-shader=first.glsl".to_string(),
        "--custom-shader=second.glsl".to_string(),
    ];
    apply_ghostty_cli_args(&args, &mut cfg).unwrap();
    assert_eq!(cfg.font_family, "JetBrains Mono");
    assert_eq!(cfg.font_family_fallbacks, vec!["Symbols Nerd Font"]);
    assert_eq!(cfg.font_size, 16.0);
    assert_eq!(cfg.padding_left, 4.0);
    assert_eq!(cfg.padding_right, 8.0);
    assert!(cfg.bold_is_bright);
    assert_eq!(cfg.custom_shader_paths, vec!["first.glsl", "second.glsl"]);
    assert_eq!(cfg.custom_shader_path.as_deref(), Some("second.glsl"));

    let changes = cfg.format_ghostty_changes_only();
    assert!(changes.contains("font-family = JetBrains Mono\n"));
    assert!(changes.contains("font-family = Symbols Nerd Font\n"));
    assert!(changes.contains("font-size = 16\n"));
    assert!(changes.contains("window-padding-x = 4,8\n"));
    assert!(changes.contains("bold-color = bright\n"));
    assert!(changes.contains("custom-shader = first.glsl\n"));
    assert!(changes.contains("custom-shader = second.glsl\n"));
    assert!(!changes.contains("window-padding-y ="));

    // All 211 keys accepted as `--<key>=` CLI flags.
    let empty_flags: Vec<String> = GHOSTTY_KNOWN_KEYS
        .iter()
        .map(|k| format!("--{k}="))
        .collect();
    let mut cfg_all = Config::default();
    assert!(apply_ghostty_cli_args(&empty_flags, &mut cfg_all).is_ok());

    // Invalid flags/values return errors without partially mutating cfg (even after valid flags).
    let before = cfg.clone();
    let bad_args = vec![
        "--font-size=24".to_string(),
        "--bogus-option=1".to_string(),
        "--background=notacolor".to_string(),
        "--font-size".to_string(),
    ];
    let errs = apply_ghostty_cli_args(&bad_args, &mut cfg).unwrap_err();
    assert_eq!(errs.len(), 3);
    assert_eq!(cfg, before);

    // validate_ghostty_config_str catches syntax, unknown key, color, enum, bool, duration, action errors.
    let bad_cfg = r#"
missing_equals
not-a-key = 1
background = xyz
cursor-style = triangle
vt-kam-allowed = maybe
undo-timeout = 5fortnights
keybind = ctrl+a=made_up_action
"#;
    let val_errs = validate_ghostty_config_str(bad_cfg);
    assert_eq!(val_errs.len(), 7, "got: {val_errs:?}");
}

#[test]
fn validate_config_file_checks_includes_cycles_and_toml() {
    let dir = std::env::temp_dir().join(format!("phantom-val-file-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let bad_sub = dir.join("bad_sub.conf");
    let main = dir.join("config");
    std::fs::write(
        &bad_sub,
        format!("background = #zzzzzz\nconfig-file = {}\n", main.display()),
    )
    .unwrap();
    std::fs::write(
        &main,
        "config-file = bad_sub.conf\nconfig-file = ?optional_missing.conf\nconfig-file = required_missing.conf\n",
    )
    .unwrap();

    let errs = validate_config_file(&main);
    assert_eq!(errs.len(), 2, "got: {errs:?}");
    assert!(errs.iter().any(|e| e.contains("invalid color")));
    assert!(errs.iter().any(|e| e.contains("required_missing.conf")));

    let good_toml = dir.join("config.toml");
    std::fs::write(&good_toml, "font_size = 15.0\n").unwrap();
    assert!(validate_config_file(&good_toml).is_empty());

    let bad_toml = dir.join("broken.toml");
    std::fs::write(&bad_toml, "font_size = [not a float").unwrap();
    assert_eq!(validate_config_file(&bad_toml).len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn config_default_files_false_and_theme_listing_and_serde_compat() {
    let dir = std::env::temp_dir().join(format!("phantom-layer-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let base = dir.join("base");
    let sub = dir.join("sub");
    let override_cfg = dir.join("override");
    std::fs::write(&base, "font-size = 20\nbackground = #112233\n").unwrap();
    std::fs::write(&sub, "config-default-files = false\n").unwrap();
    std::fs::write(
        &override_cfg,
        format!(
            "foreground = #abcdef\nconfig-file = {}\n",
            sub.display()
        ),
    )
    .unwrap();

    let layered = Config::load_from_layered_paths(&[base, override_cfg]);
    assert!(!layered.config_default_files);
    assert_eq!(
        layered.font_size,
        Config::default().font_size,
        "lower-precedence base should be discarded when config-default-files = false"
    );
    assert_eq!(layered.theme.background, Config::default().theme.background);
    assert_eq!(layered.theme.foreground, RgbColor::new(0xab, 0xcd, 0xef));

    let _ = std::fs::remove_dir_all(&dir);

    let available = list_available_themes();
    for builtin in builtin_themes() {
        assert!(
            available
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&builtin.name)),
            "missing builtin theme '{}'",
            builtin.name
        );
    }
    let mut sorted = available.clone();
    sorted.sort_by_key(|a| a.to_ascii_lowercase());
    assert_eq!(available, sorted);

    // Backwards-compat TOML deserialization without any new fields.
    let legacy: Config = toml::from_str("font_size = 14.5\npadding_x = 8.0\n").unwrap();
    assert_eq!(legacy.font_size, 14.5);
    assert_eq!(legacy.padding_x, 8.0);
    assert!(!legacy.bold_is_bright);
    assert!(legacy.custom_shader_paths.is_empty());
    assert!(legacy.key_remaps.is_empty());

    let tn = resolve_theme("TokyoNight Night", None, true).expect("TokyoNight Night theme");
    assert_eq!(tn.selection_fg, Some(RgbColor::new(0xc0, 0xca, 0xf5)));
    assert_eq!(tn.cursor_text, Some(RgbColor::new(0x1a, 0x1b, 0x26)));
}

#[test]
fn ghostty_v14_parity_blur_links_quick_size_fullscreen_and_clearing() {
    let raw = r#"
background-blur = macos-glass-regular
background-image-position = center-center
fullscreen = non-native-padded-notch
scroll-to-bottom = true
custom-shader-animation = always
link = regex:https?://\S+=open
link = regex:GH-[0-9]+=text:issue
quick-terminal-size = 50%,400px
clipboard-codepoint-map = U+2500-U+2502=U+002D
clipboard-codepoint-map = U+2014=--
selection-foreground = cell-foreground
cursor-color = cell-background
font-feature = liga,calt
font-variation = wght=600
env = A=1
command-palette-entry = title:"Test",action:clear_screen
custom-shader = a.glsl
palette = 200=#112233
"#;
    let errs = validate_ghostty_config_str(raw);
    assert!(errs.is_empty(), "unexpected errors: {errs:?}");
    let mut cfg = Config::default();
    apply_ghostty_config_str(raw, &mut cfg);

    assert!(cfg.background_blur);
    assert_eq!(cfg.background_blur_style, "macos-glass-regular");
    assert_eq!(cfg.background_image_position, "center-center");
    assert!(cfg.fullscreen);
    assert!(cfg.scroll_to_bottom_on_keystroke);
    assert!(cfg.scroll_to_bottom_on_output);
    assert!(cfg.custom_shader_animation);
    assert_eq!(
        cfg.custom_links,
        vec!["regex:https?://\\S+=open", "regex:GH-[0-9]+=text:issue"]
    );
    assert_eq!(cfg.quick_terminal_size, "50%,400px");
    assert_eq!(
        cfg.parsed_clipboard_codepoint_map(),
        vec![
            (0x2500, 0x2502, "-".into()),
            (0x2014, 0x2014, "--".into()),
        ]
    );
    assert!(explain_ghostty_key("link").is_some());
    assert!(explain_ghostty_key("quick-terminal-size").is_some());

    // Blur variants: glass-clear, radius, zero, false.
    apply_ghostty_config_str("background-blur = macos-glass-clear\n", &mut cfg);
    assert!(cfg.background_blur);
    assert_eq!(cfg.background_blur_style, "macos-glass-clear");
    apply_ghostty_config_str("background-blur = 25\n", &mut cfg);
    assert!(cfg.background_blur);
    assert_eq!(cfg.background_blur_style, "25");
    apply_ghostty_config_str("background-blur = 0\n", &mut cfg);
    assert!(!cfg.background_blur);
    assert_eq!(cfg.background_blur_style, "0");

    // Empty assignments reset all repeatable lists.
    let clears = r#"
font-feature = 
font-variation = 
env = 
link = 
command-palette-entry = 
custom-shader = 
clipboard-codepoint-map = 
quick-terminal-size = 
palette = 
"#;
    apply_ghostty_config_str(clears, &mut cfg);
    assert!(cfg.font_features.is_empty());
    assert!(cfg.font_variation.is_empty());
    assert!(cfg.env.is_empty());
    assert!(cfg.custom_links.is_empty());
    assert!(cfg.command_palette_entries.is_empty());
    assert!(cfg.custom_shader_paths.is_empty());
    assert!(cfg.custom_shader_path.is_none());
    assert!(cfg.clipboard_codepoint_map.is_empty());
    assert!(cfg.quick_terminal_size.is_empty());
    assert!(cfg.theme.palette_ext.is_empty());

    // Invalid blur, quick-terminal-size, and clipboard-codepoint-map rejected.
    let bad = r#"
background-blur = 999
background-blur = macos-glass-invalid
quick-terminal-size = 400
quick-terminal-size = -10%
quick-terminal-size = 10%,20%,30%
clipboard-codepoint-map = U+2502-U+2500=U+002D
clipboard-codepoint-map = notacodepoint=x
clipboard-codepoint-map = U+2500=U+ZZZZ
"#;
    assert_eq!(validate_ghostty_config_str(bad).len(), 8);

    // TOML backwards compatibility for newly added fields.
    let legacy: Config = toml::from_str("font_size = 14.0\n").unwrap();
    assert_eq!(legacy.background_blur_style, "false");
    assert!(legacy.quick_terminal_size.is_empty());
    assert!(legacy.custom_links.is_empty());

    // format_ghostty_changes_only emits new fields exactly once.
    let mut changed = Config::default();
    apply_ghostty_config_str(
        "background-blur = macos-glass-regular\nlink = regex:foo=open\nquick-terminal-size = 40%\n",
        &mut changed,
    );
    let diff = changed.format_ghostty_changes_only();
    assert_eq!(diff.matches("background-blur = macos-glass-regular\n").count(), 1);
    assert_eq!(diff.matches("link = regex:foo=open\n").count(), 1);
    assert_eq!(diff.matches("quick-terminal-size = 40%\n").count(), 1);
}

#[test]
fn quit_after_last_window_closed_defaults_true_and_allows_false_override() {
    let mut cfg = Config::default();
    assert!(cfg.quit_after_last_window_closed);

    apply_ghostty_config_str("quit-after-last-window-closed = false\n", &mut cfg);
    assert!(!cfg.quit_after_last_window_closed);
    assert!(
        cfg.format_ghostty_changes_only()
            .contains("quit-after-last-window-closed = false\n")
    );

    apply_ghostty_config_str("quit-after-last-window-closed = \n", &mut cfg);
    assert!(cfg.quit_after_last_window_closed);

    let legacy: Config = toml::from_str("font_size = 14.0\n").unwrap();
    assert!(legacy.quit_after_last_window_closed);
}

#[test]
fn persist_font_settings_updates_ghostty_and_toml_cleanly() {
    let dir = std::env::temp_dir().join(format!(
        "phantom-persist-font-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);

    // 1. Ghostty-syntax: create, update preserving comments/other keys/fallbacks, reset layering.
    let base_ghostty = dir.join("ghostty-base");
    std::fs::write(&base_ghostty, "font-family = Menlo\ntheme = TokyoNight Night\n").unwrap();

    let phantom_cfg = dir.join("config");
    Config::persist_font_settings(&phantom_cfg, Some("Fira Code"), Some(14.5)).unwrap();
    let created = std::fs::read_to_string(&phantom_cfg).unwrap();
    assert_eq!(created, "font-family = Fira Code\nfont-size = 14.5\n");

    std::fs::write(
        &phantom_cfg,
        "# user comment\ntheme = nord\nfont-family = \nfont-family = Menlo\nfont-family = Symbols Nerd Font Mono\nfont-size = 12\nfont-size = 13\n",
    )
    .unwrap();
    Config::persist_font_settings(&phantom_cfg, Some("SF Mono"), Some(15.0)).unwrap();
    let updated = std::fs::read_to_string(&phantom_cfg).unwrap();
    assert!(updated.contains("# user comment\n"));
    assert!(updated.contains("theme = nord\n"));
    assert!(updated.contains("font-family = SF Mono\n"));
    assert!(updated.contains("font-family = Symbols Nerd Font Mono\n"));
    assert!(!updated.contains("font-family = Menlo\n"));
    assert_eq!(updated.matches("font-size = 15\n").count(), 1);
    assert!(!updated.contains("font-size = 12"));

    // Resetting font-family emits empty override and clears fallbacks, overriding base config.
    Config::persist_font_settings(&phantom_cfg, Some(""), None).unwrap();
    let reset_raw = std::fs::read_to_string(&phantom_cfg).unwrap();
    assert_eq!(reset_raw.matches("font-family =").count(), 1);
    assert!(!reset_raw.contains("Symbols Nerd Font Mono"));
    let layered = Config::load_from_layered_paths(&[base_ghostty, phantom_cfg]);
    assert_eq!(layered.font_family, "");
    assert!(layered.font_family_fallbacks.is_empty());
    assert_eq!(layered.font_size, 15.0);
    assert_eq!(layered.theme.name, "nord");

    // 2. TOML: update top-level keys before [theme], preserving comments and tables.
    let toml_path = dir.join("config.toml");
    std::fs::write(
        &toml_path,
        "# top comment\nfont_size = 12.0\n\n[theme]\nname = \"catppuccin-mocha\"\n",
    )
    .unwrap();
    Config::persist_font_settings(&toml_path, Some("JetBrains \"Mono\""), Some(14.0)).unwrap();
    let cfg_int = Config::load_from_path(&toml_path).unwrap();
    assert_eq!(cfg_int.font_family, "JetBrains \"Mono\"");
    assert_eq!(cfg_int.font_size, 14.0);
    assert_eq!(cfg_int.theme.name, "catppuccin-mocha");

    Config::persist_font_settings(&toml_path, Some("Menlo"), Some(13.5)).unwrap();
    let cfg_frac = Config::load_from_path(&toml_path).unwrap();
    assert_eq!(cfg_frac.font_family, "Menlo");
    assert_eq!(cfg_frac.font_size, 13.5);
    assert!(std::fs::read_to_string(&toml_path).unwrap().contains("# top comment\n"));

    let _ = std::fs::remove_dir_all(&dir);
}
