use phantom_config::ghostty::{GHOSTTY_KNOWN_KEYS, apply_ghostty_config_str};
use phantom_config::themes::{RgbColor, catppuccin_mocha};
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
    assert_eq!(cfg2.theme.name, "tokyonight-night");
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
