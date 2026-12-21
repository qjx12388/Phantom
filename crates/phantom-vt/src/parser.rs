use crate::cell::{Color, Style, StyleFlags, UnderlineStyle};
use crate::terminal::Terminal;

const MAX_CSI_PARAMS: usize = 32;
const MAX_INTERMEDIATES: usize = 4;
const MAX_OSC_LEN: usize = 1024 * 1024;
const MAX_DCS_LEN: usize = 64 * 1024;
const MAX_APC_LEN: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    OscString,
    DcsString,
    ApcString,
}

#[derive(Clone, Debug)]
pub struct Parser {
    state: State,
    params: [u16; MAX_CSI_PARAMS],
    subparam_masks: u32,
    param_len: usize,
    cur_param: u32,
    has_cur_param: bool,
    intermediates: [u8; MAX_INTERMEDIATES],
    intermediate_len: usize,
    private_marker: Option<u8>,
    osc_buf: Vec<u8>,
    dcs_buf: Vec<u8>,
    apc_buf: Vec<u8>,
    tmux_active: bool,
    esc_pending_after_osc: bool,
    utf8_buf: [u8; 4],
    utf8_len: u8,
    utf8_expected: u8,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            params: [0; MAX_CSI_PARAMS],
            subparam_masks: 0,
            param_len: 0,
            cur_param: 0,
            has_cur_param: false,
            intermediates: [0; MAX_INTERMEDIATES],
            intermediate_len: 0,
            private_marker: None,
            osc_buf: Vec::with_capacity(256),
            dcs_buf: Vec::new(),
            apc_buf: Vec::new(),
            tmux_active: false,
            esc_pending_after_osc: false,
            utf8_buf: [0; 4],
            utf8_len: 0,
            utf8_expected: 0,
        }
    }

    /// Feeds bytes through the SIMD ASCII fast-path and VT500 state machine.
    pub fn feed(&mut self, term: &mut Terminal, input: &[u8]) {
        self.feed_inner(term, input, true);
    }

    /// Scalar reference path used by equivalence tests against the SIMD fast-path.
    pub fn feed_scalar(&mut self, term: &mut Terminal, input: &[u8]) {
        self.feed_inner(term, input, false);
    }

    fn feed_inner(&mut self, term: &mut Terminal, input: &[u8], use_simd: bool) {
        let mut i = 0;
        let len = input.len();

        while i < len {
            if self.state == State::Ground && self.utf8_expected == 0 && !term.modes.insert_mode {
                let run_len = if use_simd {
                    scan_printable_ascii(&input[i..])
                } else {
                    scan_printable_ascii_scalar(&input[i..])
                };
                if run_len > 0 {
                    term.write_ascii_run(&input[i..i + run_len]);
                    i += run_len;
                    continue;
                }
            }

            let b = input[i];
            i += 1;
            self.step_byte(term, b);
        }
    }

    #[inline]
    fn step_byte(&mut self, term: &mut Terminal, b: u8) {
        match self.state {
            State::Ground => self.step_ground(term, b),
            State::Escape => self.step_escape(term, b),
            State::EscapeIntermediate => self.step_escape_intermediate(term, b),
            State::CsiEntry => self.step_csi_entry(term, b),
            State::CsiParam => self.step_csi_param(term, b),
            State::CsiIntermediate => self.step_csi_intermediate(term, b),
            State::CsiIgnore => {
                if (0x40..=0x7E).contains(&b) {
                    self.state = State::Ground;
                } else if b == 0x1B {
                    self.enter_escape();
                }
            }
            State::OscString => self.step_osc(term, b),
            State::DcsString => self.step_dcs(term, b),
            State::ApcString => self.step_apc(term, b),
        }
    }

    #[inline]
    fn step_ground(&mut self, term: &mut Terminal, b: u8) {
        if self.utf8_expected > 0 {
            if (b & 0xC0) == 0x80 {
                self.utf8_buf[self.utf8_len as usize] = b;
                self.utf8_len += 1;
                if self.utf8_len == self.utf8_expected {
                    let s = core::str::from_utf8(&self.utf8_buf[..self.utf8_len as usize]);
                    self.utf8_len = 0;
                    self.utf8_expected = 0;
                    if let Ok(text) = s {
                        if let Some(ch) = text.chars().next() {
                            term.write_char(ch);
                        }
                    } else {
                        term.write_char('\u{FFFD}');
                    }
                }
                return;
            } else {
                self.utf8_len = 0;
                self.utf8_expected = 0;
                term.write_char('\u{FFFD}');
            }
        }

        if (0x20..=0x7E).contains(&b) {
            term.write_char(b as char);
            return;
        }

        match b {
            0x1B => self.enter_escape(),
            0x05 => term.handle_enq(),
            0x07 => term.bell(),
            0x08 => term.backspace(),
            0x09 => term.tab(),
            0x0A..=0x0C => term.linefeed(),
            0x0D => term.carriage_return(),
            0x0E | 0x0F => {} // SO / SI G0/G1 shift (ignored cleanly in UTF-8 terminal)
            0x7F => {}
            0x80..=0xBF => term.write_char('\u{FFFD}'),
            0xC2..=0xDF => {
                self.utf8_buf[0] = b;
                self.utf8_len = 1;
                self.utf8_expected = 2;
            }
            0xE0..=0xEF => {
                self.utf8_buf[0] = b;
                self.utf8_len = 1;
                self.utf8_expected = 3;
            }
            0xF0..=0xF4 => {
                self.utf8_buf[0] = b;
                self.utf8_len = 1;
                self.utf8_expected = 4;
            }
            _ => {}
        }
    }

    fn enter_escape(&mut self) {
        self.state = State::Escape;
        self.intermediate_len = 0;
        self.private_marker = None;
        self.param_len = 0;
        self.subparam_masks = 0;
        self.cur_param = 0;
        self.has_cur_param = false;
    }

    fn step_escape(&mut self, term: &mut Terminal, b: u8) {
        match b {
            0x1B => self.enter_escape(),
            b'[' => self.state = State::CsiEntry,
            b']' => {
                self.osc_buf.clear();
                self.esc_pending_after_osc = false;
                self.state = State::OscString;
            }
            b'P' => {
                self.dcs_buf.clear();
                self.tmux_active = false;
                self.esc_pending_after_osc = false;
                self.state = State::DcsString;
            }
            b'_' => {
                self.apc_buf.clear();
                self.esc_pending_after_osc = false;
                self.state = State::ApcString;
            }
            b' '..=b'/' => {
                self.push_intermediate(b);
                self.state = State::EscapeIntermediate;
            }
            0x30..=0x7E => {
                self.dispatch_esc(term, b);
                self.state = State::Ground;
            }
            _ => self.execute_c0(term, b),
        }
    }

    fn step_escape_intermediate(&mut self, term: &mut Terminal, b: u8) {
        match b {
            0x1B => self.enter_escape(),
            b' '..=b'/' => self.push_intermediate(b),
            0x30..=0x7E => {
                self.dispatch_esc(term, b);
                self.state = State::Ground;
            }
            _ => self.execute_c0(term, b),
        }
    }

    fn step_csi_entry(&mut self, term: &mut Terminal, b: u8) {
        match b {
            0x1B => self.enter_escape(),
            b'?' | b'>' | b'<' | b'=' => {
                self.private_marker = Some(b);
                self.state = State::CsiParam;
            }
            b'0'..=b'9' => {
                self.cur_param = (b - b'0') as u32;
                self.has_cur_param = true;
                self.state = State::CsiParam;
            }
            b';' | b':' => {
                self.finish_param(b == b':');
                self.state = State::CsiParam;
            }
            b' '..=b'/' => {
                self.push_intermediate(b);
                self.state = State::CsiIntermediate;
            }
            0x40..=0x7E => {
                self.dispatch_csi(term, b);
                self.state = State::Ground;
            }
            _ => self.execute_c0(term, b),
        }
    }

    fn step_csi_param(&mut self, term: &mut Terminal, b: u8) {
        match b {
            0x1B => self.enter_escape(),
            b'0'..=b'9' => {
                self.cur_param = self
                    .cur_param
                    .saturating_mul(10)
                    .saturating_add((b - b'0') as u32);
                self.has_cur_param = true;
            }
            b';' | b':' => self.finish_param(b == b':'),
            b' '..=b'/' => {
                self.finish_param_end();
                self.push_intermediate(b);
                self.state = State::CsiIntermediate;
            }
            0x40..=0x7E => {
                self.finish_param_end();
                self.dispatch_csi(term, b);
                self.state = State::Ground;
            }
            0x3C..=0x3F => self.state = State::CsiIgnore,
            _ => self.execute_c0(term, b),
        }
    }

    fn step_csi_intermediate(&mut self, term: &mut Terminal, b: u8) {
        match b {
            0x1B => self.enter_escape(),
            b' '..=b'/' => self.push_intermediate(b),
            0x40..=0x7E => {
                self.dispatch_csi(term, b);
                self.state = State::Ground;
            }
            0x30..=0x3F => self.state = State::CsiIgnore,
            _ => self.execute_c0(term, b),
        }
    }

    fn step_osc(&mut self, term: &mut Terminal, b: u8) {
        if self.esc_pending_after_osc {
            self.esc_pending_after_osc = false;
            if b == b'\\' {
                let raw = core::mem::take(&mut self.osc_buf);
                self.dispatch_osc(term, &raw, false);
                self.osc_buf = raw;
                self.osc_buf.clear();
                self.state = State::Ground;
                return;
            } else {
                // Unexpected ESC inside OSC aborts OSC and enters Escape.
                self.osc_buf.clear();
                self.enter_escape();
                self.step_escape(term, b);
                return;
            }
        }
        match b {
            0x07 => {
                let raw = core::mem::take(&mut self.osc_buf);
                self.dispatch_osc(term, &raw, true);
                self.osc_buf = raw;
                self.osc_buf.clear();
                self.state = State::Ground;
            }
            0x1B => self.esc_pending_after_osc = true,
            _ => {
                if self.osc_buf.len() < MAX_OSC_LEN {
                    self.osc_buf.push(b);
                }
            }
        }
    }

    fn step_dcs(&mut self, term: &mut Terminal, b: u8) {
        if self.esc_pending_after_osc {
            self.esc_pending_after_osc = false;
            if b == b'\\' {
                if self.tmux_active {
                    self.tmux_active = false;
                    term.exit_tmux_mode();
                } else {
                    let raw = core::mem::take(&mut self.dcs_buf);
                    term.handle_dcs(&raw);
                    self.dcs_buf = raw;
                    self.dcs_buf.clear();
                }
                self.state = State::Ground;
                return;
            } else {
                if self.tmux_active {
                    self.tmux_active = false;
                    term.exit_tmux_mode();
                }
                self.dcs_buf.clear();
                self.enter_escape();
                self.step_escape(term, b);
                return;
            }
        }
        if self.tmux_active {
            if b == 0x1B {
                self.esc_pending_after_osc = true;
            } else {
                term.feed_tmux_byte(b);
            }
            return;
        }
        match b {
            0x07 => {
                let raw = core::mem::take(&mut self.dcs_buf);
                term.handle_dcs(&raw);
                self.dcs_buf = raw;
                self.dcs_buf.clear();
                self.state = State::Ground;
            }
            0x1B => self.esc_pending_after_osc = true,
            _ => {
                if self.dcs_buf.len() < MAX_DCS_LEN {
                    self.dcs_buf.push(b);
                    if self.dcs_buf == b"1000p" {
                        self.dcs_buf.clear();
                        self.tmux_active = true;
                        term.enter_tmux_mode();
                    }
                }
            }
        }
    }

    fn step_apc(&mut self, term: &mut Terminal, b: u8) {
        if self.esc_pending_after_osc {
            self.esc_pending_after_osc = false;
            if b == b'\\' {
                let raw = core::mem::take(&mut self.apc_buf);
                term.handle_apc(&raw);
                self.apc_buf = raw;
                self.apc_buf.clear();
                self.state = State::Ground;
                return;
            } else {
                self.apc_buf.clear();
                self.enter_escape();
                self.step_escape(term, b);
                return;
            }
        }
        match b {
            0x1B => self.esc_pending_after_osc = true,
            _ => {
                if self.apc_buf.len() < MAX_APC_LEN {
                    self.apc_buf.push(b);
                }
            }
        }
    }

    fn execute_c0(&self, term: &mut Terminal, b: u8) {
        match b {
            0x05 => term.handle_enq(),
            0x07 => term.bell(),
            0x08 => term.backspace(),
            0x09 => term.tab(),
            0x0A..=0x0C => term.linefeed(),
            0x0D => term.carriage_return(),
            _ => {}
        }
    }

    fn push_intermediate(&mut self, b: u8) {
        if self.intermediate_len < MAX_INTERMEDIATES {
            self.intermediates[self.intermediate_len] = b;
            self.intermediate_len += 1;
        }
    }

    fn finish_param(&mut self, is_subparam: bool) {
        if self.param_len < MAX_CSI_PARAMS {
            self.params[self.param_len] = self.cur_param.min(u16::MAX as u32) as u16;
            if is_subparam && self.param_len + 1 < 32 {
                self.subparam_masks |= 1 << self.param_len;
            }
            self.param_len += 1;
        }
        self.cur_param = 0;
        self.has_cur_param = false;
    }

    fn finish_param_end(&mut self) {
        if (self.has_cur_param || self.param_len > 0) && self.param_len < MAX_CSI_PARAMS {
            self.params[self.param_len] = self.cur_param.min(u16::MAX as u32) as u16;
            self.param_len += 1;
        }
        self.cur_param = 0;
        self.has_cur_param = false;
    }

    #[inline]
    fn param_or(&self, idx: usize, default: u16) -> u16 {
        if idx < self.param_len && self.params[idx] != 0 {
            self.params[idx]
        } else {
            default
        }
    }

    fn dispatch_esc(&mut self, term: &mut Terminal, final_byte: u8) {
        match (self.intermediate_len, final_byte) {
            (0, b'7') => term.save_cursor(),
            (0, b'8') => term.restore_cursor(),
            (0, b'D') => term.index_down(),
            (0, b'E') => {
                term.carriage_return();
                term.index_down();
            }
            (0, b'H') => term.set_tab_stop(),
            (0, b'M') => term.reverse_index(),
            (0, b'c') => term.full_reset(),
            (1, b'8') if self.intermediates[0] == b'#' => term.decaln(),
            _ => {}
        }
    }

    fn dispatch_csi(&mut self, term: &mut Terminal, final_byte: u8) {
        let params = &self.params[..self.param_len];
        let private = self.private_marker;
        if term.inspector_recording {
            let mut summary = String::from("CSI ");
            if let Some(pm) = private {
                summary.push(pm as char);
            }
            for (i, &p) in params.iter().enumerate() {
                if i > 0 {
                    summary.push(';');
                }
                summary.push_str(&p.to_string());
            }
            for &inter in &self.intermediates[..self.intermediate_len] {
                summary.push(inter as char);
            }
            summary.push(final_byte as char);
            term.record_vt_event(summary);
        }

        if private == Some(b'?') {
            if self.intermediate_len == 1 && self.intermediates[0] == b'$' && final_byte == b'p' {
                term.decrqm_dec(params.first().copied().unwrap_or(0));
                return;
            }
            match final_byte {
                b'h' => {
                    for &p in params {
                        term.set_dec_private_mode(p, true);
                    }
                }
                b'l' => {
                    for &p in params {
                        term.set_dec_private_mode(p, false);
                    }
                }
                b'u' => term.query_kitty_keyboard(),
                b'n' => term.dec_device_status_report(params.first().copied().unwrap_or(0)),
                _ => {}
            }
            return;
        }

        if private == Some(b'>') {
            match final_byte {
                b'u' => {
                    let flags = params.first().copied().unwrap_or(0) as u8;
                    term.push_kitty_keyboard(flags);
                }
                b'c' => term.send_secondary_da(),
                b'q' if params.first().copied().unwrap_or(0) == 0 => term.send_xtversion(),
                _ => {}
            }
            return;
        }

        if private == Some(b'<') {
            if final_byte == b'u' {
                let count = params.first().copied().unwrap_or(1) as usize;
                term.pop_kitty_keyboard(count);
            }
            return;
        }

        if private == Some(b'=') {
            if final_byte == b'u' {
                let flags = params.first().copied().unwrap_or(0) as u8;
                let mode = params.get(1).copied().unwrap_or(1);
                term.set_kitty_keyboard(flags, mode);
            }
            return;
        }

        if self.intermediate_len == 1 {
            match (self.intermediates[0], final_byte) {
                (b' ', b'q') => term.set_cursor_style(params.first().copied().unwrap_or(0)),
                (b'$', b'p') => term.decrqm_ansi(params.first().copied().unwrap_or(0)),
                (b'!', b'p') => term.soft_reset(),
                _ => {}
            }
            return;
        }

        if self.intermediate_len > 0 {
            return;
        }

        match final_byte {
            b'@' => term.insert_chars(self.param_or(0, 1)),
            b'A' => term.move_cursor_rel(0, -(self.param_or(0, 1) as i32)),
            b'B' | b'e' => term.move_cursor_rel(0, self.param_or(0, 1) as i32),
            b'C' | b'a' => term.move_cursor_rel(self.param_or(0, 1) as i32, 0),
            b'D' => term.move_cursor_rel(-(self.param_or(0, 1) as i32), 0),
            b'E' => {
                term.carriage_return();
                term.move_cursor_rel(0, self.param_or(0, 1) as i32);
            }
            b'F' => {
                term.carriage_return();
                term.move_cursor_rel(0, -(self.param_or(0, 1) as i32));
            }
            b'G' | b'`' => term.set_cursor_col(self.param_or(0, 1).saturating_sub(1)),
            b'H' | b'f' => {
                let row = self.param_or(0, 1).saturating_sub(1);
                let col = self.param_or(1, 1).saturating_sub(1);
                term.set_cursor_pos(col, row);
            }
            b'I' => term.tab_forward(self.param_or(0, 1)),
            b'J' => term.erase_in_display(params.first().copied().unwrap_or(0)),
            b'K' => term.erase_in_line(params.first().copied().unwrap_or(0)),
            b'L' => term.insert_lines(self.param_or(0, 1)),
            b'M' => term.delete_lines(self.param_or(0, 1)),
            b'P' => term.delete_chars(self.param_or(0, 1)),
            b'S' => term.scroll_up(self.param_or(0, 1)),
            b'T' => term.scroll_down(self.param_or(0, 1)),
            b'X' => term.erase_chars(self.param_or(0, 1)),
            b'Z' => term.tab_backward(self.param_or(0, 1)),
            b'b' => term.repeat_char(self.param_or(0, 1)),
            b'd' => term.set_cursor_row(self.param_or(0, 1).saturating_sub(1)),
            b'g' => term.clear_tab_stop(params.first().copied().unwrap_or(0)),
            b'h' => {
                if params.first().copied() == Some(4) {
                    term.modes.insert_mode = true;
                }
            }
            b'l' => {
                if params.first().copied() == Some(4) {
                    term.modes.insert_mode = false;
                }
            }
            b'm' => self.apply_sgr(term, params),
            b'n' => term.device_status_report(params.first().copied().unwrap_or(0)),
            b'r' => {
                let top = self.param_or(0, 1).saturating_sub(1);
                let bottom = if self.param_len >= 2 && params[1] > 0 {
                    params[1].saturating_sub(1)
                } else {
                    term.rows().saturating_sub(1)
                };
                term.set_scroll_region(top, bottom);
            }
            b's' => {
                if term.modes.left_right_margin_mode {
                    let left = self.param_or(0, 1).saturating_sub(1);
                    let right = if self.param_len >= 2 && params[1] > 0 {
                        params[1].saturating_sub(1)
                    } else {
                        term.cols().saturating_sub(1)
                    };
                    term.set_left_right_margins(left, right);
                } else {
                    term.save_cursor();
                }
            }
            b't' => term.window_op(params),
            b'u' => term.restore_cursor(),
            b'c' => term.send_primary_da(),
            _ => {}
        }
    }

    fn apply_sgr(&self, term: &mut Terminal, params: &[u16]) {
        if params.is_empty() {
            term.set_active_style(Style::default());
            return;
        }
        let mut style = term.active_style();
        let mut idx = 0;
        while idx < params.len() {
            let p = params[idx];
            match p {
                0 => style = Style::default(),
                1 => style.flags.insert(StyleFlags::BOLD),
                2 => style.flags.insert(StyleFlags::DIM),
                3 => style.flags.insert(StyleFlags::ITALIC),
                4 => {
                    if (self.subparam_masks & (1 << idx)) != 0 && idx + 1 < params.len() {
                        style.underline = match params[idx + 1] {
                            0 => UnderlineStyle::None,
                            1 => UnderlineStyle::Single,
                            2 => UnderlineStyle::Double,
                            3 => UnderlineStyle::Curly,
                            4 => UnderlineStyle::Dotted,
                            5 => UnderlineStyle::Dashed,
                            _ => UnderlineStyle::Single,
                        };
                        idx += 1;
                    } else {
                        style.underline = UnderlineStyle::Single;
                    }
                }
                5 | 6 => style.flags.insert(StyleFlags::BLINK),
                7 => style.flags.insert(StyleFlags::INVERSE),
                8 => style.flags.insert(StyleFlags::HIDDEN),
                9 => style.flags.insert(StyleFlags::STRIKETHROUGH),
                21 => style.underline = UnderlineStyle::Double,
                22 => style.flags.remove(StyleFlags::BOLD | StyleFlags::DIM),
                23 => style.flags.remove(StyleFlags::ITALIC),
                24 => style.underline = UnderlineStyle::None,
                25 => style.flags.remove(StyleFlags::BLINK),
                27 => style.flags.remove(StyleFlags::INVERSE),
                28 => style.flags.remove(StyleFlags::HIDDEN),
                29 => style.flags.remove(StyleFlags::STRIKETHROUGH),
                30..=37 => style.fg = Color::Indexed((p - 30) as u8),
                38 => {
                    let (color, used) = parse_extended_color(
                        &params[idx + 1..],
                        colon_subparam_count(self.subparam_masks, idx),
                    );
                    if let Some(c) = color {
                        style.fg = c;
                    }
                    idx += used;
                }
                39 => style.fg = Color::Default,
                40..=47 => style.bg = Color::Indexed((p - 40) as u8),
                48 => {
                    let (color, used) = parse_extended_color(
                        &params[idx + 1..],
                        colon_subparam_count(self.subparam_masks, idx),
                    );
                    if let Some(c) = color {
                        style.bg = c;
                    }
                    idx += used;
                }
                49 => style.bg = Color::Default,
                53 => style.flags.insert(StyleFlags::OVERLINE),
                55 => style.flags.remove(StyleFlags::OVERLINE),
                58 => {
                    let (color, used) = parse_extended_color(
                        &params[idx + 1..],
                        colon_subparam_count(self.subparam_masks, idx),
                    );
                    if let Some(c) = color {
                        style.underline_color = c;
                    }
                    idx += used;
                }
                59 => style.underline_color = Color::Default,
                90..=97 => style.fg = Color::Indexed((p - 90 + 8) as u8),
                100..=107 => style.bg = Color::Indexed((p - 100 + 8) as u8),
                _ => {}
            }
            idx += 1;
        }
        term.set_active_style(style);
    }

    fn dispatch_osc(&self, term: &mut Terminal, raw: &[u8], used_bel: bool) {
        let Ok(s) = simdutf8::basic::from_utf8(raw) else {
            return;
        };
        if term.inspector_recording {
            let snippet: String = s.chars().take(120).collect();
            term.record_vt_event(format!("OSC {snippet}"));
        }
        let (cmd, rest) = s.split_once(';').unwrap_or((s, ""));
        match cmd {
            "0" => {
                term.set_title(rest);
                term.set_icon_title(rest);
            }
            "1" => term.set_icon_title(rest),
            "2" => term.set_title(rest),
            "4" => term.handle_osc4(rest, used_bel),
            "7" => term.set_cwd(rest),
            "8" => {
                // OSC 8 ; params ; URI
                if let Some((attrs, uri)) = rest.split_once(';') {
                    let id_attr = attrs
                        .split(':')
                        .find_map(|kv| kv.strip_prefix("id="))
                        .unwrap_or("");
                    term.set_hyperlink(id_attr, uri);
                }
            }
            "9" => term.handle_osc9(rest),
            "10" => term.handle_osc_dynamic_color(10, rest, used_bel),
            "11" => term.handle_osc_dynamic_color(11, rest, used_bel),
            "12" => term.handle_osc_dynamic_color(12, rest, used_bel),
            "21" => term.handle_osc21(rest, used_bel),
            "22" => term.set_pointer_shape(rest),
            "52" => {
                if let Some((sel, b64)) = rest.split_once(';') {
                    let sel_byte = sel.as_bytes().first().copied().unwrap_or(b'c');
                    term.handle_osc52(sel_byte, b64.as_bytes());
                }
            }
            "66" => term.handle_osc66(rest),
            "99" => term.handle_osc99(rest),
            "104" => term.reset_palette_colors(rest),
            "110" => term.reset_fg_color(),
            "111" => term.reset_bg_color(),
            "112" => term.reset_cursor_color(),
            "133" => term.handle_osc133(rest),
            "777" => term.handle_osc777(rest),
            "1337" => term.handle_osc1337(rest),
            "5522" => term.handle_osc5522(rest),
            _ => {}
        }
    }
}

fn colon_subparam_count(mask: u32, idx: usize) -> usize {
    let mut count = 0usize;
    while idx + count < 32 && (mask & (1u32 << (idx + count))) != 0 {
        count += 1;
    }
    count
}

fn parse_extended_color(rest: &[u16], sub_count: usize) -> (Option<Color>, usize) {
    if rest.is_empty() {
        return (None, 0);
    }
    let consumed_colon = sub_count.min(rest.len());
    match rest[0] {
        5 if rest.len() >= 2 => (Some(Color::Indexed(rest[1] as u8)), consumed_colon.max(2)),
        2 => {
            // 5-part colon syntax `38:2:cs:r:g:b` has an explicit colorspace id; 4-part `38:2:r:g:b`
            // and semicolon `38;2;r;g;b` carry RGB directly.
            if sub_count >= 5 && rest.len() >= 5 {
                (
                    Some(Color::Rgb(rest[2] as u8, rest[3] as u8, rest[4] as u8)),
                    consumed_colon.max(5),
                )
            } else if rest.len() >= 4 {
                (
                    Some(Color::Rgb(rest[1] as u8, rest[2] as u8, rest[3] as u8)),
                    consumed_colon.max(4),
                )
            } else {
                (
                    None,
                    if consumed_colon > 0 {
                        consumed_colon
                    } else {
                        rest.len()
                    },
                )
            }
        }
        _ => (None, consumed_colon),
    }
}

#[inline]
pub fn scan_printable_ascii_scalar(bytes: &[u8]) -> usize {
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if !(0x20..=0x7E).contains(&b) {
            break;
        }
        i += 1;
    }
    i
}

#[inline]
pub fn scan_printable_ascii(bytes: &[u8]) -> usize {
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is standard and mandatory on all AArch64 targets.
        unsafe { scan_printable_ascii_neon(bytes) }
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE2 is baseline on all x86_64 targets.
        unsafe { scan_printable_ascii_sse2(bytes) }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        scan_printable_ascii_swar(bytes)
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn scan_printable_ascii_neon(bytes: &[u8]) -> usize {
    use core::arch::aarch64::*;
    let len = bytes.len();
    let mut i = 0usize;
    let ptr = bytes.as_ptr();
    unsafe {
        let lo = vdupq_n_u8(0x20);
        let hi = vdupq_n_u8(0x7E);

        while i + 16 <= len {
            let v = vld1q_u8(ptr.add(i));
            let ge = vcgeq_u8(v, lo);
            let le = vcleq_u8(v, hi);
            let ok = vandq_u8(ge, le);
            if vminvq_u8(ok) == 0xFF {
                i += 16;
            } else {
                break;
            }
        }

        while i < len {
            let b = *ptr.add(i);
            if !(0x20..=0x7E).contains(&b) {
                break;
            }
            i += 1;
        }
    }
    i
}

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn scan_printable_ascii_sse2(bytes: &[u8]) -> usize {
    use core::arch::x86_64::*;
    let len = bytes.len();
    let mut i = 0usize;
    let ptr = bytes.as_ptr();
    unsafe {
        let lo = _mm_set1_epi8(0x20);
        let hi = _mm_set1_epi8(0x7E);

        while i + 16 <= len {
            let v = _mm_loadu_si128(ptr.add(i).cast::<__m128i>());
            let ge = _mm_cmpeq_epi8(_mm_max_epu8(v, lo), v);
            let le = _mm_cmpeq_epi8(_mm_min_epu8(v, hi), v);
            let ok = _mm_and_si128(ge, le);
            if _mm_movemask_epi8(ok) == 0xFFFF {
                i += 16;
            } else {
                break;
            }
        }

        while i < len {
            let b = *ptr.add(i);
            if !(0x20..=0x7E).contains(&b) {
                break;
            }
            i += 1;
        }
    }
    i
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
#[inline]
fn scan_printable_ascii_swar(bytes: &[u8]) -> usize {
    let mut i = 0;
    while i + 8 <= bytes.len() {
        let chunk = &bytes[i..i + 8];
        if chunk.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            i += 8;
        } else {
            break;
        }
    }
    i + scan_printable_ascii_scalar(&bytes[i..])
}
