// Pixel-positioned UI text glyph shader sharing the demand-paged GlyphAtlas.
struct UiTextUniforms {
    viewport_size: vec2<f32>,
    atlas_size: vec2<f32>, // (mask_atlas_size, color_atlas_size)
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
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, c > vec3<f32>(0.04045));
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
    let uv0 = vec2<f32>(f32(inst.atlas_uv.x), f32(inst.atlas_uv.y)) / tex_size + half_texel;
    let uv1 = max(
        uv0,
        vec2<f32>(f32(inst.atlas_uv.x + inst.atlas_uv.z), f32(inst.atlas_uv.y + inst.atlas_uv.w)) / tex_size - half_texel,
    );

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(uv0, uv1, c);
    out.fg = unpack_rgba(inst.fg_rgba);
    out.is_color = inst.is_color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if in.is_color != 0u {
        return textureSampleLevel(color_atlas, atlas_sampler, in.uv, 0.0);
    }
    let alpha = textureSampleLevel(mask_atlas, atlas_sampler, in.uv, 0.0).r;
    return vec4<f32>(in.fg.rgb, in.fg.a * alpha);
}
