/// Geometric rasterizer for Powerline, Powerline Extra, Unicode Block Elements,
/// Unicode Box Drawing (`U+2500..=U+257F`), Geometric corner triangles (`U+25E2..=U+25E5`,
/// `U+25F8..=U+25FA`, `U+25FF`), Braille Patterns (`U+2800..=U+28FF`), Legacy Computing Octants
/// (`U+1CD00..=U+1CDE5`), and Legacy Computing symbols (`U+1FB00..=U+1FBBF`, skipping unallocated
/// `U+1FB93` and non-sprite font icons in `U+1FBB0..=U+1FBBC`).
///
/// Matches Ghostty v1.4.0's sprite face coverage and `adjust-box-thickness` parameterization.
pub fn rasterize_builtin_glyph(ch: char, cell_w: u32, cell_h: u32) -> Option<Vec<u8>> {
    rasterize_builtin_glyph_with_thickness(ch, cell_w, cell_h, 0.0)
}

pub fn rasterize_builtin_glyph_with_thickness(
    ch: char,
    cell_w: u32,
    cell_h: u32,
    thickness_adjust: f32,
) -> Option<Vec<u8>> {
    if cell_w == 0 || cell_h == 0 || !is_supported(ch) {
        return None;
    }

    if let Some(shade) = shade_alpha(ch) {
        return Some(vec![shade; (cell_w * cell_h) as usize]);
    }

    let w_f = cell_w as f32;
    let h_f = cell_h as f32;
    let stroke_half = (w_f * 0.09 + thickness_adjust * 0.5).clamp(0.75, w_f * 0.45);
    let box_light_t = (w_f.min(h_f) * 0.125 + thickness_adjust)
        .clamp(1.0, (w_f.min(h_f) * 0.4).max(1.0));
    let mut mask = Vec::with_capacity((cell_w * cell_h) as usize);

    for py in 0..cell_h {
        for px in 0..cell_w {
            let mut sum: u32 = 0;
            for sy in 0..4u32 {
                let y = py as f32 + (sy as f32 + 0.5) * 0.25;
                let v = y / h_f;
                for sx in 0..4u32 {
                    let x = px as f32 + (sx as f32 + 0.5) * 0.25;
                    let u = x / w_f;
                    sum += sample_shade(
                        ch,
                        u,
                        v,
                        x,
                        y,
                        w_f,
                        h_f,
                        stroke_half,
                        box_light_t,
                        thickness_adjust,
                    ) as u32;
                }
            }
            mask.push(((sum + 8) / 16) as u8);
        }
    }

    Some(mask)
}

pub fn is_builtin_glyph(ch: char) -> bool {
    is_supported(ch)
}

fn is_supported(ch: char) -> bool {
    matches!(
        ch,
        '\u{2500}'..='\u{257f}'
            | '\u{2580}'..='\u{259f}'
            | '\u{25e2}'..='\u{25e5}'
            | '\u{25f8}'..='\u{25fa}'
            | '\u{25ff}'
            | '\u{2800}'..='\u{28ff}'
            | '\u{1cd00}'..='\u{1cde5}'
            | '\u{1fb00}'..='\u{1fb92}'
            | '\u{1fb94}'..='\u{1fbaf}'
            | '\u{1fbbd}'..='\u{1fbbf}'
            | '\u{e0b0}'..='\u{e0bf}'
            | '\u{e0d6}'
            | '\u{e0d7}'
    )
}

fn shade_alpha(ch: char) -> Option<u8> {
    match ch {
        '\u{2591}' => Some(64),
        '\u{2592}' | '\u{1fb90}' => Some(128),
        '\u{2593}' => Some(192),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_shade(
    ch: char,
    u: f32,
    v: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    stroke_half: f32,
    box_light_t: f32,
    thickness_adjust: f32,
) -> u8 {
    match ch {
        // Medium-shaded fractional/composite blocks (U+1FB8C..=U+1FB94)
        '\u{1fb8c}' => if u < 0.5 { 128 } else { 0 },
        '\u{1fb8d}' => if u >= 0.5 { 128 } else { 0 },
        '\u{1fb8e}' => if v < 0.5 { 128 } else { 0 },
        '\u{1fb8f}' => if v >= 0.5 { 128 } else { 0 },
        '\u{1fb91}' => if v < 0.5 { 255 } else { 128 },
        '\u{1fb92}' => if v >= 0.5 { 255 } else { 128 },
        '\u{1fb94}' => if u >= 0.5 { 255 } else { 128 },
        // Medium-shaded corner triangles (U+1FB9C..=U+1FB9F)
        '\u{1fb9c}' => if corner_triangle_fill(u, v, 0) { 128 } else { 0 },
        '\u{1fb9d}' => if corner_triangle_fill(u, v, 1) { 128 } else { 0 },
        '\u{1fb9e}' => if corner_triangle_fill(u, v, 2) { 128 } else { 0 },
        '\u{1fb9f}' => if corner_triangle_fill(u, v, 3) { 128 } else { 0 },
        _ => {
            if sample_coverage(ch, u, v, x, y, w, h, stroke_half, box_light_t, thickness_adjust) {
                255
            } else {
                0
            }
        }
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
    box_light_t: f32,
    thickness_adjust: f32,
) -> bool {
    match ch {
        // Unicode Box Drawing (U+2500..=U+257F)
        '\u{2500}'..='\u{257f}' => sample_box_drawing(ch, x, y, w, h, box_light_t),

        // Geometric corner triangles (U+25E2..=U+25E5 solid, U+25F8..=U+25FA/U+25FF outlined)
        '\u{25e2}' => corner_triangle_fill(u, v, 2),
        '\u{25e3}' => corner_triangle_fill(u, v, 3),
        '\u{25e4}' => corner_triangle_fill(u, v, 0),
        '\u{25e5}' => corner_triangle_fill(u, v, 1),
        '\u{25f8}' => corner_triangle_outline(u, v, x, y, w, h, box_light_t, 0),
        '\u{25f9}' => corner_triangle_outline(u, v, x, y, w, h, box_light_t, 1),
        '\u{25fa}' => corner_triangle_outline(u, v, x, y, w, h, box_light_t, 3),
        '\u{25ff}' => corner_triangle_outline(u, v, x, y, w, h, box_light_t, 2),

        // Unicode Braille Patterns (U+2800..=U+28FF)
        '\u{2800}'..='\u{28ff}' => sample_braille(ch, u, v, x, y, w, h, thickness_adjust),

        // Legacy Computing Supplement Octants (U+1CD00..=U+1CDE5)
        '\u{1cd00}'..='\u{1cde5}' => sample_octant(ch, u, v),

        // Legacy Computing Sextants (U+1FB00..=U+1FB3B)
        '\u{1fb00}'..='\u{1fb3b}' => sample_sextant(ch, u, v),

        // Legacy Computing Smooth Mosaics (U+1FB3C..=U+1FB67)
        '\u{1fb3c}'..='\u{1fb67}' => sample_smooth_mosaic(ch, u, v),

        // Edge triangles & inverted edge triangles (U+1FB68..=U+1FB6F)
        '\u{1fb68}' => !edge_triangle(u, v, 1),
        '\u{1fb69}' => !edge_triangle(u, v, 0),
        '\u{1fb6a}' => !edge_triangle(u, v, 3),
        '\u{1fb6b}' => !edge_triangle(u, v, 2),
        '\u{1fb6c}' => edge_triangle(u, v, 1),
        '\u{1fb6d}' => edge_triangle(u, v, 0),
        '\u{1fb6e}' => edge_triangle(u, v, 3),
        '\u{1fb6f}' => edge_triangle(u, v, 2),

        // Vertical one-eighth blocks (U+1FB70..=U+1FB75 -> columns 1..=6)
        '\u{1fb70}'..='\u{1fb75}' => {
            let n = (ch as u32 - 0x1fb70 + 1) as f32;
            u >= n / 8.0 && u < (n + 1.0) / 8.0
        }
        // Horizontal one-eighth blocks (U+1FB76..=U+1FB7B -> rows 1..=6)
        '\u{1fb76}'..='\u{1fb7b}' => {
            let n = (ch as u32 - 0x1fb76 + 1) as f32;
            v >= n / 8.0 && v < (n + 1.0) / 8.0
        }
        // Composite edge/fractional blocks & patterns (U+1FB7C..=U+1FB97)
        '\u{1fb7c}' => u < 0.125 || v >= 0.875,
        '\u{1fb7d}' => u < 0.125 || v < 0.125,
        '\u{1fb7e}' => u >= 0.875 || v < 0.125,
        '\u{1fb7f}' => u >= 0.875 || v >= 0.875,
        '\u{1fb80}' => v < 0.125 || v >= 0.875,
        '\u{1fb81}' => {
            v < 0.125
                || (0.25..0.375).contains(&v)
                || (0.5..0.625).contains(&v)
                || v >= 0.875
        }
        '\u{1fb82}' => v < 0.25,
        '\u{1fb83}' => v < 0.375,
        '\u{1fb84}' => v < 0.625,
        '\u{1fb85}' => v < 0.75,
        '\u{1fb86}' => v < 0.875,
        '\u{1fb87}' => u >= 0.75,
        '\u{1fb88}' => u >= 0.625,
        '\u{1fb89}' => u >= 0.375,
        '\u{1fb8a}' => u >= 0.25,
        '\u{1fb8b}' => u >= 0.125,
        '\u{1fb95}' => checkerboard_hit(u, v, w, h, 0),
        '\u{1fb96}' => checkerboard_hit(u, v, w, h, 1),
        '\u{1fb97}' => (0.25..0.5).contains(&v) || v >= 0.75,
        // Diagonal hatching fills (U+1FB98..=U+1FB99)
        '\u{1fb98}' => diagonal_hatch(x, y, w, h, box_light_t, false),
        '\u{1fb99}' => diagonal_hatch(x, y, w, h, box_light_t, true),
        // Double edge triangles (U+1FB9A..=U+1FB9B)
        '\u{1fb9a}' => edge_triangle(u, v, 0) || edge_triangle(u, v, 2),
        '\u{1fb9b}' => edge_triangle(u, v, 1) || edge_triangle(u, v, 3),
        // Corner diagonal lines (U+1FBA0..=U+1FBAE)
        '\u{1fba0}'..='\u{1fbae}' => sample_corner_diagonals(ch, x, y, w, h, box_light_t * 0.5),
        // Heavy vertical with light horizontal (U+1FBAF)
        '\u{1fbaf}' => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let hl = box_light_t * 0.5;
            let hh = (box_light_t * 2.0).min(w.min(h) * 0.65) * 0.5;
            (x - cx).abs() <= hh || (y - cy).abs() <= hl
        }
        // Inverted diagonal cross & corner diagonals (U+1FBBD..=U+1FBBF)
        '\u{1fbbd}' => {
            let hl = box_light_t * 0.5;
            !(dist_to_segment(x, y, 0.0, h, w, 0.0) <= hl
                || dist_to_segment(x, y, 0.0, 0.0, w, h) <= hl)
        }
        '\u{1fbbe}' => !sample_corner_diagonals('\u{1fba3}', x, y, w, h, box_light_t * 0.5),
        '\u{1fbbf}' => !sample_corner_diagonals('\u{1fbae}', x, y, w, h, box_light_t * 0.5),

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    None,
    Light,
    Heavy,
    Double,
}

fn box_arms(ch: char) -> (Line, Line, Line, Line) {
    use Line::{Double as D, Heavy as H, Light as L, None as N};
    // Tuple order: (left, right, up, down)
    match ch as u32 {
        0x2500 => (L, L, N, N),
        0x2501 => (H, H, N, N),
        0x2502 => (N, N, L, L),
        0x2503 => (N, N, H, H),
        // Corners
        0x250c => (N, L, N, L),
        0x250d => (N, H, N, L),
        0x250e => (N, L, N, H),
        0x250f => (N, H, N, H),
        0x2510 => (L, N, N, L),
        0x2511 => (H, N, N, L),
        0x2512 => (L, N, N, H),
        0x2513 => (H, N, N, H),
        0x2514 => (N, L, L, N),
        0x2515 => (N, H, L, N),
        0x2516 => (N, L, H, N),
        0x2517 => (N, H, H, N),
        0x2518 => (L, N, L, N),
        0x2519 => (H, N, L, N),
        0x251a => (L, N, H, N),
        0x251b => (H, N, H, N),
        // Vertical + right
        0x251c => (N, L, L, L),
        0x251d => (N, H, L, L),
        0x251e => (N, L, H, L),
        0x251f => (N, L, L, H),
        0x2520 => (N, L, H, H),
        0x2521 => (N, H, H, L),
        0x2522 => (N, H, L, H),
        0x2523 => (N, H, H, H),
        // Vertical + left
        0x2524 => (L, N, L, L),
        0x2525 => (H, N, L, L),
        0x2526 => (L, N, H, L),
        0x2527 => (L, N, L, H),
        0x2528 => (L, N, H, H),
        0x2529 => (H, N, H, L),
        0x252a => (H, N, L, H),
        0x252b => (H, N, H, H),
        // Horizontal + down
        0x252c => (L, L, N, L),
        0x252d => (H, L, N, L),
        0x252e => (L, H, N, L),
        0x252f => (H, H, N, L),
        0x2530 => (L, L, N, H),
        0x2531 => (H, L, N, H),
        0x2532 => (L, H, N, H),
        0x2533 => (H, H, N, H),
        // Horizontal + up
        0x2534 => (L, L, L, N),
        0x2535 => (H, L, L, N),
        0x2536 => (L, H, L, N),
        0x2537 => (H, H, L, N),
        0x2538 => (L, L, H, N),
        0x2539 => (H, L, H, N),
        0x253a => (L, H, H, N),
        0x253b => (H, H, H, N),
        // Crosses
        0x253c => (L, L, L, L),
        0x253d => (H, L, L, L),
        0x253e => (L, H, L, L),
        0x253f => (H, H, L, L),
        0x2540 => (L, L, H, L),
        0x2541 => (L, L, L, H),
        0x2542 => (L, L, H, H),
        0x2543 => (H, L, H, L),
        0x2544 => (L, H, H, L),
        0x2545 => (H, L, L, H),
        0x2546 => (L, H, L, H),
        0x2547 => (H, H, H, L),
        0x2548 => (H, H, L, H),
        0x2549 => (H, L, H, H),
        0x254a => (L, H, H, H),
        0x254b => (H, H, H, H),
        // Double lines & junctions
        0x2550 => (D, D, N, N),
        0x2551 => (N, N, D, D),
        0x2552 => (N, D, N, L),
        0x2553 => (N, L, N, D),
        0x2554 => (N, D, N, D),
        0x2555 => (D, N, N, L),
        0x2556 => (L, N, N, D),
        0x2557 => (D, N, N, D),
        0x2558 => (N, D, L, N),
        0x2559 => (N, L, D, N),
        0x255a => (N, D, D, N),
        0x255b => (D, N, L, N),
        0x255c => (L, N, D, N),
        0x255d => (D, N, D, N),
        0x255e => (N, D, L, L),
        0x255f => (N, L, D, D),
        0x2560 => (N, D, D, D),
        0x2561 => (D, N, L, L),
        0x2562 => (L, N, D, D),
        0x2563 => (D, N, D, D),
        0x2564 => (D, D, N, L),
        0x2565 => (L, L, N, D),
        0x2566 => (D, D, N, D),
        0x2567 => (D, D, L, N),
        0x2568 => (L, L, D, N),
        0x2569 => (D, D, D, N),
        0x256a => (D, D, L, L),
        0x256b => (L, L, D, D),
        0x256c => (D, D, D, D),
        // Half lines
        0x2574 => (L, N, N, N),
        0x2575 => (N, N, L, N),
        0x2576 => (N, L, N, N),
        0x2577 => (N, N, N, L),
        0x2578 => (H, N, N, N),
        0x2579 => (N, N, H, N),
        0x257a => (N, H, N, N),
        0x257b => (N, N, N, H),
        // Mixed light/heavy
        0x257c => (L, H, N, N),
        0x257d => (N, N, L, H),
        0x257e => (H, L, N, N),
        0x257f => (N, N, H, L),
        _ => (N, N, N, N),
    }
}

fn sample_box_drawing(ch: char, x: f32, y: f32, w: f32, h: f32, light_t: f32) -> bool {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let hl = light_t * 0.5;
    let hh = (light_t * 2.0).min(w.min(h) * 0.65) * 0.5;
    let d_off = (light_t).min(w.min(h) * 0.3);

    // Dashed lines
    match ch as u32 {
        0x2504 => return (y - cy).abs() <= hl && dash_hit(x, w, 3),
        0x2505 => return (y - cy).abs() <= hh && dash_hit(x, w, 3),
        0x2506 => return (x - cx).abs() <= hl && dash_hit(y, h, 3),
        0x2507 => return (x - cx).abs() <= hh && dash_hit(y, h, 3),
        0x2508 => return (y - cy).abs() <= hl && dash_hit(x, w, 4),
        0x2509 => return (y - cy).abs() <= hh && dash_hit(x, w, 4),
        0x250a => return (x - cx).abs() <= hl && dash_hit(y, h, 4),
        0x250b => return (x - cx).abs() <= hh && dash_hit(y, h, 4),
        0x254c => return (y - cy).abs() <= hl && dash_hit(x, w, 2),
        0x254d => return (y - cy).abs() <= hh && dash_hit(x, w, 2),
        0x254e => return (x - cx).abs() <= hl && dash_hit(y, h, 2),
        0x254f => return (x - cx).abs() <= hh && dash_hit(y, h, 2),
        // Rounded corners
        0x256d => return rounded_corner(x, y, cx, cy, w, h, hl, true, true),
        0x256e => return rounded_corner(x, y, cx, cy, w, h, hl, false, true),
        0x256f => return rounded_corner(x, y, cx, cy, w, h, hl, false, false),
        0x2570 => return rounded_corner(x, y, cx, cy, w, h, hl, true, false),
        // Diagonals
        0x2571 => return dist_to_segment(x, y, 0.0, h, w, 0.0) <= hl,
        0x2572 => return dist_to_segment(x, y, 0.0, 0.0, w, h) <= hl,
        0x2573 => {
            return dist_to_segment(x, y, 0.0, h, w, 0.0) <= hl
                || dist_to_segment(x, y, 0.0, 0.0, w, h) <= hl;
        }
        _ => {}
    }

    let (left, right, up, down) = box_arms(ch);

    let perp_v_half = match (up, down) {
        (Line::Heavy, _) | (_, Line::Heavy) => hh,
        (Line::Double, _) | (_, Line::Double) => d_off + hl,
        _ => hl,
    };
    let perp_h_half = match (left, right) {
        (Line::Heavy, _) | (_, Line::Heavy) => hh,
        (Line::Double, _) | (_, Line::Double) => d_off + hl,
        _ => hl,
    };

    // Single (light/heavy) horizontal arms
    if matches!(left, Line::Light | Line::Heavy) {
        let half = if left == Line::Heavy { hh } else { hl };
        let x_end = if up == Line::Double || down == Line::Double {
            cx + d_off + hl
        } else {
            cx + perp_v_half
        };
        if x <= x_end && (y - cy).abs() <= half {
            return true;
        }
    }
    if matches!(right, Line::Light | Line::Heavy) {
        let half = if right == Line::Heavy { hh } else { hl };
        let x_start = if up == Line::Double || down == Line::Double {
            cx - d_off - hl
        } else {
            cx - perp_v_half
        };
        if x >= x_start && (y - cy).abs() <= half {
            return true;
        }
    }

    // Single (light/heavy) vertical arms
    if matches!(up, Line::Light | Line::Heavy) {
        let half = if up == Line::Heavy { hh } else { hl };
        let y_end = if left == Line::Double || right == Line::Double {
            cy + d_off + hl
        } else {
            cy + perp_h_half
        };
        if y <= y_end && (x - cx).abs() <= half {
            return true;
        }
    }
    if matches!(down, Line::Light | Line::Heavy) {
        let half = if down == Line::Heavy { hh } else { hl };
        let y_start = if left == Line::Double || right == Line::Double {
            cy - d_off - hl
        } else {
            cy - perp_h_half
        };
        if y >= y_start && (x - cx).abs() <= half {
            return true;
        }
    }

    // Double horizontal bars (top at cy - d_off, bottom at cy + d_off)
    let on_h_top = (y - (cy - d_off)).abs() <= hl;
    let on_h_bot = (y - (cy + d_off)).abs() <= hl;
    if left == Line::Double {
        let top_end = if up == Line::Double {
            cx - d_off + hl
        } else if right == Line::Double {
            cx
        } else {
            cx + perp_v_half
        };
        let bot_end = if down == Line::Double {
            cx - d_off + hl
        } else if right == Line::Double {
            cx
        } else {
            cx + perp_v_half
        };
        if (on_h_top && x <= top_end) || (on_h_bot && x <= bot_end) {
            return true;
        }
    }
    if right == Line::Double {
        let top_start = if up == Line::Double {
            cx + d_off - hl
        } else if left == Line::Double {
            cx
        } else {
            cx - perp_v_half
        };
        let bot_start = if down == Line::Double {
            cx + d_off - hl
        } else if left == Line::Double {
            cx
        } else {
            cx - perp_v_half
        };
        if (on_h_top && x >= top_start) || (on_h_bot && x >= bot_start) {
            return true;
        }
    }

    // Double vertical bars (left at cx - d_off, right at cx + d_off)
    let on_v_left = (x - (cx - d_off)).abs() <= hl;
    let on_v_right = (x - (cx + d_off)).abs() <= hl;
    if up == Line::Double {
        let left_end = if left == Line::Double {
            cy - d_off + hl
        } else if down == Line::Double {
            cy
        } else {
            cy + perp_h_half
        };
        let right_end = if right == Line::Double {
            cy - d_off + hl
        } else if down == Line::Double {
            cy
        } else {
            cy + perp_h_half
        };
        if (on_v_left && y <= left_end) || (on_v_right && y <= right_end) {
            return true;
        }
    }
    if down == Line::Double {
        let left_start = if left == Line::Double {
            cy + d_off - hl
        } else if up == Line::Double {
            cy
        } else {
            cy - perp_h_half
        };
        let right_start = if right == Line::Double {
            cy + d_off - hl
        } else if up == Line::Double {
            cy
        } else {
            cy - perp_h_half
        };
        if (on_v_left && y >= left_start) || (on_v_right && y >= right_start) {
            return true;
        }
    }

    // Close outer corner gap on pure double corners (`╔ ╗ ╚ ╝`)
    if right == Line::Double && down == Line::Double && left == Line::None && up == Line::None
        && on_h_top
        && x >= cx - d_off - hl
        && x <= cx + d_off - hl
    {
        return true;
    }
    if left == Line::Double && down == Line::Double && right == Line::None && up == Line::None
        && on_h_top
        && x >= cx - d_off + hl
        && x <= cx + d_off + hl
    {
        return true;
    }
    if right == Line::Double && up == Line::Double && left == Line::None && down == Line::None
        && on_h_bot
        && x >= cx - d_off - hl
        && x <= cx + d_off - hl
    {
        return true;
    }
    if left == Line::Double && up == Line::Double && right == Line::None && down == Line::None
        && on_h_bot
        && x >= cx - d_off + hl
        && x <= cx + d_off + hl
    {
        return true;
    }

    false
}

fn dash_hit(pos: f32, total: f32, count: u32) -> bool {
    let phase = ((pos / total.max(1.0)) * count as f32).fract();
    (0.12..=0.72).contains(&phase)
}

#[allow(clippy::too_many_arguments)]
fn rounded_corner(
    x: f32,
    y: f32,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    half: f32,
    go_right: bool,
    go_down: bool,
) -> bool {
    let r = (w.min(h) * 0.45).max(1.0);
    let arc_cx = if go_right { cx + r } else { cx - r };
    let arc_cy = if go_down { cy + r } else { cy - r };

    let in_arc_x = if go_right { x <= arc_cx } else { x >= arc_cx };
    let in_arc_y = if go_down { y <= arc_cy } else { y >= arc_cy };
    if in_arc_x && in_arc_y {
        let dist = ((x - arc_cx).powi(2) + (y - arc_cy).powi(2)).sqrt();
        if (dist - r).abs() <= half {
            return true;
        }
    }
    // Straight horizontal stub to cell edge
    let h_stub = if go_right { x >= arc_cx } else { x <= arc_cx };
    if h_stub && (y - cy).abs() <= half {
        return true;
    }
    // Straight vertical stub to cell edge
    let v_stub = if go_down { y >= arc_cy } else { y <= arc_cy };
    if v_stub && (x - cx).abs() <= half {
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn sample_braille(
    ch: char,
    _u: f32,
    _v: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    thickness_adjust: f32,
) -> bool {
    let bits = (ch as u32) - 0x2800;
    if bits == 0 {
        return false;
    }
    let radius = (w.min(h * 0.5) * 0.145 + thickness_adjust * 0.25).clamp(0.75, w * 0.21);
    let col_x = [w * 0.28, w * 0.72];
    let row_y = [h * 0.16, h * 0.39, h * 0.62, h * 0.85];
    const DOT_POS: [(usize, usize); 8] = [
        (0, 0), // bit 0: dot 1
        (0, 1), // bit 1: dot 2
        (0, 2), // bit 2: dot 3
        (1, 0), // bit 3: dot 4
        (1, 1), // bit 4: dot 5
        (1, 2), // bit 5: dot 6
        (0, 3), // bit 6: dot 7
        (1, 3), // bit 7: dot 8
    ];
    for (bit, &(ci, ri)) in DOT_POS.iter().enumerate() {
        if (bits & (1 << bit)) != 0 {
            let dx = x - col_x[ci];
            let dy = y - row_y[ri];
            if dx * dx + dy * dy <= radius * radius {
                return true;
            }
        }
    }
    false
}

// Exact 230-entry octant bitmask table derived from Ghostty v1.4.0 `src/font/sprite/draw/octants.txt`.
// Bits 0..=7 correspond to octants 1..=8 (row-major 2x4 grid: top-left = bit 0, bottom-right = bit 7).
const OCTANT_MASKS: [u8; 230] = [
    0x04, 0x06, 0x07, 0x08, 0x09, 0x0b, 0x0c, 0x0d, 0x0e, 0x10, 0x11, 0x12, 0x13, 0x15, 0x16, 0x17,
    0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27,
    0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38,
    0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a,
    0x4b, 0x4c, 0x4d, 0x4e, 0x4f, 0x51, 0x52, 0x53, 0x54, 0x56, 0x57, 0x58, 0x59, 0x5b, 0x5c, 0x5d,
    0x5e, 0x60, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x6b, 0x6c, 0x6d, 0x6e,
    0x6f, 0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x7b, 0x7c, 0x7d, 0x7e,
    0x7f, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d, 0x8e, 0x8f,
    0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0x9b, 0x9c, 0x9d, 0x9e, 0x9f,
    0xa1, 0xa2, 0xa3, 0xa4, 0xa6, 0xa7, 0xa8, 0xa9, 0xab, 0xac, 0xad, 0xae, 0xb0, 0xb1, 0xb2, 0xb3,
    0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xbb, 0xbc, 0xbd, 0xbe, 0xbf, 0xc1, 0xc2, 0xc3, 0xc4,
    0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xcb, 0xcc, 0xcd, 0xce, 0xcf, 0xd0, 0xd1, 0xd2, 0xd3, 0xd4,
    0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xdb, 0xdc, 0xdd, 0xde, 0xdf, 0xe0, 0xe1, 0xe2, 0xe3, 0xe4,
    0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xeb, 0xec, 0xed, 0xee, 0xef, 0xf1, 0xf2, 0xf3, 0xf4, 0xf6,
    0xf7, 0xf8, 0xf9, 0xfb, 0xfd, 0xfe,
];

fn sample_octant(ch: char, u: f32, v: f32) -> bool {
    let idx = (ch as u32 - 0x1cd00) as usize;
    let mask = OCTANT_MASKS[idx];
    let col = usize::from(u >= 0.5);
    let row = ((v * 4.0).floor() as usize).min(3);
    (mask & (1 << (row * 2 + col))) != 0
}

// 44 smooth mosaic polygon masks derived from Ghostty v1.4.0 `symbols_for_legacy_computing.zig`.
// Bit order: tl(0), ul(1), ll(2), bl(3), bc(4), br(5), lr(6), ur(7), tr(8), tc(9).
const SMOOTH_MOSAICS: [u16; 44] = [
    0x01c, 0x02c, 0x01a, 0x02a, 0x019, 0x32a, 0x12a, 0x32c,
    0x12c, 0x328, 0x0ac, 0x070, 0x068, 0x0b0, 0x0a8, 0x130,
    0x2a9, 0x0a9, 0x269, 0x069, 0x229, 0x06a, 0x135, 0x125,
    0x133, 0x123, 0x131, 0x203, 0x103, 0x205, 0x105, 0x209,
    0x185, 0x159, 0x149, 0x199, 0x189, 0x119, 0x380, 0x181,
    0x340, 0x141, 0x320, 0x143,
];

fn sample_smooth_mosaic(ch: char, u: f32, v: f32) -> bool {
    const VERTS: [(f32, f32); 10] = [
        (0.0, 0.0),         // tl
        (0.0, 1.0 / 3.0),   // ul
        (0.0, 2.0 / 3.0),   // ll
        (0.0, 1.0),         // bl
        (0.5, 1.0),         // bc
        (1.0, 1.0),         // br
        (1.0, 2.0 / 3.0),   // lr
        (1.0, 1.0 / 3.0),   // ur
        (1.0, 0.0),         // tr
        (0.5, 0.0),         // tc
    ];
    let mask = SMOOTH_MOSAICS[(ch as u32 - 0x1fb3c) as usize];
    let mut poly = [(0.0f32, 0.0f32); 10];
    let mut n = 0usize;
    for (bit, &pt) in VERTS.iter().enumerate() {
        if (mask & (1 << bit)) != 0 {
            poly[n] = pt;
            n += 1;
        }
    }
    point_in_polygon(u, v, &poly[..n])
}

fn point_in_polygon(px: f32, py: f32, poly: &[(f32, f32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let crosses = (yi > py) != (yj > py);
        if crosses && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

// Edge: 0 = top, 1 = left, 2 = bottom, 3 = right.
fn edge_triangle(u: f32, v: f32, edge: u8) -> bool {
    match edge {
        0 => v <= 0.5 && (u - 0.5).abs() <= 0.5 - v,
        1 => u <= 0.5 && (v - 0.5).abs() <= 0.5 - u,
        2 => v >= 0.5 && (u - 0.5).abs() <= v - 0.5,
        _ => u >= 0.5 && (v - 0.5).abs() <= u - 0.5,
    }
}

// Corner: 0 = tl, 1 = tr, 2 = br, 3 = bl.
fn corner_triangle_fill(u: f32, v: f32, corner: u8) -> bool {
    match corner {
        0 => u + v <= 1.0,
        1 => u >= v,
        2 => u + v >= 1.0,
        _ => v >= u,
    }
}

#[allow(clippy::too_many_arguments)]
fn corner_triangle_outline(
    u: f32,
    v: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    thick: f32,
    corner: u8,
) -> bool {
    if !corner_triangle_fill(u, v, corner) {
        return false;
    }
    let (p0, p1, p2) = match corner {
        0 => ((0.0, 0.0), (0.0, h), (w, 0.0)),
        1 => ((0.0, 0.0), (w, h), (w, 0.0)),
        2 => ((0.0, h), (w, h), (w, 0.0)),
        _ => ((0.0, 0.0), (0.0, h), (w, h)),
    };
    dist_to_segment(x, y, p0.0, p0.1, p1.0, p1.1) <= thick
        || dist_to_segment(x, y, p1.0, p1.1, p2.0, p2.1) <= thick
        || dist_to_segment(x, y, p2.0, p2.1, p0.0, p0.1) <= thick
}

fn checkerboard_hit(u: f32, v: f32, w: f32, h: f32, parity: usize) -> bool {
    let x_size = 4usize;
    let y_size = (4.0 * (h / w.max(1.0))).round().max(1.0) as usize;
    let xi = ((u * x_size as f32).floor() as usize).min(x_size - 1);
    let yi = ((v * y_size as f32).floor() as usize).min(y_size - 1);
    (xi + yi) % 2 == parity
}

fn diagonal_hatch(x: f32, y: f32, w: f32, h: f32, thick: f32, reverse: bool) -> bool {
    let line_count = (w / (2.0 * thick.max(1.0))).floor().max(1.0);
    let stride = (w / line_count).round().max(2.0);
    let slope = w / h.max(1.0);
    let coord = if reverse { x + y * slope } else { x - y * slope };
    let rem = coord.rem_euclid(stride);
    let d = rem.min(stride - rem);
    d <= thick * 0.5
}

fn sample_corner_diagonals(ch: char, x: f32, y: f32, w: f32, h: f32, half: f32) -> bool {
    // Bitmask: bit 0 = tl, bit 1 = tr, bit 2 = bl, bit 3 = br.
    let bits: u8 = match ch as u32 {
        0x1fba0 => 0b0001,
        0x1fba1 => 0b0010,
        0x1fba2 => 0b0100,
        0x1fba3 => 0b1000,
        0x1fba4 => 0b0101,
        0x1fba5 => 0b1010,
        0x1fba6 => 0b1100,
        0x1fba7 => 0b0011,
        0x1fba8 => 0b1001,
        0x1fba9 => 0b0110,
        0x1fbaa => 0b1110,
        0x1fbab => 0b1101,
        0x1fbac => 0b1011,
        0x1fbad => 0b0111,
        0x1fbae => 0b1111,
        _ => 0,
    };
    let cx = w * 0.5;
    let cy = h * 0.5;
    ((bits & 0b0001) != 0 && dist_to_segment(x, y, cx, 0.0, 0.0, cy) <= half)
        || ((bits & 0b0010) != 0 && dist_to_segment(x, y, cx, 0.0, w, cy) <= half)
        || ((bits & 0b0100) != 0 && dist_to_segment(x, y, cx, h, 0.0, cy) <= half)
        || ((bits & 0b1000) != 0 && dist_to_segment(x, y, cx, h, w, cy) <= half)
}

fn sample_sextant(ch: char, u: f32, v: f32) -> bool {
    let idx = (ch as u32) - 0x1fb00;
    // Skip 0 (space), 21 (left half U+258C), 42 (right half U+2590), 63 (full block U+2588).
    let mask = if idx < 20 {
        idx + 1
    } else if idx < 40 {
        idx + 2
    } else {
        idx + 3
    };
    let col = usize::from(u >= 0.5);
    let row = if v < 1.0 / 3.0 {
        0
    } else if v < 2.0 / 3.0 {
        1
    } else {
        2
    };
    let bit = row * 2 + col;
    (mask & (1 << bit)) != 0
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
