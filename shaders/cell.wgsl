// Single-pass instanced terminal cell shader:
// bg + glyph mask/color + underline/double/curly/dotted/dashed + strike + overline
// + hidden + blink + OSC 8 hover + cursor (block/hollow/beam/underline) + metric adjustments.
struct Uniforms {
    viewport_size: vec2<f32>,
    cell_size: vec2<f32>,
    atlas_size: vec2<f32>,        // (mask_atlas_size, color_atlas_size)
    pane_origin: vec2<f32>,
    time_secs: f32,
    cursor_blink: f32,
    cursor_opacity: f32,
    alpha_blending_linear: f32,
    cursor_color: vec4<f32>,      // sRGB RGBA
    cursor_text_color: vec4<f32>, // sRGB RGBA; a == 0 means auto-invert cell bg
    selection_bg: vec4<f32>,      // sRGB RGBA
    underline_adj: vec2<f32>,     // (pos_px, thickness_delta_px)
    strike_adj: vec2<f32>,        // (pos_px, thickness_delta_px)
    overline_adj: vec2<f32>,      // (pos_px, thickness_delta_px)
    cursor_adj: vec2<f32>,        // (thickness_delta_px, height_delta_px)
    render_flags: vec4<f32>,      // x: default_bg_opaque (>0.5 when opaque solid default bg)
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
    @location(6) deco_rgba: u32,
};

// Packed flags_deco bits:
// 0..3: underline style (0=none, 1=single, 2=double, 3=curly, 4=dotted, 5=dashed)
// 3: strikethrough
// 4: selected
// 5: cursor block
// 6: cursor beam
// 7: cursor underline
// 8: color glyph (sample color_atlas instead of mask_atlas)
// 9: is_default_bg (bg uses transparent alpha when unpainted so bg image/opacity shines through)
// 10: is_wide (span 2 columns instead of 1)
// 11: overline (SGR 53)
// 12: hidden (SGR 8)
// 13: blink (SGR 5/6)
// 14: cursor hollow (unfocused block cursor)
// 15: hyperlink hover underline (OSC 8)
// 16: has_custom_deco_rgba (use deco_rgba for underline/overline color)

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_uv: vec2<f32>,
    @location(1) atlas_uv: vec2<f32>,
    @location(2) glyph_uv_norm: vec2<f32>,
    @location(3) fg: vec4<f32>,
    @location(4) bg: vec4<f32>,
    @location(5) deco: vec4<f32>,
    @location(6) @interpolate(flat) flags_deco: u32,
    @location(7) @interpolate(flat) has_glyph: u32,
    @location(8) glyph_local_rect: vec4<f32>, // x0, y0, x1, y1 in cell-normalized space
    @location(9) @interpolate(flat) span_x: f32,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(low, high, clamped > vec3<f32>(0.0031308));
}

fn unpack_rgba_srgb(c: u32) -> vec4<f32> {
    return vec4<f32>(
        f32(c & 0xffu) / 255.0,
        f32((c >> 8u) & 0xffu) / 255.0,
        f32((c >> 16u) & 0xffu) / 255.0,
        f32((c >> 24u) & 0xffu) / 255.0,
    );
}

fn unpack_rgba_linear(c: u32) -> vec4<f32> {
    let srgb = unpack_rgba_srgb(c);
    return vec4<f32>(srgb_to_linear(srgb.rgb), srgb.a);
}

fn blend_over(dst: vec4<f32>, src_rgb: vec3<f32>, src_a: f32) -> vec4<f32> {
    let a = clamp(src_a, 0.0, 1.0);
    if a <= 0.0 {
        return dst;
    }
    let out_a = a + dst.a * (1.0 - a);
    if out_a <= 1e-5 {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let out_rgb = (src_rgb * a + dst.rgb * dst.a * (1.0 - a)) / out_a;
    return vec4<f32>(out_rgb, out_a);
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

// Ghostty v1.4.0 linear-corrected glyph alpha weight adjustment (matches shaders.metal).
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

fn blend_over_mode(dst: vec4<f32>, src_rgb: vec3<f32>, src_a: f32) -> vec4<f32> {
    if u.alpha_blending_linear > 0.5 {
        return blend_over(dst, src_rgb, src_a);
    }
    let dst_s = vec4<f32>(linear_to_srgb(dst.rgb), dst.a);
    let src_s = linear_to_srgb(src_rgb);
    let res_s = blend_over(dst_s, src_s, src_a);
    return vec4<f32>(srgb_to_linear(res_s.rgb), res_s.a);
}

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    inst: CellInstance,
) -> VsOut {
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
        (px.x / max(u.viewport_size.x, 1.0)) * 2.0 - 1.0,
        1.0 - (px.y / max(u.viewport_size.y, 1.0)) * 2.0,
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
    let is_color_glyph = (inst.flags_deco & (1u << 8u)) != 0u;
    let tex_size = vec2<f32>(select(u.atlas_size.x, u.atlas_size.y, is_color_glyph));
    out.atlas_uv = vec2<f32>(f32(inst.atlas_uv.x), f32(inst.atlas_uv.y)) / tex_size;
    out.glyph_uv_norm = vec2<f32>(gw, gh) / tex_size;
    out.fg = unpack_rgba_linear(inst.fg_rgba);
    out.bg = unpack_rgba_linear(inst.bg_rgba);
    out.deco = unpack_rgba_linear(inst.deco_rgba);
    out.flags_deco = inst.flags_deco;
    out.has_glyph = select(0u, 1u, inst.atlas_uv.z > 0u && inst.atlas_uv.w > 0u);
    out.glyph_local_rect = vec4<f32>(gx0, gy0, gx1, gy1);
    out.span_x = span_x;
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
    let is_default_bg = (in.flags_deco & (1u << 9u)) != 0u;
    let overline = (in.flags_deco & (1u << 11u)) != 0u;
    let hidden = (in.flags_deco & (1u << 12u)) != 0u;
    let blink = (in.flags_deco & (1u << 13u)) != 0u;
    let cursor_hollow = (in.flags_deco & (1u << 14u)) != 0u;
    let hyperlink_hover = (in.flags_deco & (1u << 15u)) != 0u;
    let has_custom_deco = (in.flags_deco & (1u << 16u)) != 0u;

    let cur_col_lin = vec4<f32>(srgb_to_linear(u.cursor_color.rgb), clamp(u.cursor_color.a * u.cursor_opacity, 0.0, 1.0));
    let sel_bg_lin = vec4<f32>(srgb_to_linear(u.selection_bg.rgb), u.selection_bg.a);

    if is_default_bg {
        color.a = select(0.0, 1.0, u.render_flags.x > 0.5);
    }

    var fg = in.fg;
    if selected {
        color = blend_over_mode(color, sel_bg_lin.rgb, sel_bg_lin.a);
    }

    let cell_w = max(u.cell_size.x * in.span_x, 1.0);
    let cell_h = max(u.cell_size.y, 1.0);
    let px_x = in.local_uv.x * cell_w;
    let px_y = in.local_uv.y * cell_h;

    let cur_height_delta = u.cursor_adj.y;
    let cur_y0 = max(0.0, -cur_height_delta * 0.5);
    let cur_y1 = min(cell_h, cell_h + cur_height_delta * 0.5);
    let in_cur_y = px_y >= cur_y0 && px_y <= cur_y1;

    if cursor_block && !cursor_hollow && u.cursor_blink > 0.5 && in_cur_y {
        color = blend_over_mode(color, cur_col_lin.rgb, cur_col_lin.a);
        if u.cursor_text_color.a > 0.01 {
            fg = vec4<f32>(srgb_to_linear(u.cursor_text_color.rgb), u.cursor_text_color.a);
        } else {
            fg = vec4<f32>(in.bg.rgb, 1.0);
        }
    }

    let blink_visible = !blink || (fract(u.time_secs) < 0.5);
    let draw_glyph = in.has_glyph == 1u && !hidden && blink_visible;

    if draw_glyph {
        let r = in.glyph_local_rect;
        if in.local_uv.x >= r.x && in.local_uv.x <= r.z && in.local_uv.y >= r.y && in.local_uv.y <= r.w {
            let rel = vec2<f32>(
                (in.local_uv.x - r.x) / max(r.z - r.x, 1e-5),
                (in.local_uv.y - r.y) / max(r.w - r.y, 1e-5),
            );
            let tex_size = vec2<f32>(select(u.atlas_size.x, u.atlas_size.y, is_color_glyph));
            let half_texel = vec2<f32>(0.5) / tex_size;
            let uv_min = in.atlas_uv + half_texel;
            let uv_max = max(uv_min, in.atlas_uv + in.glyph_uv_norm - half_texel);
            let uv = clamp(in.atlas_uv + rel * in.glyph_uv_norm, uv_min, uv_max);
            if is_color_glyph {
                let sample_rgba = textureSampleLevel(color_atlas, atlas_sampler, uv, 0.0);
                color = blend_over_mode(color, sample_rgba.rgb, sample_rgba.a);
            } else {
                var mask = textureSampleLevel(mask_atlas, atlas_sampler, uv, 0.0).r;
                if u.alpha_blending_linear > 1.5 || (u.alpha_blending_linear < 0.5 && color.a < 0.5) {
                    mask = correct_alpha_linear(fg.rgb, color.rgb, mask);
                }
                color = blend_over_mode(color, fg.rgb, mask * fg.a);
            }
        }
    }

    let deco_color = select(fg, in.deco, has_custom_deco);

    // Decorations (parameterized by metric adjustments in physical pixels)
    let eff_underline = select(underline_style, 1u, underline_style == 0u && hyperlink_hover);
    let ul_thick = clamp(max(1.0, cell_h * 0.06) + u.underline_adj.y, 1.0, cell_h * 0.4);
    let ul_center = cell_h * 0.91 + u.underline_adj.x;
    let ul_half = ul_thick * 0.5;
    let x = in.local_uv.x;

    if eff_underline == 1u && abs(px_y - ul_center) <= ul_half {
        color = blend_over_mode(color, deco_color.rgb, 0.95 * deco_color.a);
    } else if eff_underline == 2u {
        let gap = max(1.0, ul_thick * 1.1);
        if abs(px_y - (ul_center - gap)) <= ul_half || abs(px_y - (ul_center + gap * 0.4)) <= ul_half {
            color = blend_over_mode(color, deco_color.rgb, 0.95 * deco_color.a);
        }
    } else if eff_underline == 3u {
        let amp = max(1.0, cell_h * 0.04);
        let wave = ul_center + amp * sin(x * 12.56637 * in.span_x);
        if abs(px_y - wave) <= max(ul_half, 0.8) {
            color = blend_over_mode(color, deco_color.rgb, 0.95 * deco_color.a);
        }
    } else if eff_underline == 4u && abs(px_y - ul_center) <= ul_half && fract(x * 4.0 * in.span_x) < 0.5 {
        color = blend_over_mode(color, deco_color.rgb, 0.95 * deco_color.a);
    } else if eff_underline == 5u && abs(px_y - ul_center) <= ul_half && fract(x * 2.0 * in.span_x) < 0.65 {
        color = blend_over_mode(color, deco_color.rgb, 0.95 * deco_color.a);
    }

    if strike {
        let st_thick = clamp(max(1.0, cell_h * 0.06) + u.strike_adj.y, 1.0, cell_h * 0.4);
        let st_center = cell_h * 0.51 + u.strike_adj.x;
        if abs(px_y - st_center) <= st_thick * 0.5 {
            color = blend_over_mode(color, fg.rgb, 0.95 * fg.a);
        }
    }

    if overline {
        let ol_thick = clamp(max(1.0, cell_h * 0.06) + u.overline_adj.y, 1.0, cell_h * 0.4);
        let ol_center = cell_h * 0.06 + u.overline_adj.x;
        if abs(px_y - ol_center) <= ol_thick * 0.5 {
            color = blend_over_mode(color, deco_color.rgb, 0.95 * deco_color.a);
        }
    }

    // Hollow unfocused block cursor (drawn regardless of blink or when cursor is block & unfocused)
    if cursor_hollow && in_cur_y {
        let stroke = clamp(max(1.0, cell_w * 0.09) + u.cursor_adj.x, 1.0, min(cell_w, cell_h) * 0.45);
        let on_edge = px_x <= stroke
            || px_x >= cell_w - stroke
            || px_y <= cur_y0 + stroke
            || px_y >= cur_y1 - stroke;
        if on_edge {
            color = blend_over_mode(color, cur_col_lin.rgb, cur_col_lin.a);
        }
    }

    if u.cursor_blink > 0.5 && in_cur_y {
        if cursor_beam {
            let beam_w = clamp(max(2.0, u.cell_size.x * 0.14) + u.cursor_adj.x, 1.0, cell_w);
            if px_x <= beam_w {
                color = blend_over_mode(color, cur_col_lin.rgb, cur_col_lin.a);
            }
        } else if cursor_under {
            let cur_u_h = clamp(max(2.0, cell_h * 0.12) + u.cursor_adj.x, 1.0, cell_h);
            if px_y >= cur_y1 - cur_u_h {
                color = blend_over_mode(color, cur_col_lin.rgb, cur_col_lin.a);
            }
        }
    }

    return color;
}
