#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MobileKey {
    Esc,
    Tab,
    CtrlToggle,
    AltToggle,
    Up,
    Down,
    Left,
    Right,
    Pipe,
    Slash,
    Tilde,
    Paste,
}

#[derive(Clone, Copy, Debug)]
pub struct MobileKeyRect {
    pub key: MobileKey,
    pub label: &'static str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, Default)]
pub struct MobileBar {
    pub visible: bool,
    pub ctrl_armed: bool,
    pub alt_armed: bool,
}

const KEYS: &[(MobileKey, &str)] = &[
    (MobileKey::Esc, "ESC"),
    (MobileKey::Tab, "TAB"),
    (MobileKey::CtrlToggle, "CTRL"),
    (MobileKey::AltToggle, "ALT"),
    (MobileKey::Up, "UP"),
    (MobileKey::Down, "DN"),
    (MobileKey::Left, "LT"),
    (MobileKey::Right, "RT"),
    (MobileKey::Pipe, "|"),
    (MobileKey::Slash, "/"),
    (MobileKey::Tilde, "~"),
    (MobileKey::Paste, "PASTE"),
];

impl MobileBar {
    pub fn height_px(&self, scale: f32) -> f32 {
        if self.visible { 44.0 * scale } else { 0.0 }
    }

    pub fn buttons(&self, viewport_w: f32, y: f32, scale: f32) -> Vec<MobileKeyRect> {
        if !self.visible {
            return Vec::new();
        }
        let pad = 4.0 * scale;
        let h = 36.0 * scale;
        let count = KEYS.len() as f32;
        let btn_w = ((viewport_w - pad * (count + 1.0)) / count).max(20.0);
        KEYS.iter()
            .enumerate()
            .map(|(idx, &(key, label))| MobileKeyRect {
                key,
                label,
                x: pad + (idx as f32) * (btn_w + pad),
                y: y + 4.0 * scale,
                w: btn_w,
                h,
            })
            .collect()
    }

    pub fn hit_test(
        &self,
        x: f32,
        y: f32,
        viewport_w: f32,
        bar_y: f32,
        scale: f32,
    ) -> Option<MobileKey> {
        self.buttons(viewport_w, bar_y, scale)
            .into_iter()
            .find(|b| x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h)
            .map(|b| b.key)
    }

    pub fn key_bytes(key: MobileKey) -> Option<&'static [u8]> {
        match key {
            MobileKey::Esc => Some(b"\x1b"),
            MobileKey::Tab => Some(b"\t"),
            MobileKey::Up => Some(b"\x1b[A"),
            MobileKey::Down => Some(b"\x1b[B"),
            MobileKey::Right => Some(b"\x1b[C"),
            MobileKey::Left => Some(b"\x1b[D"),
            MobileKey::Pipe => Some(b"|"),
            MobileKey::Slash => Some(b"/"),
            MobileKey::Tilde => Some(b"~"),
            _ => None,
        }
    }
}
