// SDF rounded-rect / border / glass UI chrome shader.
struct UiUniforms {
    viewport_size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: UiUniforms;

struct UiRectInstance {
    @location(0) rect: vec4<f32>,      // x, y, w, h in physical pixels
    @location(1) fill_rgba: u32,
    @location(2) border_rgba: u32,
    @location(3) radius_px: f32,
    @location(4) border_width: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_px: vec2<f32>,
    @location(1) half_size: vec2<f32>,
    @location(2) fill: vec4<f32>,
    @location(3) border: vec4<f32>,
    @location(4) radius_px: f32,
    @location(5) border_width: f32,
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

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: UiRectInstance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let c = corners[vid];
    let size = inst.rect.zw;
    let px = inst.rect.xy + c * size;
    let ndc = vec2<f32>(
        (px.x / u.viewport_size.x) * 2.0 - 1.0,
        1.0 - (px.y / u.viewport_size.y) * 2.0,
    );

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.half_size = size * 0.5;
    out.local_px = c * size - out.half_size;
    out.fill = unpack_rgba(inst.fill_rgba);
    out.border = unpack_rgba(inst.border_rgba);
    out.radius_px = min(inst.radius_px, min(out.half_size.x, out.half_size.y));
    out.border_width = inst.border_width;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dist = sd_rounded_box(in.local_px, in.half_size, in.radius_px);
    let alpha_fill = clamp(0.5 - dist, 0.0, 1.0);
    if alpha_fill <= 0.001 {
        discard;
    }

    var out_col = in.fill;
    if in.border_width > 0.0 {
        let inner = clamp(0.5 - (dist + in.border_width), 0.0, 1.0);
        let border_mix = clamp(alpha_fill - inner, 0.0, 1.0);
        out_col = mix(in.fill, in.border, border_mix * in.border.a);
    }
    return vec4<f32>(out_col.rgb, out_col.a * alpha_fill);
}
