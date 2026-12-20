/// Events emitted by the tmux control mode (`DCS 1000p`) stream parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TmuxEvent {
    Enter,
    Begin {
        timestamp: u64,
        command_id: u64,
        flags: u64,
    },
    End {
        output: String,
    },
    Error {
        output: String,
    },
    Output {
        pane_id: u32,
        data: Vec<u8>,
    },
    WindowAdd {
        window_id: u32,
    },
    WindowClose {
        window_id: u32,
    },
    WindowRenamed {
        window_id: u32,
        name: String,
    },
    LayoutChange {
        window_id: u32,
        layout: String,
        visible_layout: String,
        raw_flags: String,
    },
    SessionChanged {
        session_id: u32,
        name: String,
    },
    Exit {
        reason: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TmuxState {
    Idle,
    Notification,
    Block,
    Broken,
}

const DEFAULT_MAX_BYTES: usize = 1024 * 1024;

/// Streaming line parser for tmux control mode (`\x1bP1000p ... \x1b\\`),
/// modeled after Ghostty v1.4.0's `src/terminal/tmux/control.zig`.
#[derive(Clone, Debug)]
pub struct TmuxParser {
    state: TmuxState,
    buffer: Vec<u8>,
    max_bytes: usize,
}

impl Default for TmuxParser {
    fn default() -> Self {
        Self::new()
    }
}

impl TmuxParser {
    pub fn new() -> Self {
        Self {
            state: TmuxState::Idle,
            buffer: Vec::with_capacity(256),
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }

    pub fn reset(&mut self) {
        self.state = TmuxState::Idle;
        self.buffer.clear();
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TmuxEvent> {
        let mut events = Vec::new();
        for &b in bytes {
            if let Some(ev) = self.put(b) {
                events.push(ev);
            }
        }
        events
    }

    pub fn put(&mut self, byte: u8) -> Option<TmuxEvent> {
        match self.state {
            TmuxState::Broken => return None,
            TmuxState::Idle => {
                if byte == b'\r' || byte == b'\n' {
                    return None;
                }
                if byte != b'%' {
                    self.state = TmuxState::Broken;
                    self.buffer.clear();
                    return Some(TmuxEvent::Exit { reason: None });
                }
                self.buffer.clear();
                self.state = TmuxState::Notification;
            }
            TmuxState::Notification => {
                if byte == b'\n' {
                    return self.parse_notification();
                }
            }
            TmuxState::Block => {
                if byte == b'\n' {
                    let line_start = self
                        .buffer
                        .iter()
                        .rposition(|&b| b == b'\n')
                        .map_or(0, |i| i + 1);
                    let line = &self.buffer[line_start..];
                    if let Some(is_end) = parse_block_terminator(line) {
                        let output_bytes = trim_trailing_crlf(&self.buffer[..line_start]);
                        let output = String::from_utf8_lossy(output_bytes).into_owned();
                        self.buffer.clear();
                        self.state = TmuxState::Idle;
                        return Some(if is_end {
                            TmuxEvent::End { output }
                        } else {
                            TmuxEvent::Error { output }
                        });
                    }
                }
            }
        }

        if self.buffer.len() >= self.max_bytes {
            self.state = TmuxState::Broken;
            self.buffer.clear();
            return Some(TmuxEvent::Exit {
                reason: Some("buffer limit exceeded".to_owned()),
            });
        }
        self.buffer.push(byte);
        None
    }

    fn parse_notification(&mut self) -> Option<TmuxEvent> {
        let raw = trim_trailing_cr(&self.buffer);
        let line = core::str::from_utf8(raw).ok().unwrap_or("");
        let (cmd, rest) = match line.split_once(' ') {
            Some((c, r)) => (c, r),
            None => (line, ""),
        };

        let event = match cmd {
            "%begin" => {
                let mut fields = rest.split_ascii_whitespace();
                let timestamp = fields.next().and_then(|s| s.parse::<u64>().ok())?;
                let command_id = fields.next().and_then(|s| s.parse::<u64>().ok())?;
                let flags = fields.next().and_then(|s| s.parse::<u64>().ok())?;
                if fields.next().is_some() {
                    self.buffer.clear();
                    self.state = TmuxState::Idle;
                    return None;
                }
                self.buffer.clear();
                self.state = TmuxState::Block;
                return Some(TmuxEvent::Begin {
                    timestamp,
                    command_id,
                    flags,
                });
            }
            "%output" => {
                let (pane_tok, data_str) = rest.split_once(' ')?;
                let pane_id = pane_tok.strip_prefix('%')?.parse::<u32>().ok()?;
                Some(TmuxEvent::Output {
                    pane_id,
                    data: unescape_tmux_octal(data_str.as_bytes()),
                })
            }
            "%window-add" => {
                let window_id = rest.strip_prefix('@')?.parse::<u32>().ok()?;
                Some(TmuxEvent::WindowAdd { window_id })
            }
            "%window-close" => {
                let window_id = rest.strip_prefix('@')?.parse::<u32>().ok()?;
                Some(TmuxEvent::WindowClose { window_id })
            }
            "%window-renamed" => {
                let (win_tok, name) = rest.split_once(' ')?;
                let window_id = win_tok.strip_prefix('@')?.parse::<u32>().ok()?;
                Some(TmuxEvent::WindowRenamed {
                    window_id,
                    name: name.to_owned(),
                })
            }
            "%layout-change" => {
                let mut parts = rest.splitn(4, ' ');
                let win_tok = parts.next()?;
                let layout = parts.next()?;
                let visible_layout = parts.next()?;
                let raw_flags = parts.next().unwrap_or("");
                let window_id = win_tok.strip_prefix('@')?.parse::<u32>().ok()?;
                Some(TmuxEvent::LayoutChange {
                    window_id,
                    layout: layout.to_owned(),
                    visible_layout: visible_layout.to_owned(),
                    raw_flags: raw_flags.to_owned(),
                })
            }
            "%session-changed" => {
                let (sess_tok, name) = rest.split_once(' ')?;
                let session_id = sess_tok.strip_prefix('$')?.parse::<u32>().ok()?;
                Some(TmuxEvent::SessionChanged {
                    session_id,
                    name: name.to_owned(),
                })
            }
            "%exit" => {
                let reason = (!rest.is_empty()).then(|| rest.to_owned());
                Some(TmuxEvent::Exit { reason })
            }
            _ => None,
        };

        self.buffer.clear();
        self.state = TmuxState::Idle;
        event
    }
}

/// Validates tmux `%end <time> <cmd_id> <flags>` / `%error <time> <cmd_id> <flags>` guard lines.
/// Returns `Some(true)` for `%end`, `Some(false)` for `%error`, or `None` for payload lines.
fn parse_block_terminator(raw: &[u8]) -> Option<bool> {
    let line = core::str::from_utf8(trim_trailing_cr(raw)).ok()?;
    let mut fields = line.split_ascii_whitespace();
    let is_end = match fields.next()? {
        "%end" => true,
        "%error" => false,
        _ => return None,
    };
    fields.next()?.parse::<u64>().ok()?;
    fields.next()?.parse::<u64>().ok()?;
    fields.next()?.parse::<u64>().ok()?;
    if fields.next().is_some() {
        return None;
    }
    Some(is_end)
}

/// Unescapes tmux `%output` octal sequences (`\ooo` where each `o` is `'0'..='7'`).
pub fn unescape_tmux_octal(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'\\'
            && i + 3 < input.len()
            && is_octal(input[i + 1])
            && is_octal(input[i + 2])
            && is_octal(input[i + 3])
        {
            let val = ((input[i + 1] - b'0') as u16) * 64
                + ((input[i + 2] - b'0') as u16) * 8
                + ((input[i + 3] - b'0') as u16);
            out.push((val & 0xFF) as u8);
            i += 4;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    out
}

#[inline]
fn is_octal(b: u8) -> bool {
    (b'0'..=b'7').contains(&b)
}

#[inline]
fn trim_trailing_cr(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(b"\r").unwrap_or(bytes)
}

#[inline]
fn trim_trailing_crlf(mut bytes: &[u8]) -> &[u8] {
    while let Some(&last) = bytes.last() {
        if last == b'\r' || last == b'\n' {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}
