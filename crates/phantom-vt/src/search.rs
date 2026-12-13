use memchr::memmem;
use regex_automata::meta::Regex;

use crate::cell::GraphemePool;
use crate::page::PageRing;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub abs_row: usize,
    pub start_col: u16,
    pub end_col: u16,
}

/// Searches hot and compressed LZ4 scrollback pages incrementally without inflating full history.
pub struct SearchEngine;

impl SearchEngine {
    pub fn search(
        ring: &PageRing,
        graphemes: &GraphemePool,
        query: &str,
        use_regex: bool,
        case_insensitive: bool,
        max_matches: usize,
    ) -> Result<Vec<SearchMatch>, String> {
        if query.is_empty() || max_matches == 0 {
            return Ok(Vec::new());
        }

        let mut matches = Vec::new();
        let mut line_buf = String::with_capacity(256);
        let mut col_offsets: Vec<(usize, u16, u16)> = Vec::with_capacity(256);

        if use_regex {
            let pattern = if case_insensitive {
                format!("(?i){query}")
            } else {
                query.to_owned()
            };
            let re = Regex::new(&pattern).map_err(|e| e.to_string())?;
            ring.visit_all_rows(|abs_row, meta, cells| {
                let len = (meta.len_hint as usize).min(cells.len());
                if len == 0 {
                    return true;
                }
                extract_row_text(&cells[..len], graphemes, &mut line_buf, &mut col_offsets);
                for m in re.find_iter(&line_buf) {
                    if m.is_empty() {
                        continue;
                    }
                    if let Some((sc, ec)) = byte_to_col_range(&col_offsets, m.start(), m.end()) {
                        matches.push(SearchMatch {
                            abs_row,
                            start_col: sc,
                            end_col: ec,
                        });
                        if matches.len() >= max_matches {
                            return false;
                        }
                    }
                }
                true
            });
        } else if !case_insensitive {
            let finder = memmem::Finder::new(query.as_bytes());
            ring.visit_all_rows(|abs_row, meta, cells| {
                let len = (meta.len_hint as usize).min(cells.len());
                if len == 0 {
                    return true;
                }
                extract_row_text(&cells[..len], graphemes, &mut line_buf, &mut col_offsets);
                let hay = line_buf.as_bytes();
                let mut offset = 0;
                while let Some(pos) = finder.find(&hay[offset..]) {
                    let start_b = offset + pos;
                    let end_b = start_b + query.len();
                    if let Some((sc, ec)) = byte_to_col_range(&col_offsets, start_b, end_b) {
                        matches.push(SearchMatch {
                            abs_row,
                            start_col: sc,
                            end_col: ec,
                        });
                        if matches.len() >= max_matches {
                            return false;
                        }
                    }
                    offset = end_b.max(start_b + 1);
                }
                true
            });
        } else {
            let needle_lower = query.to_lowercase();
            let finder = memmem::Finder::new(needle_lower.as_bytes());
            ring.visit_all_rows(|abs_row, meta, cells| {
                let len = (meta.len_hint as usize).min(cells.len());
                if len == 0 {
                    return true;
                }
                extract_row_text(&cells[..len], graphemes, &mut line_buf, &mut col_offsets);
                let lowered = line_buf.to_lowercase();
                let hay = lowered.as_bytes();
                let mut offset = 0;
                while let Some(pos) = finder.find(&hay[offset..]) {
                    let start_b = offset + pos;
                    let end_b = start_b + needle_lower.len();
                    if let Some((sc, ec)) = byte_to_col_range(&col_offsets, start_b, end_b) {
                        matches.push(SearchMatch {
                            abs_row,
                            start_col: sc,
                            end_col: ec,
                        });
                        if matches.len() >= max_matches {
                            return false;
                        }
                    }
                    offset = end_b.max(start_b + 1);
                }
                true
            });
        }

        Ok(matches)
    }
}

fn extract_row_text(
    cells: &[crate::cell::Cell],
    graphemes: &GraphemePool,
    out: &mut String,
    col_offsets: &mut Vec<(usize, u16, u16)>,
) {
    out.clear();
    col_offsets.clear();
    for (col_idx, cell) in cells.iter().enumerate() {
        if cell.is_wide_spacer() {
            continue;
        }
        let start_byte = out.len();
        if cell.is_grapheme() {
            if let Some(g) = graphemes.get(cell.raw_value()) {
                out.push_str(g);
            }
        } else if let Some(ch) = cell.as_char() {
            out.push(ch);
        }
        if out.len() > start_byte {
            let span = if cell.is_wide() { 2 } else { 1 };
            col_offsets.push((start_byte, col_idx as u16, (col_idx + span) as u16));
        }
    }
}

fn byte_to_col_range(
    offsets: &[(usize, u16, u16)],
    start_byte: usize,
    end_byte: usize,
) -> Option<(u16, u16)> {
    if offsets.is_empty() || end_byte <= start_byte {
        return None;
    }
    let s_idx = offsets.partition_point(|&(b, _, _)| b <= start_byte);
    let e_idx = offsets.partition_point(|&(b, _, _)| b <= end_byte.saturating_sub(1));
    let sc = if s_idx == 0 {
        offsets[0].1
    } else {
        offsets[s_idx - 1].1
    };
    let ec = if e_idx == 0 {
        offsets[0].2
    } else {
        offsets[e_idx - 1].2
    };
    Some((sc, ec))
}
