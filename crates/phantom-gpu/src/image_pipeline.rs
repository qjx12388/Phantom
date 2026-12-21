use std::io::Cursor;

use phantom_vt::{KittyImageFormat, ResolvedUnicodePlacement};

const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_IMAGE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundImageFit {
    Contain,
    #[default]
    Cover,
    Stretch,
    None,
}

impl BackgroundImageFit {
    pub fn from_ghostty_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "contain" => Self::Contain,
            "stretch" => Self::Stretch,
            "none" => Self::None,
            _ => Self::Cover,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundImagePosition {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    #[default]
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl BackgroundImagePosition {
    pub fn from_ghostty_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "top-left" => Self::TopLeft,
            "top-center" => Self::TopCenter,
            "top-right" => Self::TopRight,
            "center-left" => Self::CenterLeft,
            "center-right" => Self::CenterRight,
            "bottom-left" => Self::BottomLeft,
            "bottom-center" => Self::BottomCenter,
            "bottom-right" => Self::BottomRight,
            _ => Self::Center,
        }
    }

    pub fn anchor(self) -> (f32, f32) {
        match self {
            Self::TopLeft => (0.0, 0.0),
            Self::TopCenter => (0.5, 0.0),
            Self::TopRight => (1.0, 0.0),
            Self::CenterLeft => (0.0, 0.5),
            Self::Center => (0.5, 0.5),
            Self::CenterRight => (1.0, 0.5),
            Self::BottomLeft => (0.0, 1.0),
            Self::BottomCenter => (0.5, 1.0),
            Self::BottomRight => (1.0, 1.0),
        }
    }
}

/// Computes `(dest_rect [x, y, w, h], uv_rect [u0, v0, u1, v1])` for a background image.
pub fn compute_image_quad(
    vp_w: f32,
    vp_h: f32,
    img_w: f32,
    img_h: f32,
    fit: BackgroundImageFit,
    position: BackgroundImagePosition,
    repeat: bool,
) -> ([f32; 4], [f32; 4]) {
    let vp_w = vp_w.max(1.0);
    let vp_h = vp_h.max(1.0);
    let img_w = img_w.max(1.0);
    let img_h = img_h.max(1.0);
    let (ax, ay) = position.anchor();

    if repeat {
        let (tile_w, tile_h) = match fit {
            BackgroundImageFit::Stretch => (vp_w, vp_h),
            BackgroundImageFit::Contain => {
                let s = (vp_w / img_w).min(vp_h / img_h);
                ((img_w * s).max(1.0), (img_h * s).max(1.0))
            }
            BackgroundImageFit::Cover => {
                let s = (vp_w / img_w).max(vp_h / img_h);
                ((img_w * s).max(1.0), (img_h * s).max(1.0))
            }
            BackgroundImageFit::None => (img_w, img_h),
        };
        let u_span = vp_w / tile_w;
        let v_span = vp_h / tile_h;
        let u0 = -ax * (u_span - 1.0);
        let v0 = -ay * (v_span - 1.0);
        return ([0.0, 0.0, vp_w, vp_h], [u0, v0, u0 + u_span, v0 + v_span]);
    }

    match fit {
        BackgroundImageFit::Stretch => ([0.0, 0.0, vp_w, vp_h], [0.0, 0.0, 1.0, 1.0]),
        BackgroundImageFit::Contain => {
            let s = (vp_w / img_w).min(vp_h / img_h);
            let dw = img_w * s;
            let dh = img_h * s;
            ([ax * (vp_w - dw), ay * (vp_h - dh), dw, dh], [0.0, 0.0, 1.0, 1.0])
        }
        BackgroundImageFit::Cover => {
            let s = (vp_w / img_w).max(vp_h / img_h);
            let vis_u = (vp_w / (img_w * s)).clamp(0.0, 1.0);
            let vis_v = (vp_h / (img_h * s)).clamp(0.0, 1.0);
            let u0 = ax * (1.0 - vis_u);
            let v0 = ay * (1.0 - vis_v);
            ([0.0, 0.0, vp_w, vp_h], [u0, v0, u0 + vis_u, v0 + vis_v])
        }
        BackgroundImageFit::None => (
            [ax * (vp_w - img_w), ay * (vp_h - img_h), img_w, img_h],
            [0.0, 0.0, 1.0, 1.0],
        ),
    }
}

/// Computes `(dest_rect [x, y, w, h], uv_rect [u0, v0, u1, v1])` for one row run of
/// Kitty Unicode placeholder (`U+10EEEE`) virtual placement cells, preserving aspect ratio
/// and centering inside the virtual placement grid (matching Ghostty v1.4.0 `graphics_unicode.zig`).
#[allow(clippy::too_many_arguments)]
pub fn compute_unicode_placement_quad(
    run: &ResolvedUnicodePlacement,
    tex_w: u32,
    tex_h: u32,
    cell_w: f32,
    cell_h: f32,
    pane_x: f32,
    scrolled_y: f32,
    vis_row: isize,
) -> Option<([f32; 4], [f32; 4])> {
    if tex_w == 0 || tex_h == 0 || run.width == 0 || cell_w <= 0.0 || cell_h <= 0.0 {
        return None;
    }

    let tw = tex_w as f64;
    let th = tex_h as f64;
    let cw = cell_w as f64;
    let ch = cell_h as f64;

    let base_sx = (run.source_x as f64).min(tw);
    let base_sy = (run.source_y as f64).min(th);
    let img_w = if run.source_w > 0 {
        (run.source_w as f64).min((tw - base_sx).max(0.0))
    } else {
        (tw - base_sx).max(0.0)
    };
    let img_h = if run.source_h > 0 {
        (run.source_h as f64).min((th - base_sy).max(0.0))
    } else {
        (th - base_sy).max(0.0)
    };
    if img_w <= 0.0 || img_h <= 0.0 {
        return None;
    }

    let grid_cols = if run.virtual_cols > 0 {
        run.virtual_cols as f64
    } else {
        (img_w / cw).ceil().max(1.0)
    };
    let grid_rows = if run.virtual_rows > 0 {
        run.virtual_rows as f64
    } else {
        (img_h / ch).ceil().max(1.0)
    };
    if run.image_col as f64 >= grid_cols || run.image_row as f64 >= grid_rows {
        return None;
    }

    let p_cols_px = grid_cols * cw;
    let p_rows_px = grid_rows * ch;
    let (scale, x_off_px, y_off_px) = if img_w * p_rows_px > img_h * p_cols_px {
        let s = p_cols_px / img_w;
        (s, 0.0, (p_rows_px - img_h * s) * 0.5)
    } else {
        let s = p_rows_px / img_h;
        (s, (p_cols_px - img_w * s) * 0.5, 0.0)
    };
    if scale <= 0.0 {
        return None;
    }

    let img_rect_x0 = x_off_px;
    let img_rect_y0 = y_off_px;
    let img_rect_x1 = x_off_px + img_w * scale;
    let img_rect_y1 = y_off_px + img_h * scale;

    let run_x0 = run.image_col as f64 * cw;
    let run_x1 = (run.image_col as f64 + run.width as f64) * cw;
    let run_y0 = run.image_row as f64 * ch;
    let run_y1 = (run.image_row as f64 + 1.0) * ch;

    let vis_x0 = run_x0.max(img_rect_x0);
    let vis_x1 = run_x1.min(img_rect_x1);
    let vis_y0 = run_y0.max(img_rect_y0);
    let vis_y1 = run_y1.min(img_rect_y1);
    if vis_x1 <= vis_x0 || vis_y1 <= vis_y0 {
        return None;
    }

    let dest_x = pane_x as f64 + run.col as f64 * cw + (vis_x0 - run_x0);
    let dest_y = scrolled_y as f64 + vis_row as f64 * ch + (vis_y0 - run_y0);
    let dest_w = vis_x1 - vis_x0;
    let dest_h = vis_y1 - vis_y0;

    let u0 = (base_sx + (vis_x0 - img_rect_x0) / scale) / tw;
    let v0 = (base_sy + (vis_y0 - img_rect_y0) / scale) / th;
    let u1 = (base_sx + (vis_x1 - img_rect_x0) / scale) / tw;
    let v1 = (base_sy + (vis_y1 - img_rect_y0) / scale) / th;

    Some((
        [dest_x as f32, dest_y as f32, dest_w as f32, dest_h as f32],
        [u0 as f32, v0 as f32, u1 as f32, v1 as f32],
    ))
}

/// Decodes a Kitty Graphics image payload (`Rgb24`, `Rgba32`, or `Png`) into tightly packed RGBA8.
pub fn decode_image_to_rgba(
    format: KittyImageFormat,
    width: u32,
    height: u32,
    data: &[u8],
) -> Result<(u32, u32, Vec<u8>), String> {
    match format {
        KittyImageFormat::Png => decode_png_bytes(data),
        KittyImageFormat::Rgba32 => {
            if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
                return Err(format!("invalid RGBA32 dimensions: {width}x{height}"));
            }
            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|px| px.checked_mul(4))
                .ok_or_else(|| "RGBA32 byte size overflow".to_owned())?;
            if expected > MAX_IMAGE_BYTES || data.len() < expected {
                return Err(format!(
                    "RGBA32 buffer too small: got {}, need {expected}",
                    data.len()
                ));
            }
            Ok((width, height, data[..expected].to_vec()))
        }
        KittyImageFormat::Rgb24 => {
            if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
                return Err(format!("invalid RGB24 dimensions: {width}x{height}"));
            }
            let px_count = (width as usize)
                .checked_mul(height as usize)
                .ok_or_else(|| "RGB24 pixel count overflow".to_owned())?;
            let expected_in = px_count
                .checked_mul(3)
                .ok_or_else(|| "RGB24 input size overflow".to_owned())?;
            let expected_out = px_count
                .checked_mul(4)
                .ok_or_else(|| "RGB24 output size overflow".to_owned())?;
            if expected_out > MAX_IMAGE_BYTES || data.len() < expected_in {
                return Err(format!(
                    "RGB24 buffer too small: got {}, need {expected_in}",
                    data.len()
                ));
            }
            let mut rgba = Vec::with_capacity(expected_out);
            for chunk in data[..expected_in].as_chunks::<3>().0 {
                rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            Ok((width, height, rgba))
        }
    }
}

/// Decodes PNG bytes into tightly packed RGBA8 `(width, height, rgba)`.
pub fn decode_png_bytes(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG header error: {e}"))?;
    let info = reader.info();
    if info.width == 0
        || info.height == 0
        || info.width > MAX_IMAGE_DIM
        || info.height > MAX_IMAGE_DIM
    {
        return Err(format!("invalid PNG dimensions: {}x{}", info.width, info.height));
    }
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG output buffer size overflow".to_owned())?;
    if buf_size > MAX_IMAGE_BYTES {
        return Err(format!("PNG exceeds memory limit ({buf_size} bytes)"));
    }
    let mut raw = vec![0u8; buf_size];
    let out_info = reader
        .next_frame(&mut raw)
        .map_err(|e| format!("PNG decode error: {e}"))?;
    let bytes = &raw[..out_info.buffer_size()];
    let w = out_info.width;
    let h = out_info.height;
    let px_count = (w as usize)
        .checked_mul(h as usize)
        .ok_or_else(|| "PNG pixel count overflow".to_owned())?;

    let rgba = match out_info.color_type {
        png::ColorType::Rgba => bytes[..px_count * 4].to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(px_count * 4);
            for c in bytes[..px_count * 3].as_chunks::<3>().0 {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(px_count * 4);
            for &g in &bytes[..px_count] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(px_count * 4);
            for c in bytes[..px_count * 2].as_chunks::<2>().0 {
                out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            out
        }
        png::ColorType::Indexed => {
            return Err("unexpected unexpanded indexed PNG".to_owned());
        }
    };
    Ok((w, h, rgba))
}

/// Reads and decodes a background image file (currently PNG).
pub fn load_image_file(path: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("failed to read '{path}': {e}"))?;
    decode_png_bytes(&bytes)
}
