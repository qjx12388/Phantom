use phantom_vt::cell::{Cell, Color, StyleFlags, UnderlineStyle};
use phantom_vt::protocols::{
    KeyEventKind, KeyMods, KittyKeyboardFlags, MouseButtonKind, TermKey, encode_key_event,
    encode_key_event_full, encode_mouse_event,
};
use phantom_vt::{GraphemeWidthMethod, MouseTrackingMode, ProgressReport, Terminal};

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

#[test]
fn grapheme_clustering_respects_mode_2027_and_width_method() {
    let mut term = Terminal::new(30, 6);
    // Combining acute accent
    term.feed("e\u{0301}".as_bytes());
    assert_eq!(term.screen().cursor.col, 1);
    let c0 = term.visible_row(0).unwrap().1[0];
    assert!(c0.is_grapheme());
    assert_eq!(term.graphemes.get(c0.raw_value()), Some("e\u{0301}"));

    // Variation selector U+FE0F widens heart in Unicode width mode
    term.feed("\r\n\u{2764}\u{FE0F}".as_bytes());
    let r1 = term.visible_row_hot(1).unwrap().1;
    assert!(r1[0].is_grapheme());
    assert!(r1[0].is_wide());
    assert!(r1[1].is_wide_spacer());
    assert_eq!(term.graphemes.get(r1[0].raw_value()), Some("\u{2764}\u{FE0F}"));
    assert_eq!(term.screen().cursor.col, 2);

    // U+FE0E keeps text presentation narrow
    term.feed("\u{2764}\u{FE0E}".as_bytes());
    let r1 = term.visible_row_hot(1).unwrap().1;
    assert!(r1[2].is_grapheme());
    assert!(!r1[2].is_wide());
    assert_eq!(term.graphemes.get(r1[2].raw_value()), Some("\u{2764}\u{FE0E}"));

    // ZWJ emoji sequence clusters into one cell
    term.feed("\r\n👨\u{200D}👩\u{200D}👧".as_bytes());
    let r2 = term.visible_row_hot(2).unwrap().1;
    assert!(r2[0].is_grapheme());
    assert_eq!(
        term.graphemes.get(r2[0].raw_value()),
        Some("👨\u{200D}👩\u{200D}👧")
    );
    assert!(r2[0].is_wide());

    // Two flag pairs stay two distinct grapheme cells
    term.feed("\r\n🇺🇸🇯🇵".as_bytes());
    let r3 = term.visible_row_hot(3).unwrap().1;
    assert_eq!(term.graphemes.get(r3[0].raw_value()), Some("🇺🇸"));
    assert!(r3[0].is_wide());
    assert_eq!(term.graphemes.get(r3[2].raw_value()), Some("🇯🇵"));
    assert!(r3[2].is_wide());

    // Skin-tone modifier attaches onto base emoji
    term.feed("\r\n👍🏽".as_bytes());
    let r4 = term.visible_row_hot(4).unwrap().1;
    assert_eq!(term.graphemes.get(r4[0].raw_value()), Some("👍🏽"));

    // Legacy width method does not promote heart+VS16 to wide
    term.grapheme_width_method = GraphemeWidthMethod::Legacy;
    term.feed("\r\n\u{2764}\u{FE0F}".as_bytes());
    let r5 = term.visible_row(5).unwrap().1;
    assert!(r5[0].is_grapheme());
    assert!(!r5[0].is_wide());

    // Disabling DEC mode 2027 stops ZWJ/RI/skin-tone clustering
    term.feed(b"\x1b[?2027l");
    assert!(!term.modes.grapheme_clustering);
    term.feed(b"\x1b[?2027$p");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b[?2027;2$y".to_vec()));
    term.feed("\x1b[6;5H👍🏽".as_bytes());
    let r5 = term.visible_row(5).unwrap().1;
    assert_eq!(r5[4].as_char(), Some('👍'));
    assert_eq!(r5[6].as_char(), Some('\u{1F3FD}'));
}

#[test]
fn mouse_event_encoding_covers_all_modes_and_sgr() {
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::Left,
            0,
            0,
            true,
            false,
            KeyMods::empty(),
            MouseTrackingMode::None,
            true
        ),
        None
    );
    // X10 legacy press and release
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::Left,
            0,
            0,
            true,
            false,
            KeyMods::empty(),
            MouseTrackingMode::X10,
            false
        ),
        Some(vec![0x1B, b'[', b'M', 32, 33, 33])
    );
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::Left,
            0,
            0,
            false,
            false,
            KeyMods::SHIFT,
            MouseTrackingMode::X10,
            false
        ),
        Some(vec![0x1B, b'[', b'M', 32 + 3 + 4, 33, 33])
    );
    // X10 suppresses motion
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::Left,
            5,
            5,
            true,
            true,
            KeyMods::empty(),
            MouseTrackingMode::X10,
            true
        ),
        None
    );
    // ButtonEvent allows drag motion but suppresses free motion
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::Left,
            5,
            3,
            true,
            true,
            KeyMods::empty(),
            MouseTrackingMode::ButtonEvent,
            true
        ),
        Some(b"\x1b[<32;6;4M".to_vec())
    );
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::None,
            5,
            3,
            false,
            true,
            KeyMods::empty(),
            MouseTrackingMode::ButtonEvent,
            true
        ),
        None
    );
    // AnyEvent reports free motion
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::None,
            5,
            3,
            false,
            true,
            KeyMods::empty(),
            MouseTrackingMode::AnyEvent,
            true
        ),
        Some(b"\x1b[<35;6;4M".to_vec())
    );
    // SGR release retains button code with lowercase 'm'
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::Right,
            9,
            19,
            false,
            false,
            KeyMods::CTRL,
            MouseTrackingMode::X10,
            true
        ),
        Some(b"\x1b[<18;10;20m".to_vec())
    );
    // Wheel with Alt + Shift
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::WheelUp,
            1,
            2,
            true,
            false,
            KeyMods::SHIFT | KeyMods::ALT,
            MouseTrackingMode::X10,
            true
        ),
        Some(b"\x1b[<76;2;3M".to_vec())
    );
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::WheelRight,
            1,
            2,
            true,
            false,
            KeyMods::empty(),
            MouseTrackingMode::X10,
            true
        ),
        Some(b"\x1b[<67;2;3M".to_vec())
    );
    assert_eq!(
        encode_mouse_event(
            MouseButtonKind::WheelDown,
            1,
            2,
            false,
            false,
            KeyMods::empty(),
            MouseTrackingMode::AnyEvent,
            true
        ),
        None
    );
}

#[test]
fn dynamic_osc_colors_query_set_and_reset() {
    let mut term = Terminal::new(80, 24);
    let mut pal = [(0u8, 0u8, 0u8); 16];
    pal[1] = (0xAA, 0x11, 0x22);
    term.set_default_colors((0xDE, 0xAD, 0xBE), (0x10, 0x20, 0x30), (0xFF, 0xCC, 0x00), pal, true);

    // 16-bit query replies matching terminator (ST vs BEL)
    term.feed(b"\x1b]4;1;?\x1b\\\x1b]10;?;?;?\x07");
    assert_eq!(
        term.pending_replies,
        vec![
            b"\x1b]4;1;rgb:aaaa/1111/2222\x1b\\".to_vec(),
            b"\x1b]10;rgb:dede/adad/bebe\x07".to_vec(),
            b"\x1b]11;rgb:1010/2020/3030\x07".to_vec(),
            b"\x1b]12;rgb:ffff/cccc/0000\x07".to_vec(),
        ]
    );
    term.pending_replies.clear();

    // Set via rgb:RR/GG/BB, #RRGGBB, rgb:RRRR/GGGG/BBBB
    term.feed(b"\x1b]4;2;rgb:12/34/56\x07\x1b]10;#abcdef\x07\x1b]11;rgb:1122/3344/5566\x07\x1b]12;#f0f\x07");
    assert_eq!(term.palette_override(2), Some((0x12, 0x34, 0x56)));
    assert_eq!(term.effective_fg_override(), Some((0xAB, 0xCD, 0xEF)));
    assert_eq!(term.effective_bg_override(), Some((0x11, 0x33, 0x55)));
    assert_eq!(term.effective_cursor_override(), Some((0xFF, 0x00, 0xFF)));

    // 8-bit report format
    term.set_default_colors((0, 0, 0), (0, 0, 0), (0, 0, 0), pal, false);
    term.feed(b"\x1b]10;?\x1b\\");
    assert_eq!(
        term.pending_replies.pop(),
        Some(b"\x1b]10;rgb:ab/cd/ef\x1b\\".to_vec())
    );

    // Resets (bare OSC 104/110/111/112)
    term.feed(b"\x1b]104;2\x07\x1b]110\x07\x1b]111\x1b\\\x1b]112\x07");
    assert_eq!(term.palette_override(2), None);
    assert_eq!(term.effective_fg_override(), None);
    assert_eq!(term.effective_bg_override(), None);
    assert_eq!(term.effective_cursor_override(), None);
}

#[test]
fn osc_9_22_52_777_and_icon_title() {
    let mut term = Terminal::new(80, 24);
    term.feed(b"\x1b]2;Main Title\x07\x1b]1;Icon Name\x07");
    assert_eq!(term.title, "Main Title");
    assert_eq!(term.icon_title, "Icon Name");
    term.feed(b"\x1b]0;Unified\x07");
    assert_eq!(term.title, "Unified");
    assert_eq!(term.icon_title, "Unified");

    // OSC 9;4 progress reports
    term.feed(b"\x1b]9;4;1;42\x07");
    assert_eq!(term.progress, Some(ProgressReport::Normal(42)));
    term.feed(b"\x1b]9;4;2;150\x07");
    assert_eq!(term.progress, Some(ProgressReport::Error(100)));
    term.feed(b"\x1b]9;4;3\x07");
    assert_eq!(term.progress, Some(ProgressReport::Indeterminate));
    term.feed(b"\x1b]9;4;4;25\x07");
    assert_eq!(term.progress, Some(ProgressReport::Paused(25)));
    term.feed(b"\x1b]9;4;0\x07");
    assert_eq!(term.progress, Some(ProgressReport::Hidden));

    // OSC 9 notification + OSC 777 notification
    term.feed(b"\x1b]9;Build complete\x07\x1b]777;notify;Alert;line1;line2\x07");
    assert_eq!(
        term.pending_notifications,
        vec![
            (String::new(), "Build complete".to_owned()),
            ("Alert".to_owned(), "line1;line2".to_owned()),
        ]
    );

    // OSC 52 write and read query
    term.feed(b"\x1b]52;c;aGk=\x07\x1b]52;p;?\x07");
    assert_eq!(term.pending_clipboard, Some((b'c', b"aGk=".to_vec())));
    assert_eq!(term.pending_clipboard_read, Some(b'p'));

    // OSC 22 pointer shape
    term.feed(b"\x1b]22;pointer\x07");
    assert_eq!(term.pointer_shape.as_deref(), Some("pointer"));
    term.feed(b"\x1b]22;\x07");
    assert_eq!(term.pointer_shape, None);
}

#[test]
fn dcs_xtversion_decrqm_dsr_winops_enq_decstr_decaln_rep_tabs_and_margins() {
    let mut term = Terminal::new(20, 6);
    term.pixel_size = (800, 480);
    term.cell_pixel_size = (10, 20);
    term.enquiry_response = "PHANTOM-ENQ".into();

    // XTVERSION
    term.feed(b"\x1b[>0q");
    assert_eq!(
        term.pending_replies.pop(),
        Some(
            concat!("\x1bP>|phantom ", env!("CARGO_PKG_VERSION"), "\x1b\\")
                .as_bytes()
                .to_vec(),
        )
    );

    // XTGETTCAP (RGB=524742, Tc=5463, TN=544e, unknown=5a5a)
    term.feed(b"\x1bP+q524742;5463;544e;5a5a\x1b\\");
    assert_eq!(
        term.pending_replies,
        vec![
            b"\x1bP1+r524742=382f382f38\x1b\\".to_vec(),
            b"\x1bP1+r5463\x1b\\".to_vec(),
            b"\x1bP1+r544e=7068616e746f6d\x1b\\".to_vec(),
            b"\x1bP0+r5a5a\x1b\\".to_vec(),
        ]
    );
    term.pending_replies.clear();

    // DECRQSS
    term.feed(b"\x1b[1;38;2;10;20;30m\x1b[5 q\x1b[2;5r");
    term.feed(b"\x1bP$qm\x1b\\\x1bP$qr\x1b\\\x1bP$q q\x1b\\\x1bP$qz\x1b\\");
    assert_eq!(
        term.pending_replies,
        vec![
            b"\x1bP1$r0;1;38;2;10;20;30m\x1b\\".to_vec(),
            b"\x1bP1$r2;5r\x1b\\".to_vec(),
            b"\x1bP1$r5 q\x1b\\".to_vec(),
            b"\x1bP0$r\x1b\\".to_vec(),
        ]
    );
    term.pending_replies.clear();

    // DECRQM for DEC and ANSI modes
    term.feed(b"\x1b[?2026h\x1b[?2026$p\x1b[?2027$p\x1b[?9999$p\x1b[4h\x1b[4$p");
    assert_eq!(
        term.pending_replies,
        vec![
            b"\x1b[?2026;1$y".to_vec(),
            b"\x1b[?2027;1$y".to_vec(),
            b"\x1b[?9999;0$y".to_vec(),
            b"\x1b[4;1$y".to_vec(),
        ]
    );
    term.pending_replies.clear();

    // CSI ? 996 n color scheme DSR
    term.color_scheme_dark = true;
    term.feed(b"\x1b[?996n");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b[?997;1n".to_vec()));
    term.color_scheme_dark = false;
    term.feed(b"\x1b[?996n");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b[?997;2n".to_vec()));

    // XTWINOPS 14/16/18/21
    term.feed(b"\x1b]2;Secret\x07\x1b[14t\x1b[16t\x1b[18t\x1b[21t");
    assert_eq!(
        term.pending_replies,
        vec![
            b"\x1b[4;480;800t".to_vec(),
            b"\x1b[6;20;10t".to_vec(),
            b"\x1b[8;6;20t".to_vec(),
        ]
    );
    term.pending_replies.clear();
    term.title_report_allowed = true;
    term.feed(b"\x1b[21t");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b]lSecret\x1b\\".to_vec()));

    // ENQ
    term.feed(b"\x05");
    assert_eq!(term.pending_replies.pop(), Some(b"PHANTOM-ENQ".to_vec()));

    // DECALN fills active screen with 'E'
    term.feed(b"\x1b#8");
    for r in 0..term.rows() {
        let (_, row) = term.visible_row(r).unwrap();
        assert!(row.iter().all(|c| c.as_char() == Some('E')));
    }

    // DECSTR resets modes & style without clearing cells
    term.feed(b"\x1b[?6h\x1b[?25l\x1b[1m\x1b[!p");
    assert!(!term.modes.origin_mode);
    assert!(term.screen().cursor.visible);
    assert_eq!(term.active_style(), phantom_vt::Style::default());
    assert_eq!(term.visible_row(0).unwrap().1[0].as_char(), Some('E'));

    // REP
    term.feed(b"\x1b[1;1HZ\x1b[4b");
    let (_, r0) = term.visible_row(0).unwrap();
    assert_eq!(
        (0..5).map(|i| r0[i].as_char().unwrap()).collect::<String>(),
        "ZZZZZ"
    );

    // CHT / CBT
    term.feed(b"\x1b[1;1H\x1b[2I");
    assert_eq!(term.screen().cursor.col, 16);
    term.feed(b"\x1b[1Z");
    assert_eq!(term.screen().cursor.col, 8);

    // DECLRMM + DECSLRM
    term.feed(b"\x1b[1;1H0123456789\x1b[?69h\x1b[3;6s\x1b[?6h\x1b[1;1HABCDEFGH");
    let (_, r0) = term.visible_row(0).unwrap();
    assert_eq!(r0[0].as_char(), Some('0'));
    assert_eq!(r0[1].as_char(), Some('1'));
    assert_eq!(r0[2].as_char(), Some('A'));
    assert_eq!(r0[5].as_char(), Some('D'));
    assert_eq!(r0[6].as_char(), Some('6'));
    let (_, r1) = term.visible_row(1).unwrap();
    assert_eq!(r1[2].as_char(), Some('E'));
    assert_eq!(r1[5].as_char(), Some('H'));
}

#[test]
fn kitty_keyboard_full_and_kitty_graphics_extended() {
    // REPORT_ALTERNATES: shifted key
    let alt_flags = KittyKeyboardFlags::DISAMBIGUATE | KittyKeyboardFlags::REPORT_ALTERNATES;
    assert_eq!(
        encode_key_event_full(
            TermKey::Char('a'),
            KeyMods::SHIFT,
            KeyEventKind::Press,
            alt_flags,
            false,
            Some('A'),
            Some('a'),
            None
        ),
        Some(b"\x1b[97:65;2u".to_vec())
    );
    // REPORT_ALTERNATES: base layout key without shifted key emits `::`
    assert_eq!(
        encode_key_event_full(
            TermKey::Char('я'),
            KeyMods::CTRL,
            KeyEventKind::Press,
            alt_flags,
            false,
            None,
            Some('z'),
            None
        ),
        Some(b"\x1b[1103::122;5u".to_vec())
    );
    // REPORT_TEXT on press & repeat, omitted on release
    let text_flags = KittyKeyboardFlags::REPORT_ALL_KEYS
        | KittyKeyboardFlags::REPORT_EVENTS
        | KittyKeyboardFlags::REPORT_TEXT;
    assert_eq!(
        encode_key_event_full(
            TermKey::Char('a'),
            KeyMods::SHIFT,
            KeyEventKind::Press,
            text_flags,
            false,
            None,
            None,
            Some("A")
        ),
        Some(b"\x1b[97;2;65u".to_vec())
    );
    assert_eq!(
        encode_key_event_full(
            TermKey::Char('a'),
            KeyMods::empty(),
            KeyEventKind::Repeat,
            text_flags,
            false,
            None,
            None,
            Some("a")
        ),
        Some(b"\x1b[97;1:2;97u".to_vec())
    );
    assert_eq!(
        encode_key_event_full(
            TermKey::Char('a'),
            KeyMods::empty(),
            KeyEventKind::Release,
            text_flags,
            false,
            None,
            None,
            Some("a")
        ),
        Some(b"\x1b[97;1:3u".to_vec())
    );

    // Kitty graphics: a=q query, q=1/q=2 suppression, placement params, o=z zlib, deletes, storage cap
    let mut term = Terminal::new(40, 20);
    term.feed(b"\x1b_Ga=q,f=24,s=1,v=1,i=42;AAAA\x1b\\");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=42;OK\x1b\\".to_vec()));
    assert!(!term.graphics.images().contains_key(&42));

    // q=1 suppresses OK, still reports errors
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1,i=10,p=3,x=1,y=2,w=3,h=4,X=5,Y=6,z=-2,C=1,q=1;AAAA\x1b\\");
    assert!(term.pending_replies.is_empty());
    let pl = &term.graphics.placements()[0];
    assert_eq!(pl.placement_id, 3);
    assert_eq!((pl.source_x, pl.source_y, pl.source_w, pl.source_h), (1, 2, 3, 4));
    assert_eq!((pl.offset_x, pl.offset_y, pl.z_index, pl.cursor_movement), (5, 6, -2, 1));

    term.feed(b"\x1b_Ga=p,i=999,q=1;\x1b\\");
    assert!(
        term.pending_replies
            .pop()
            .is_some_and(|r| String::from_utf8_lossy(&r).contains("ENOENT"))
    );
    // q=2 suppresses error too
    term.feed(b"\x1b_Ga=p,i=999,q=2;\x1b\\");
    assert!(term.pending_replies.is_empty());

    // o=z fixed-Huffman zlib payload: [255, 0, 128, 255] * 4
    term.feed(b"\x1b_Ga=t,f=32,o=z,s=2,v=2,i=50;eJz7z9Dw/z8SBgBTzAn5\x1b\\");
    assert_eq!(
        term.graphics.images().get(&50).map(|i| i.data.as_slice()),
        Some([255u8, 0, 128, 255].repeat(4).as_slice())
    );
    // o=z dynamic-Huffman zlib payload: (0..512).map(|i| (i % 37) as u8)
    term.feed(b"\x1b_Ga=t,f=32,o=z,s=16,v=8,i=51;eJxjYGRiZmFlY+fg5OLm4eXjFxAUEhYRFROXkJSSlpGVk1dQVFJWYRhVNFwVAQAwWyOk\x1b\\");
    let expected_dyn: Vec<u8> = (0..512).map(|i| (i % 37) as u8).collect();
    assert_eq!(
        term.graphics.images().get(&51).map(|i| i.data.as_slice()),
        Some(expected_dyn.as_slice())
    );

    // Delete variants: d=z removes placement at z=-2 (keeping image 10), D=I frees image
    term.feed(b"\x1b_Ga=d,d=z,z=-2;\x1b\\");
    assert!(term.graphics.placements().is_empty());
    assert!(term.graphics.images().contains_key(&10));
    term.feed(b"\x1b_Ga=d,d=I,i=10;\x1b\\");
    assert!(!term.graphics.images().contains_key(&10));

    // d=r range delete
    term.feed(b"\x1b_Ga=d,d=R,x=50,y=51;\x1b\\");
    assert!(!term.graphics.images().contains_key(&50));
    assert!(!term.graphics.images().contains_key(&51));

    // d=c cursor delete and d=p cell delete
    term.feed(b"\x1b[2;3H\x1b_Ga=T,f=24,s=1,v=1,i=60,c=2,r=2,q=2;AAAA\x1b\\");
    term.feed(b"\x1b[5;6H\x1b_Ga=T,f=24,s=1,v=1,i=61,c=2,r=2,q=2;BBBB\x1b\\");
    term.feed(b"\x1b[2;3H\x1b_Ga=d,d=C;\x1b\\");
    assert!(!term.graphics.images().contains_key(&60));
    assert!(term.graphics.images().contains_key(&61));
    // d=p at 1-based x=6, y=5 (cursor col 5, row 4)
    term.feed(b"\x1b_Ga=d,d=P,x=6,y=5;\x1b\\");
    assert!(!term.graphics.images().contains_key(&61));

    // Anonymous a=T without i=/I= emits no reply (matches Ghostty/Kitty spec for unnumbered images).
    term.pending_replies.clear();
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1;AAAA\x1b\\");
    assert!(term.pending_replies.is_empty());

    // Explicit i= and I= emit OK replies unless q=1 suppresses them.
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1,i=7;AAAA\x1b\\");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=7;OK\x1b\\".to_vec()));
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1,I=8;AAAA\x1b\\");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=8;OK\x1b\\".to_vec()));
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1,i=7,q=1;AAAA\x1b\\");
    assert!(term.pending_replies.is_empty());

    // Storage limit eviction & oversize rejection
    term.graphics.set_max_storage_bytes(4);
    term.pending_replies.clear();
    term.feed(b"\x1b_Ga=t,f=24,s=1,v=1,i=70;AAAA\x1b\\"); // 3 bytes
    term.feed(b"\x1b_Ga=t,f=24,s=1,v=1,i=71;BBBB\x1b\\"); // 3 bytes -> evicts 70
    assert!(!term.graphics.images().contains_key(&70));
    assert!(term.graphics.images().contains_key(&71));
    term.pending_replies.clear();
    term.feed(b"\x1b_Ga=t,f=32,s=2,v=1,i=72;AAAAAAAAAAA=\x1b\\"); // 8 bytes > 4
    assert!(!term.graphics.images().contains_key(&72));
    assert!(
        term.pending_replies
            .pop()
            .is_some_and(|r| String::from_utf8_lossy(&r).contains("ENOSPC"))
    );
}

#[test]
fn shrink_fresh_terminal_trims_trailing_blank_rows_without_fake_scrollback() {
    let mut term = Terminal::new(100, 30);
    term.feed(b"hello world");
    term.resize(80, 20);
    assert_eq!(term.max_scroll_offset(), 0);
    assert_eq!(term.rows(), 20);
    assert_eq!(term.cols(), 80);

    // Content below the new height is preserved in scrollback.
    let mut term2 = Terminal::new(80, 30);
    for i in 0..25 {
        term2.feed(format!("line {i}\r\n").as_bytes());
    }
    term2.resize(80, 20);
    assert!(term2.max_scroll_offset() > 0);
}

#[test]
fn narrowing_fresh_terminal_does_not_create_fake_scrollback() {
    let mut term = Terminal::new(100, 30);
    term.feed(b"prompt$ ");
    term.resize(49, 30);
    assert_eq!(term.screen().ring.total_rows(), 30);
    assert_eq!(term.max_scroll_offset(), 0);
}

#[test]
fn resize_reflow_tracks_cursor_on_wrapped_prompt_and_scrollback_pull() {
    // 1. Full screen with a prompt + right-aligned RPROMPT at the bottom row.
    // Narrowing wraps the RPROMPT onto extra rows; cursor must stay on the prompt start row
    // so `\r\x1b[J` clears both the prompt start and its wrapped tail cleanly.
    let mut term = Terminal::new(40, 6);
    for i in 0..5 {
        term.feed(format!("out {i}\r\n").as_bytes());
    }
    term.feed(b"~ ");
    term.feed(b"\x1b[28C07:33:21\x1b[36D");
    assert_eq!(term.screen().cursor.row, 5);
    assert_eq!(term.screen().cursor.col, 2);

    term.resize(20, 6);
    // Prompt line (40 chars) wrapped onto 2 rows at width 20; cursor col 2 is on the first of those 2 rows (row 4).
    assert_eq!(term.screen().cursor.row, 4);
    assert_eq!(term.screen().cursor.col, 2);
    term.feed(b"\r\x1b[J");
    assert_eq!(
        term.visible_row(4).unwrap().1.iter().filter(|c| !c.is_empty_space()).count(),
        0
    );
    assert_eq!(
        term.visible_row(5).unwrap().1.iter().filter(|c| !c.is_empty_space()).count(),
        0
    );

    // 2. Growing height pulls scrollback lines into view and moves cursor.row down onto the prompt row.
    let mut term2 = Terminal::new(40, 5);
    for i in 0..8 {
        term2.feed(format!("line {i}\r\n").as_bytes());
    }
    term2.feed(b"prompt$ ");
    assert_eq!(term2.screen().cursor.row, 4);
    term2.resize(40, 10);
    assert_eq!(term2.screen().cursor.row, 8);
    assert_eq!(term2.screen().cursor.col, 8);
}

#[test]
fn kitty_animations_and_unicode_placeholders() {
    use phantom_vt::{KittyAnimationState, kitty_diacritic_index};

    let mut term = Terminal::new(40, 10);

    // 2x1 RGBA base image (root frame: opaque red, opaque green).
    // [255,0,0,255, 0,255,0,255] -> base64 "/wAA/wD/AP8="
    term.feed(b"\x1b_Ga=T,f=32,s=2,v=1,i=10;/wAA/wD/AP8=\x1b\\");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=10;OK\x1b\\".to_vec()));
    assert!(!term.graphics.has_active_animations());

    // Anonymous a=T still emits no reply.
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1;AAAA\x1b\\");
    assert!(term.pending_replies.is_empty());

    // Add frame 2 (1x1 opaque blue [0,0,255,255] -> "AAD//w==") at x=1 over root base (c=1), delay 50ms, chunked.
    term.feed(b"\x1b_Ga=f,i=10,f=32,s=1,v=1,x=1,c=1,z=50,m=1;AAD/\x1b\\");
    assert!(term.pending_replies.is_empty());
    term.feed(b"\x1b_Ga=f,m=0;/w==\x1b\\");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=10,r=2;OK\x1b\\".to_vec()));

    let img = term.graphics.images().get(&10).unwrap();
    assert_eq!(img.frame_count(), 2);
    assert_eq!(img.active_frame_index(), 0);
    assert_eq!(img.active_dims(), (2, 1));
    assert_eq!(img.frames[0].rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);

    // Add frame 3 with explicit background fill (0x112233FF = 287454207) and overwrite X=1.
    term.feed(b"\x1b_Ga=f,i=10,f=32,s=1,v=1,Y=287454207,X=1,z=60;AAD//w==\x1b\\");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=10,r=3;OK\x1b\\".to_vec()));
    assert_eq!(
        term.graphics.images().get(&10).unwrap().frames[1].rgba,
        vec![0, 0, 255, 255, 0x11, 0x22, 0x33, 0xFF]
    );

    // Compose (a=c): copy pixel x=0 from frame 1 (red) onto frame 2 at x=0? Copy x=1 (green) to x=0 on frame 3.
    term.feed(b"\x1b_Ga=c,i=10,r=1,c=3,X=1,Y=0,x=0,y=0,w=1,h=1,C=1;\x1b\\");
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=10;OK\x1b\\".to_vec()));
    assert_eq!(
        term.graphics.images().get(&10).unwrap().frames[1].rgba,
        vec![0, 255, 0, 255, 0x11, 0x22, 0x33, 0xFF]
    );

    // Overlapping self-compose is rejected.
    term.feed(b"\x1b_Ga=c,i=10,r=1,c=1,X=0,Y=0,x=0,y=0,w=2,h=1;\x1b\\");
    assert!(
        term.pending_replies
            .pop()
            .is_some_and(|r| String::from_utf8_lossy(&r).contains("EINVAL"))
    );

    // Start animation (a=a): root delay 40ms, state=Running (s=3), loops=2 (v=2 -> 1 loop).
    term.feed(b"\x1b_Ga=a,i=10,r=1,z=40,s=3,v=2;\x1b\\");
    assert!(term.pending_replies.is_empty());
    assert!(term.graphics.has_active_animations());
    assert_eq!(
        term.graphics.images().get(&10).unwrap().animation_state,
        KittyAnimationState::Running
    );

    // Advance 39ms -> still frame 0; advance 1ms -> frame 1; advance 50ms -> frame 2.
    assert!(!term.graphics.tick_animations(39));
    assert!(term.graphics.tick_animations(1));
    assert_eq!(term.graphics.images().get(&10).unwrap().active_frame_index(), 1);
    assert_eq!(
        term.graphics.images().get(&10).unwrap().active_rgba(),
        &[255, 0, 0, 255, 0, 0, 255, 255]
    );
    assert!(term.graphics.tick_animations(50));
    assert_eq!(term.graphics.images().get(&10).unwrap().active_frame_index(), 2);

    // Advancing past frame 2 exhausts the single loop and parks.
    assert!(!term.graphics.tick_animations(60));
    assert!(!term.graphics.has_active_animations());

    // Loading state (s=2) parks on last frame awaiting more frames.
    term.feed(b"\x1b_Ga=a,i=10,s=2,v=1,c=2;\x1b\\");
    assert!(term.graphics.has_active_animations());
    assert!(term.graphics.tick_animations(50));
    assert_eq!(term.graphics.images().get(&10).unwrap().active_frame_index(), 2);
    assert!(!term.graphics.has_active_animations());

    // Diacritic table spot checks matching Ghostty v1.4.0.
    assert_eq!(kitty_diacritic_index('\u{0305}'), Some(0));
    assert_eq!(kitty_diacritic_index('\u{0483}'), Some(30));
    assert_eq!(kitty_diacritic_index('\u{1D242}'), Some(294));
    assert_eq!(kitty_diacritic_index('a'), None);

    // Virtual placement (U=1) + U+10EEEE Unicode placeholder run with row/col/high-id diacritics.
    // image_id = (1 << 24) | 7 -> fg=7 (low byte), 3rd diacritic U+030D (index 1 = high byte 1).
    let id = (1u32 << 24) | 7;
    term.feed(format!("\x1b_Ga=t,f=32,s=2,v=2,i={id},q=2;AAAAAAAAAAAAAAAAAAAAAA==\x1b\\").as_bytes());
    term.feed(format!("\x1b_Ga=p,i={id},p=3,U=1,c=2,r=2,q=2;\x1b\\").as_bytes());
    // Place two adjacent placeholder cells on row 0: (row=0, col=0, high=1) and (row=0, col=1, high=1).
    let seq = "\x1b[1;1H\x1b[38;5;7;58;5;3m\u{10EEEE}\u{0305}\u{0305}\u{030D}\u{10EEEE}\u{0305}\u{030D}\u{030D}\x1b[0m";
    term.feed(seq.as_bytes());

    let resolved = term.resolve_unicode_placements();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].image_id, id);
    assert_eq!(resolved[0].placement_id, 3);
    assert_eq!(resolved[0].col, 0);
    assert_eq!(resolved[0].image_row, 0);
    assert_eq!(resolved[0].image_col, 0);
    assert_eq!(resolved[0].width, 2);
    assert_eq!((resolved[0].virtual_cols, resolved[0].virtual_rows), (2, 2));
}

#[test]
fn kitty_unicode_placeholders_file_medium_and_colon_sgr() {
    fn b64(input: &[u8]) -> String {
        const TBL: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TBL[((n >> 18) & 63) as usize] as char);
            out.push(TBL[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 { TBL[((n >> 6) & 63) as usize] as char } else { '=' });
            out.push(if chunk.len() > 2 { TBL[(n & 63) as usize] as char } else { '=' });
        }
        out
    }

    let mut term = Terminal::new(40, 10);

    // U=2 creates a virtual placement and forwards source_x/y/w/h.
    let img_id = 0x010203u32;
    term.feed(
        format!("\x1b_Ga=t,f=32,s=2,v=2,i={img_id},q=2;AAAAAAAAAAAAAAAAAAAAAA==\x1b\\").as_bytes(),
    );
    term.feed(
        format!("\x1b_Ga=p,i={img_id},p=9,U=2,c=4,r=2,x=1,y=2,w=3,h=4,q=2;\x1b\\").as_bytes(),
    );

    // Both 4-part (38:2:R:G:B) and 5-part (38:2::R:G:B) colon SGR preserve trailing ;58:5:9.
    term.feed("\x1b[1;1H\x1b[38:2:1:2:3;58:5:9m\u{10EEEE}\u{0305}\u{0305}\x1b[0m".as_bytes());
    term.feed("\x1b[2;1H\x1b[38:2::1:2:3;58:5:9m\u{10EEEE}\u{030D}\u{0305}\x1b[0m".as_bytes());
    let resolved = term.resolve_unicode_placements();
    assert_eq!(resolved.len(), 2);
    for (idx, r) in resolved.iter().enumerate() {
        assert_eq!(r.image_id, img_id);
        assert_eq!(r.placement_id, 9);
        assert_eq!(r.image_row, idx as u32);
        assert_eq!((r.source_x, r.source_y, r.source_w, r.source_h), (1, 2, 3, 4));
    }

    // t=f with O=1, S=4 reads exact byte slice; file remains on disk.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("phantom-kitty-test-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fpath = dir.join("payload.bin");
    std::fs::write(&fpath, [9u8, 10, 20, 30, 40, 99]).unwrap();
    let fpath_b64 = b64(fpath.to_string_lossy().as_bytes());
    term.feed(format!("\x1b_Ga=t,f=32,s=1,v=1,i=42,t=f,O=1,S=4;{fpath_b64}\x1b\\").as_bytes());
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=42;OK\x1b\\".to_vec()));
    assert_eq!(term.graphics.images().get(&42).unwrap().data, vec![10, 20, 30, 40]);
    assert!(fpath.exists());

    // t=t rejects path missing "tty-graphics-protocol" without deleting it.
    term.feed(format!("\x1b_Ga=t,f=32,s=1,v=1,i=43,t=t;{fpath_b64}\x1b\\").as_bytes());
    assert!(
        term.pending_replies
            .pop()
            .is_some_and(|r| String::from_utf8_lossy(&r).contains("EINVAL"))
    );
    assert!(fpath.exists());

    // t=t reads and deletes valid temporary file containing "tty-graphics-protocol".
    let tpath = dir.join("tty-graphics-protocol-sample.bin");
    std::fs::write(&tpath, [1u8, 2, 3, 4]).unwrap();
    let tpath_b64 = b64(tpath.to_string_lossy().as_bytes());
    term.feed(format!("\x1b_Ga=t,f=32,s=1,v=1,i=44,t=t;{tpath_b64}\x1b\\").as_bytes());
    assert_eq!(term.pending_replies.pop(), Some(b"\x1b_Gi=44;OK\x1b\\".to_vec()));
    assert_eq!(term.graphics.images().get(&44).unwrap().data, vec![1, 2, 3, 4]);
    assert!(!tpath.exists());

    // t=f rejects a directory with EINVAL:not a regular file before File::open.
    let dir_b64 = b64(dir.to_string_lossy().as_bytes());
    term.feed(format!("\x1b_Ga=t,f=32,s=1,v=1,i=45,t=f;{dir_b64}\x1b\\").as_bytes());
    assert!(
        term.pending_replies
            .pop()
            .is_some_and(|r| String::from_utf8_lossy(&r).contains("EINVAL:not a regular file"))
    );

    // t=t rejects a regular file outside temp dirs even if named "tty-graphics-protocol".
    let non_tmp_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("phantom-kitty-nontmp-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&non_tmp_dir).unwrap();
    let non_tmp_file = non_tmp_dir.join("tty-graphics-protocol-outside.bin");
    std::fs::write(&non_tmp_file, [5u8, 6, 7, 8]).unwrap();
    let non_tmp_b64 = b64(non_tmp_file.to_string_lossy().as_bytes());
    term.feed(format!("\x1b_Ga=t,f=32,s=1,v=1,i=46,t=t;{non_tmp_b64}\x1b\\").as_bytes());
    assert!(
        term.pending_replies
            .pop()
            .is_some_and(|r| String::from_utf8_lossy(&r).contains("EINVAL:invalid temporary file path"))
    );
    assert!(non_tmp_file.exists());
    let _ = std::fs::remove_dir_all(&non_tmp_dir);

    let _ = std::fs::remove_dir_all(&dir);

    // Trailing ITU T.416 colon subparams and unsupported colorspaces must not leak as SGR params.
    term.feed(b"\x1b[3;1H\x1b[0m\x1b[1;38:2:0:10:20:30:0:0mA\x1b[0m\x1b[1;38:4:0:1:2:3:4mB\x1b[0m");
    let (_, row2) = term.visible_row(2).unwrap();
    let (ch_a, sid_a) = (row2[0].as_char(), row2[0].style_id);
    let (ch_b, sid_b) = (row2[1].as_char(), row2[1].style_id);
    assert_eq!(ch_a, Some('A'));
    assert_eq!(ch_b, Some('B'));
    let style_a = term.styles.get(sid_a);
    assert!(style_a.flags.contains(StyleFlags::BOLD));
    assert_eq!(style_a.fg, Color::Rgb(10, 20, 30));
    let style_b = term.styles.get(sid_b);
    assert!(style_b.flags.contains(StyleFlags::BOLD));
    assert_eq!(style_b.underline, UnderlineStyle::None);
}

#[test]
fn osc21_osc99_osc5522_osc1337_and_osc66() {
    use phantom_vt::KittyClipboardEvent;

    let mut term = Terminal::new(80, 24);
    let mut pal = [(0u8, 0u8, 0u8); 16];
    pal[2] = (0x10, 0x80, 0x20);
    term.set_default_colors((0xDE, 0xAD, 0xBE), (0x10, 0x20, 0x30), (0xFF, 0xCC, 0x00), pal, true);

    // OSC 21 query, set (rgb:/#/rgbi:), reset, and reject digit separators (1_0).
    term.feed(
        b"\x1b]21;foreground=?;2=?;cursor_text=#010203;selection_foreground=rgb:11/22/33;selection_background=rgbi:1.0/0.0/0.5;1_0=#ffffff\x1b\\",
    );
    assert_eq!(
        term.pending_replies,
        vec![
            b"\x1b]21;foreground=rgb:dede/adad/bebe\x1b\\".to_vec(),
            b"\x1b]21;2=rgb:1010/8080/2020\x1b\\".to_vec(),
        ]
    );
    assert_eq!(term.effective_cursor_text_override(), Some((0x01, 0x02, 0x03)));
    assert_eq!(term.effective_selection_fg_override(), Some((0x11, 0x22, 0x33)));
    assert_eq!(term.effective_selection_bg_override(), Some((255, 0, 128)));
    assert_eq!(term.palette_override(10), None);
    // Empty value resets override.
    term.feed(b"\x1b]21;cursor_text;selection_foreground=\x1b\\");
    assert_eq!(term.effective_cursor_text_override(), None);
    assert_eq!(term.effective_selection_fg_override(), None);

    // OSC 99 multi-part d=0 assembly, e=1 base64, u=2, o=never filtering.
    term.feed(b"\x1b]99;i=job1:d=0:p=title:u=2;Build \x1b\\");
    assert!(term.pending_notifications.is_empty());
    term.feed(b"\x1b]99;i=job1:d=0:p=title;Done\x1b\\");
    term.feed(b"\x1b]99;i=job1:d=1:p=body:e=1;b2s=\x1b\\");
    term.feed(b"\x1b]99;i=drop:o=never:p=title;Hidden\x1b\\");
    term.feed(b"\x1b]99;i=bg:o=unfocused:p=title;Kept\x1b\\");
    assert_eq!(
        term.pending_notifications,
        vec![
            ("Build Done".to_owned(), "ok".to_owned()),
            ("Kept".to_owned(), String::new()),
        ]
    );

    // OSC 5522 Kitty clipboard protocol.
    term.feed(b"\x1b]5522;type=write:id=w1:loc=primary;dGV4dC9wbGFpbg==\x1b\\");
    term.feed(b"\x1b]5522;type=wdata:id=w1:mime=text/plain;aGVsbG8=\x1b\\");
    term.feed(b"\x1b]5522;type=read:id=r1;dGV4dC9odG1sIHRleHQvcGxhaW4=\x1b\\");
    term.feed(b"\x1b]5522;type=rdata:id=r1:mime=text/plain;d29ybGQ=\x1b\\");
    assert_eq!(
        term.pending_kitty_clipboard,
        vec![
            KittyClipboardEvent::Write {
                id: Some("w1".to_owned()),
                mimes: vec!["text/plain".to_owned()],
                loc: Some("primary".to_owned()),
            },
            KittyClipboardEvent::WriteData {
                id: Some("w1".to_owned()),
                mime: Some("text/plain".to_owned()),
                data: b"hello".to_vec(),
            },
            KittyClipboardEvent::Read {
                id: Some("r1".to_owned()),
                mimes: vec!["text/html".to_owned(), "text/plain".to_owned()],
                loc: None,
            },
            KittyClipboardEvent::ReadData {
                id: Some("r1".to_owned()),
                mime: Some("text/plain".to_owned()),
                data: b"world".to_vec(),
            },
        ]
    );

    // OSC 1337 iTerm2 extensions.
    term.feed(b"\x1b]1337;CurrentDir=/tmp/demo\x07");
    assert_eq!(term.cwd.as_deref(), Some("/tmp/demo"));
    term.feed(b"\x1b]1337;SetUserVar=FOO=YmFy\x07");
    assert_eq!(term.user_vars.get("FOO").map(String::as_str), Some("bar"));
    term.feed(b"\x1b]1337;SetUserVar=FOO=\x07");
    assert!(!term.user_vars.contains_key("FOO"));
    term.feed(b"\x1b]1337;CursorShape=1\x07");
    assert_eq!(term.screen().cursor.style, phantom_vt::CursorStyle::Bar);
    term.feed(b"\x1b]1337;RequestAttention=yes\x07");
    assert!(term.attention_requested);
    term.feed(b"\x1b]1337;RequestAttention=no\x07");
    assert!(!term.attention_requested);

    // OSC 66 Kitty text sizing preserves text payload and parses metadata.
    term.feed(b"\x1b]66;s=2:w=3:n=1:d=2;BIG\x1b\\");
    assert_eq!(
        term.last_text_sizing,
        Some(phantom_vt::KittyTextSizing {
            scale: 2,
            width: 3,
            numerator: 1,
            denominator: 2,
        })
    );
    let r0 = term.visible_row(0).unwrap().1;
    assert_eq!(
        (0..3).map(|i| r0[i].as_char().unwrap()).collect::<String>(),
        "BIG"
    );
    // Unsafe C0 byte in OSC 66 payload is dropped safely.
    term.feed(b"\x1b]66;s=3;bad\ntext\x1b\\");
    assert_eq!(term.last_text_sizing.unwrap().scale, 2);
}

#[test]
fn formatter_outputs_plain_vt_and_html() {
    use phantom_vt::{FormatKind, Selection, format_screen, format_selection};

    let mut term = Terminal::new(40, 6);
    term.feed(
        b"\x1b[1;38;2;255;100;50;48;5;4;4:3mHi\x1b[0m \x1b]8;id=lnk1;https://example.com/?a=1&b=2\x1b\\<go>\x1b]8;;\x1b\\\r\n\xe4\xbd\xa0\xe5\xa5\xbd",
    );

    let plain = format_screen(&term, FormatKind::Plain);
    assert_eq!(plain, "Hi <go>\n你好");

    let vt = format_screen(&term, FormatKind::Vt);
    assert!(vt.contains("\x1b[0;1;4:3;38;2;255;100;50;44mHi\x1b[0m"));
    assert!(vt.contains("\x1b]8;id=lnk1;https://example.com/?a=1&b=2\x1b\\<go>\x1b]8;;\x1b\\"));
    assert!(vt.contains("\r\n你好"));

    let html = format_screen(&term, FormatKind::Html);
    assert!(html.contains("color: #ff6432;"));
    assert!(html.contains("background-color: var(--vt-palette-4);"));
    assert!(html.contains("font-weight: bold;"));
    assert!(html.contains("text-decoration-style: wavy;"));
    assert!(html.contains("<a href=\"https://example.com/?a=1&amp;b=2\">&lt;go&gt;</a>"));
    assert!(html.contains("\n你好"));

    // Selection starting on wide spacer of '你' (col 1) expands left to keep '你好'.
    let sel = Selection {
        start_abs_row: 1,
        start_col: 1,
        end_abs_row: 1,
        end_col: 3,
    };
    assert_eq!(format_selection(&term, sel, FormatKind::Plain), "你好");
}

#[test]
fn tmux_control_mode_parses_dcs_1000p_stream() {
    use phantom_vt::TmuxEvent;

    let mut term = Terminal::new(80, 24);
    let chunks: &[&[u8]] = &[
        b"\x1bP1000p",
        b"%begin 1700 42 1\n%end not really\nhello\n%end 1700 42 1\n",
        b"%begin 1701 43 0\nboom\n%error 1701 43 0\n",
        b"%output %3 hi\\033[31m\\134\\012\n",
        b"%window-add @2\n%window-renamed @2 dev shell\n%window-close @2\n",
        b"%layout-change @1 abc,def ghi,jkl *\n",
        b"%session-changed $5 main\n",
        b"%exit bye\n\x1b\\",
    ];
    for chunk in chunks {
        term.feed(chunk);
    }

    assert_eq!(
        term.pending_tmux_events,
        vec![
            TmuxEvent::Enter,
            TmuxEvent::Begin {
                timestamp: 1700,
                command_id: 42,
                flags: 1,
            },
            TmuxEvent::End {
                output: "%end not really\nhello".to_owned(),
            },
            TmuxEvent::Begin {
                timestamp: 1701,
                command_id: 43,
                flags: 0,
            },
            TmuxEvent::Error {
                output: "boom".to_owned(),
            },
            TmuxEvent::Output {
                pane_id: 3,
                data: b"hi\x1b[31m\\\n".to_vec(),
            },
            TmuxEvent::WindowAdd { window_id: 2 },
            TmuxEvent::WindowRenamed {
                window_id: 2,
                name: "dev shell".to_owned(),
            },
            TmuxEvent::WindowClose { window_id: 2 },
            TmuxEvent::LayoutChange {
                window_id: 1,
                layout: "abc,def".to_owned(),
                visible_layout: "ghi,jkl".to_owned(),
                raw_flags: "*".to_owned(),
            },
            TmuxEvent::SessionChanged {
                session_id: 5,
                name: "main".to_owned(),
            },
            TmuxEvent::Exit {
                reason: Some("bye".to_owned()),
            },
            TmuxEvent::Exit { reason: None },
        ]
    );
}

#[test]
fn vt_inspector_recording_cell_info_and_modes_summary() {
    let mut term = Terminal::new(40, 10);
    term.feed(b"\x1b[31mOff\x1b[0m");
    assert!(term.vt_event_log.is_empty());

    term.inspector_recording = true;
    term.feed(b"\x1b[?2004h\x1b]2;Insp\x07\x1bP+q544e\x1b\\\x1b_Ga=q,i=1;AAAA\x1b\\");
    assert!(term.vt_event_log.iter().any(|e| e.starts_with("CSI ?2004h")));
    assert!(term.vt_event_log.iter().any(|e| e.starts_with("OSC 2;Insp")));
    assert!(term.vt_event_log.iter().any(|e| e.starts_with("DCS +q544e")));
    assert!(term.vt_event_log.iter().any(|e| e.starts_with("APC Ga=q,i=1")));

    // Bounded to 128 entries.
    for i in 0..200 {
        term.feed(format!("\x1b[{i}m").as_bytes());
    }
    assert_eq!(term.vt_event_log.len(), 128);

    term.feed(b"\x1b[1;1H\x1b]8;;https://phantom.dev\x1b\\A\x1b]8;;\x1b\\");
    let info = term.inspect_cell(0, 0).unwrap();
    assert!(info.contains("char('A', U+0041)"));
    assert!(info.contains("link=https://phantom.dev"));

    let modes = term.modes_summary();
    assert!(modes.iter().any(|m| m == "auto_wrap"));
    assert!(modes.iter().any(|m| m == "bracketed_paste"));
}

fn row_text(term: &mut Terminal, row: u16) -> String {
    let (_, cells) = term.visible_row(row).unwrap();
    cells
        .iter()
        .map(|c| c.as_char().unwrap_or(' '))
        .collect()
}

fn right_edge(row: &str) -> Option<usize> {
    row.rfind(|c: char| c != ' ').map(|idx| idx + 1)
}

#[test]
fn right_prompt_adapts_across_widen_shrink_rewiden_and_sigwinch() {
    let mut term = Terminal::new(100, 12);

    // Prompt #1: Powerlevel10k first prompt emits 133;P;k=i + 133;B without 133;A.
    // Right badge is 8 chars ("21:40:00") with ZLE_RPROMPT_INDENT=1 (ends at col 99).
    term.feed(b"~ \x1b[K\x1b[89C21:40:00\x1b[97D\x1b]133;P;k=i\x07\x1b]133;B\x07ll\r\n");
    term.feed(b"\x1b]133;C\x07file_a\r\nfile_b\r\n\x1b]133;D;0;aid=1\x07");

    // Prompt #2: full OSC 133;A + \r\x1b[J + \x1b[K + CUF + right badge + CUB + 133;P;k=i + 133;B.
    term.feed(
        b"\x1b]133;A;cl=line;aid=1\x07\r\x1b[J~ \x1b[K\x1b[89C21:40:07\x1b[97D\x1b]133;P;k=i\x07\x1b]133;B\x07echo ok\r\n",
    );
    term.feed(b"\x1b]133;C\x07ok\r\n\x1b]133;D;0;aid=1\x07");

    // Active Prompt #3: right badge "21:40:26" (8 chars, col 91..99), cursor on left at col 2.
    term.feed(
        b"\x1b]133;A;cl=line;aid=1\x07\r\x1b[J~ \x1b[K\x1b[89C21:40:26\x1b[97D\x1b]133;P;k=i\x07\x1b]133;B\x07",
    );
    assert_eq!(term.prompts.blocks().len(), 3);
    let p1_row = term.prompts.blocks()[0].prompt_row as u16;
    let p2_row = term.prompts.blocks()[1].prompt_row as u16;
    let p3_row = term.prompts.blocks()[2].prompt_row as u16;
    assert_eq!(term.screen().cursor.row, p3_row);
    assert_eq!(term.screen().cursor.col, 2);

    // Widen 100 -> 160: all 3 prompts re-align to col 159 (right_margin = 1).
    term.resize(160, 12);
    for (row, badge) in [(p1_row, "21:40:00"), (p2_row, "21:40:07"), (p3_row, "21:40:26")] {
        let txt = row_text(&mut term, row);
        assert!(txt.starts_with("~ "), "row {row}: {txt:?}");
        assert_eq!(right_edge(&txt), Some(159), "row {row}: {txt:?}");
        assert!(txt.ends_with(&format!("{badge} ")), "row {row}: {txt:?}");
    }
    assert_eq!(term.screen().cursor.row, p3_row);
    assert_eq!(term.screen().cursor.col, 2);

    // Simulate Zsh SIGWINCH redraw on active Prompt #3 without re-emitting 133;A/133;B.
    term.feed(b"\r\x1b[J~ \x1b[K\x1b[149C21:40:26\x1b[157D");
    assert_eq!(term.prompts.blocks().len(), 3);

    // Shrink 160 -> 60 and re-widen 60 -> 140: all 3 prompts stay single-line and flush to cols - 1.
    for target_cols in [60u16, 140u16] {
        term.resize(target_cols, 12);
        let expected_end = target_cols as usize - 1;
        for (row, badge) in [(p1_row, "21:40:00"), (p2_row, "21:40:07"), (p3_row, "21:40:26")] {
            let txt = row_text(&mut term, row);
            assert!(txt.starts_with("~ "), "cols={target_cols} row {row}: {txt:?}");
            assert_eq!(
                right_edge(&txt),
                Some(expected_end),
                "cols={target_cols} row {row}: {txt:?}"
            );
            assert!(
                txt.ends_with(&format!("{badge} ")),
                "cols={target_cols} row {row}: {txt:?}"
            );
        }
        assert_eq!(term.screen().cursor.row, p3_row);
        assert_eq!(term.screen().cursor.col, 2);
    }
}

#[test]
fn prompt_sp_wrap_does_not_merge_command_output_with_next_prompt() {
    let mut term = Terminal::new(100, 12);
    let spaces_99 = " ".repeat(99);

    // Output without trailing newline followed by Zsh PROMPT_SP (`%` + 99 spaces wraps row, then `\r \r`).
    term.feed(b"}");
    term.feed(format!("\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m{spaces_99}\r \r").as_bytes());
    term.feed(b"\x1b]133;D;0;aid=1\x07\x1b]133;A;cl=line;aid=1\x07");
    term.feed(
        b"\r\x1b[J~ \x1b[K\x1b[86C4s 21:40:15\x1b[97D\x1b]133;P;k=i\x07\x1b]133;B\x07proxy\r\n",
    );
    term.feed(b"\x1b]133;C\x07}");
    term.feed(format!("\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m{spaces_99}\r \r").as_bytes());
    term.feed(b"\x1b]133;D;0;aid=1\x07\x1b]133;A;cl=line;aid=1\x07");
    term.feed(
        b"\r\x1b[J~ \x1b[K\x1b[89C21:40:26\x1b[97D\x1b]133;P;k=i\x07\x1b]133;B\x07",
    );

    let (meta0, _) = term.visible_row(0).unwrap();
    assert!(!meta0.is_wrapped(), "PROMPT_SP wrap must be cleared on OSC 133;A");
    let (meta2, _) = term.visible_row(2).unwrap();
    assert!(!meta2.is_wrapped(), "second PROMPT_SP wrap must be cleared on OSC 133;A");

    // Widen 100 -> 160: both `}%` rows stay separate and both prompts align to col 159.
    term.resize(160, 12);
    let r0 = row_text(&mut term, 0);
    let r1 = row_text(&mut term, 1);
    let r2 = row_text(&mut term, 2);
    let r3 = row_text(&mut term, 3);
    assert!(r0.starts_with("}%"), "r0={r0:?}");
    assert!(!r0.contains('~'), "prompt merged onto }}% row: {r0:?}");
    assert!(r1.starts_with("~ proxy"), "r1={r1:?}");
    assert_eq!(right_edge(&r1), Some(159), "r1={r1:?}");
    assert!(r1.ends_with("4s 21:40:15 "), "r1={r1:?}");
    assert!(r2.starts_with("}%"), "r2={r2:?}");
    assert!(r3.starts_with("~ "), "r3={r3:?}");
    assert_eq!(right_edge(&r3), Some(159), "r3={r3:?}");
    assert!(r3.ends_with("21:40:26 "), "r3={r3:?}");
    assert_eq!(term.screen().cursor.row, 3);
    assert_eq!(term.screen().cursor.col, 2);

    // Zsh SIGWINCH `\r\x1b[J` on the active prompt must not erase the preceding `}%` row.
    term.feed(b"\r\x1b[J");
    assert!(row_text(&mut term, 2).starts_with("}%"));
}

#[test]
fn right_prompt_detection_avoids_false_positives() {
    let mut term = Terminal::new(80, 10);

    // 1. Output row with large blank gap ending at col 79 must NOT shift on widen.
    term.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07table\r\n");
    term.feed(b"\x1b]133;C\x07COL_A\x1b[69CEND_X \r\n\x1b]133;D;0\x07");

    // 2. Prompt row without right prompt where typed command has multiple spaces and ends at col 79.
    term.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07echo");
    term.feed(" ".repeat(70).as_bytes());
    term.feed(b"tail\r\n\x1b]133;C\x07\x1b]133;D;0\x07");

    // 3. Prompt row whose right prompt was cleared with `\x1b[K` before resize.
    term.feed(b"\x1b]133;A\x07\r\x1b[J~ \x1b[68C21:40:00\x1b[76D\x1b]133;B\x07");
    term.feed(b"\x1b[K");

    term.resize(120, 10);

    let out_row = row_text(&mut term, 1);
    assert_eq!(right_edge(&out_row), Some(79), "output row shifted: {out_row:?}");
    let cmd_row = row_text(&mut term, 2);
    assert_eq!(right_edge(&cmd_row), Some(80), "command row shifted: {cmd_row:?}");
    let cleared_prompt = row_text(&mut term, 3);
    assert_eq!(right_edge(&cleared_prompt), Some(1), "cleared prompt kept badge: {cleared_prompt:?}");
}

#[test]
fn two_line_prompt_decsc_right_prompt_and_narrow_collapse() {
    let mut term = Terminal::new(80, 10);

    // 2-line prompt: line 1 writes right prompt using spaces then \r\n inside Prompt zone.
    term.feed(b"\x1b]133;A\x07TOP");
    term.feed(" ".repeat(72).as_bytes());
    term.feed(b"RIGHT\r\n$ \x1b]133;B\x07\r\n\x1b]133;C\x07\x1b]133;D;0\x07");

    // DECSC/DECRC right prompt with ZLE_RPROMPT_INDENT=1.
    term.feed(b"\x1b]133;A\x07> \x1b7\x1b[72C12:34\x1b8\x1b]133;B\x07");

    term.resize(120, 10);
    let line1 = row_text(&mut term, 0);
    assert!(line1.starts_with("TOP"), "line1={line1:?}");
    assert_eq!(right_edge(&line1), Some(120), "flush-right line1={line1:?}");
    assert!(line1.ends_with("RIGHT"), "line1={line1:?}");

    let decsc_row = row_text(&mut term, 2);
    assert!(decsc_row.starts_with("> "), "decsc_row={decsc_row:?}");
    assert_eq!(right_edge(&decsc_row), Some(119), "decsc_row={decsc_row:?}");
    assert!(decsc_row.ends_with("12:34 "), "decsc_row={decsc_row:?}");
    assert_eq!(term.screen().cursor.row, 2);
    assert_eq!(term.screen().cursor.col, 2);

    // Ultra-narrow collapse: "> " (2) + gap (2) + "12:34" (5) + margin (1) = 10 > 6.
    // Must wrap compactly onto 2 rows (no blank padding rows) with cursor on the start row.
    term.resize(6, 10);
    let r_start = row_text(&mut term, 3);
    let r_cont = row_text(&mut term, 4);
    assert!(r_start.starts_with("> "), "r_start={r_start:?}");
    assert!(r_start.contains("12") || r_cont.contains("12"), "r_start={r_start:?} r_cont={r_cont:?}");
    assert_eq!(term.screen().cursor.row, 3);
    assert_eq!(term.screen().cursor.col, 2);
    assert_eq!(
        term.visible_row(5).unwrap().1.iter().filter(|c| !c.is_empty_space()).count(),
        0,
        "unexpected extra wrapped blank row"
    );
}

#[test]
fn cross_page_selection_copies_across_cold_and_hot_scrollback() {
    use phantom_vt::{FormatKind, Selection, format_selection};

    let mut term = Terminal::with_scrollback(80, 24, 64, 512);
    for i in 0..200 {
        term.feed(format!("ROW-{i:03} cross page payload\r\n").as_bytes());
    }
    let stats = term.memory_stats();
    assert!(
        stats.cold_rows > 10,
        "expected early rows in cold LZ4 pages, got {stats:?}"
    );
    assert!(stats.hot_rows > 0, "expected recent rows in hot pages");

    let sel = Selection {
        start_abs_row: 5,
        start_col: 0,
        end_abs_row: 190,
        end_col: 25,
    };
    term.selection = Some(sel);

    let expected_lines: Vec<String> = (5..=190)
        .map(|i| format!("ROW-{i:03} cross page payload"))
        .collect();
    let expected = expected_lines.join("\n");

    let selected = term.selected_text().expect("selected_text must return cross-page text");
    assert_eq!(selected, expected);

    let formatted = format_selection(&term, sel, FormatKind::Plain);
    assert_eq!(formatted, expected);
}

#[test]
fn scrollback_and_alt_screen_vt_formatters_preserve_styles_links_cjk_wraps_and_bounds() {
    use phantom_vt::formatter::{format_alt_screen_vt, format_scrollback_vt};

    let mut term = Terminal::new(20, 6);
    term.feed(b"\r\n\r\n");
    term.feed(
        "\x1b[38;2;255;120;0mERR\x1b[0m \x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\ 你好\r\n"
            .as_bytes(),
    );
    // Soft-wrapped line longer than 20 columns.
    term.feed(b"0123456789abcdefghijKLMNO\r\n");
    assert!(format_alt_screen_vt(&term, 4096).is_none());

    let dumped = format_scrollback_vt(&term, 50, 4096);
    assert!(
        dumped.starts_with("\x1b[0;38;2;255;120;0mERR"),
        "leading blanks not trimmed: {dumped:?}"
    );
    assert!(dumped.contains("https://example.com"));
    assert!(dumped.contains("你好"));
    assert!(dumped.contains("0123456789abcdefghijKLMNO"), "soft wrap lost: {dumped:?}");

    // Replaying into a wider terminal keeps the soft-wrapped line intact on one row.
    let mut replayed = Terminal::new(40, 6);
    replayed.feed(dumped.as_bytes());
    let plain = phantom_vt::formatter::format_screen(&replayed, phantom_vt::formatter::FormatKind::Plain);
    let lines: Vec<&str> = plain.lines().collect();
    assert_eq!(lines, vec!["ERR link 你好", "0123456789abcdefghijKLMNO"]);

    // Truncating by max_lines and max_bytes drops oldest logical lines cleanly.
    let mut many = Terminal::new(40, 6);
    for i in 0..30 {
        many.feed(format!("LINE-{i:02}-你好-payload\r\n").as_bytes());
    }
    let last_two = format_scrollback_vt(&many, 3, 4096);
    assert!(!last_two.contains("LINE-00"));
    assert!(last_two.contains("LINE-29"));
    let bounded = format_scrollback_vt(&many, 50, 64);
    assert!(bounded.len() <= 64, "len={}", bounded.len());
    assert!(bounded.contains("LINE-29"), "bounded={bounded:?}");
    assert!(!bounded.contains("LINE-00"), "bounded={bounded:?}");

    // Alternate screen capture returns viewport only while using_alt is true.
    term.feed(b"\x1b[?1049h\x1b[2J\x1b[H\x1b[32mVIM BUFFER\x1b[0m\r\nline 2");
    assert!(term.using_alt);
    let alt = format_alt_screen_vt(&term, 4096).expect("alt screen expected");
    assert!(alt.contains("VIM BUFFER"));
    assert!(alt.contains("line 2"));
    assert!(alt.contains("32m"), "alt={alt:?}");
    // Primary scrollback remains intact while in alt screen.
    let prim = format_scrollback_vt(&term, 50, 4096);
    assert!(prim.contains("ERR"));
    assert!(!prim.contains("VIM BUFFER"));
}
