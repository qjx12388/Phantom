use bytemuck::{Pod, Zeroable};

/// Uniform layout shared between Rust and custom post-processing shaders (both WGSL and Shadertoy GLSL).
///
/// The first 16 bytes (`i_resolution`, `i_time`, `i_time_delta`) match the legacy
/// `PostUniforms { resolution: vec2<f32>, time_secs: f32, _pad: f32 }` layout in
/// `shaders/post_passthrough.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct PostUniforms {
    pub i_resolution: [f32; 2],
    pub i_time: f32,
    pub i_time_delta: f32,
    pub i_frame: i32,
    pub i_focus: i32,
    pub i_time_cursor_change: f32,
    pub _pad0: f32,
    pub i_current_cursor: [f32; 4],
    pub i_previous_cursor: [f32; 4],
    pub i_current_cursor_color: [f32; 4],
    pub i_previous_cursor_color: [f32; 4],
    pub i_resolution_full: [f32; 4],
}

const _: () = assert!(core::mem::size_of::<PostUniforms>() == 112);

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
    let (cleaned, defines) = preprocess_glsl(glsl);
    let tokens = tokenize(&cleaned)?;
    let expanded = apply_object_defines(tokens, &defines);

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

const WGSL_PREAMBLE: &str = r#"// Auto-translated from Ghostty / Shadertoy GLSL.
struct PostUniforms {
    i_resolution: vec2<f32>,
    i_time: f32,
    i_time_delta: f32,
    i_frame: i32,
    i_focus: i32,
    i_time_cursor_change: f32,
    _pad0: f32,
    i_current_cursor: vec4<f32>,
    i_previous_cursor: vec4<f32>,
    i_current_cursor_color: vec4<f32>,
    i_previous_cursor_color: vec4<f32>,
    i_resolution_full: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: PostUniforms;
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
    return vec3<f32>(u.i_resolution_full.x, u.i_resolution_full.y, max(u.i_resolution_full.z, 1.0));
}

fn _st_sample(uv: vec2<f32>) -> vec4<f32> {
    let flipped = vec2<f32>(uv.x, 1.0 - uv.y);
    return textureSampleLevel(iChannel0, iChannel0_sampler, flipped, 0.0);
}
"#;

fn preprocess_glsl(src: &str) -> (String, Vec<(String, Vec<Token>)>) {
    let stripped = strip_comments(src);
    let mut out = String::with_capacity(stripped.len());
    let mut defines = Vec::new();
    for line in stripped.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("#define") {
            let rest = rest.trim_start();
            // Skip function-like macros (`#define FOO(x) ...`) and keep object-like `#define NAME val`.
            let name_end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let name = &rest[..name_end];
            let after_name = &rest[name_end..];
            if !name.is_empty() && !after_name.starts_with('(') {
                let val_str = after_name.trim();
                if let Ok(toks) = tokenize(val_str)
                    && !toks.is_empty()
                {
                    defines.push((name.to_owned(), toks));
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
    (out, defines)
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

fn apply_object_defines(tokens: Vec<Token>, defines: &[(String, Vec<Token>)]) -> Vec<Token> {
    if defines.is_empty() {
        return tokens;
    }
    let mut current = tokens;
    // Allow chained simple #defines up to 4 passes.
    for _ in 0..4 {
        let mut changed = false;
        let mut next = Vec::with_capacity(current.len());
        for tok in &current {
            if tok.kind == TokKind::Ident
                && let Some((_, repl)) = defines.iter().find(|(k, _)| k == &tok.text)
            {
                next.extend(repl.iter().cloned());
                changed = true;
                continue;
            }
            next.push(tok.clone());
        }
        current = next;
        if !changed {
            break;
        }
    }
    current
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
        "iFrame" => Some("u.i_frame"),
        "iFocus" => Some("u.i_focus"),
        "iTimeCursorChange" => Some("u.i_time_cursor_change"),
        "iCurrentCursor" => Some("u.i_current_cursor"),
        "iPreviousCursor" => Some("u.i_previous_cursor"),
        "iCurrentCursorColor" => Some("u.i_current_cursor_color"),
        "iPreviousCursorColor" => Some("u.i_previous_cursor_color"),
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
}

impl Translator {
    fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            found_main_image: false,
            current_main_out: None,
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
                let decl = self.translate_decl_tail(
                    wgsl_type,
                    name_tok.text,
                    if is_const { "const" } else { "var<private>" },
                )?;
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
        let mut main_out_name: Option<String> = None;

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
            if is_main && qual == "out" && main_out_name.is_none() {
                main_out_name = Some(pname);
                continue;
            }
            wgsl_params.push(format!("{pname}: {ptype}"));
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
            self.current_main_out = Some(out_var.clone());
            let body = self.translate_block_tokens(&body_tokens)?;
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
            let body = self.translate_block_tokens(&body_tokens)?;
            Ok(format!(
                "fn {fn_name}({}){ret_sig} {{\n{body}\n}}\n",
                wgsl_params.join(", ")
            ))
        }
    }

    fn translate_decl_tail(
        &mut self,
        wgsl_type: &str,
        first_name: String,
        storage: &str,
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
        format_decl_list(wgsl_type, &collected, storage)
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

    fn translate_block_tokens(&self, tokens: &[Token]) -> Result<String, String> {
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
                out.push_str("    {\n");
                out.push_str(&self.translate_block_tokens(inner)?);
                out.push_str("    }\n");
                i = next_i;
                continue;
            }

            if tok.kind == TokKind::Ident {
                match tok.text.as_str() {
                    "if" => {
                        let (cond, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                        let cond_s = translate_expr(cond)?;
                        out.push_str(&format!("    if ({cond_s}) "));
                        if next_i < tokens.len() && tokens[next_i].text == "{" {
                            let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(blk)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(stmt)?);
                            out.push_str("    }\n");
                            next_i = after;
                        }
                        i = next_i;
                        continue;
                    }
                    "else" => {
                        if i + 1 < tokens.len() && tokens[i + 1].text == "if" {
                            out.push_str("    else ");
                            i += 1;
                            // Handle `else if` inline
                            let (cond, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                            let cond_s = translate_expr(cond)?;
                            out.push_str(&format!("if ({cond_s}) "));
                            if next_i < tokens.len() && tokens[next_i].text == "{" {
                                let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                                out.push_str("{\n");
                                out.push_str(&self.translate_block_tokens(blk)?);
                                out.push_str("    }\n");
                                next_i = after;
                            } else {
                                let (stmt, after) = slice_until_semi(tokens, next_i);
                                out.push_str("{\n");
                                out.push_str(&self.translate_block_tokens(stmt)?);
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
                            out.push_str(&self.translate_block_tokens(blk)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("    else {\n");
                            out.push_str(&self.translate_block_tokens(stmt)?);
                            out.push_str("    }\n");
                            next_i = after;
                        }
                        i = next_i;
                        continue;
                    }
                    "for" => {
                        let (hdr, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                        let parts = split_top_level(hdr, ";");
                        let init_s = parts
                            .first()
                            .map(|p| translate_for_init(p))
                            .transpose()?
                            .unwrap_or_default();
                        let cond_s = parts
                            .get(1)
                            .map(|p| translate_expr(p))
                            .transpose()?
                            .unwrap_or_default();
                        let step_s = parts
                            .get(2)
                            .map(|p| translate_step(p))
                            .transpose()?
                            .unwrap_or_default();
                        out.push_str(&format!("    for ({init_s}; {cond_s}; {step_s}) "));
                        if next_i < tokens.len() && tokens[next_i].text == "{" {
                            let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(blk)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(stmt)?);
                            out.push_str("    }\n");
                            next_i = after;
                        }
                        i = next_i;
                        continue;
                    }
                    "while" => {
                        let (cond, mut next_i) = slice_balanced(tokens, i + 1, "(", ")")?;
                        let cond_s = translate_expr(cond)?;
                        out.push_str(&format!("    while ({cond_s}) "));
                        if next_i < tokens.len() && tokens[next_i].text == "{" {
                            let (blk, after) = slice_balanced(tokens, next_i, "{", "}")?;
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(blk)?);
                            out.push_str("    }\n");
                            next_i = after;
                        } else {
                            let (stmt, after) = slice_until_semi(tokens, next_i);
                            out.push_str("{\n");
                            out.push_str(&self.translate_block_tokens(stmt)?);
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
                            out.push_str(&format!("    return {};\n", translate_expr(expr)?));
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
                            out.push_str(&format_decl_list(wgsl_type, decl, "let")?);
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
                            out.push_str(&format_decl_list(wgsl_type, decl, "var")?);
                            out.push('\n');
                            i = next_i;
                            continue;
                        }
                    }
                }
            }

            let (stmt, next_i) = slice_until_semi_inner(tokens, i);
            if !stmt.is_empty() {
                let s = translate_step(stmt)?;
                out.push_str(&format!("    {s};\n"));
            }
            i = next_i;
        }
        Ok(out)
    }
}

fn format_decl_list(wgsl_type: &str, tokens: &[Token], storage: &str) -> Result<String, String> {
    let items = split_top_level(tokens, ",");
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        if item.is_empty() {
            continue;
        }
        let name = sanitize_wgsl_ident(&item[0].text);
        if let Some(eq_idx) = item.iter().position(|t| t.kind == TokKind::Punct && t.text == "=") {
            let rhs = translate_expr(&item[eq_idx + 1..])?;
            parts.push(format!("{storage} {name}: {wgsl_type} = {rhs};"));
        } else {
            parts.push(format!("{storage} {name}: {wgsl_type};"));
        }
    }
    Ok(parts.join(" "))
}

fn translate_for_init(tokens: &[Token]) -> Result<String, String> {
    if tokens.is_empty() {
        return Ok(String::new());
    }
    if tokens[0].kind == TokKind::Ident
        && let Some(wgsl_type) = map_glsl_type(&tokens[0].text)
        && tokens.len() >= 2
    {
        let decl = format_decl_list(wgsl_type, &tokens[1..], "var")?;
        return Ok(decl.trim_end_matches(';').to_owned());
    }
    translate_step(tokens)
}

fn translate_step(tokens: &[Token]) -> Result<String, String> {
    if tokens.len() == 2 && tokens[1].kind == TokKind::Punct {
        if tokens[1].text == "++" {
            let var = translate_expr(&tokens[0..1])?;
            return Ok(format!("{var} = {var} + 1"));
        }
        if tokens[1].text == "--" {
            let var = translate_expr(&tokens[0..1])?;
            return Ok(format!("{var} = {var} - 1"));
        }
    }
    if tokens.len() == 2 && tokens[0].kind == TokKind::Punct {
        if tokens[0].text == "++" {
            let var = translate_expr(&tokens[1..2])?;
            return Ok(format!("{var} = {var} + 1"));
        }
        if tokens[0].text == "--" {
            let var = translate_expr(&tokens[1..2])?;
            return Ok(format!("{var} = {var} - 1"));
        }
    }
    translate_expr(tokens)
}

fn translate_expr(tokens: &[Token]) -> Result<String, String> {
    if tokens.is_empty() {
        return Ok(String::new());
    }

    // Handle top-level ternary `cond ? a : b` -> `select(b, a, cond)`.
    if let Some((q_idx, c_idx)) = find_top_level_ternary(tokens) {
        let cond = translate_expr(&tokens[..q_idx])?;
        let t_expr = translate_expr(&tokens[q_idx + 1..c_idx])?;
        let f_expr = translate_expr(&tokens[c_idx + 1..])?;
        return Ok(format!("select({f_expr}, {t_expr}, {cond})"));
    }

    // Handle top-level assignment rhs with ternary cleanly: `x = cond ? a : b`.
    if let Some(eq_idx) = tokens.iter().position(|t| {
        t.kind == TokKind::Punct && matches!(t.text.as_str(), "=" | "+=" | "-=" | "*=" | "/=")
    }) && eq_idx > 0
        && find_top_level_ternary(&tokens[eq_idx + 1..]).is_some()
    {
        let lhs = translate_expr(&tokens[..eq_idx])?;
        let rhs = translate_expr(&tokens[eq_idx + 1..])?;
        return Ok(format!("{lhs} {} {rhs}", tokens[eq_idx].text));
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
            let translated_args: Vec<String> = args
                .iter()
                .map(|a| translate_expr(a))
                .collect::<Result<_, _>>()?;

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

        if tok.kind == TokKind::Punct && tok.text == "(" {
            let (inner, next_i) = slice_balanced(tokens, i, "(", ")")?;
            out.push(format!("({})", translate_expr(inner)?));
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
