/// Geometric rasterizer for Powerline, Powerline Extra, and Unicode Block Elements.
///
/// Matches Ghostty's approach of drawing these PUA/box glyphs directly as crisp
/// cell-filling vector shapes instead of relying on missing or misaligned font glyphs.
pub fn rasterize_builtin_glyph(ch: char, cell_w: u32, cell_h: u32) -> Option<Vec<u8>> {
    if cell_w == 0 || cell_h == 0 || !is_supported(ch) {
        return None;
    }

    if let Some(shade) = shade_alpha(ch) {
        return Some(vec![shade; (cell_w * cell_h) as usize]);
    }

    let w_f = cell_w as f32;
    let h_f = cell_h as f32;
    let stroke_half = (w_f * 0.09).max(1.0);
    let mut mask = Vec::with_capacity((cell_w * cell_h) as usize);

    for py in 0..cell_h {
        for px in 0..cell_w {
            let mut hits: u32 = 0;
            for sy in 0..4u32 {
                let y = py as f32 + (sy as f32 + 0.5) * 0.25;
                let v = y / h_f;
                for sx in 0..4u32 {
                    let x = px as f32 + (sx as f32 + 0.5) * 0.25;
                    let u = x / w_f;
                    if sample_coverage(ch, u, v, x, y, w_f, h_f, stroke_half) {
                        hits += 1;
                    }
                }
            }
            mask.push(((hits * 255 + 8) / 16) as u8);
        }
    }

    Some(mask)
}

fn is_supported(ch: char) -> bool {
    matches!(
        ch,
        '\u{2580}'..='\u{259f}' | '\u{e0b0}'..='\u{e0bf}' | '\u{e0d6}' | '\u{e0d7}'
    )
}

fn shade_alpha(ch: char) -> Option<u8> {
    match ch {
        '\u{2591}' => Some(64),
        '\u{2592}' => Some(128),
        '\u{2593}' => Some(192),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_coverage(
    ch: char,
    u: f32,
    v: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    stroke_half: f32,
) -> bool {
    match ch {
        // Powerline arrows
        '\u{e0b0}' => u <= 1.0 - 2.0 * (v - 0.5).abs(),
        '\u{e0b1}' => {
            dist_to_segment(x, y, 0.0, 0.0, w, h * 0.5) <= stroke_half
                || dist_to_segment(x, y, w, h * 0.5, 0.0, h) <= stroke_half
        }
        '\u{e0b2}' => u >= 2.0 * (v - 0.5).abs(),
        '\u{e0b3}' => {
            dist_to_segment(x, y, w, 0.0, 0.0, h * 0.5) <= stroke_half
                || dist_to_segment(x, y, 0.0, h * 0.5, w, h) <= stroke_half
        }

        // Powerline Extra round/slant separators
        '\u{e0b4}' => u * u + (2.0 * v - 1.0).powi(2) <= 1.0,
        '\u{e0b5}' => ellipse_outline(x, y, 0.0, h * 0.5, w, h * 0.5, stroke_half),
        '\u{e0b6}' => (1.0 - u).powi(2) + (2.0 * v - 1.0).powi(2) <= 1.0,
        '\u{e0b7}' => ellipse_outline(x, y, w, h * 0.5, w, h * 0.5, stroke_half),
        '\u{e0b8}' => v >= u,
        '\u{e0b9}' | '\u{e0bf}' => dist_to_segment(x, y, 0.0, 0.0, w, h) <= stroke_half,
        '\u{e0ba}' => u >= 1.0 - v,
        '\u{e0bb}' | '\u{e0bd}' => dist_to_segment(x, y, w, 0.0, 0.0, h) <= stroke_half,
        '\u{e0bc}' => u <= 1.0 - v,
        '\u{e0be}' => v <= u,

        // Inverted Powerline solid triangles
        '\u{e0d6}' => u >= 1.0 - 2.0 * (v - 0.5).abs(),
        '\u{e0d7}' => u <= 2.0 * (v - 0.5).abs(),

        // Unicode Block Elements (U+2580..=U+259F)
        '\u{2580}' => v < 0.5,
        '\u{2581}'..='\u{2588}' => {
            let n = (ch as u32 - 0x2580) as f32;
            v >= 1.0 - n / 8.0
        }
        '\u{2589}'..='\u{258f}' => {
            let n = (0x2590 - ch as u32) as f32;
            u < n / 8.0
        }
        '\u{2590}' => u >= 0.5,
        '\u{2594}' => v < 0.125,
        '\u{2595}' => u >= 0.875,
        '\u{2596}'..='\u{259f}' => {
            let (ul, ur, ll, lr) = quadrant_mask(ch);
            match (u < 0.5, v < 0.5) {
                (true, true) => ul,
                (false, true) => ur,
                (true, false) => ll,
                (false, false) => lr,
            }
        }
        _ => false,
    }
}

fn quadrant_mask(ch: char) -> (bool, bool, bool, bool) {
    match ch {
        '\u{2596}' => (false, false, true, false),
        '\u{2597}' => (false, false, false, true),
        '\u{2598}' => (true, false, false, false),
        '\u{2599}' => (true, false, true, true),
        '\u{259a}' => (true, false, false, true),
        '\u{259b}' => (true, true, true, false),
        '\u{259c}' => (true, true, false, true),
        '\u{259d}' => (false, true, false, false),
        '\u{259e}' => (false, true, true, false),
        '\u{259f}' => (false, true, true, true),
        _ => (false, false, false, false),
    }
}

fn dist_to_segment(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= f32::EPSILON {
        return ((px - x0).powi(2) + (py - y0).powi(2)).sqrt();
    }
    let t = (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
    let proj_x = x0 + t * vx;
    let proj_y = y0 + t * vy;
    ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt()
}

fn ellipse_outline(px: f32, py: f32, cx: f32, cy: f32, rx: f32, ry: f32, stroke_half: f32) -> bool {
    let nx = (px - cx) / rx.max(1.0);
    let ny = (py - cy) / ry.max(1.0);
    let val = nx * nx + ny * ny - 1.0;
    let gx = 2.0 * nx / rx.max(1.0);
    let gy = 2.0 * ny / ry.max(1.0);
    let grad = (gx * gx + gy * gy).sqrt();
    if grad <= f32::EPSILON {
        return false;
    }
    (val.abs() / grad) <= stroke_half
}
