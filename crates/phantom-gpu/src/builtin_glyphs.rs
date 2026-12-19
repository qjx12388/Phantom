/// Geometric rasterizer for Powerline, Powerline Extra, Unicode Block Elements,
/// Unicode Box Drawing (`U+2500..=U+257F`), Braille Patterns (`U+2800..=U+28FF`),
/// and Legacy Computing sextants (`U+1FB00..=U+1FB3B`).
///
/// Matches Ghostty's approach of drawing these glyphs directly as crisp
/// cell-filling vector shapes parameterized by `adjust-box-thickness`.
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
            let mut hits: u32 = 0;
            for sy in 0..4u32 {
                let y = py as f32 + (sy as f32 + 0.5) * 0.25;
                let v = y / h_f;
                for sx in 0..4u32 {
                    let x = px as f32 + (sx as f32 + 0.5) * 0.25;
                    let u = x / w_f;
                    if sample_coverage(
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
                    ) {
                        hits += 1;
                    }
                }
            }
            mask.push(((hits * 255 + 8) / 16) as u8);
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
            | '\u{2800}'..='\u{28ff}'
            | '\u{1fb00}'..='\u{1fb3b}'
            | '\u{e0b0}'..='\u{e0bf}'
            | '\u{e0d6}'
            | '\u{e0d7}'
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
    box_light_t: f32,
    thickness_adjust: f32,
) -> bool {
    match ch {
        // Unicode Box Drawing (U+2500..=U+257F)
        '\u{2500}'..='\u{257f}' => sample_box_drawing(ch, x, y, w, h, box_light_t),

        // Unicode Braille Patterns (U+2800..=U+28FF)
        '\u{2800}'..='\u{28ff}' => sample_braille(ch, u, v, x, y, w, h, thickness_adjust),

        // Legacy Computing Sextants (U+1FB00..=U+1FB3B)
        '\u{1fb00}'..='\u{1fb3b}' => sample_sextant(ch, u, v),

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
