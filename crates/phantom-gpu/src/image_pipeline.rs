use std::io::Cursor;

use phantom_vt::KittyImageFormat;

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
