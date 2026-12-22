// Pixel-positioned UI text glyph shader sharing the demand-paged GlyphAtlas.
struct UiTextUniforms {
    viewport_size: vec2<f32>,
    atlas_size: vec2<f32>,        // (mask_atlas_size, color_atlas_size)
    bg_hint_lin_and_mode: vec4<f32>, // xyz = linear ui_surface bg, w = alpha_blending_mode
};

@group(0) @binding(0) var<uniform> u: UiTextUniforms;
@group(0) @binding(1) var mask_atlas: texture_2d<f32>;
@group(0) @binding(2) var color_atlas: texture_2d<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;

struct UiGlyphInstance {
    @location(0) pos_px: vec2<f32>,
    @location(1) size_px: vec2<f32>,
    @location(2) atlas_uv: vec4<u32>,
    @location(3) fg_rgba: u32,
    @location(4) is_color: u32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) fg: vec4<f32>,
    @location(2) @interpolate(flat) is_color: u32,
    @location(3) @interpolate(flat) uv_min: vec2<f32>,
    @location(4) @interpolate(flat) uv_max: vec2<f32>,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, c > vec3<f32>(0.04045));
}

fn srgb_to_linear_f(v: f32) -> f32 {
    let c = max(v, 0.0);
    return select(c / 12.92, pow((c + 0.055) / 1.055, 2.4), c > 0.04045);
}

fn linear_to_srgb_f(v: f32) -> f32 {
    let c = max(v, 0.0);
    return select(c * 12.92, 1.055 * pow(c, 1.0 / 2.4) - 0.055, c > 0.0031308);
}

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn correct_alpha_linear(fg_rgb: vec3<f32>, bg_rgb: vec3<f32>, alpha: f32) -> f32 {
    let fg_l = luminance(fg_rgb);
    let bg_l = luminance(bg_rgb);
    if abs(fg_l - bg_l) > 0.001 {
        let blend_l = srgb_to_linear_f(
            linear_to_srgb_f(fg_l) * alpha + linear_to_srgb_f(bg_l) * (1.0 - alpha),
        );
        return clamp((blend_l - bg_l) / (fg_l - bg_l), 0.0, 1.0);
    }
    return alpha;
}

fn unpack_rgba(c: u32) -> vec4<f32> {
    let srgb = vec3<f32>(
        f32(c & 0xffu) / 255.0,
        f32((c >> 8u) & 0xffu) / 255.0,
        f32((c >> 16u) & 0xffu) / 255.0,
    );
    return vec4<f32>(srgb_to_linear(srgb), f32((c >> 24u) & 0xffu) / 255.0);
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: UiGlyphInstance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let c = corners[vid];
    let px = inst.pos_px + c * inst.size_px;
    let ndc = vec2<f32>(
        (px.x / u.viewport_size.x) * 2.0 - 1.0,
        1.0 - (px.y / u.viewport_size.y) * 2.0,
    );

    let tex_size = vec2<f32>(select(u.atlas_size.x, u.atlas_size.y, inst.is_color != 0u));
    let half_texel = vec2<f32>(0.5) / tex_size;
    let raw_uv0 = vec2<f32>(f32(inst.atlas_uv.x), f32(inst.atlas_uv.y)) / tex_size;
    let raw_uv1 = vec2<f32>(f32(inst.atlas_uv.x + inst.atlas_uv.z), f32(inst.atlas_uv.y + inst.atlas_uv.w)) / tex_size;
    let uv_min = raw_uv0 + half_texel;
    let uv_max = max(uv_min, raw_uv1 - half_texel);

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(raw_uv0, raw_uv1, c);
    out.fg = unpack_rgba(inst.fg_rgba);
    out.is_color = inst.is_color;
    out.uv_min = uv_min;
    out.uv_max = uv_max;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = clamp(in.uv, in.uv_min, in.uv_max);
    if in.is_color != 0u {
        return textureSampleLevel(color_atlas, atlas_sampler, uv, 0.0);
    }
    var alpha = textureSampleLevel(mask_atlas, atlas_sampler, uv, 0.0).r;
    if u.bg_hint_lin_and_mode.w < 0.5 || u.bg_hint_lin_and_mode.w > 1.5 {
        alpha = correct_alpha_linear(in.fg.rgb, u.bg_hint_lin_and_mode.xyz, alpha);
    }
    return vec4<f32>(in.fg.rgb, in.fg.a * alpha);
}
