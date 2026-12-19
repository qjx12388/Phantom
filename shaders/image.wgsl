// Textured quad shader for background images and Kitty Graphics Protocol placements.
struct ImageUniforms {
    viewport_size: vec2<f32>,
    opacity: f32,
    repeat_mode: u32,
    dest_rect: vec4<f32>, // x, y, w, h in physical pixels
    uv_rect: vec4<f32>,   // u0, v0, u1, v1
};

@group(0) @binding(0) var<uniform> u: ImageUniforms;
@group(0) @binding(1) var img_tex: texture_2d<f32>;
@group(0) @binding(2) var img_sampler: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let c = corners[vid];
    let px = u.dest_rect.xy + c * u.dest_rect.zw;
    let ndc = vec2<f32>(
        (px.x / max(u.viewport_size.x, 1.0)) * 2.0 - 1.0,
        1.0 - (px.y / max(u.viewport_size.y, 1.0)) * 2.0,
    );

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(u.uv_rect.xy, u.uv_rect.zw, c);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var sample_uv = in.uv;
    if u.repeat_mode != 0u {
        sample_uv = fract(sample_uv);
    } else if sample_uv.x < 0.0 || sample_uv.x > 1.0 || sample_uv.y < 0.0 || sample_uv.y > 1.0 {
        discard;
    }
    let texel = textureSampleLevel(img_tex, img_sampler, sample_uv, 0.0);
    let alpha = texel.a * u.opacity;
    if alpha <= 0.001 {
        discard;
    }
    return vec4<f32>(texel.rgb, alpha);
}
