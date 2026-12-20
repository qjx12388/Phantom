use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

pub const CURSORSTYLE_BLOCK: i32 = 0;
pub const CURSORSTYLE_BLOCK_HOLLOW: i32 = 1;
pub const CURSORSTYLE_BAR: i32 = 2;
pub const CURSORSTYLE_UNDERLINE: i32 = 3;
pub const CURSORSTYLE_LOCK: i32 = 4;

/// Uniform layout matching Ghostty v1.4.0 `shadertoy.Uniforms` (`shadertoy_prefix.glsl`).
/// Strictly 16-byte std140/WGSL aligned (4496 bytes total).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CustomShaderUniforms {
    pub i_resolution: [f32; 3],
    pub i_time: f32,
    pub i_time_delta: f32,
    pub i_frame_rate: f32,
    pub i_frame: i32,
    pub _pad0: f32,
    pub i_channel_time: [[f32; 4]; 4],
    pub i_channel_resolution: [[f32; 4]; 4],
    pub i_mouse: [f32; 4],
    pub i_date: [f32; 4],
    pub i_sample_rate: f32,
    pub _pad1_0: f32,
    pub _pad1_1: f32,
    pub _pad1_2: f32,
    pub i_current_cursor: [f32; 4],
    pub i_previous_cursor: [f32; 4],
    pub i_current_cursor_color: [f32; 4],
    pub i_previous_cursor_color: [f32; 4],
    pub i_current_cursor_style: i32,
    pub i_previous_cursor_style: i32,
    pub i_cursor_visible: i32,
    pub i_time_cursor_change: f32,
    pub i_time_focus: f32,
    pub i_focus: i32,
    pub _pad2_0: f32,
    pub _pad2_1: f32,
    pub i_palette: [[f32; 4]; 256],
    pub i_background_color: [f32; 4],
    pub i_foreground_color: [f32; 4],
    pub i_cursor_color: [f32; 4],
    pub i_cursor_text: [f32; 4],
    pub i_selection_foreground_color: [f32; 4],
    pub i_selection_background_color: [f32; 4],
}

impl Default for CustomShaderUniforms {
    fn default() -> Self {
        Self {
            i_resolution: [0.0, 0.0, 1.0],
            i_time: 0.0,
            i_time_delta: 0.0,
            i_frame_rate: 60.0,
            i_frame: 0,
            _pad0: 0.0,
            i_channel_time: [[0.0; 4]; 4],
            i_channel_resolution: [[0.0; 4]; 4],
            i_mouse: [0.0; 4],
            i_date: [0.0; 4],
            i_sample_rate: 0.0,
            _pad1_0: 0.0,
            _pad1_1: 0.0,
            _pad1_2: 0.0,
            i_current_cursor: [0.0; 4],
            i_previous_cursor: [0.0; 4],
            i_current_cursor_color: [1.0; 4],
            i_previous_cursor_color: [1.0; 4],
            i_current_cursor_style: CURSORSTYLE_BLOCK,
            i_previous_cursor_style: CURSORSTYLE_BLOCK,
            i_cursor_visible: 1,
            i_time_cursor_change: 0.0,
            i_time_focus: 0.0,
            i_focus: 1,
            _pad2_0: 0.0,
            _pad2_1: 0.0,
            i_palette: [[0.0; 4]; 256],
            i_background_color: [0.0, 0.0, 0.0, 1.0],
            i_foreground_color: [1.0; 4],
            i_cursor_color: [1.0; 4],
            i_cursor_text: [0.0, 0.0, 0.0, 1.0],
            i_selection_foreground_color: [1.0; 4],
            i_selection_background_color: [0.5, 0.5, 0.5, 1.0],
        }
    }
}

pub type PostUniforms = CustomShaderUniforms;

const _: () = {
    assert!(core::mem::size_of::<CustomShaderUniforms>() == 4496);
    assert!(core::mem::size_of::<CustomShaderUniforms>().is_multiple_of(16));
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_channel_time) == 32);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_channel_resolution) == 96);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_mouse) == 160);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_date) == 176);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_current_cursor) == 208);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_current_cursor_style) == 272);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_time_focus) == 288);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_palette) == 304);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_background_color) == 4400);
    assert!(core::mem::offset_of!(CustomShaderUniforms, i_selection_background_color) == 4480);
};

/// Returns `[year, month (1..=12), day (1..=31), seconds_since_midnight]` from `SystemTime`.
pub fn current_shader_date() -> [f32; 4] {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs();
    let days = (total_secs / 86_400) as i64;
    let secs_in_day = (total_secs % 86_400) as f32 + dur.subsec_nanos() as f32 * 1e-9;
    let (year, month, day) = civil_from_days(days);
    [year as f32, month as f32, day as f32, secs_in_day]
}

// Howard Hinnant's Gregorian civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Returns true if `src` appears to be a Ghostty / Shadertoy GLSL shader rather than WGSL.
pub fn is_glsl_shadertoy(src: &str) -> bool {
    !src.contains("@fragment") && src.contains("mainImage")
}

/// Validates a WGSL shader string with `naga`.
pub fn validate_wgsl(src: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    );
    validator.validate(&module).map_err(|e| format!("{e:?}"))?;
    Ok(())
}

/// Compiles and validates either a WGSL post-process shader or a Ghostty Shadertoy GLSL shader.
/// Returns validated WGSL source ready for `wgpu::Device::create_shader_module`.
pub fn compile_custom_shader_source(src: &str) -> Result<String, String> {
    let wgsl = if is_glsl_shadertoy(src) {
        transpile_shadertoy_glsl_to_wgsl(src)?
    } else {
        src.to_owned()
    };
    validate_wgsl(&wgsl)?;
    Ok(wgsl)
}

/// Translates a Ghostty / Shadertoy GLSL fragment shader (`mainImage(out vec4, in vec2)`)
/// into validated WGSL compatible with `phantom-gpu`'s post-process pipeline.
pub fn transpile_shadertoy_glsl_to_wgsl(glsl: &str) -> Result<String, String> {
    let (cleaned, defines, func_defines) = preprocess_glsl(glsl);
    let tokens = tokenize(&cleaned)?;
    let expanded = apply_defines(tokens, &defines, &func_defines);

    let mut translator = Translator::new(expanded);
    let body = translator.translate_module()?;

    if !translator.found_main_image {
        return Err("GLSL Shadertoy shader is missing mainImage(out vec4, in vec2)".to_owned());
    }

    let wgsl = format!(
        r#"{WGSL_PREAMBLE}
{body}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
    let fragCoord = vec2<f32>(in.pos.x, max(u.i_resolution.y, 1.0) - in.pos.y);
    return mainImage(fragCoord);
}}
"#
    );

    validate_wgsl(&wgsl).map_err(|e| format!("Transpiled WGSL failed validation: {e}\n--- WGSL ---\n{wgsl}"))?;
    Ok(wgsl)
}

const WGSL_PREAMBLE: &str = r#"// Auto-translated from Ghostty v1.4.0 / Shadertoy GLSL.
struct Globals {
    i_resolution: vec3<f32>,
    i_time: f32,
    i_time_delta: f32,
    i_frame_rate: f32,
    i_frame: i32,
    _pad0: f32,
    i_channel_time: array<vec4<f32>, 4>,
    i_channel_resolution: array<vec4<f32>, 4>,
    i_mouse: vec4<f32>,
    i_date: vec4<f32>,
    i_sample_rate: f32,
    _pad1_0: f32,
    _pad1_1: f32,
    _pad1_2: f32,
    i_current_cursor: vec4<f32>,
    i_previous_cursor: vec4<f32>,
    i_current_cursor_color: vec4<f32>,
    i_previous_cursor_color: vec4<f32>,
    i_current_cursor_style: i32,
    i_previous_cursor_style: i32,
    i_cursor_visible: i32,
    i_time_cursor_change: f32,
    i_time_focus: f32,
    i_focus: i32,
    _pad2_0: f32,
    _pad2_1: f32,
    i_palette: array<vec4<f32>, 256>,
    i_background_color: vec4<f32>,
    i_foreground_color: vec4<f32>,
    i_cursor_color: vec4<f32>,
    i_cursor_text: vec4<f32>,
    i_selection_foreground_color: vec4<f32>,
    i_selection_background_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Globals;
@group(0) @binding(1) var iChannel0: texture_2d<f32>;
@group(0) @binding(2) var iChannel0_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var pts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = pts[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, 1.0 - (p.y + 1.0) * 0.5);
    return out;
}

fn _st_res() -> vec3<f32> {
    return vec3<f32>(u.i_resolution.x, u.i_resolution.y, max(u.i_resolution.z, 1.0));
}

fn _st_sample(uv: vec2<f32>) -> vec4<f32> {
    let flipped = vec2<f32>(uv.x, 1.0 - uv.y);
    return textureSampleLevel(iChannel0, iChannel0_sampler, flipped, 0.0);
}
"#;

type ObjectDefine = (String, Vec<Token>);
type FuncDefine = (String, Vec<String>, Vec<Token>);

fn preprocess_glsl(src: &str) -> (String, Vec<ObjectDefine>, Vec<FuncDefine>) {
    let stripped = strip_comments(src);
    let mut out = String::with_capacity(stripped.len());
    let mut defines = vec![
        ("CURSORSTYLE_BLOCK".to_owned(), vec![Token { kind: TokKind::Number, text: "0".to_owned() }]),
        ("CURSORSTYLE_BLOCK_HOLLOW".to_owned(), vec![Token { kind: TokKind::Number, text: "1".to_owned() }]),
        ("CURSORSTYLE_BAR".to_owned(), vec![Token { kind: TokKind::Number, text: "2".to_owned() }]),
        ("CURSORSTYLE_UNDERLINE".to_owned(), vec![Token { kind: TokKind::Number, text: "3".to_owned() }]),
        ("CURSORSTYLE_LOCK".to_owned(), vec![Token { kind: TokKind::Number, text: "4".to_owned() }]),
        ("texture2D".to_owned(), vec![Token { kind: TokKind::Ident, text: "texture".to_owned() }]),
    ];
    let mut func_defines = Vec::new();
    for line in stripped.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("#define") {
            let rest = rest.trim_start();
            let name_end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let name = &rest[..name_end];
            let after_name = &rest[name_end..];
            if !name.is_empty() {
                if let Some(paren_rest) = after_name.strip_prefix('(')
                    && let Some(close_idx) = paren_rest.find(')')
                {
                    let params: Vec<String> = paren_rest[..close_idx]
                        .split(',')
                        .map(|p| p.trim().to_owned())
                        .filter(|p| !p.is_empty())
                        .collect();
                    let body_str = paren_rest[close_idx + 1..].trim();
                    if let Ok(body_toks) = tokenize(body_str)
                        && !body_toks.is_empty()
                    {
                        func_defines.push((name.to_owned(), params, body_toks));
                    }
                } else {
                    let val_str = after_name.trim();
                    if let Ok(toks) = tokenize(val_str)
                        && !toks.is_empty()
                    {
                        defines.push((name.to_owned(), toks));
                    }
                }
            }
            out.push('\n');
            continue;
        }
        if trimmed.starts_with('#') {
            out.push('\n');
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, defines, func_defines)
}

fn strip_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Ident,
    Number,
    Punct,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokKind,
    text: String,
}

fn tokenize(src: &str) -> Result<Vec<Token>, String> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Token {
                kind: TokKind::Ident,
                text: src[start..i].to_owned(),
            });
            continue;
        }
        if b.is_ascii_digit() || (b == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            let start = i;
            let mut has_dot = b == b'.';
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                if c.is_ascii_digit() {
                    i += 1;
                } else if c == b'.' && !has_dot {
                    has_dot = true;
                    i += 1;
                } else if (c == b'e' || c == b'E') && i > start {
                    i += 1;
                    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                        i += 1;
                    }
                } else if c == b'x' || c == b'X' || (c.is_ascii_hexdigit() && src[start..i].starts_with("0x")) {
                    i += 1;
                } else if matches!(c, b'f' | b'F' | b'u' | b'U') {
                    i += 1;
                    break;
                } else {
                    break;
                }
            }
            let norm = normalize_number(&src[start..i]);
            tokens.push(Token {
                kind: TokKind::Number,
                text: norm,
            });
            continue;
        }
        // Two-character operators
        if i + 1 < bytes.len() {
            let two = &src[i..i + 2];
            if matches!(
                two,
                "==" | "!="
                    | "<="
                    | ">="
                    | "&&"
                    | "||"
                    | "++"
                    | "--"
                    | "+="
                    | "-="
                    | "*="
                    | "/="
                    | "<<"
                    | ">>"
            ) {
                tokens.push(Token {
                    kind: TokKind::Punct,
                    text: two.to_owned(),
                });
                i += 2;
                continue;
            }
        }
        let ch = src[i..].chars().next().unwrap();
        tokens.push(Token {
            kind: TokKind::Punct,
            text: ch.to_string(),
        });
        i += ch.len_utf8();
    }
    Ok(tokens)
}

fn normalize_number(raw: &str) -> String {
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        return format!("0x{hex}");
    }
    let is_unsigned = raw.ends_with('u') || raw.ends_with('U');
    let trimmed = raw
        .trim_end_matches(['f', 'F', 'u', 'U']);
    if is_unsigned {
        return format!("{trimmed}u");
    }
    if let Some(rest) = trimmed.strip_prefix('.') {
        return format!("0.{rest}");
    }
    if trimmed.ends_with('.') {
        return format!("{trimmed}0");
    }
    trimmed.to_owned()
}

fn apply_defines(
    tokens: Vec<Token>,
    defines: &[ObjectDefine],
    func_defines: &[FuncDefine],
) -> Vec<Token> {
    if defines.is_empty() && func_defines.is_empty() {
        return tokens;
    }
    let mut current = tokens;
    // Allow chained simple #defines and function-like macros up to 4 passes.
    for _ in 0..4 {
        let mut changed = false;
        let mut next = Vec::with_capacity(current.len());
        let mut i = 0;
        while i < current.len() {
            let tok = &current[i];
            if tok.kind == TokKind::Ident {
                if i + 1 < current.len()
                    && current[i + 1].kind == TokKind::Punct
                    && current[i + 1].text == "("
                    && let Some((_, params, body)) =
                        func_defines.iter().find(|(k, _, _)| k == &tok.text)
                    && let Ok((args_raw, next_i)) = slice_balanced(&current, i + 1, "(", ")")
                {
                    let args = split_top_level(args_raw, ",");
                    if args.len() == params.len() || (params.is_empty() && args_raw.is_empty()) {
                        for btok in body {
                            if btok.kind == TokKind::Ident
                                && let Some(pidx) = params.iter().position(|p| p == &btok.text)
                            {
                                next.extend(args[pidx].iter().cloned());
                            } else {
                                next.push(btok.clone());
                            }
                        }
                        changed = true;
                        i = next_i;
                        continue;
                    }
                }
                if let Some((_, repl)) = defines.iter().find(|(k, _)| k == &tok.text) {
                    next.extend(repl.iter().cloned());
                    changed = true;
                    i += 1;
                    continue;
                }
            }
            next.push(tok.clone());
            i += 1;
        }
        current = next;
        if !changed {
            break;
        }
    }
    current
}

fn glsl_type_arity(wgsl_type: &str) -> Option<u8> {
    match wgsl_type {
        "f32" => Some(1),
        "vec2<f32>" => Some(2),
        "vec3<f32>" => Some(3),
        "vec4<f32>" => Some(4),
        _ => None,
    }
}

fn default_type_env() -> HashMap<String, u8> {
    let mut env = HashMap::new();
    env.insert("iResolution".to_owned(), 3);
    env.insert("iTime".to_owned(), 1);
    env.insert("iTimeDelta".to_owned(), 1);
    env.insert("iFrameRate".to_owned(), 1);
    env.insert("iChannelTime".to_owned(), 1);
    env.insert("iChannelResolution".to_owned(), 3);
    env.insert("iMouse".to_owned(), 4);
    env.insert("iDate".to_owned(), 4);
    env.insert("iSampleRate".to_owned(), 1);
    env.insert("iCurrentCursor".to_owned(), 4);
    env.insert("iPreviousCursor".to_owned(), 4);
    env.insert("iCurrentCursorColor".to_owned(), 4);
    env.insert("iPreviousCursorColor".to_owned(), 4);
    env.insert("iTimeCursorChange".to_owned(), 1);
    env.insert("iTimeFocus".to_owned(), 1);
    env.insert("iPalette".to_owned(), 3);
    env.insert("iBackgroundColor".to_owned(), 3);
    env.insert("iForegroundColor".to_owned(), 3);
    env.insert("iCursorColor".to_owned(), 3);
    env.insert("iCursorText".to_owned(), 3);
    env.insert("iSelectionForegroundColor".to_owned(), 3);
    env.insert("iSelectionBackgroundColor".to_owned(), 3);
    env
}

fn map_glsl_type(ident: &str) -> Option<&'static str> {
    match ident {
        "float" => Some("f32"),
        "int" => Some("i32"),
        "uint" => Some("u32"),
        "bool" => Some("bool"),
        "vec2" => Some("vec2<f32>"),
        "vec3" => Some("vec3<f32>"),
        "vec4" => Some("vec4<f32>"),
        "ivec2" => Some("vec2<i32>"),
        "ivec3" => Some("vec3<i32>"),
        "ivec4" => Some("vec4<i32>"),
        "uvec2" => Some("vec2<u32>"),
        "uvec3" => Some("vec3<u32>"),
        "uvec4" => Some("vec4<u32>"),
        "bvec2" => Some("vec2<bool>"),
        "bvec3" => Some("vec3<bool>"),
        "bvec4" => Some("vec4<bool>"),
        "mat2" => Some("mat2x2<f32>"),
        "mat3" => Some("mat3x3<f32>"),
        "mat4" => Some("mat4x4<f32>"),
        "void" => Some("void"),
        _ => None,
    }
}

fn map_uniform_ident(ident: &str) -> Option<&'static str> {
    match ident {
        "iResolution" => Some("_st_res()"),
        "iTime" => Some("u.i_time"),
        "iTimeDelta" => Some("u.i_time_delta"),
        "iFrameRate" => Some("u.i_frame_rate"),
        "iFrame" => Some("u.i_frame"),
        "iMouse" => Some("u.i_mouse"),
        "iDate" => Some("u.i_date"),
        "iSampleRate" => Some("u.i_sample_rate"),
        "iCurrentCursor" => Some("u.i_current_cursor"),
        "iPreviousCursor" => Some("u.i_previous_cursor"),
        "iCurrentCursorColor" => Some("u.i_current_cursor_color"),
        "iPreviousCursorColor" => Some("u.i_previous_cursor_color"),
        "iCurrentCursorStyle" => Some("u.i_current_cursor_style"),
        "iPreviousCursorStyle" => Some("u.i_previous_cursor_style"),
        "iCursorVisible" => Some("u.i_cursor_visible"),
        "iTimeCursorChange" => Some("u.i_time_cursor_change"),
        "iTimeFocus" => Some("u.i_time_focus"),
        "iFocus" => Some("u.i_focus"),
        "iBackgroundColor" => Some("u.i_background_color.xyz"),
        "iForegroundColor" => Some("u.i_foreground_color.xyz"),
        "iCursorColor" => Some("u.i_cursor_color.xyz"),
        "iCursorText" => Some("u.i_cursor_text.xyz"),
        "iSelectionForegroundColor" => Some("u.i_selection_foreground_color.xyz"),
        "iSelectionBackgroundColor" => Some("u.i_selection_background_color.xyz"),
        _ => None,
    }
}

fn map_indexed_vec4_uniform(ident: &str) -> Option<(&'static str, &'static str)> {
    match ident {
        "iChannelTime" => Some(("u.i_channel_time", ".x")),
        "iChannelResolution" => Some(("u.i_channel_resolution", ".xyz")),
        "iPalette" => Some(("u.i_palette", ".xyz")),
        _ => None,
    }
}

/// Escapes common GLSL variable names that collide with WGSL reserved keywords.
fn sanitize_wgsl_ident(ident: &str) -> String {
    match ident {
        "active" | "abstract" | "alignof" | "as" | "asm" | "auto" | "cast" | "catch" | "class"
        | "co_await" | "common" | "compile" | "compile_fragment" | "concept" | "const_cast"
        | "debugger" | "decltype" | "delete" | "demote" | "demote_to_helper" | "do"
        | "dynamic_cast" | "enum" | "explicit" | "export" | "extends" | "extern" | "external"
        | "fallthrough" | "filter" | "final" | "finally" | "friend" | "from" | "fxgroup" | "get"
        | "goto" | "groupshared" | "highp" | "impl" | "implements" | "import" | "inline"
        | "instanceof" | "interface" | "layout" | "lowp" | "macro" | "macro_rules" | "match"
        | "mediump" | "meta" | "mod" | "module" | "move" | "mut" | "mutable" | "namespace"
        | "new" | "nil" | "noexcept" | "noinline" | "nointerpolation" | "non_coherent"
        | "noncoherent" | "noperspective" | "null" | "nullptr" | "of" | "operator" | "package"
        | "packoffset" | "partition" | "pass" | "patch" | "pixelfragment" | "precise"
        | "precision" | "premerge" | "priv" | "protected" | "pub" | "public" | "readonly"
        | "ref" | "regardless" | "register" | "reinterpret_cast" | "require" | "resource"
        | "restrict" | "self" | "set" | "shared" | "sizeof" | "smooth" | "snorm" | "static"
        | "static_assert" | "static_cast" | "std" | "subroutine" | "super" | "target" | "template"
        | "this" | "thread_local" | "throw" | "trait" | "try" | "type" | "typedef" | "typeid"
        | "typename" | "typeof" | "union" | "unless" | "unorm" | "unsafe" | "unsized" | "use"
        | "using" | "varying" | "virtual" | "volatile" | "wgsl" | "where" | "with"
        | "writeonly" | "yield" => format!("_gl_{ident}"),
        _ => ident.to_owned(),
    }
}

struct Translator {
    tokens: Vec<Token>,
    pos: usize,
    found_main_image: bool,
    current_main_out: Option<String>,
    global_env: HashMap<String, u8>,
}

impl Translator {
    fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            found_main_image: false,
            current_main_out: None,
            global_env: default_type_env(),
        }
    }

    fn peek(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.pos + offset)
    }

    fn next(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let t = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(t)
        } else {
            None
        }
    }

    fn is_punct(&self, offset: usize, p: &str) -> bool {
        self.peek(offset)
            .is_some_and(|t| t.kind == TokKind::Punct && t.text == p)
    }

    fn translate_module(&mut self) -> Result<String, String> {
        let mut out = String::new();
        while self.pos < self.tokens.len() {
            // Skip `uniform ...;` and `precision ...;`
            if let Some(tok) = self.peek(0)
                && tok.kind == TokKind::Ident
                && matches!(tok.text.as_str(), "uniform" | "precision" | "layout")
            {
                while let Some(t) = self.next() {
                    if t.text == ";" {
                        break;
                    }
                }
                continue;
            }

            // Optional `const` qualifier for top-level constants
            let mut is_const = false;
            if let Some(tok) = self.peek(0)
                && tok.kind == TokKind::Ident
                && tok.text == "const"
            {
                is_const = true;
                self.next();
            }

            let Some(type_tok) = self.next() else {
                break;
            };
            if type_tok.kind != TokKind::Ident {
                continue;
            }
            let Some(wgsl_type) = map_glsl_type(&type_tok.text) else {
                // Skip unknown top-level token cleanly until `;` or `{}`
                if type_tok.text == ";" {
                    continue;
                }
                return Err(format!("Unsupported top-level GLSL token: '{}'", type_tok.text));
            };

            let Some(name_tok) = self.next() else {
                return Err("Unexpected EOF after GLSL type".to_owned());
            };
            if self.is_punct(0, "(") {
                let func = self.translate_function(wgsl_type, &name_tok.text)?;
                out.push_str(&func);
                out.push('\n');
            } else {
                // Global variable / constant declaration(s)
                let mut env = self.global_env.clone();
                let decl = self.translate_decl_tail(
                    wgsl_type,
                    name_tok.text,
                    if is_const { "const" } else { "var<private>" },
                    &mut env,
                )?;
                self.global_env = env;
                out.push_str(&decl);
                out.push('\n');
            }
        }
        Ok(out)
    }

    fn translate_function(&mut self, ret_type: &str, name: &str) -> Result<String, String> {
        let param_tokens = self.collect_balanced("(", ")")?;
        let params = split_top_level(&param_tokens, ",");

        let is_main = name == "mainImage";
        let mut wgsl_params = Vec::new();
        let mut mutable_shadows = String::new();
        let mut main_out_name: Option<String> = None;
        let mut local_env = self.global_env.clone();
        if let Some(arity) = glsl_type_arity(ret_type) {
            let fn_name = sanitize_wgsl_ident(name);
            self.global_env.insert(fn_name.clone(), arity);
            local_env.insert(fn_name, arity);
        }

        for p in params {
            if p.is_empty() {
                continue;
            }
            let mut idx = 0;
            let mut qual = "";
            while idx < p.len()
                && p[idx].kind == TokKind::Ident
                && matches!(p[idx].text.as_str(), "in" | "out" | "inout" | "const" | "highp" | "mediump" | "lowp")
            {
                if matches!(p[idx].text.as_str(), "out" | "inout") {
                    qual = p[idx].text.as_str();
                }
                idx += 1;
            }
            if idx + 1 >= p.len() {
                continue;
            }
            let ptype = map_glsl_type(&p[idx].text)
                .ok_or_else(|| format!("Unsupported parameter type '{}'", p[idx].text))?;
            let pname = sanitize_wgsl_ident(&p[idx + 1].text);
            if let Some(arity) = glsl_type_arity(ptype) {
                local_env.insert(pname.clone(), arity);
            }
            if is_main && qual == "out" && main_out_name.is_none() {
                main_out_name = Some(pname);
                continue;
            }
            if is_main {
                wgsl_params.push(format!("{pname}: {ptype}"));
            } else {
                // GLSL parameters are mutable by default; shadow them with local `var` in WGSL.
                let arg_name = format!("_arg_{pname}");
                wgsl_params.push(format!("{arg_name}: {ptype}"));
                mutable_shadows.push_str(&format!("    var {pname}: {ptype} = {arg_name};\n"));
            }
        }

        // Skip forward declaration ending in `;`
        if self.is_punct(0, ";") {
            self.next();
            return Ok(String::new());
        }

        let body_tokens = self.collect_balanced("{", "}")?;
        if is_main {
            self.found_main_image = true;
            let out_var = main_out_name.unwrap_or_else(|| "fragColor".to_owned());
            local_env.insert(out_var.clone(), 4);
            self.current_main_out = Some(out_var.clone());
            let body = self.translate_block_tokens(&body_tokens, &mut local_env)?;
            self.current_main_out = None;
            Ok(format!(
                "fn mainImage({}) -> vec4<f32> {{\n    var {out_var}: vec4<f32> = vec4<f32>(0.0);\n{body}\n    return {out_var};\n}}\n",
                wgsl_params.join(", ")
            ))
        } else {
            let ret_sig = if ret_type == "void" {
                String::new()
            } else {
                format!(" -> {ret_type}")
            };
            let fn_name = sanitize_wgsl_ident(name);
            let body = self.translate_block_tokens(&body_tokens, &mut local_env)?;
            Ok(format!(
                "fn {fn_name}({}){ret_sig} {{\n{mutable_shadows}{body}\n}}\n",
                wgsl_params.join(", ")
            ))
        }
    }

    fn translate_decl_tail(
        &mut self,
        wgsl_type: &str,
        first_name: String,
        storage: &str,
        env: &mut HashMap<String, u8>,
    ) -> Result<String, String> {
        let mut collected = vec![Token {
            kind: TokKind::Ident,
            text: first_name,
        }];
        while let Some(tok) = self.next() {
            if tok.kind == TokKind::Punct && tok.text == ";" {
                break;
            }
            collected.push(tok);
        }
        format_decl_list(wgsl_type, &collected, storage, env)
    }

    fn collect_balanced(&mut self, open: &str, close: &str) -> Result<Vec<Token>, String> {
        let first = self
            .next()
            .ok_or_else(|| format!("Expected '{open}', got EOF"))?;
        if first.text != open {
            return Err(format!("Expected '{open}', got '{}'", first.text));
        }
        let mut depth = 1usize;
        let mut out = Vec::new();
        while let Some(tok) = self.next() {
            if tok.kind == TokKind::Punct {
                if tok.text == open {
                    depth += 1;
                } else if tok.text == close {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                }
            }
            out.push(tok);
        }
        Err(format!("Unclosed '{open}' in GLSL shader"))
    }

    fn translate_block_tokens(
        &self,
        tokens: &[Token],
        env: &mut HashMap<String, u8>,
    ) -> Result<String, String> {
        let mut out = String::new();
        let mut i = 0;
        while i < tokens.len() {
            let tok = &tokens[i];
            if tok.kind == TokKind::Punct && tok.text == ";" {
                i += 1;
                continue;
            }
            if tok.kind == TokKind::Punct && tok.text == "{" {
                let (inner, next_i) = slice_balanced(tokens, i, "{", "}")?;
                let mut child_env = env.clone();
                out.push_str("    {\n");
                out.push_str(&self.translate_block_tokens(inner, &mut child_env)?);
                out.push_str("    }\n");
                i = next_i;
                continue;
            }

            if tok.kind == TokKind::Ident {
                match tok.text.as_str() {
                    "if" => {
                        let (cond, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                        let cond_s = translate_expr(cond, env)?;
                        out.push_str(&format!("    if ({cond_s}) "));
                        let mut child_env = env.clone();
                        if next_i < tokens.len() && tokens[next_i].text == "{" {
                            let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(blk, &mut child_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(stmt, &mut child_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        }
                        i = next_i;
                        continue;
                    }
                    "else" => {
                        let mut child_env = env.clone();
                        if i + 1 < tokens.len() && tokens[i + 1].text == "if" {
                            out.push_str("    else ");
                            i += 1;
                            let (cond, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                            let cond_s = translate_expr(cond, env)?;
                            out.push_str(&format!("if ({cond_s}) "));
                            if next_i < tokens.len() && tokens[next_i].text == "{" {
                                let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                                out.push_str("{\n");
                                out.push_str(&self.translate_block_tokens(blk, &mut child_env)?);
                                out.push_str("    }\n");
                                next_i = after;
                            } else {
                                let (stmt, after) = slice_until_semi(tokens, next_i);
                                out.push_str("{\n");
                                out.push_str(&self.translate_block_tokens(stmt, &mut child_env)?);
                                out.push_str("    }\n");
                                next_i = after;
                            }
                            i = next_i;
                            continue;
                        }
                        let mut next_i = i + 1;
                        if next_i < tokens.len() && tokens[next_i].text == "{" {
                            let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                            out.push_str("    else {\n");
                            out.push_str(&self.translate_block_tokens(blk, &mut child_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("    else {\n");
                            out.push_str(&self.translate_block_tokens(stmt, &mut child_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        }
                        i = next_i;
                        continue;
                    }
                    "for" => {
                        let (hdr, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                        let parts = split_top_level(hdr, ";");
                        let mut loop_env = env.clone();
                        let init_s = parts
                            .first()
                            .map(|p| translate_for_init(p, &mut loop_env))
                            .transpose()?
                            .unwrap_or_default();
                        let cond_s = parts
                            .get(1)
                            .map(|p| translate_expr(p, &loop_env))
                            .transpose()?
                            .unwrap_or_default();
                        let step_s = parts
                            .get(2)
                            .map(|p| translate_step(p, &loop_env))
                            .transpose()?
                            .unwrap_or_default();
                        out.push_str(&format!("    for ({init_s}; {cond_s}; {step_s}) "));
                        if next_i < tokens.len() && tokens[next_i].text == "{" {
                            let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(blk, &mut loop_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(stmt, &mut loop_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        }
                        i = next_i;
                        continue;
                    }
                    "while" => {
                        let (cond, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                        let cond_s = translate_expr(cond, env)?;
                        out.push_str(&format!("    while ({cond_s}) "));
                        let mut child_env = env.clone();
                        if next_i < tokens.len() && tokens[next_i].text == "{" {
                            let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(blk, &mut child_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(stmt, &mut child_env)?);
                            out.push_str("    }\n");
                            next_i = after;
                        }
                        i = next_i;
                        continue;
                    }
                    "return" => {
                        let (expr, next_i) = slice_until_semi_inner(tokens, i + 1);
                        if expr.is_empty() {
                            if let Some(ref out_var) = self.current_main_out {
                                out.push_str(&format!("    return {out_var};\n"));
                            } else {
                                out.push_str("    return;\n");
                            }
                        } else {
                            out.push_str(&format!("    return {};\n", translate_expr(expr, env)?));
                        }
                        i = next_i;
                        continue;
                    }
                    "break" | "continue" => {
                        out.push_str(&format!("    {};\n", tok.text));
                        i += 1;
                        if i < tokens.len() && tokens[i].text == ";" {
                            i += 1;
                        }
                        continue;
                    }
                    "const" => {
                        if i + 1 < tokens.len()
                            && let Some(wgsl_type) = map_glsl_type(&tokens[i + 1].text)
                        {
                            let (decl, next_i) = slice_until_semi_inner(tokens, i + 2);
                            out.push_str("    ");
                            out.push_str(&format_decl_list(wgsl_type, decl, "let", env)?);
                            out.push('\n');
                            i = next_i;
                            continue;
                        }
                    }
                    _ => {
                        if let Some(wgsl_type) = map_glsl_type(&tok.text)
                            && i + 1 < tokens.len()
                            && tokens[i + 1].kind == TokKind::Ident
                        {
                            let (decl, next_i) = slice_until_semi_inner(tokens, i + 1);
                            out.push_str("    ");
                            out.push_str(&format_decl_list(wgsl_type, decl, "var", env)?);
                            out.push('\n');
                            i = next_i;
                            continue;
                        }
                    }
                }
            }

            let (stmt, next_i) = slice_until_semi_inner(tokens, i);
            if !stmt.is_empty() {
                if let Some(expanded) = try_translate_swizzle_assign(stmt, env)? {
                    out.push_str(&format!("    {expanded}\n"));
                } else {
                    let s = translate_step(stmt, env)?;
                    out.push_str(&format!("    {s};\n"));
                }
            }
            i = next_i;
        }
        Ok(out)
    }
}

fn format_decl_list(
    wgsl_type: &str,
    tokens: &[Token],
    storage: &str,
    env: &mut HashMap<String, u8>,
) -> Result<String, String> {
    let items = split_top_level(tokens, ",");
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        if item.is_empty() {
            continue;
        }
        let name = sanitize_wgsl_ident(&item[0].text);
        if let Some(arity) = glsl_type_arity(wgsl_type) {
            env.insert(name.clone(), arity);
        }
        if let Some(eq_idx) = item.iter().position(|t| t.kind == TokKind::Punct && t.text == "=") {
            let rhs = translate_expr(&item[eq_idx + 1..], env)?;
            parts.push(format!("{storage} {name}: {wgsl_type} = {rhs};"));
        } else {
            parts.push(format!("{storage} {name}: {wgsl_type};"));
        }
    }
    Ok(parts.join(" "))
}

fn translate_for_init(tokens: &[Token], env: &mut HashMap<String, u8>) -> Result<String, String> {
    if tokens.is_empty() {
        return Ok(String::new());
    }
    if tokens[0].kind == TokKind::Ident
        && let Some(wgsl_type) = map_glsl_type(&tokens[0].text)
        && tokens.len() >= 2
    {
        let decl = format_decl_list(wgsl_type, &tokens[1..], "var", env)?;
        return Ok(decl.trim_end_matches(';').to_owned());
    }
    translate_step(tokens, env)
}

fn map_swizzle_char(c: char) -> Option<char> {
    match c {
        'x' | 'y' | 'z' | 'w' | 'r' | 'g' | 'b' | 'a' => Some(c),
        's' => Some('x'),
        't' => Some('y'),
        'p' => Some('z'),
        'q' => Some('w'),
        _ => None,
    }
}

fn try_translate_swizzle_assign(
    stmt: &[Token],
    env: &HashMap<String, u8>,
) -> Result<Option<String>, String> {
    let mut depth = 0usize;
    let mut eq_idx = None;
    for (i, tok) in stmt.iter().enumerate() {
        if tok.kind == TokKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "=" | "+=" | "-=" | "*=" | "/=" if depth == 0 => {
                    eq_idx = Some(i);
                    break;
                }
                _ => {}
            }
        }
    }
    let Some(eq_idx) = eq_idx else {
        return Ok(None);
    };
    let lhs = &stmt[..eq_idx];
    let rhs = &stmt[eq_idx + 1..];
    if lhs.len() < 3 || rhs.is_empty() {
        return Ok(None);
    }
    if lhs[lhs.len() - 2].kind != TokKind::Punct || lhs[lhs.len() - 2].text != "." {
        return Ok(None);
    }
    let swz_tok = &lhs[lhs.len() - 1];
    if swz_tok.kind != TokKind::Ident || !(2..=4).contains(&swz_tok.text.len()) {
        return Ok(None);
    }
    let Some(mapped_chars): Option<Vec<char>> =
        swz_tok.text.chars().map(map_swizzle_char).collect()
    else {
        return Ok(None);
    };

    let n = mapped_chars.len();
    let wgsl_swz: String = mapped_chars.iter().collect();
    let base_s = translate_expr(&lhs[..lhs.len() - 2], env)?;
    let rhs_s = translate_expr(rhs, env)?;
    let op = stmt[eq_idx].text.as_str();
    let init = if op == "=" {
        format!("vec{n}<f32>({rhs_s})")
    } else {
        let bin_op = &op[..1];
        format!("({base_s}.{wgsl_swz}) {bin_op} vec{n}<f32>({rhs_s})")
    };
    let comps = ['x', 'y', 'z', 'w'];
    let mut assigns = String::new();
    for (idx, ch) in mapped_chars.iter().enumerate() {
        if idx > 0 {
            assigns.push(' ');
        }
        assigns.push_str(&format!("{base_s}.{ch} = _sw.{};", comps[idx]));
    }
    Ok(Some(format!("{{ let _sw = {init}; {assigns} }}")))
}

fn translate_step(tokens: &[Token], env: &HashMap<String, u8>) -> Result<String, String> {
    if tokens.len() == 2 && tokens[1].kind == TokKind::Punct {
        if tokens[1].text == "++" {
            let var = translate_expr(&tokens[0..1], env)?;
            return Ok(format!("{var} = {var} + 1"));
        }
        if tokens[1].text == "--" {
            let var = translate_expr(&tokens[0..1], env)?;
            return Ok(format!("{var} = {var} - 1"));
        }
    }
    if tokens.len() == 2 && tokens[0].kind == TokKind::Punct {
        if tokens[0].text == "++" {
            let var = translate_expr(&tokens[1..2], env)?;
            return Ok(format!("{var} = {var} + 1"));
        }
        if tokens[0].text == "--" {
            let var = translate_expr(&tokens[1..2], env)?;
            return Ok(format!("{var} = {var} - 1"));
        }
    }
    translate_expr(tokens, env)
}

fn infer_expr_arity(tokens: &[Token], env: &HashMap<String, u8>) -> Option<u8> {
    if tokens.is_empty() {
        return None;
    }
    let add_terms = split_top_level_additive(tokens);
    if add_terms.len() > 1 {
        let mut best: Option<u8> = None;
        for (_, term) in add_terms {
            if let Some(a) = infer_expr_arity(term, env) {
                best = Some(best.map_or(a, |b| b.max(a)));
            }
        }
        return best;
    }
    let mul_terms = split_top_level_ops(tokens, &["*", "/"]);
    if mul_terms.len() > 1 {
        let mut best: Option<u8> = None;
        for (_, term) in mul_terms {
            if let Some(a) = infer_expr_arity(term, env) {
                best = Some(best.map_or(a, |b| b.max(a)));
            }
        }
        return best;
    }
    if let Some((q_idx, c_idx)) = find_top_level_ternary(tokens) {
        let t = infer_expr_arity(&tokens[q_idx + 1..c_idx], env);
        let f = infer_expr_arity(&tokens[c_idx + 1..], env);
        return match (t, f) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }

    // Handle leading unary +/- on a single term.
    let mut start = 0usize;
    while start < tokens.len()
        && tokens[start].kind == TokKind::Punct
        && matches!(tokens[start].text.as_str(), "+" | "-")
    {
        start += 1;
    }
    let toks = &tokens[start..];
    if toks.is_empty() {
        return None;
    }

    // Trailing swizzle `.xyz` determines result arity.
    if toks.len() >= 3
        && toks[toks.len() - 2].kind == TokKind::Punct
        && toks[toks.len() - 2].text == "."
        && toks[toks.len() - 1].kind == TokKind::Ident
    {
        let swz = &toks[toks.len() - 1].text;
        if (1..=4).contains(&swz.len()) && swz.chars().all(|c| map_swizzle_char(c).is_some()) {
            return Some(swz.len() as u8);
        }
    }

    // Parenthesized expression.
    if toks[0].kind == TokKind::Punct
        && toks[0].text == "("
        && let Ok((inner, end)) = slice_balanced(toks, 0, "(", ")")
        && end == toks.len()
    {
        return infer_expr_arity(inner, env);
    }

    // Single numeric literal.
    if toks.len() == 1 && toks[0].kind == TokKind::Number {
        return if toks[0].text.ends_with('u') {
            None
        } else {
            Some(1)
        };
    }

    // Array-indexed Ghostty uniforms (e.g. `iPalette[i]`, `iChannelResolution[0]`, `iChannelTime[0]`).
    if toks.len() >= 3
        && toks[0].kind == TokKind::Ident
        && toks[1].kind == TokKind::Punct
        && toks[1].text == "["
        && let Ok((_, end)) = slice_balanced(toks, 1, "[", "]")
        && end == toks.len()
    {
        return env.get(&toks[0].text).copied();
    }

    // Single identifier lookup.
    if toks.len() == 1 && toks[0].kind == TokKind::Ident {
        return env.get(&toks[0].text).copied();
    }

    // Function call or vector constructor.
    if toks[0].kind == TokKind::Ident
        && toks.len() >= 3
        && toks[1].kind == TokKind::Punct
        && toks[1].text == "("
        && let Ok((args_raw, end)) = slice_balanced(toks, 1, "(", ")")
        && end == toks.len()
    {
        let name = toks[0].text.as_str();
        return match name {
            "vec2" => Some(2),
            "vec3" => Some(3),
            "vec4" | "texture" | "texture2D" => Some(4),
            "float" | "length" | "dot" | "distance" => Some(1),
            "abs" | "normalize" | "max" | "min" | "clamp" | "mix" | "smoothstep" | "step"
            | "floor" | "ceil" | "fract" | "sin" | "cos" | "tan" | "pow" | "sqrt" | "exp"
            | "log" | "inversesqrt" | "dFdx" | "dFdy" | "mod" | "sign" => split_top_level(args_raw, ",")
                .into_iter()
                .filter_map(|a| infer_expr_arity(a, env))
                .max(),
            _ => env.get(name).copied(),
        };
    }

    None
}

fn has_top_level_bool_or_comma(tokens: &[Token]) -> bool {
    let mut depth = 0usize;
    for tok in tokens {
        if tok.kind == TokKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||" | "," if depth == 0 => {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

fn split_top_level_additive(tokens: &[Token]) -> Vec<(Option<&'static str>, &[Token])> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut cur_op: Option<&'static str> = None;
    for i in 0..tokens.len() {
        let tok = &tokens[i];
        if tok.kind == TokKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "+" | "-" if depth == 0 && i > start => {
                    let prev = &tokens[i - 1];
                    let prev_is_operand = prev.kind != TokKind::Punct
                        || matches!(prev.text.as_str(), ")" | "]");
                    if prev_is_operand {
                        parts.push((cur_op, &tokens[start..i]));
                        cur_op = Some(if tok.text == "+" { "+" } else { "-" });
                        start = i + 1;
                    }
                }
                _ => {}
            }
        }
    }
    if start < tokens.len() {
        parts.push((cur_op, &tokens[start..]));
    }
    parts
}

fn split_top_level_ops<'a>(tokens: &'a [Token], ops: &[&'static str]) -> Vec<(Option<&'static str>, &'a [Token])> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut cur_op: Option<&'static str> = None;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                s if depth == 0 => {
                    if let Some(&matched) = ops.iter().find(|&&o| o == s) {
                        parts.push((cur_op, &tokens[start..i]));
                        cur_op = Some(matched);
                        start = i + 1;
                    }
                }
                _ => {}
            }
        }
    }
    if start < tokens.len() {
        parts.push((cur_op, &tokens[start..]));
    }
    parts
}

fn promote_if_needed(expr_s: String, expr_arity: Option<u8>, target_arity: u8) -> String {
    if (2..=4).contains(&target_arity) && expr_arity == Some(1) {
        format!("vec{target_arity}<f32>({expr_s})")
    } else {
        expr_s
    }
}

fn translate_expr(tokens: &[Token], env: &HashMap<String, u8>) -> Result<String, String> {
    if tokens.is_empty() {
        return Ok(String::new());
    }

    // Handle top-level assignment `lhs op rhs` first so additive promotion only inspects `rhs`.
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate() {
        if t.kind == TokKind::Punct {
            match t.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "=" | "+=" | "-=" | "*=" | "/=" if depth == 0 && i > 0 => {
                    let lhs = translate_expr(&tokens[..i], env)?;
                    let rhs = translate_expr(&tokens[i + 1..], env)?;
                    return Ok(format!("{lhs} {} {rhs}", t.text));
                }
                _ => {}
            }
        }
    }

    // Handle top-level ternary `cond ? a : b` -> `select(b, a, cond)`.
    if let Some((q_idx, c_idx)) = find_top_level_ternary(tokens) {
        let cond = translate_expr(&tokens[..q_idx], env)?;
        let t_expr = translate_expr(&tokens[q_idx + 1..c_idx], env)?;
        let f_expr = translate_expr(&tokens[c_idx + 1..], env)?;
        return Ok(format!("select({f_expr}, {t_expr}, {cond})"));
    }

    // Promote scalar operands in vector `+` / `-` expressions (WGSL forbids `vecN +/- f32`).
    if !has_top_level_bool_or_comma(tokens) {
        let add_terms = split_top_level_additive(tokens);
        if add_terms.len() > 1 {
            let arities: Vec<Option<u8>> = add_terms
                .iter()
                .map(|(_, term)| infer_expr_arity(term, env))
                .collect();
            let max_arity = arities.iter().copied().flatten().max().unwrap_or(1);
            if (2..=4).contains(&max_arity) && arities.contains(&Some(1)) {
                let mut joined = String::new();
                for ((op, term), arity) in add_terms.into_iter().zip(arities) {
                    if let Some(op_s) = op {
                        joined.push(' ');
                        joined.push_str(op_s);
                        joined.push(' ');
                    }
                    let rendered = translate_expr(term, env)?;
                    joined.push_str(&promote_if_needed(rendered, arity, max_arity));
                }
                return Ok(joined);
            }
        }
    }

    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.kind == TokKind::Ident
            && i + 1 < tokens.len()
            && tokens[i + 1].kind == TokKind::Punct
            && tokens[i + 1].text == "("
        {
            let (args_raw, next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
            let args = split_top_level(args_raw, ",");
            let arg_arities: Vec<Option<u8>> =
                args.iter().map(|a| infer_expr_arity(a, env)).collect();
            let max_arg_arity = arg_arities.iter().copied().flatten().max().unwrap_or(1);
            let mut translated_args: Vec<String> = args
                .iter()
                .map(|a| translate_expr(a, env))
                .collect::<Result<_, _>>()?;

            if matches!(
                tok.text.as_str(),
                "max" | "min" | "clamp" | "step" | "smoothstep" | "mod"
            ) && (2..=4).contains(&max_arg_arity)
            {
                for (arg_s, &arity) in translated_args.iter_mut().zip(arg_arities.iter()) {
                    let prev = std::mem::take(arg_s);
                    *arg_s = promote_if_needed(prev, arity, max_arg_arity);
                }
            }

            match tok.text.as_str() {
                "texture" | "texture2D" if translated_args.len() >= 2 => {
                    out.push(format!("_st_sample({})", translated_args[1]));
                }
                "mod" if translated_args.len() == 2 => {
                    let a = &translated_args[0];
                    let b = &translated_args[1];
                    out.push(format!("(({a}) - ({b}) * floor(({a}) / ({b})))"));
                }
                "atan" if translated_args.len() == 2 => {
                    out.push(format!("atan2({}, {})", translated_args[0], translated_args[1]));
                }
                "inversesqrt" => {
                    out.push(format!("inverseSqrt({})", translated_args.join(", ")));
                }
                "dFdx" => {
                    out.push(format!("dpdx({})", translated_args.join(", ")));
                }
                "dFdy" => {
                    out.push(format!("dpdy({})", translated_args.join(", ")));
                }
                "float" => out.push(format!("f32({})", translated_args.join(", "))),
                "int" => out.push(format!("i32({})", translated_args.join(", "))),
                "uint" => out.push(format!("u32({})", translated_args.join(", "))),
                _ => {
                    if let Some(wgsl_ty) = map_glsl_type(&tok.text) {
                        out.push(format!("{wgsl_ty}({})", translated_args.join(", ")));
                    } else {
                        out.push(format!(
                            "{}({})",
                            sanitize_wgsl_ident(&tok.text),
                            translated_args.join(", ")
                        ));
                    }
                }
            }
            i = next_i;
            continue;
        }

        if tok.kind == TokKind::Ident
            && i + 1 < tokens.len()
            && tokens[i + 1].kind == TokKind::Punct
            && tokens[i + 1].text == "["
            && let Some((field, swz)) = map_indexed_vec4_uniform(&tok.text)
        {
            let (idx_raw, next_i) = slice_balanced(tokens, i + 1, "[", "]")?;
            let idx_expr = translate_expr(idx_raw, env)?;
            out.push(format!("{field}[{idx_expr}]{swz}"));
            i = next_i;
            continue;
        }

        if tok.kind == TokKind::Punct && tok.text == "(" {
            let (inner, next_i) = slice_balanced(tokens, i, "(", ")")?;
            out.push(format!("({})", translate_expr(inner, env)?));
            i = next_i;
            continue;
        }

        if tok.kind == TokKind::Ident {
            let after_dot = i > 0 && tokens[i - 1].kind == TokKind::Punct && tokens[i - 1].text == ".";
            if after_dot {
                out.push(tok.text.clone());
            } else if let Some(mapped) = map_uniform_ident(&tok.text) {
                out.push(mapped.to_owned());
            } else if let Some(ty) = map_glsl_type(&tok.text) {
                out.push(ty.to_owned());
            } else {
                out.push(sanitize_wgsl_ident(&tok.text));
            }
        } else {
            out.push(tok.text.clone());
        }
        i += 1;
    }

    Ok(join_tokens_cleanly(&out))
}

fn join_tokens_cleanly(parts: &[String]) -> String {
    let mut s = String::new();
    for (idx, p) in parts.iter().enumerate() {
        if idx > 0 {
            let prev = &parts[idx - 1];
            let no_space = prev == "."
                || p == "."
                || prev == "("
                || p == ")"
                || p == ","
                || prev == "["
                || p == "]";
            if !no_space {
                s.push(' ');
            }
        }
        s.push_str(p);
    }
    s
}

fn slice_balanced<'a>(
    tokens: &'a [Token],
    start: usize,
    open: &str,
    close: &str,
) -> Result<(&'a [Token], usize), String> {
    if start >= tokens.len() || tokens[start].text != open {
        return Err(format!("Expected '{open}' while parsing GLSL"));
    }
    let mut depth = 1usize;
    let mut i = start + 1;
    while i < tokens.len() {
        if tokens[i].kind == TokKind::Punct {
            if tokens[i].text == open {
                depth += 1;
            } else if tokens[i].text == close {
                depth -= 1;
                if depth == 0 {
                    return Ok((&tokens[start + 1..i], i + 1));
                }
            }
        }
        i += 1;
    }
    Err(format!("Unclosed '{open}' while parsing GLSL"))
}

fn slice_until_semi(tokens: &[Token], start: usize) -> (&[Token], usize) {
    let mut depth = 0usize;
    let mut i = start;
    while i < tokens.len() {
        if tokens[i].kind == TokKind::Punct {
            match tokens[i].text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                ";" if depth == 0 => return (&tokens[start..i + 1], i + 1),
                _ => {}
            }
        }
        i += 1;
    }
    (&tokens[start..], tokens.len())
}

fn slice_until_semi_inner(tokens: &[Token], start: usize) -> (&[Token], usize) {
    let mut depth = 0usize;
    let mut i = start;
    while i < tokens.len() {
        if tokens[i].kind == TokKind::Punct {
            match tokens[i].text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                ";" if depth == 0 => return (&tokens[start..i], i + 1),
                _ => {}
            }
        }
        i += 1;
    }
    (&tokens[start..], tokens.len())
}

fn split_top_level<'a>(tokens: &'a [Token], sep: &str) -> Vec<&'a [Token]> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                s if s == sep && depth == 0 => {
                    parts.push(&tokens[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    if start < tokens.len() {
        parts.push(&tokens[start..]);
    }
    parts
}

fn find_top_level_ternary(tokens: &[Token]) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut q_idx = None;
    let mut ternary_depth = 0usize;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "?" if depth == 0 => {
                    if q_idx.is_none() {
                        q_idx = Some(i);
                    } else {
                        ternary_depth += 1;
                    }
                }
                ":" if depth == 0 && q_idx.is_some() => {
                    if ternary_depth == 0 {
                        return Some((q_idx.unwrap(), i));
                    }
                    ternary_depth -= 1;
                }
                _ => {}
            }
        }
    }
    None
}
