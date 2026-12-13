use phantom_vt::Terminal;
use phantom_vt::cell::{Cell, Color, StyleFlags, UnderlineStyle};
use phantom_vt::protocols::{KeyEventKind, KeyMods, KittyKeyboardFlags, TermKey, encode_key_event};

#[test]
fn cell_is_exactly_8_bytes() {
    assert_eq!(core::mem::size_of::<Cell>(), 8);
}

#[test]
fn simd_matches_scalar_across_mixed_streams() {
    let mut chunks: Vec<&[u8]> = vec![
        b"Hello, Phantom terminal!\r\n",
        b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()-_=+[]{}|;:',.<>?/`~",
        b"\x1b[38;2;255;120;40mTruecolor\x1b[0m \x1b[4:3mCurly\x1b[24m\r\n",
        "中文日本語한국어 🚀🔥🦀 combining: e\u{0301} end\r\n".as_bytes(),
        b"\x1b[?7lNoWrapLongLine0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ\x1b[?7h\r\n",
        b"Tab\tStop\x08\x08XX\r\n",
        b"\x1b[2;5HPositioned\x1b[K",
    ];
    // Include single-byte chunking edge case across UTF-8 & escapes
    let mut term_simd = Terminal::new(40, 12);
    let mut term_scalar = Terminal::new(40, 12);

    for chunk in &chunks {
        term_simd.feed(chunk);
        for &b in *chunk {
            term_scalar.feed_scalar(&[b]);
        }
    }

    // Also test large multi-wrap ASCII chunk
    let big = vec![b'A'; 4096];
    chunks.push(&big);
    term_simd.feed(&big);
    term_scalar.feed_scalar(&big);

    assert_eq!(term_simd.cols(), term_scalar.cols());
    assert_eq!(term_simd.rows(), term_scalar.rows());
    assert_eq!(term_simd.screen().cursor, term_scalar.screen().cursor);

    for r in 0..term_simd.rows() {
        let (m1, c1) = term_simd.visible_row(r).unwrap();
        let (m2, c2) = term_scalar.visible_row(r).unwrap();
        assert_eq!(m1.len_hint, m2.len_hint, "len_hint mismatch on row {r}");
        assert_eq!(m1.is_wrapped(), m2.is_wrapped(), "wrap mismatch on row {r}");
        assert_eq!(c1, c2, "cell mismatch on row {r}");
    }
}

#[test]
fn sgr_truecolor_and_underline_styles() {
    let mut term = Terminal::new(80, 24);
    term.feed(b"\x1b[1;3;38:2::12:34:56;48;5;200;4:3mStyled");
    let (_, row) = term.visible_row(0).unwrap();
    let style_id = row[0].style_id;
    let style = term.styles.get(style_id);
    assert!(style.flags.contains(StyleFlags::BOLD));
    assert!(style.flags.contains(StyleFlags::ITALIC));
    assert_eq!(style.fg, Color::Rgb(12, 34, 56));
    assert_eq!(style.bg, Color::Indexed(200));
    assert_eq!(style.underline, UnderlineStyle::Curly);
}

#[test]
fn alt_screen_preserves_primary() {
    let mut term = Terminal::new(40, 10);
    term.feed(b"Primary Line\r\n");
    term.feed(b"\x1b[?1049hAlt Screen");
    assert!(term.using_alt);
    let (_, alt_r0) = term.visible_row(0).unwrap();
    assert_eq!(alt_r0[0].as_char(), Some('A'));

    term.feed(b"\x1b[?1049l");
    assert!(!term.using_alt);
    let (_, pri_r0) = term.visible_row(0).unwrap();
    assert_eq!(pri_r0[0].as_char(), Some('P'));
}

#[test]
fn lz4_cold_scrollback_compression_and_regex_search() {
    let mut term = Terminal::with_scrollback(80, 24, 128, 100_000);
    for i in 0..10_000 {
        let line = if i == 4242 {
            format!("line {i:05} needle-token-999 build log output\r\n")
        } else {
            format!("line {i:05} ordinary stdout line with trailing spaces\r\n")
        };
        term.feed(line.as_bytes());
    }

    let stats = term.memory_stats();
    assert!(
        stats.cold_rows > 8000,
        "expected >8000 cold rows, got {}",
        stats.cold_rows
    );
    assert!(
        stats.compression_ratio > 3.0,
        "expected >=3x LZ4 ratio, got {:.2}",
        stats.compression_ratio
    );

    let matches = term.search("needle-token-\\d+", true, false, 16).unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].start_col, 11);

    // Also verify reading a cold scrollback row directly via LRU decompression cache.
    term.scroll_viewport(5000);
    let (_, row) = term.visible_row(0).unwrap();
    assert_eq!(row[0].as_char(), Some('l'));
}

#[test]
fn osc133_prompt_blocks_and_kitty_protocols() {
    let mut term = Terminal::new(80, 24);
    term.feed(
        b"\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07file1\r\nfile2\r\n\x1b]133;D;0\x07",
    );
    term.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07false\r\n\x1b]133;C\x07\x1b]133;D;1\x07");

    assert_eq!(term.prompts.blocks().len(), 2);
    assert_eq!(term.prompts.blocks()[0].exit_code, Some(0));
    assert_eq!(term.prompts.blocks()[1].exit_code, Some(1));
    assert_eq!(term.prompts.jump_prev_prompt(4), Some(3));
    assert_eq!(term.prompts.jump_prev_prompt(3), Some(0));

    // Kitty keyboard push/query/encode
    term.feed(b"\x1b[>1u\x1b[?u");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b[?1u".to_vec()));
    let encoded = encode_key_event(
        TermKey::Char('c'),
        KeyMods::CTRL,
        KeyEventKind::Press,
        KittyKeyboardFlags::DISAMBIGUATE,
        false,
    );
    assert_eq!(encoded, Some(b"\x1b[99;5u".to_vec()));

    // Kitty graphics APC framing
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1,i=7;AAAA\x1b\\");
    assert_eq!(
        term.graphics
            .images()
            .get(&7)
            .map(|img| img.data.as_slice()),
        Some(&[0, 0, 0][..])
    );
    assert_eq!(term.graphics.placements().len(), 1);
}

#[test]
fn snapshot_roundtrip_preserves_grid_and_cursor() {
    let mut src = Terminal::new(60, 20);
    src.feed(b"\x1b]2;Dev Shell\x07\x1b[32mhello\x1b[0m world\r\nline 2");
    let snap = src.export_snapshot();

    let mut dst = Terminal::new(20, 10);
    dst.apply_snapshot(&snap).unwrap();
    assert_eq!(dst.cols(), 60);
    assert_eq!(dst.rows(), 20);
    assert_eq!(dst.title, "Dev Shell");
    assert_eq!(dst.screen().cursor.col, src.screen().cursor.col);
    assert_eq!(dst.screen().cursor.row, src.screen().cursor.row);
    let ch0 = dst.visible_row(0).unwrap().1[0].as_char();
    let ch1 = dst.visible_row(1).unwrap().1[0].as_char();
    assert_eq!(ch0, Some('h'));
    assert_eq!(ch1, Some('l'));
}

#[test]
fn reflow_resize_preserves_wrapped_text() {
    let mut term = Terminal::new(10, 5);
    term.feed(b"1234567890ABCD");
    // Should wrap onto row 1 at width 10.
    let (_, r1) = term.visible_row(1).unwrap();
    assert_eq!(r1[0].as_char(), Some('A'));

    // Resize wider to 20 cols: line should unwrap cleanly back onto one row.
    term.resize(20, 5);
    let (_, wide_r0) = term.visible_row(0).unwrap();
    assert_eq!(wide_r0[10].as_char(), Some('A'));
    assert_eq!(wide_r0[13].as_char(), Some('D'));
}

#[test]
fn wide_chinese_overwrite_selection_and_search() {
    let mut term = Terminal::new(20, 4);
    term.feed("你好世界A".as_bytes());
    // Cursor should be at col 9 after 4 wide chars (8 cols) + 1 narrow 'A'.
    assert_eq!(term.screen().cursor.col, 9);

    let (_, row0) = term.visible_row(0).unwrap();
    assert_eq!(row0[0].as_char(), Some('你'));
    assert!(row0[0].is_wide());
    assert!(row0[1].is_wide_spacer());
    assert_eq!(row0[2].as_char(), Some('好'));
    assert!(row0[2].is_wide());
    assert!(row0[3].is_wide_spacer());

    // Selection starting on the right spacer half of '你' (col 1) should still copy '你好'.
    term.selection = Some(phantom_vt::Selection {
        start_abs_row: 0,
        start_col: 1,
        end_abs_row: 0,
        end_col: 3,
    });
    assert_eq!(term.selected_text().as_deref(), Some("你好"));

    // Scrollback/screen search should match Chinese text cleanly.
    let hits = term.search("你好世界", false, false, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].start_col, 0);
    assert_eq!(hits[0].end_col, 8);

    // Overwriting spacer column 1 with 'X' must blank the leading wide half cleanly.
    term.feed(b"\x1b[1;2HX");
    let (_, after_half_overwrite) = term.visible_row(0).unwrap();
    assert!(after_half_overwrite[0].is_empty_space());
    assert!(!after_half_overwrite[0].is_wide());
    assert_eq!(after_half_overwrite[1].as_char(), Some('X'));
    assert_eq!(after_half_overwrite[2].as_char(), Some('好'));

    // Erasing 1 column at '好' (col 2) must blank its trailing spacer at col 3 too.
    term.feed(b"\x1b[1;3H\x1b[1X");
    let (_, after_ech) = term.visible_row(0).unwrap();
    assert!(after_ech[2].is_empty_space());
    assert!(after_ech[3].is_empty_space());
    assert!(!after_ech[3].is_wide_spacer());
    assert_eq!(after_ech[4].as_char(), Some('世'));
}
