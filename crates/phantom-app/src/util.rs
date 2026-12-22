use std::path::PathBuf;

use phantom_config::{Config, MetricAdjust};
use phantom_gpu::RenderStyleOptions;
use phantom_vt::Terminal;
use winit::window::CursorIcon;

/// Unescapes `\n`, `\r`, `\t`, `\\`, `\e`, `\xHH`, and `\u{HHHH}` sequences used by
/// Ghostty `text:`, `esc:`, `csi:`, and `input` configuration entries.
pub fn unescape_ghostty_bytes(raw: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            let mut tmp = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('r') => out.push(b'\r'),
            Some('t') => out.push(b'\t'),
            Some('e') => out.push(0x1b),
            Some('\\') => out.push(b'\\'),
            Some('"') => out.push(b'"'),
            Some('\'') => out.push(b'\''),
            Some('x') => {
                let h1 = chars.next();
                let h2 = chars.next();
                if let (Some(a), Some(b)) = (h1, h2) {
                    let s = format!("{a}{b}");
                    if let Ok(byte) = u8::from_str_radix(&s, 16) {
                        out.push(byte);
                        continue;
                    }
                    out.extend_from_slice(b"\\x");
                    let mut tmp = [0u8; 4];
                    out.extend_from_slice(a.encode_utf8(&mut tmp).as_bytes());
                    out.extend_from_slice(b.encode_utf8(&mut tmp).as_bytes());
                } else {
                    out.extend_from_slice(b"\\x");
                }
            }
            Some('u') if chars.peek() == Some(&'{') => {
                let _ = chars.next();
                let mut hex = String::new();
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                    hex.push(c);
                }
                if let Ok(cp) = u32::from_str_radix(&hex, 16)
                    && let Some(uc) = char::from_u32(cp)
                {
                    let mut tmp = [0u8; 4];
                    out.extend_from_slice(uc.encode_utf8(&mut tmp).as_bytes());
                }
            }
            Some(other) => {
                out.push(b'\\');
                let mut tmp = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut tmp).as_bytes());
            }
            None => out.push(b'\\'),
        }
    }
    out
}

/// Decodes a Ghostty `input` entry (`text:...` or `raw:...` or plain text).
pub fn decode_input_entry(entry: &str) -> Vec<u8> {
    if let Some(rest) = entry.strip_prefix("text:") {
        unescape_ghostty_bytes(rest)
    } else if let Some(rest) = entry.strip_prefix("raw:") {
        rest.as_bytes().to_vec()
    } else {
        unescape_ghostty_bytes(entry)
    }
}

/// Parses a Ghostty command line with basic single/double quoting.
pub fn parse_command_line(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in raw.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some('"') => {
                if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some(_) => cur.push(ch),
            None if ch == '\\' => escaped = true,
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if escaped {
        cur.push('\\');
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

/// Parses an OSC 7 `file://host/path` URI into a local directory path.
pub fn parse_osc7_cwd(cwd: &str) -> Option<PathBuf> {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path_str = if let Some(rest) = trimmed.strip_prefix("file://") {
        let idx = rest.find('/')?;
        let decoded = percent_decode(&rest[idx..]);
        #[cfg(windows)]
        {
            let bytes = decoded.as_bytes();
            if bytes.len() >= 3
                && bytes[0] == b'/'
                && bytes[1].is_ascii_alphabetic()
                && bytes[2] == b':'
            {
                decoded[1..].to_owned()
            } else {
                decoded
            }
        }
        #[cfg(not(windows))]
        {
            decoded
        }
    } else {
        trimmed.to_owned()
    };
    let pb = PathBuf::from(path_str);
    pb.is_dir().then_some(pb)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Pure-Rust base64 encoder (RFC 4648) for OSC 52 clipboard read replies.
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Pure-Rust base64 decoder (RFC 4648, ignores ASCII whitespace).
pub fn base64_decode(input: &[u8]) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        let c0 = val(chunk[0])?;
        let c1 = val(chunk[1])?;
        out.push((c0 << 2) | (c1 >> 4));
        if chunk.len() > 2 && chunk[2] != b'=' {
            let c2 = val(chunk[2])?;
            out.push((c1 << 4) | (c2 >> 2));
            if chunk.len() > 3 && chunk[3] != b'=' {
                let c3 = val(chunk[3])?;
                out.push((c2 << 6) | c3);
            }
        }
    }
    Some(out)
}

/// Converts a `MetricAdjust` entry to a physical-pixel delta relative to `base_px`.
pub fn metric_adjust_delta_px(adj: MetricAdjust, base_px: f32, scale: f32) -> f32 {
    adj.apply(base_px, scale) - base_px
}

/// Parses Ghostty `font-codepoint-map` entries (`U+ABCD` or `U+ABCD-U+EFGH`).
pub fn parse_codepoint_map(entries: &[(String, String)]) -> Vec<(u32, u32, String)> {
    let mut out = Vec::new();
    for (range, family) in entries {
        let fam = family.trim();
        if fam.is_empty() {
            continue;
        }
        for part in range.split(',') {
            let p = part.trim();
            if let Some((start_s, end_s)) = p.split_once('-') {
                if let (Some(a), Some(b)) = (parse_codepoint(start_s), parse_codepoint(end_s)) {
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    out.push((lo, hi, fam.to_owned()));
                }
            } else if let Some(cp) = parse_codepoint(p) {
                out.push((cp, cp, fam.to_owned()));
            }
        }
    }
    out
}

fn parse_codepoint(raw: &str) -> Option<u32> {
    let s = raw.trim();
    let hex = s
        .strip_prefix("U+")
        .or_else(|| s.strip_prefix("u+"))
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(hex, 16).ok()
}

/// Builds `RenderStyleOptions` from the active `Config`, DPI scale, cell height, and focus state.
pub fn build_render_style_options(
    cfg: &Config,
    scale: f32,
    cell_h: f32,
    focused: bool,
) -> RenderStyleOptions {
    let base_h = cell_h.max(1.0);
    let base_stroke = (scale.max(1.0)).round();
    RenderStyleOptions {
        cursor_opacity: cfg.cursor_opacity.clamp(0.0, 1.0),
        focused,
        bold_is_bright: cfg.bold_is_bright,
        minimum_contrast: cfg.minimum_contrast.max(1.0),
        font_thicken: cfg.font_thicken,
        font_thicken_strength: cfg.font_thicken_strength,
        font_features: cfg.font_features.clone(),
        ligatures: cfg.ligatures,
        font_family_fallbacks: cfg.font_family_fallbacks.clone(),
        font_family_bold: cfg.font_family_bold.clone(),
        font_family_italic: cfg.font_family_italic.clone(),
        font_family_bold_italic: cfg.font_family_bold_italic.clone(),
        disable_bold: cfg.font_style_bold.trim().eq_ignore_ascii_case("false"),
        disable_italic: cfg.font_style_italic.trim().eq_ignore_ascii_case("false"),
        disable_bold_italic: cfg
            .font_style_bold_italic
            .trim()
            .eq_ignore_ascii_case("false"),
        font_codepoint_map: parse_codepoint_map(&cfg.font_codepoint_map),
        background_opacity_cells: cfg.background_opacity_cells,
        alpha_blending_linear: cfg.alpha_blending.trim().to_ascii_lowercase().starts_with("linear"),
        adjust_underline_pos: metric_adjust_delta_px(cfg.adjust_underline_position, base_h, scale),
        adjust_underline_thickness: metric_adjust_delta_px(
            cfg.adjust_underline_thickness,
            base_stroke,
            scale,
        ),
        adjust_strikethrough_pos: metric_adjust_delta_px(
            cfg.adjust_strikethrough_position,
            base_h,
            scale,
        ),
        adjust_strikethrough_thickness: metric_adjust_delta_px(
            cfg.adjust_strikethrough_thickness,
            base_stroke,
            scale,
        ),
        adjust_overline_pos: metric_adjust_delta_px(cfg.adjust_overline_position, base_h, scale),
        adjust_overline_thickness: metric_adjust_delta_px(
            cfg.adjust_overline_thickness,
            base_stroke,
            scale,
        ),
        adjust_cursor_thickness: metric_adjust_delta_px(
            cfg.adjust_cursor_thickness,
            base_stroke,
            scale,
        ),
        adjust_cursor_height: metric_adjust_delta_px(cfg.adjust_cursor_height, base_h, scale),
        adjust_box_thickness: metric_adjust_delta_px(cfg.adjust_box_thickness, base_stroke, scale),
        search_fg: Some(cfg.search_foreground),
        search_bg: Some(cfg.search_background),
        search_selected_fg: Some(cfg.search_selected_foreground),
        search_selected_bg: Some(cfg.search_selected_background),
        custom_shader_animation: cfg.custom_shader_animation,
    }
}

/// Checks whether pasted text looks potentially dangerous for shell execution.
pub fn is_unsafe_paste(text: &str, bracketed: bool, bracketed_safe: bool) -> bool {
    if text.contains('\x1b') {
        return true;
    }
    if text.contains("\x1b[201~") {
        return true;
    }
    let has_newline = text.contains('\n') || text.contains('\r');
    if !has_newline {
        return false;
    }
    if bracketed {
        !bracketed_safe
    } else {
        true
    }
}

/// Maps Ghostty/CSS cursor shape names (OSC 22) to `winit::window::CursorIcon`.
pub fn map_pointer_shape(shape: &str) -> CursorIcon {
    match shape.trim().to_ascii_lowercase().as_str() {
        "default" | "arrow" | "left_ptr" => CursorIcon::Default,
        "text" | "xterm" | "ibeam" => CursorIcon::Text,
        "pointer" | "hand" | "hand2" => CursorIcon::Pointer,
        "crosshair" | "cross" => CursorIcon::Crosshair,
        "wait" | "watch" => CursorIcon::Wait,
        "progress" => CursorIcon::Progress,
        "help" => CursorIcon::Help,
        "not-allowed" | "no-drop" => CursorIcon::NotAllowed,
        "move" | "all-scroll" => CursorIcon::Move,
        "grab" => CursorIcon::Grab,
        "grabbing" => CursorIcon::Grabbing,
        "ew-resize" | "col-resize" => CursorIcon::ColResize,
        "ns-resize" | "row-resize" => CursorIcon::RowResize,
        "nwse-resize" => CursorIcon::NwseResize,
        "nesw-resize" => CursorIcon::NeswResize,
        "zoom-in" => CursorIcon::ZoomIn,
        "zoom-out" => CursorIcon::ZoomOut,
        "cell" => CursorIcon::Cell,
        "copy" => CursorIcon::Copy,
        "alias" => CursorIcon::Alias,
        "context-menu" => CursorIcon::ContextMenu,
        "vertical-text" => CursorIcon::VerticalText,
        _ => CursorIcon::Text,
    }
}

/// Extracts plain text of a visible row along with column indices matching each char.
pub fn visible_row_text(term: &mut Terminal, vis_row: u16) -> String {
    let cols = term.cols() as usize;
    let Some((_, cells)) = term.visible_row(vis_row) else {
        return String::new();
    };
    let mut s = String::with_capacity(cols);
    for cell in cells.iter().take(cols) {
        if cell.is_wide_spacer() {
            continue;
        }
        if let Some(ch) = cell.as_char() {
            s.push(ch);
        } else {
            s.push(' ');
        }
    }
    s
}

/// Detects an OSC 8 hyperlink, plain URL, or configured Ghostty regex `link` rule
/// at the given visible `(col, row)`.
pub fn detect_link_at(
    term: &mut Terminal,
    col: u16,
    vis_row: u16,
    allow_osc8: bool,
    allow_url: bool,
) -> (Option<u16>, Option<String>) {
    detect_link_at_with_rules(term, col, vis_row, allow_osc8, allow_url, &[])
}

pub fn detect_link_at_with_rules(
    term: &mut Terminal,
    col: u16,
    vis_row: u16,
    allow_osc8: bool,
    allow_url: bool,
    custom_link_regexes: &[String],
) -> (Option<u16>, Option<String>) {
    if allow_osc8
        && let Some((_, cells)) = term.visible_row(vis_row)
        && let Some(cell) = cells.get(col as usize)
        && let Some(hid) = cell.hyperlink_id()
        && let Some(entry) = term.hyperlinks.get(hid)
    {
        return (Some(hid), Some(entry.uri.clone()));
    }
    if allow_url {
        let line = visible_row_text(term, vis_row);
        if let Some(url) = find_url_at_col(&line, col as usize) {
            return (None, Some(url));
        }
        if !custom_link_regexes.is_empty()
            && let Some(matched) = find_custom_link_at_col(&line, col as usize, custom_link_regexes)
        {
            return (None, Some(matched));
        }
    }
    (None, None)
}

/// Evaluates Ghostty `link = <regex>` patterns against `line` and returns the span covering `col`.
pub fn find_custom_link_at_col(line: &str, col: usize, patterns: &[String]) -> Option<String> {
    use regex_automata::Input;
    use regex_automata::meta::Regex;
    for pat in patterns {
        let trimmed = pat.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(re) = Regex::new(trimmed) else {
            continue;
        };
        let mut pos = 0usize;
        while pos <= line.len() {
            let Some(m) = re.find(Input::new(line).span(pos..line.len())) else {
                break;
            };
            let start_col = line[..m.start()].chars().count();
            let end_col = start_col + line[m.start()..m.end()].chars().count();
            if col >= start_col && col < end_col {
                return Some(line[m.start()..m.end()].to_owned());
            }
            if m.end() == pos {
                break;
            }
            pos = m.end();
        }
    }
    None
}

/// Finds a URL span in `line` covering character index `col`.
pub fn find_url_at_col(line: &str, col: usize) -> Option<String> {
    let prefixes = ["https://", "http://", "file://", "ftp://", "mailto:"];
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    for prefix in prefixes {
        let mut search_from = 0;
        while let Some(rel) = line[search_from..].find(prefix) {
            let start_byte = search_from + rel;
            let mut end_byte = start_byte + prefix.len();
            for (bi, ch) in &chars {
                if *bi < end_byte {
                    continue;
                }
                if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`' | '|') {
                    break;
                }
                end_byte = bi + ch.len_utf8();
            }
            let raw = line[start_byte..end_byte]
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
            let start_col = line[..start_byte].chars().count();
            let end_col = start_col + raw.chars().count();
            if raw.len() > prefix.len() && col >= start_col && col < end_col {
                return Some(raw.to_owned());
            }
            search_from = start_byte + prefix.len();
        }
    }
    None
}

/// Finds inclusive `(start_col, end_col)` word boundaries around `col` on `line`,
/// honoring Ghostty's `selection-word-chars`.
pub fn word_bounds_at(line: &str, col: usize, word_chars: &str) -> (u16, u16) {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let idx = col.min(chars.len() - 1);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || word_chars.contains(ch);
    let target_is_word = is_word(chars[idx]);
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) == target_is_word && !chars[start - 1].is_whitespace()
    {
        if !target_is_word && chars[start - 1] != chars[idx] {
            break;
        }
        start -= 1;
    }
    let mut end = idx;
    while end + 1 < chars.len()
        && is_word(chars[end + 1]) == target_is_word
        && !chars[end + 1].is_whitespace()
    {
        if !target_is_word && chars[end + 1] != chars[idx] {
            break;
        }
        end += 1;
    }
    (start as u16, end as u16)
}

/// Opens a URL or file path via the OS default handler (argv-safe, no shell interpolation).
pub fn open_path_or_url(target: &str) {
    if target.trim().is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(target).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", target])
        .spawn();
}

/// Sends a best-effort native desktop notification without shell interpolation.
pub fn send_desktop_notification(title: &str, body: &str) {
    let t = title.replace(['\\', '"', '\n', '\r'], " ");
    let b = body.replace(['\\', '"', '\n', '\r'], " ");
    #[cfg(target_os = "macos")]
    {
        let script = format!("display notification \"{b}\" with title \"{t}\"");
        let _ = std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("notify-send")
            .args([&t, &b])
            .spawn();
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = (t, b);
}

/// Plays an optional custom bell audio file (argv-safe).
pub fn play_bell_audio(path: Option<&str>, volume: f32) {
    let Some(p) = path.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    #[cfg(target_os = "macos")]
    {
        let vol = format!("{:.2}", volume.clamp(0.0, 1.0));
        let _ = std::process::Command::new("afplay")
            .args(["-v", &vol, p])
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = volume;
        let _ = std::process::Command::new("paplay").arg(p).spawn();
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = (p, volume);
}

/// Converts a `Config` theme to `phantom-vt` `set_default_colors` inputs.
pub fn sync_terminal_theme(term: &mut Terminal, cfg: &Config) {
    let pal: [(u8, u8, u8); 16] = std::array::from_fn(|i| {
        let c = cfg.theme.palette[i];
        (c.r, c.g, c.b)
    });
    let fg = cfg.theme.foreground;
    let bg = cfg.theme.background;
    let cur = cfg.theme.cursor;
    let report_16 = !cfg.osc_color_report_format.trim().starts_with('8');
    term.set_default_colors(
        (fg.r, fg.g, fg.b),
        (bg.r, bg.g, bg.b),
        (cur.r, cur.g, cur.b),
        pal,
        report_16,
    );
}
