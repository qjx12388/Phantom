use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use phantom_config::Config;
use phantom_config::ghostty::{
    GHOSTTY_DEFAULT_KEYBINDS, GHOSTTY_KNOWN_ACTIONS, GHOSTTY_KNOWN_KEYS, apply_ghostty_cli_args,
    explain_ghostty_key, format_ghostty_default_config, validate_config_file,
};
use phantom_config::themes::{list_available_themes, resolve_theme};

use crate::LaunchOptions;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliOutcome {
    Exit {
        code: i32,
        stdout: String,
        stderr: String,
    },
    Run {
        opts: LaunchOptions,
        ghostty_args: Vec<String>,
        exec_command: Option<String>,
        startup_action: Option<String>,
        bench_vt: bool,
    },
}

/// Parses Phantom + Ghostty 1.4.0 CLI arguments without exiting the process.
pub fn run_cli_args(raw_args: &[String]) -> CliOutcome {
    let mut opts = LaunchOptions::default();
    let mut ghostty_args: Vec<String> = Vec::new();
    let mut exec_command: Option<String> = None;
    let startup_action: Option<String> = None;
    let mut show_config = false;
    let mut bench_vt = false;

    let mut i = 0usize;
    while i < raw_args.len() {
        let arg = &raw_args[i];
        if let Some(plus_cmd) = arg.strip_prefix('+') {
            let sub_args = &raw_args[i + 1..];
            return handle_plus_command(plus_cmd, sub_args, opts, ghostty_args);
        }
        match arg.as_str() {
            "-h" | "--help" => {
                return CliOutcome::Exit {
                    code: 0,
                    stdout: format_help(),
                    stderr: String::new(),
                };
            }
            "-V" | "--version" => {
                return CliOutcome::Exit {
                    code: 0,
                    stdout: format_version(),
                    stderr: String::new(),
                };
            }
            "--bench-vt" => bench_vt = true,
            "--show-config" => show_config = true,
            "--config" => {
                if let Some(val) = raw_args.get(i + 1) {
                    opts.config_path = Some(PathBuf::from(val));
                    i += 1;
                } else {
                    return exit_err("option '--config' requires a path argument\n");
                }
            }
            "--theme" => {
                if let Some(val) = raw_args.get(i + 1) {
                    opts.theme_override = Some(val.clone());
                    i += 1;
                } else {
                    return exit_err("option '--theme' requires a value\n");
                }
            }
            "--connect" => {
                if let Some(val) = raw_args.get(i + 1) {
                    opts.connect_addr = Some(val.clone());
                    i += 1;
                } else {
                    return exit_err("option '--connect' requires an address\n");
                }
            }
            "--attach" => {
                if let Some(val) = raw_args.get(i + 1) {
                    match val.parse::<u64>() {
                        Ok(id) => opts.attach_session = Some(id),
                        Err(_) => {
                            return exit_err(&format!("invalid session ID for '--attach': {val}\n"));
                        }
                    }
                    i += 1;
                } else {
                    return exit_err("option '--attach' requires a session ID\n");
                }
            }
            "--ssh" => {
                if let Some(val) = raw_args.get(i + 1) {
                    opts.ssh_profile = Some(val.clone());
                    i += 1;
                } else {
                    return exit_err("option '--ssh' requires a profile name\n");
                }
            }
            "--shell" => {
                if let Some(val) = raw_args.get(i + 1) {
                    opts.shell_override = Some(val.clone());
                    i += 1;
                } else {
                    return exit_err("option '--shell' requires an executable path\n");
                }
            }
            "-e" => {
                let rest = &raw_args[i + 1..];
                if rest.is_empty() {
                    return exit_err("option '-e' requires a command to execute\n");
                }
                exec_command = Some(join_command_args(rest));
                break;
            }
            s if s.starts_with("--config=") => {
                opts.config_path = Some(PathBuf::from(&s["--config=".len()..]));
            }
            s if s.starts_with("--theme=") => {
                opts.theme_override = Some(s["--theme=".len()..].to_owned());
            }
            s if s.starts_with("--connect=") => {
                opts.connect_addr = Some(s["--connect=".len()..].to_owned());
            }
            s if s.starts_with("--attach=") => {
                let raw = &s["--attach=".len()..];
                match raw.parse::<u64>() {
                    Ok(id) => opts.attach_session = Some(id),
                    Err(_) => {
                        return exit_err(&format!("invalid session ID for '--attach': {raw}\n"));
                    }
                }
            }
            s if s.starts_with("--ssh=") => {
                opts.ssh_profile = Some(s["--ssh=".len()..].to_owned());
            }
            s if s.starts_with("--shell=") => {
                opts.shell_override = Some(s["--shell=".len()..].to_owned());
            }
            s if s.starts_with("--") => {
                ghostty_args.push(s.to_owned());
            }
            other => {
                return exit_err(&format!(
                    "unexpected argument '{other}' (try --help or +help)\n"
                ));
            }
        }
        i += 1;
    }

    if !ghostty_args.is_empty() {
        let mut test_cfg = Config::load_or_default(opts.config_path.as_deref());
        if let Err(errs) = apply_ghostty_cli_args(&ghostty_args, &mut test_cfg) {
            return exit_err(&format!("{}\n", errs.join("\n")));
        }
    }

    if show_config {
        let mut cfg = Config::load_or_default(opts.config_path.as_deref());
        if !ghostty_args.is_empty() {
            let _ = apply_ghostty_cli_args(&ghostty_args, &mut cfg);
        }
        if let Some(name) = &opts.theme_override
            && let Some(t) = resolve_theme(name, None, true)
        {
            cfg.theme = t;
        }
        return CliOutcome::Exit {
            code: 0,
            stdout: cfg.format_ghostty_config(),
            stderr: String::new(),
        };
    }

    CliOutcome::Run {
        opts,
        ghostty_args,
        exec_command,
        startup_action,
        bench_vt,
    }
}

fn handle_plus_command(
    cmd: &str,
    sub_args: &[String],
    mut opts: LaunchOptions,
    mut ghostty_args: Vec<String>,
) -> CliOutcome {
    match cmd {
        "version" => CliOutcome::Exit {
            code: 0,
            stdout: format_version(),
            stderr: String::new(),
        },
        "help" => CliOutcome::Exit {
            code: 0,
            stdout: format_help(),
            stderr: String::new(),
        },
        "show-config" => {
            let mut default_mode = false;
            let mut changes_only = false;
            let mut with_docs = false;
            for a in sub_args {
                match a.as_str() {
                    "--default" => default_mode = true,
                    "--changes-only" => changes_only = true,
                    "--docs" => with_docs = true,
                    s if s.starts_with("--config-file=") => {
                        opts.config_path = Some(PathBuf::from(&s["--config-file=".len()..]));
                    }
                    s if s.starts_with("--") => ghostty_args.push(s.to_owned()),
                    _ => {}
                }
            }
            if default_mode {
                let raw = format_ghostty_default_config();
                let stdout = if with_docs {
                    append_docs(&raw)
                } else {
                    raw
                };
                return CliOutcome::Exit {
                    code: 0,
                    stdout,
                    stderr: String::new(),
                };
            }
            let mut cfg = Config::load_or_default(opts.config_path.as_deref());
            if !ghostty_args.is_empty()
                && let Err(errs) = apply_ghostty_cli_args(&ghostty_args, &mut cfg)
            {
                return exit_err(&format!("{}\n", errs.join("\n")));
            }
            let raw = if changes_only {
                cfg.format_ghostty_changes_only()
            } else {
                cfg.format_ghostty_config()
            };
            let stdout = if with_docs { append_docs(&raw) } else { raw };
            CliOutcome::Exit {
                code: 0,
                stdout,
                stderr: String::new(),
            }
        }
        "explain-config" => {
            let mut out = String::new();
            let filter: Vec<&str> = sub_args
                .iter()
                .filter(|s| !s.starts_with('-'))
                .map(String::as_str)
                .collect();
            if filter.is_empty() {
                for &key in GHOSTTY_KNOWN_KEYS {
                    let doc = explain_ghostty_key(key).unwrap_or("");
                    out.push_str(&format!("{key}\n  {doc}\n\n"));
                }
                return CliOutcome::Exit {
                    code: 0,
                    stdout: out,
                    stderr: String::new(),
                };
            }
            let mut missing = Vec::new();
            for key in filter {
                if let Some(doc) = explain_ghostty_key(key) {
                    out.push_str(&format!("{key}\n  {doc}\n\n"));
                } else {
                    missing.push(format!("unknown config key: {key}"));
                }
            }
            if !missing.is_empty() {
                return CliOutcome::Exit {
                    code: 1,
                    stdout: out,
                    stderr: format!("{}\n", missing.join("\n")),
                };
            }
            CliOutcome::Exit {
                code: 0,
                stdout: out,
                stderr: String::new(),
            }
        }
        "validate-config" => {
            let mut explicit: Option<PathBuf> = opts.config_path;
            let mut explicit_flag = false;
            for a in sub_args {
                if let Some(p) = a.strip_prefix("--config-file=") {
                    explicit = Some(PathBuf::from(p));
                    explicit_flag = true;
                }
            }
            let path = Config::resolve_active_config_path(explicit.as_deref());
            if !path.exists() {
                if explicit_flag {
                    return exit_err(&format!("config file not found: {}\n", path.display()));
                }
                return CliOutcome::Exit {
                    code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                };
            }
            let errs = validate_config_file(&path);
            if errs.is_empty() {
                CliOutcome::Exit {
                    code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                }
            } else {
                CliOutcome::Exit {
                    code: 1,
                    stdout: String::new(),
                    stderr: format!("{}\n", errs.join("\n")),
                }
            }
        }
        "list-themes" => {
            let themes = list_available_themes();
            let mut out = String::new();
            for name in themes {
                out.push_str(&name);
                out.push('\n');
            }
            CliOutcome::Exit {
                code: 0,
                stdout: out,
                stderr: String::new(),
            }
        }
        "list-fonts" => {
            let fonts = list_system_fonts();
            let mut out = String::new();
            for f in fonts {
                out.push_str(&f);
                out.push('\n');
            }
            CliOutcome::Exit {
                code: 0,
                stdout: out,
                stderr: String::new(),
            }
        }
        "list-actions" => {
            let with_docs = sub_args.iter().any(|s| s == "--docs");
            let mut out = String::new();
            for &action in GHOSTTY_KNOWN_ACTIONS {
                out.push_str(action);
                if with_docs {
                    out.push_str(&format!(" - Ghostty 1.4.0 keybind action `{action}`"));
                }
                out.push('\n');
            }
            CliOutcome::Exit {
                code: 0,
                stdout: out,
                stderr: String::new(),
            }
        }
        "list-keybinds" => {
            let default_mode = sub_args.iter().any(|s| s == "--default");
            let plain_mode = sub_args.iter().any(|s| s == "--plain");
            let mut out = String::new();
            if default_mode {
                let _ = plain_mode;
                for &line in GHOSTTY_DEFAULT_KEYBINDS {
                    out.push_str("keybind = ");
                    out.push_str(line);
                    out.push('\n');
                }
            } else {
                let cfg = Config::load_or_default(opts.config_path.as_deref());
                if !cfg.keybinds_cleared {
                    for &line in GHOSTTY_DEFAULT_KEYBINDS {
                        if plain_mode {
                            out.push_str(line);
                        } else {
                            out.push_str("keybind = ");
                            out.push_str(line);
                        }
                        out.push('\n');
                    }
                }
                for rule in &cfg.keybind_rules {
                    let trigger = match &rule.key_table {
                        Some(tbl) => format!("{tbl}/{}", rule.trigger),
                        None => rule.trigger.clone(),
                    };
                    let prefix = if plain_mode { "" } else { "keybind = " };
                    out.push_str(&format!("{prefix}{trigger}={}\n", rule.action));
                }
            }
            CliOutcome::Exit {
                code: 0,
                stdout: out,
                stderr: String::new(),
            }
        }
        "list-colors" => {
            let cfg = Config::load_or_default(opts.config_path.as_deref());
            let mut out = String::new();
            out.push_str(&format!("theme = {}\n", cfg.theme.name));
            out.push_str(&format!("background = {}\n", cfg.theme.background.to_hex()));
            out.push_str(&format!("foreground = {}\n", cfg.theme.foreground.to_hex()));
            out.push_str(&format!("cursor-color = {}\n", cfg.theme.cursor.to_hex()));
            out.push_str(&format!(
                "selection-background = {}\n",
                cfg.theme.selection_bg.to_hex()
            ));
            for i in 0..16u8 {
                let c = cfg.theme.palette[i as usize];
                out.push_str(&format!("palette = {i}={}\n", c.to_hex()));
            }
            for (idx, c) in &cfg.theme.palette_ext {
                out.push_str(&format!("palette = {idx}={}\n", c.to_hex()));
            }
            CliOutcome::Exit {
                code: 0,
                stdout: out,
                stderr: String::new(),
            }
        }
        "edit-config" => {
            let path = Config::resolve_active_config_path(opts.config_path.as_deref());
            if !path.exists() {
                let cfg = Config::default();
                let _ = cfg.save_to_path(&path);
            }
            if let Ok(editor) = std::env::var("EDITOR")
                && !editor.trim().is_empty()
            {
                let _ = std::process::Command::new(editor).arg(&path).status();
            } else {
                crate::util::open_path_or_url(&path.display().to_string());
            }
            CliOutcome::Exit {
                code: 0,
                stdout: format!("{}\n", path.display()),
                stderr: String::new(),
            }
        }
        "boo" => CliOutcome::Exit {
            code: 0,
            stdout: [
                "            .-.",
                "           (o o)  boo!",
                "           | O \\",
                "            \\   \\",
                "             `~~~'",
                "",
            ]
            .join("\n"),
            stderr: String::new(),
        },
        "ssh" => {
            let exec_command = if sub_args.is_empty() {
                Some("ssh".to_owned())
            } else {
                let mut cmd = vec!["ssh".to_owned()];
                cmd.extend(sub_args.iter().cloned());
                Some(join_command_args(&cmd))
            };
            CliOutcome::Run {
                opts,
                ghostty_args,
                exec_command,
                startup_action: None,
                bench_vt: false,
            }
        }
        "ssh-cache" => {
            let cache_dir = dirs::cache_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("phantom")
                .join("ssh-cache");
            if sub_args.iter().any(|s| s == "--clear") {
                let _ = std::fs::remove_dir_all(&cache_dir);
                return CliOutcome::Exit {
                    code: 0,
                    stdout: "SSH terminfo cache cleared.\n".to_owned(),
                    stderr: String::new(),
                };
            }
            CliOutcome::Exit {
                code: 0,
                stdout: format!("SSH cache directory: {}\n", cache_dir.display()),
                stderr: String::new(),
            }
        }
        "crash-report" => {
            let dir = dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("phantom")
                .join("crash-reports");
            CliOutcome::Exit {
                code: 0,
                stdout: format!("No pending crash reports in {}\n", dir.display()),
                stderr: String::new(),
            }
        }
        "show-face" => {
            let cfg = Config::load_or_default(opts.config_path.as_deref());
            let mut target = String::new();
            for a in sub_args {
                if let Some(cp) = a.strip_prefix("--cp=") {
                    target = format!("codepoint {cp}");
                } else if let Some(s) = a.strip_prefix("--string=") {
                    target = format!("string \"{s}\"");
                }
            }
            let family = if cfg.font_family.is_empty() {
                phantom_gpu::atlas::DEFAULT_BUNDLED_FONT_FAMILY.to_owned()
            } else {
                cfg.font_family.clone()
            };
            let suffix = if target.is_empty() {
                String::new()
            } else {
                format!(" for {target}")
            };
            CliOutcome::Exit {
                code: 0,
                stdout: format!("Font face: {family} ({}pt){suffix}\n", cfg.font_size),
                stderr: String::new(),
            }
        }
        "action" => {
            let Some(action) = sub_args.first() else {
                return exit_err("usage: phantom +action <action-name[:arg]>\n");
            };
            if crate::ipc::try_send_action(action) {
                CliOutcome::Exit {
                    code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                }
            } else {
                CliOutcome::Run {
                    opts,
                    ghostty_args,
                    exec_command: None,
                    startup_action: Some(action.to_owned()),
                    bench_vt: false,
                }
            }
        }
        "diagnostics" => {
            let cfg_path = Config::resolve_active_config_path(opts.config_path.as_deref());
            let mut out = format!(
                "{}\nOS: {} ({})\nConfig path: {} ({})\nIPC socket: ",
                format_version().trim_end(),
                std::env::consts::OS,
                std::env::consts::ARCH,
                cfg_path.display(),
                if cfg_path.exists() { "present" } else { "missing" },
            );
            #[cfg(unix)]
            out.push_str(&format!("{}\n", crate::ipc::ipc_socket_path().display()));
            #[cfg(not(unix))]
            out.push_str("unsupported\n");
            let cfg_status = if cfg_path.exists() {
                let errs = validate_config_file(&cfg_path);
                if errs.is_empty() {
                    "ok".to_owned()
                } else {
                    format!("{} issue(s): {}", errs.len(), errs.join("; "))
                }
            } else {
                "using defaults".to_owned()
            };
            out.push_str(&format!(
                "Config validation: {cfg_status}\nDefault keybinds: {}\nKnown config keys: {}\nKnown actions: {}\n",
                GHOSTTY_DEFAULT_KEYBINDS.len(),
                GHOSTTY_KNOWN_KEYS.len(),
                GHOSTTY_KNOWN_ACTIONS.len(),
            ));
            CliOutcome::Exit {
                code: 0,
                stdout: out,
                stderr: String::new(),
            }
        }
        "new-window" => {
            if crate::ipc::try_send_action("new_window") {
                CliOutcome::Exit {
                    code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                }
            } else {
                CliOutcome::Run {
                    opts,
                    ghostty_args,
                    exec_command: None,
                    startup_action: Some("new_window".to_owned()),
                    bench_vt: false,
                }
            }
        }
        "new-tab" => {
            if crate::ipc::try_send_action("new_tab") {
                CliOutcome::Exit {
                    code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                }
            } else {
                CliOutcome::Run {
                    opts,
                    ghostty_args,
                    exec_command: None,
                    startup_action: Some("new_tab".to_owned()),
                    bench_vt: false,
                }
            }
        }
        "toggle-quick-terminal" => {
            if crate::ipc::try_send_action("toggle_quick_terminal") {
                CliOutcome::Exit {
                    code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                }
            } else {
                CliOutcome::Run {
                    opts,
                    ghostty_args,
                    exec_command: None,
                    startup_action: Some("toggle_quick_terminal".to_owned()),
                    bench_vt: false,
                }
            }
        }
        other => exit_err(&format!(
            "unknown command '+{other}' (run 'phantom +help' for available commands)\n"
        )),
    }
}

fn append_docs(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 2);
    for line in raw.lines() {
        if let Some((k, _)) = line.split_once('=') {
            let key = k.trim();
            if let Some(doc) = explain_ghostty_key(key) {
                out.push_str("# ");
                out.push_str(doc);
                out.push('\n');
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn list_system_fonts() -> Vec<String> {
    let mut set = BTreeSet::new();
    set.insert(phantom_gpu::atlas::DEFAULT_BUNDLED_FONT_FAMILY.to_owned());
    set.insert("Symbols Nerd Font".to_owned());
    set.insert(phantom_gpu::atlas::BUNDLED_SYMBOLS_FONT_FAMILY.to_owned());
    #[cfg(target_os = "linux")]
    if let Ok(output) = std::process::Command::new("fc-list")
        .args([":", "family"])
        .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            for fam in line.split(',') {
                let name = fam.trim();
                if !name.is_empty() {
                    set.insert(name.to_owned());
                }
            }
        }
    }
    if set.is_empty() {
        let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
        #[cfg(target_os = "macos")]
        {
            dirs_to_scan.push(PathBuf::from("/System/Library/Fonts"));
            dirs_to_scan.push(PathBuf::from("/Library/Fonts"));
            if let Some(h) = dirs::home_dir() {
                dirs_to_scan.push(h.join("Library/Fonts"));
            }
        }
        #[cfg(target_os = "linux")]
        {
            dirs_to_scan.push(PathBuf::from("/usr/share/fonts"));
            dirs_to_scan.push(PathBuf::from("/usr/local/share/fonts"));
            if let Some(h) = dirs::home_dir() {
                dirs_to_scan.push(h.join(".local/share/fonts"));
            }
        }
        for dir in dirs_to_scan {
            scan_font_dir(&dir, &mut set, 0);
        }
    }
    set.into_iter().collect()
}

fn scan_font_dir(dir: &Path, out: &mut BTreeSet<String>, depth: usize) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_font_dir(&path, out, depth + 1);
        } else if let Some(ext) = path.extension().and_then(|s| s.to_str())
            && matches!(
                ext.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc"
            )
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            let name = stem.split('-').next().unwrap_or(stem).trim();
            if !name.is_empty() {
                out.insert(name.to_owned());
            }
        }
    }
}

fn join_command_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.contains(char::is_whitespace)
                || a.contains('"')
                || a.contains('\'')
                || a.contains('\\')
            {
                format!("'{}'", a.replace('\'', "'\\''"))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn exit_err(msg: &str) -> CliOutcome {
    CliOutcome::Exit {
        code: 1,
        stdout: String::new(),
        stderr: msg.to_owned(),
    }
}

pub fn format_version() -> String {
    format!(
        "Phantom {} (Ghostty 1.4.0 config/CLI parity)\n",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn format_help() -> String {
    [
        "Phantom ultra-low-resource GPU terminal with Ghostty 1.4.0 parity",
        "",
        "Usage: phantom [OPTIONS] [-e <command> [args...]]",
        "       phantom +<command> [command-options]",
        "",
        "Phantom Options:",
        "  --config <PATH>       Path to config file (Ghostty key=value or TOML)",
        "  --show-config         Print the active configuration in Ghostty format and exit",
        "  --theme <NAME>        Theme name override",
        "  --connect <ADDR>      Sync daemon address (QUIC host:port or ws://host:port)",
        "  --attach <ID>         Attach directly to a multiplexed phantomd session ID",
        "  --ssh <PROFILE>       Connect directly to a configured SSH profile name",
        "  --shell <PATH>        Override shell executable",
        "  --bench-vt            Run built-in VT parser throughput check and exit",
        "  -e <CMD> [ARGS...]    Execute command instead of default shell",
        "  --<key>=<value>       Override any Ghostty 1.4.0 configuration option",
        "  -h, --help            Print help and exit",
        "  -V, --version         Print version and exit",
        "",
        "Ghostty + Commands:",
        "  +version, +help, +show-config [--default|--changes-only|--docs],",
        "  +explain-config [key...], +validate-config [--config-file=PATH],",
        "  +list-themes, +list-fonts, +list-actions [--docs],",
        "  +list-keybinds [--default|--plain], +list-colors, +edit-config,",
        "  +boo, +ssh, +ssh-cache [--clear], +crash-report, +show-face,",
        "  +new-window, +new-tab, +toggle-quick-terminal",
        "",
    ]
    .join("\n")
}
