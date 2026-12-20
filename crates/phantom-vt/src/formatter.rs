use core::fmt::Write;

use crate::cell::{Cell, Color, Style, StyleFlags, UnderlineStyle};
use crate::page::RowMeta;
use crate::terminal::{Selection, Terminal, serialize_sgr};

/// Output encoding format for terminal screen and selection formatting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatKind {
    Plain,
    Vt,
    Html,
}

/// Formats the active viewport of `term` as plain text, VT/ANSI sequences, or semantic HTML.
pub fn format_screen(term: &Terminal, kind: FormatKind) -> String {
    let screen = term.screen();
    let base = screen
        .viewport_base_abs_row()
        .saturating_sub(term.viewport_scroll);
    let rows = screen.rows as usize;
    let cols = screen.cols as usize;
    if rows == 0 || cols == 0 {
        return String::new();
    }

    let mut row_slices = Vec::with_capacity(rows);
    collect_rows(term, base, base + rows - 1, |abs_row, meta, cells| {
        row_slices.push((abs_row, meta, cells.to_vec()));
    });

    // Trim trailing completely blank rows so formatted dumps stay compact.
    while row_slices.len() > 1 {
        let Some((_, _, cells)) = row_slices.last() else {
            break;
        };
        if cells.iter().all(is_default_blank) {
            row_slices.pop();
        } else {
            break;
        }
    }

    let mut out = String::new();
    let newline = match kind {
        FormatKind::Vt => "\r\n",
        FormatKind::Plain | FormatKind::Html => "\n",
    };

    let mut active_style = Style::default();
    let mut active_link: u16 = 0;

    for (idx, (_, _meta, cells)) in row_slices.iter().enumerate() {
        let end = trim_trailing_default_blanks(cells);
        emit_row_slice(
            term,
            &cells[..end],
            kind,
            &mut active_style,
            &mut active_link,
            &mut out,
        );
        close_open_attrs(kind, &mut active_style, &mut active_link, &mut out);
        if idx + 1 < row_slices.len() {
            out.push_str(newline);
        }
    }
    out
}

/// Formats the given `Selection` on the active screen of `term`.
pub fn format_selection(term: &Terminal, sel: Selection, kind: FormatKind) -> String {
    let ((r0, c0), (r1, c1)) = sel.normalized();
    let mut row_slices = Vec::new();
    collect_rows(term, r0, r1, |abs_row, meta, cells| {
        row_slices.push((abs_row, meta, cells.to_vec()));
    });

    let mut out = String::new();
    let newline = match kind {
        FormatKind::Vt => "\r\n",
        FormatKind::Plain | FormatKind::Html => "\n",
    };

    let mut active_style = Style::default();
    let mut active_link: u16 = 0;

    for (idx, (abs_row, meta, cells)) in row_slices.iter().enumerate() {
        let mut start_col = if *abs_row == r0 { c0 as usize } else { 0 };
        if start_col < cells.len() && cells[start_col].is_wide_spacer() && start_col > 0 {
            start_col -= 1;
        }
        let end_col = if *abs_row == r1 {
            (c1 as usize + 1).min(cells.len())
        } else {
            let trimmed = trim_trailing_default_blanks(cells);
            trimmed.max((meta.len_hint as usize).min(cells.len()))
        };
        if start_col < end_col {
            emit_row_slice(
                term,
                &cells[start_col..end_col],
                kind,
                &mut active_style,
                &mut active_link,
                &mut out,
            );
        }
        close_open_attrs(kind, &mut active_style, &mut active_link, &mut out);
        if idx + 1 < row_slices.len() {
            out.push_str(newline);
        }
    }
    out
}

fn collect_rows<F>(term: &Terminal, start_abs: usize, end_abs: usize, mut f: F)
where
    F: FnMut(usize, RowMeta, &[Cell]),
{
    let ring = &term.screen().ring;
    let mut all_hot = true;
    for r in start_abs..=end_abs {
        if ring.hot_row_cells(r).is_none() {
            all_hot = false;
            break;
        }
    }
    if all_hot {
        for r in start_abs..=end_abs {
            if let (Some(meta), Some(cells)) = (ring.hot_row_meta(r), ring.hot_row_cells(r)) {
                f(r, *meta, cells);
            }
        }
        return;
    }
    ring.visit_all_rows(|abs_row, meta, cells| {
        if abs_row > end_abs {
            return false;
        }
        if abs_row >= start_abs {
            f(abs_row, meta, cells);
        }
        true
    });
}

#[inline]
fn is_default_blank(cell: &Cell) -> bool {
    cell.is_empty_space() && cell.style_id == 0 && cell.hyperlink_id().is_none()
}

fn trim_trailing_default_blanks(cells: &[Cell]) -> usize {
    let mut end = cells.len();
    while end > 0 && is_default_blank(&cells[end - 1]) {
        end -= 1;
    }
    end
}

fn emit_row_slice(
    term: &Terminal,
    cells: &[Cell],
    kind: FormatKind,
    active_style: &mut Style,
    active_link: &mut u16,
    out: &mut String,
) {
    for cell in cells {
        if cell.is_wide_spacer() {
            continue;
        }
        let next_link = cell.hyperlink_id().unwrap_or(0);
        let next_style = term.styles.get(cell.style_id);

        if kind != FormatKind::Plain && (next_link != *active_link || next_style != *active_style) {
            if next_link != *active_link {
                if *active_style != Style::default() {
                    emit_style_close(kind, out);
                    *active_style = Style::default();
                }
                if *active_link != 0 {
                    emit_hyperlink_close(kind, out);
                }
                if next_link != 0
                    && let Some(entry) = term.hyperlinks.get(next_link)
                {
                    emit_hyperlink_open(kind, &entry.id_attr, &entry.uri, out);
                }
                *active_link = next_link;
            }
            if next_style != *active_style {
                if *active_style != Style::default() {
                    emit_style_close(kind, out);
                }
                if next_style != Style::default() {
                    emit_style_open(kind, next_style, out);
                }
                *active_style = next_style;
            }
        }

        if cell.is_grapheme() {
            if let Some(g) = term.graphemes.get(cell.raw_value()) {
                push_text(kind, g, out);
            }
        } else if let Some(ch) = cell.as_char() {
            push_char(kind, ch, out);
        }
    }
}

fn close_open_attrs(
    kind: FormatKind,
    active_style: &mut Style,
    active_link: &mut u16,
    out: &mut String,
) {
    if kind == FormatKind::Plain {
        return;
    }
    if *active_style != Style::default() {
        emit_style_close(kind, out);
        *active_style = Style::default();
    }
    if *active_link != 0 {
        emit_hyperlink_close(kind, out);
        *active_link = 0;
    }
}

fn emit_style_open(kind: FormatKind, style: Style, out: &mut String) {
    match kind {
        FormatKind::Plain => {}
        FormatKind::Vt => {
            let sgr = serialize_sgr(style);
            let _ = write!(out, "\x1b[{sgr}m");
        }
        FormatKind::Html => {
            out.push_str("<span style=\"");
            write_html_style(style, out);
            out.push_str("\">");
        }
    }
}

fn emit_style_close(kind: FormatKind, out: &mut String) {
    match kind {
        FormatKind::Plain => {}
        FormatKind::Vt => out.push_str("\x1b[0m"),
        FormatKind::Html => out.push_str("</span>"),
    }
}

fn emit_hyperlink_open(kind: FormatKind, id_attr: &str, uri: &str, out: &mut String) {
    match kind {
        FormatKind::Plain => {}
        FormatKind::Vt => {
            if id_attr.is_empty() {
                let _ = write!(out, "\x1b]8;;{uri}\x1b\\");
            } else {
                let _ = write!(out, "\x1b]8;id={id_attr};{uri}\x1b\\");
            }
        }
        FormatKind::Html => {
            out.push_str("<a href=\"");
            push_text(FormatKind::Html, uri, out);
            out.push_str("\">");
        }
    }
}

fn emit_hyperlink_close(kind: FormatKind, out: &mut String) {
    match kind {
        FormatKind::Plain => {}
        FormatKind::Vt => out.push_str("\x1b]8;;\x1b\\"),
        FormatKind::Html => out.push_str("</a>"),
    }
}

fn write_html_style(style: Style, out: &mut String) {
    let (fg, bg) = if style.flags.contains(StyleFlags::INVERSE) {
        (style.bg, style.fg)
    } else {
        (style.fg, style.bg)
    };
    if fg != Color::Default {
        out.push_str("color: ");
        write_css_color(fg, out);
        out.push(';');
    }
    if bg != Color::Default {
        out.push_str("background-color: ");
        write_css_color(bg, out);
        out.push(';');
    }
    if style.flags.contains(StyleFlags::BOLD) {
        out.push_str("font-weight: bold;");
    }
    if style.flags.contains(StyleFlags::DIM) {
        out.push_str("opacity: 0.5;");
    }
    if style.flags.contains(StyleFlags::ITALIC) {
        out.push_str("font-style: italic;");
    }
    if style.flags.contains(StyleFlags::HIDDEN) {
        out.push_str("visibility: hidden;");
    }

    let mut decorations = Vec::with_capacity(3);
    if style.underline != UnderlineStyle::None {
        decorations.push("underline");
    }
    if style.flags.contains(StyleFlags::STRIKETHROUGH) {
        decorations.push("line-through");
    }
    if style.flags.contains(StyleFlags::OVERLINE) {
        decorations.push("overline");
    }
    if !decorations.is_empty() {
        out.push_str("text-decoration: ");
        out.push_str(&decorations.join(" "));
        out.push(';');
    }
    match style.underline {
        UnderlineStyle::None | UnderlineStyle::Single => {}
        UnderlineStyle::Double => out.push_str("text-decoration-style: double;"),
        UnderlineStyle::Curly => out.push_str("text-decoration-style: wavy;"),
        UnderlineStyle::Dotted => out.push_str("text-decoration-style: dotted;"),
        UnderlineStyle::Dashed => out.push_str("text-decoration-style: dashed;"),
    }
    if style.underline_color != Color::Default {
        out.push_str("text-decoration-color: ");
        write_css_color(style.underline_color, out);
        out.push(';');
    }
}

fn write_css_color(color: Color, out: &mut String) {
    match color {
        Color::Default => {}
        Color::Indexed(n) => {
            let _ = write!(out, "var(--vt-palette-{n})");
        }
        Color::Rgb(r, g, b) => {
            let _ = write!(out, "#{r:02x}{g:02x}{b:02x}");
        }
    }
}

fn push_text(kind: FormatKind, text: &str, out: &mut String) {
    if kind == FormatKind::Html {
        for ch in text.chars() {
            push_char(kind, ch, out);
        }
    } else {
        out.push_str(text);
    }
}

fn push_char(kind: FormatKind, ch: char, out: &mut String) {
    if kind == FormatKind::Html {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    } else {
        out.push(ch);
    }
}
