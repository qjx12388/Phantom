// Single-pass instanced terminal cell shader (bg + glyph mask/color + underline/curly/strike + cursor).
struct Uniforms {
    viewport_size: vec2<f32>,
    cell_size: vec2<f32>,
    atlas_size: vec2<f32>,
    pane_origin: vec2<f32>,
    time_secs: f32,
    cursor_blink: f32,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var mask_atlas: texture_2d<f32>;
@group(0) @binding(2) var color_atlas: texture_2d<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;

struct CellInstance {
    @location(0) grid_pos: vec2<u32>,     // unpacked from u16x2
    @location(1) atlas_uv: vec4<u32>,     // u0, v0, w, h in atlas pixels
    @location(2) glyph_offset: vec2<i32>, // bearing x, y
    @location(3) fg_rgba: u32,
    @location(4) bg_rgba: u32,
    @location(5) flags_deco: u32,
};

// Packed flags_deco bits:
// 0..3: underline style (0=none, 1=single, 2=double, 3=curly, 4=dotted, 5=dashed)
// 3: strikethrough
// 4: selected
// 5: cursor block
// 6: cursor beam
// 7: cursor underline
// 8: color glyph (sample color_atlas instead of mask_atlas)
// 9: has glyph (atlas_uv.z > 0 && atlas_uv.w > 0)
// 10: is_wide (span 2 columns instead of 1)

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_uv: vec2<f32>,
    @location(1) atlas_uv: vec2<f32>,
    @location(2) glyph_uv_norm: vec2<f32>,
    @location(3) fg: vec4<f32>,
    @location(4) bg: vec4<f32>,
    @location(5) @interpolate(flat) flags_deco: u32,
    @location(6) @interpolate(flat) has_glyph: u32,
    @location(7) glyph_local_rect: vec4<f32>, // x0, y0, x1, y1 in cell-normalized space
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
fn vs_main(
    @builtin(vertex_index) vid: u32,
    inst: CellInstance,
) -> VsOut {
    // 2 triangles covering [0, 1]^2 cell quad
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let corner = corners[vid];
    let span_x = select(1.0, 2.0, (inst.flags_deco & (1u << 10u)) != 0u);
    let cell_dim = vec2<f32>(u.cell_size.x * span_x, u.cell_size.y);
    let cell_origin = u.pane_origin + vec2<f32>(f32(inst.grid_pos.x), f32(inst.grid_pos.y)) * u.cell_size;
    let px = cell_origin + corner * cell_dim;

    let ndc = vec2<f32>(
        (px.x / u.viewport_size.x) * 2.0 - 1.0,
        1.0 - (px.y / u.viewport_size.y) * 2.0,
    );

    let gw = f32(inst.atlas_uv.z);
    let gh = f32(inst.atlas_uv.w);
    let gx0 = f32(inst.glyph_offset.x) / max(cell_dim.x, 1.0);
    let gy0 = f32(inst.glyph_offset.y) / max(cell_dim.y, 1.0);
    let gx1 = gx0 + gw / max(cell_dim.x, 1.0);
    let gy1 = gy0 + gh / max(cell_dim.y, 1.0);

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.local_uv = corner;
    out.atlas_uv = vec2<f32>(f32(inst.atlas_uv.x), f32(inst.atlas_uv.y)) / u.atlas_size;
    out.glyph_uv_norm = vec2<f32>(gw, gh) / u.atlas_size;
    out.fg = unpack_rgba(inst.fg_rgba);
    out.bg = unpack_rgba(inst.bg_rgba);
    out.flags_deco = inst.flags_deco;
    out.has_glyph = select(0u, 1u, inst.atlas_uv.z > 0u && inst.atlas_uv.w > 0u);
    out.glyph_local_rect = vec4<f32>(gx0, gy0, gx1, gy1);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var color = in.bg;

    let underline_style = in.flags_deco & 0x7u;
    let strike = (in.flags_deco & (1u << 3u)) != 0u;
    let selected = (in.flags_deco & (1u << 4u)) != 0u;
    let cursor_block = (in.flags_deco & (1u << 5u)) != 0u;
    let cursor_beam = (in.flags_deco & (1u << 6u)) != 0u;
    let cursor_under = (in.flags_deco & (1u << 7u)) != 0u;
    let is_color_glyph = (in.flags_deco & (1u << 8u)) != 0u;

    var fg = in.fg;
    if selected {
        color = mix(color, vec4<f32>(0.24, 0.32, 0.48, 1.0), 0.75);
    }

    if cursor_block && u.cursor_blink > 0.5 {
        let tmp = color;
        color = vec4<f32>(fg.rgb, 1.0);
        fg = tmp;
    }

    if in.has_glyph == 1u {
        let r = in.glyph_local_rect;
        if in.local_uv.x >= r.x && in.local_uv.x <= r.z && in.local_uv.y >= r.y && in.local_uv.y <= r.w {
            let rel = vec2<f32>(
                (in.local_uv.x - r.x) / max(r.z - r.x, 1e-5),
                (in.local_uv.y - r.y) / max(r.w - r.y, 1e-5),
            );
            let half_texel = vec2<f32>(0.5) / u.atlas_size;
            let uv_min = in.atlas_uv + half_texel;
            let uv_max = max(uv_min, in.atlas_uv + in.glyph_uv_norm - half_texel);
            let uv = clamp(in.atlas_uv + rel * in.glyph_uv_norm, uv_min, uv_max);
            if is_color_glyph {
                let sample_rgba = textureSampleLevel(color_atlas, atlas_sampler, uv, 0.0);
                color = mix(color, vec4<f32>(sample_rgba.rgb, 1.0), sample_rgba.a);
            } else {
                let mask = textureSampleLevel(mask_atlas, atlas_sampler, uv, 0.0).r;
                color = mix(color, vec4<f32>(fg.rgb, 1.0), mask * fg.a);
            }
        }
    }

    // Decorations
    let y = in.local_uv.y;
    let x = in.local_uv.x;
    if underline_style == 1u && y >= 0.88 && y <= 0.94 {
        color = mix(color, fg, 0.95);
    } else if underline_style == 2u && ((y >= 0.84 && y <= 0.88) || (y >= 0.92 && y <= 0.96)) {
        color = mix(color, fg, 0.95);
    } else if underline_style == 3u {
        let wave = 0.90 + 0.04 * sin(x * 12.56637);
        if abs(y - wave) < 0.03 {
            color = mix(color, fg, 0.95);
        }
    } else if underline_style == 4u && y >= 0.88 && y <= 0.94 && fract(x * 4.0) < 0.5 {
        color = mix(color, fg, 0.95);
    } else if underline_style == 5u && y >= 0.88 && y <= 0.94 && fract(x * 2.0) < 0.65 {
        color = mix(color, fg, 0.95);
    }

    if strike && y >= 0.48 && y <= 0.54 {
        color = mix(color, fg, 0.95);
    }

    if u.cursor_blink > 0.5 {
        if cursor_beam && x <= 0.14 {
            color = vec4<f32>(in.fg.rgb, 1.0);
        } else if cursor_under && y >= 0.88 {
            color = vec4<f32>(in.fg.rgb, 1.0);
        }
    }

    return color;
}
