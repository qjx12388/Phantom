use phantom_config::themes::Theme;
use phantom_ui::anim::Spring;
use phantom_ui::layout::{FocusDir, SplitAxis, WorkspaceLayout};
use phantom_ui::palette::{
    CommandPalette, CustomPaletteEntry, GHOSTTY_PALETTE_ENTRIES, PaletteAction, PaletteCommand,
};
use phantom_ui::{
    ConfirmDialog, ConfirmDialogAction, ConfirmDialogHit, PaneScrollInfo, ProgressState,
    ResizeOverlayMode, ResizeOverlayPosition, SearchBarHit, UiState, compute_balanced_padding,
    compute_scrollbar_rect,
};

#[test]
fn ui_types_remain_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<UiState>();
    assert_send_sync::<WorkspaceLayout>();
}

#[test]
fn split_layout_and_focus_navigation_work() {
    let mut ws = WorkspaceLayout::new();
    let p1 = ws.active_pane();
    let p2 = ws.split_active(SplitAxis::Horizontal);
    let p3 = ws.split_active(SplitAxis::Vertical);
    assert_ne!(p1, p2);
    assert_ne!(p2, p3);

    let (viewports, sashes) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    assert_eq!(viewports.len(), 3);
    assert_eq!(sashes.len(), 2);

    // Focusing left from bottom-right p3 should land on left pane p1
    assert_eq!(ws.focus_direction(FocusDir::Left, 1000.0, 600.0), Some(p1));
    assert_eq!(ws.active_pane(), p1);

    assert!(ws.close_pane(p2));
    let (viewports_after, _) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    assert_eq!(viewports_after.len(), 2);
}

#[test]
fn fuzzy_palette_ranks_best_match_first() {
    let mut pal = CommandPalette::default();
    pal.toggle();
    pal.query = "spri".into();
    let hits = pal.filtered();
    assert!(!hits.is_empty());
    assert_eq!(hits[0].1.action, PaletteAction::SplitHorizontal);
}

#[test]
fn spring_settles_smoothly_for_zero_idle_cpu() {
    let mut s = Spring::new(0.0, 24.0);
    s.set_target(100.0);
    let mut settled = false;
    for _ in 0..120 {
        if !s.step(1.0 / 120.0) {
            settled = true;
            break;
        }
    }
    assert!(settled);
    assert!((s.value - 100.0).abs() < 0.1);
}

#[test]
fn directional_splits_zoom_resize_equalize_and_close_tab_work() {
    let mut ws = WorkspaceLayout::new();
    let p1 = ws.active_pane();

    // Split Left puts new pane on the left half
    let p_left = ws.split_active_dir(SplitAxis::Horizontal, true);
    let (vps, sashes) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    assert_eq!(vps.len(), 2);
    assert_eq!(sashes.len(), 1);
    let vp_left = vps.iter().find(|v| v.pane_id == p_left).unwrap();
    let vp_p1 = vps.iter().find(|v| v.pane_id == p1).unwrap();
    assert!(vp_left.x < vp_p1.x);

    // Resize divider right widens left pane
    assert!(ws.resize_active_split(FocusDir::Right, 0.1));
    let (vps_resized, _) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    let vp_left_resized = vps_resized.iter().find(|v| v.pane_id == p_left).unwrap();
    assert!(vp_left_resized.w > 550.0);

    // Equalize restores 50/50 split
    ws.equalize_splits();
    let (vps_eq, _) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    let vp_left_eq = vps_eq.iter().find(|v| v.pane_id == p_left).unwrap();
    assert!((vp_left_eq.w - 499.0).abs() < 1.0);

    // Zoom split hides other panes & sashes
    assert!(ws.toggle_zoom_split());
    assert!(ws.is_zoomed());
    let (vps_zoom, sashes_zoom) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    assert_eq!(vps_zoom.len(), 1);
    assert_eq!(vps_zoom[0].pane_id, p_left);
    assert!(sashes_zoom.is_empty());

    // Cycling split unzooms and switches focus
    assert_eq!(ws.focus_cycle_split(1), Some(p1));
    assert!(!ws.is_zoomed());

    // Split Up puts new pane above current pane
    let p_up = ws.split_active_dir(SplitAxis::Vertical, true);
    let (vps_up, _) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    let vp_up = vps_up.iter().find(|v| v.pane_id == p_up).unwrap();
    let vp_p1_after = vps_up.iter().find(|v| v.pane_id == p1).unwrap();
    assert!(vp_up.y < vp_p1_after.y);

    // New tab + close_active_tab returns all pane IDs in that tab
    let tab2_p = ws.new_tab("Tab2");
    let tab2_split = ws.split_active(SplitAxis::Horizontal);
    let removed = ws.close_active_tab().expect("tab2 should close");
    assert_eq!(removed.len(), 2);
    assert!(removed.contains(&tab2_p));
    assert!(removed.contains(&tab2_split));
    assert!(ws.close_active_tab().is_none());
}

#[test]
fn scrollbar_draws_and_hit_tests_proportionally() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();
    let p1 = ui.layout.active_pane();

    // No scrollback -> no scrollbar
    ui.set_pane_scroll(PaneScrollInfo {
        pane_id: p1,
        total_rows: 24,
        visible_rows: 24,
        viewport_scroll: 0,
    });
    let base = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(base.rects.len(), 0);
    assert!(ui.hit_test_scrollbar(796.0, 300.0).is_none());

    // Scrollable pane at bottom (viewport_scroll = 0)
    ui.set_pane_scroll(PaneScrollInfo {
        pane_id: p1,
        total_rows: 200,
        visible_rows: 50,
        viewport_scroll: 0,
    });
    let dl = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl.rects.len(), 2); // track + thumb
    let sb = compute_scrollbar_rect(
        0.0,
        0.0,
        800.0,
        600.0,
        1.0,
        &PaneScrollInfo {
            pane_id: p1,
            total_rows: 200,
            visible_rows: 50,
            viewport_scroll: 0,
        },
    )
    .unwrap();
    // Thumb is 25% of track height and parked at the bottom
    assert!((sb.thumb_h / sb.track_h - 0.25).abs() < 0.02);
    assert!((sb.thumb_y + sb.thumb_h - (sb.track_y + sb.track_h)).abs() < 0.5);

    // Hit-test thumb at bottom -> scroll ~0
    let hit_bot = ui.hit_test_scrollbar(sb.track_x + 2.0, sb.thumb_y + sb.thumb_h * 0.5).unwrap();
    assert_eq!(hit_bot.pane_id, p1);
    assert!(hit_bot.on_thumb);
    assert_eq!(hit_bot.target_viewport_scroll, 0);

    // Hit-test top of track -> scroll near max (150)
    let hit_top = ui.hit_test_scrollbar(sb.track_x + 2.0, sb.track_y + 2.0).unwrap();
    assert!(!hit_top.on_thumb);
    assert_eq!(hit_top.target_viewport_scroll, 150);

    // Hit-test via explicit viewports slice
    let hit_in = ui
        .hit_test_scrollbar_in(sb.track_x + 2.0, sb.track_y + sb.track_h * 0.5, &dl.pane_viewports, 1.0)
        .unwrap();
    assert!((hit_in.target_viewport_scroll as isize - 75).abs() <= 2);

    // Setting scrollbar mode to "never" hides and disables hit-testing
    ui.set_scrollbar_mode("never");
    let dl_never = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl_never.rects.len(), 0);
    assert!(ui.hit_test_scrollbar(sb.track_x + 2.0, sb.thumb_y + 5.0).is_none());
}

#[test]
fn resize_overlay_modes_positions_and_fade_work() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();

    // Default AfterFirst skips the very first resize notification
    assert_eq!(ui.resize_overlay_mode, ResizeOverlayMode::AfterFirst);
    ui.notify_resize(80, 24);
    assert!(ui.resize_overlay.is_none());

    // Second resize displays `100 × 30`
    ui.resize_overlay_duration_secs = 0.75;
    ui.notify_resize(100, 30);
    assert!(ui.resize_overlay.is_some());
    let dl = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl.text_runs.iter().any(|t| t.text == "100 × 30"));

    // All 7 positions place the pill at distinct expected coordinates
    let positions = [
        ResizeOverlayPosition::Center,
        ResizeOverlayPosition::TopLeft,
        ResizeOverlayPosition::TopCenter,
        ResizeOverlayPosition::TopRight,
        ResizeOverlayPosition::BottomLeft,
        ResizeOverlayPosition::BottomCenter,
        ResizeOverlayPosition::BottomRight,
    ];
    let mut coords = Vec::new();
    for pos in positions {
        ui.resize_overlay_position = pos;
        let dl_pos = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
        let pill = dl_pos.rects[0].rect;
        coords.push((pill[0].round() as i32, pill[1].round() as i32));
    }
    coords.sort();
    coords.dedup();
    assert_eq!(coords.len(), 7);

    // Check string parsing parity with Ghostty config values
    assert_eq!(ResizeOverlayPosition::parse("top-left"), ResizeOverlayPosition::TopLeft);
    assert_eq!(ResizeOverlayPosition::parse("bottom-right"), ResizeOverlayPosition::BottomRight);
    assert_eq!(ResizeOverlayMode::parse("never"), ResizeOverlayMode::Never);
    assert_eq!(ResizeOverlayMode::parse("always"), ResizeOverlayMode::Always);

    // Auto-fade and clear via step_animations
    assert!(ui.step_animations(0.65)); // remaining 0.10s -> fading
    let fading_alpha = ui.resize_overlay.unwrap().alpha();
    assert!(fading_alpha > 0.0 && fading_alpha < 1.0);
    assert!(!ui.step_animations(0.20)); // expired
    assert!(ui.resize_overlay.is_none());

    // Never mode suppresses overlay entirely
    ui.resize_overlay_mode = ResizeOverlayMode::Never;
    ui.notify_resize(120, 40);
    assert!(ui.resize_overlay.is_none());
}

#[test]
fn progress_bar_renders_all_states_and_animates_indeterminate() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();

    ui.progress = Some(ProgressState::Normal(50));
    let dl = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl.rects.len(), 2); // track + fill
    assert!((dl.rects[1].rect[2] - 400.0).abs() < 0.5);

    ui.progress = Some(ProgressState::Error(0));
    let dl_err = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl_err.rects.len(), 2);
    assert!((dl_err.rects[1].rect[2] - 800.0).abs() < 0.5);

    ui.progress = Some(ProgressState::Paused(25));
    let dl_paused = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl_paused.rects.len(), 2);
    assert!((dl_paused.rects[1].rect[2] - 200.0).abs() < 0.5);

    ui.progress = Some(ProgressState::Indeterminate);
    let dl_i1 = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(ui.step_animations(0.25));
    let dl_i2 = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_i2.rects[1].rect[0] > dl_i1.rects[1].rect[0]);

    // progress_style = false suppresses bar and animation wakeup
    ui.progress_style = false;
    let dl_off = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl_off.rects.len(), 0);
    assert!(!ui.step_animations(0.1));
}

#[test]
fn link_preview_pill_renders_and_truncates_utf8_safely() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();

    let long_url = format!("https://example.com/{}", "é".repeat(200));
    ui.hovered_url = Some(long_url);
    let dl = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl.rects.len(), 1);
    let pill = dl.rects[0].rect;
    assert!(pill[0] < 30.0); // bottom-left
    assert!(pill[1] > 500.0);
    assert!(dl.text_runs[0].text.ends_with('…'));

    ui.link_previews = false;
    let dl_off = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_off.rects.is_empty());
}

#[test]
fn confirm_dialog_and_timed_toast_work() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();

    ui.show_confirm_dialog(ConfirmDialog::paste_protection("echo hi\nrm -rf /"));
    let dl = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl.text_runs.iter().any(|t| t.text == "Confirm Paste"));
    assert!(dl.text_runs.iter().any(|t| t.text == "Paste"));
    assert!(dl.text_runs.iter().any(|t| t.text == "Cancel"));

    // Confirm button is bottom-right of centered card; cancel is left of it
    let confirm_rect = dl.rects.last().unwrap().rect;
    let cancel_rect = dl.rects[dl.rects.len() - 2].rect;
    assert_eq!(
        ui.hit_test_confirm_dialog(
            confirm_rect[0] + confirm_rect[2] * 0.5,
            confirm_rect[1] + confirm_rect[3] * 0.5
        ),
        Some(ConfirmDialogHit::Confirm)
    );
    assert_eq!(
        ui.hit_test_confirm_dialog(
            cancel_rect[0] + cancel_rect[2] * 0.5,
            cancel_rect[1] + cancel_rect[3] * 0.5
        ),
        Some(ConfirmDialogHit::Cancel)
    );
    assert_eq!(ui.hit_test_confirm_dialog(5.0, 5.0), Some(ConfirmDialogHit::Outside));

    // Toggle focus to Cancel and hit Enter
    ui.confirm_dialog.as_mut().unwrap().toggle_selection();
    assert_eq!(
        ui.confirm_dialog_enter(),
        Some((ConfirmDialogHit::Cancel, ConfirmDialogAction::PasteUnsafe))
    );
    assert!(ui.hit_test_confirm_dialog(5.0, 5.0).is_none());

    // Close surface dialog with Esc
    ui.show_confirm_dialog(ConfirmDialog::close_surface());
    assert_eq!(ui.confirm_dialog_escape(), Some(ConfirmDialogAction::CloseSurface));
    assert!(ui.confirm_dialog.is_none());

    // Timed status toast auto-clears via step_animations
    ui.show_toast("Copied 42 bytes", 0.5);
    let dl_toast = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_toast.text_runs.iter().any(|t| t.text == "Copied 42 bytes"));
    assert!(ui.step_animations(0.3));
    assert!(ui.status_toast.is_some());
    assert!(!ui.step_animations(0.25));
    assert!(ui.status_toast.is_none());

    // Directly assigned status_toast remains visible indefinitely
    ui.status_toast = Some("Sticky".into());
    assert!(!ui.step_animations(5.0));
    assert_eq!(ui.status_toast.as_deref(), Some("Sticky"));
}

#[test]
fn asymmetric_padding_and_padding_balance_distribute_remainder_symmetrically() {
    let pad = compute_balanced_padding(
        800.0,
        600.0,
        1.0,
        (4.0, 12.0, 6.0, 10.0),
        Some((9.0, 19.0)),
        true,
    );
    // inner_w = 800 - 16 = 784; 784 % 9 = 1 -> +0.5 left, +0.5 right
    assert!((pad.left - 4.5).abs() < 0.001);
    assert!((pad.right - 12.5).abs() < 0.001);
    // inner_h = 600 - 16 = 584; 584 % 19 = 14 -> +7.0 top, +7.0 bottom
    assert!((pad.top - 13.0).abs() < 0.001);
    assert!((pad.bottom - 17.0).abs() < 0.001);

    let ui = UiState::new(false);
    let theme = Theme::default();
    let dl = ui.build_draw_list_ex(
        800.0,
        600.0,
        1.0,
        &theme,
        (4.0, 12.0, 6.0, 10.0),
        Some((9.0, 19.0)),
        true,
    );
    let vp = dl.pane_viewports[0];
    assert!((vp.x - 4.5).abs() < 0.001);
    assert!((vp.y - 13.0).abs() < 0.001);
    assert!((vp.w - 783.0).abs() < 0.001); // exact multiple of 9
    assert!((vp.h - 570.0).abs() < 0.001); // exact multiple of 19
}

#[test]
fn tab_move_position_preserve_zoom_and_sash_drag_work() {
    let mut ws = WorkspaceLayout::new();
    let p1 = ws.active_pane();
    // Tab order: [Shell(p1)]
    let p_end = ws.new_tab_at_position("End", false);
    // Tab order: [Shell, End], active = 1
    ws.select_tab(0);
    let p_mid = ws.new_tab_at_position("Mid", true);
    // Inserted immediately after active tab 0 -> [Shell, Mid, End], active = 1
    let titles: Vec<&str> = ws.tabs.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, vec!["Shell", "Mid", "End"]);
    assert_eq!(ws.active_pane(), p_mid);

    // Move tab right -> [Shell, End, Mid], active = 2; wrap right -> [Mid, Shell, End], active = 0
    assert_eq!(ws.move_tab(1), 2);
    assert_eq!(ws.move_tab(1), 0);
    let titles_moved: Vec<&str> = ws.tabs.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles_moved, vec!["Mid", "Shell", "End"]);
    // Move left wraps back to index 2
    assert_eq!(ws.move_tab(-1), 2);
    assert_ne!(p1, p_end);

    // split_preserve_zoom keeps zoom active across focus_direction and focus_cycle_split
    ws.select_tab(1); // Shell
    let s1 = ws.active_pane();
    let s2 = ws.split_active(SplitAxis::Horizontal);
    let s3 = ws.split_active(SplitAxis::Vertical);
    ws.split_preserve_zoom = true;
    assert!(ws.toggle_zoom_split());
    assert_eq!(ws.active_tab().zoomed_pane, Some(s3));

    assert_eq!(ws.focus_direction(FocusDir::Left, 1000.0, 600.0), Some(s1));
    assert_eq!(ws.active_tab().zoomed_pane, Some(s1));

    assert_eq!(ws.focus_cycle_split(1), Some(s2));
    assert_eq!(ws.active_tab().zoomed_pane, Some(s2));

    // Unzoom and drag both outer horizontal sash (0) and nested vertical sash (1)
    assert!(!ws.toggle_zoom_split());
    let (_, sashes) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    assert_eq!(sashes.len(), 2);
    assert!(ws.set_split_ratio_at_sash(0, 700.0, 300.0));
    assert!(ws.set_split_ratio_at_sash(1, 800.0, 180.0));
    let (vps, _) = ws.compute_active_layout(0.0, 0.0, 1000.0, 600.0, 2.0);
    let vp_s1 = vps.iter().find(|v| v.pane_id == s1).unwrap();
    let vp_s2 = vps.iter().find(|v| v.pane_id == s2).unwrap();
    assert!((vp_s1.w - 698.6).abs() < 1.5);
    assert!((vp_s2.h - 179.4).abs() < 1.5);
    assert!(!ws.set_split_ratio_at_sash(9, 100.0, 100.0));
}

#[test]
fn tab_bar_sash_tab_overview_and_search_bar_hit_tests_work() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();
    ui.layout.new_tab("Docs");
    ui.layout.new_tab("Logs");
    ui.layout.select_tab(0);
    ui.layout.split_active(SplitAxis::Horizontal);
    ui.search_bar.open_bar();

    let dl = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(dl.pane_viewports.len(), 2);

    // Click second tab pill
    assert_eq!(ui.hit_test_tab(250.0, 16.0), Some(1));
    assert_eq!(ui.hit_test_tab(450.0, 16.0), Some(2));
    assert_eq!(ui.hit_test_tab(450.0, 80.0), None);

    // Hit-test horizontal sash between panes
    let sash_x = dl.pane_viewports[0].x + dl.pane_viewports[0].w + 1.0;
    assert_eq!(ui.hit_test_sash(sash_x, 300.0), Some(0));
    assert_eq!(ui.hit_test_sash(100.0, 300.0), None);

    // Hit-test search bar [.*] and [Aa] toggles
    let bx = 900.0 - 380.0 - 14.0;
    let by = 32.0 + 8.0;
    assert_eq!(ui.hit_test_search_bar(bx + 20.0, by + 18.0), Some(SearchBarHit::ToggleRegex));
    assert_eq!(
        ui.hit_test_search_bar(bx + 60.0, by + 18.0),
        Some(SearchBarHit::ToggleCaseSensitive)
    );
    assert_eq!(ui.hit_test_search_bar(bx + 200.0, by + 18.0), Some(SearchBarHit::Input));
    ui.search_bar.toggle_regex();
    ui.search_bar.toggle_case_sensitive();
    assert!(ui.search_bar.use_regex);
    assert!(ui.search_bar.case_insensitive);

    // Tab overview open, keyboard move, click hit-test, and accept
    ui.toggle_tab_overview();
    assert!(ui.tab_overview.open);
    ui.tab_overview_move(1);
    assert_eq!(ui.tab_overview.selected, 1);
    let dl_ov = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_ov.text_runs.iter().any(|t| t.text.contains("Tab Overview (3)")));
    // Locate card rects right after backdrop + panel (last 3 rects)
    let card_rects = &dl_ov.rects[dl_ov.rects.len() - 3..];
    for (idx, inst) in card_rects.iter().enumerate() {
        assert_eq!(
            ui.hit_test_tab_overview(
                inst.rect[0] + inst.rect[2] * 0.5,
                inst.rect[1] + inst.rect[3] * 0.5
            ),
            Some(idx)
        );
    }
    assert_eq!(ui.tab_overview_accept(), Some(1));
    assert_eq!(ui.layout.active_tab, 1);
    assert!(!ui.tab_overview.open);
}

#[test]
fn palette_supports_ghostty_entries_and_custom_injection() {
    assert_eq!(GHOSTTY_PALETTE_ENTRIES.len(), 91);

    let parsed = CustomPaletteEntry::parse_ghostty_entry(
        r#"title:"Run \"Unit\" Tests",description:"Execute cargo test",action:"text:cargo test\n""#,
    )
    .expect("valid spec");
    assert_eq!(parsed.title, r#"Run "Unit" Tests"#);
    assert_eq!(parsed.description, "Execute cargo test");
    assert_eq!(parsed.action, "text:cargo test\n");
    assert!(CustomPaletteEntry::parse_ghostty_entry("description:\"missing title\"").is_none());

    let mut ui = UiState::new(false);
    let theme = Theme::default();
    ui.palette.toggle();
    assert!(ui.palette.add_custom_entry_spec(
        r#"title:"Deploy Staging",description:"Trigger deploy",action:"text:make deploy""#
    ));
    ui.palette.query = "deploy staging".into();

    let hits = ui.palette.filtered_items();
    assert!(!hits.is_empty());
    assert!(matches!(hits[0].1.command, PaletteCommand::Custom(_)));

    // Draw list reflects unified list when custom entries exist
    let dl = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl.text_runs.iter().any(|t| t.text == "Deploy Staging"));

    assert_eq!(
        ui.palette.accept_command(),
        Some(PaletteCommand::Custom(CustomPaletteEntry {
            title: "Deploy Staging".into(),
            description: "Trigger deploy".into(),
            action: "text:make deploy".into(),
        }))
    );

    // Ghostty entry lookup works via filtered_items
    ui.palette.toggle();
    ui.palette.query = "toggle tab overview".into();
    let g_hits = ui.palette.filtered_items();
    assert!(matches!(
        g_hits[0].1.command,
        PaletteCommand::Ghostty {
            action: "toggle_tab_overview",
            ..
        }
    ));

    // Command palette deduplicates overlapping builtin/Ghostty entries (no Split Right (Horizontal)).
    ui.palette.query = "split".into();
    let split_labels: Vec<String> = ui
        .palette
        .filtered_items()
        .into_iter()
        .map(|(_, item)| item.label)
        .collect();
    assert!(split_labels.iter().any(|l| l == "Split Right"));
    assert!(!split_labels.iter().any(|l| l.contains("Horizontal")));
}

#[test]
fn tab_titles_truncate_and_overlays_render_opaque() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();
    ui.layout.tabs[0].title = "corrin@very-long-macbook-pro-hostname:~/projects/phantom".into();
    ui.layout.new_tab("second-very-long-tab-title-here");
    ui.palette.toggle();
    ui.palette.show_all_entries = true;
    ui.palette.query = "split".into();
    ui.search_bar.open_bar();
    ui.inspector_open = true;
    ui.inspector_lines = vec!["line".into()];

    let dl = ui.build_draw_list(600.0, 420.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl.text_runs.iter().any(|t| t.text.starts_with("1: ") && t.text.ends_with('…')));
    // Overlay cards (tab strip, search bar, palette, inspector) must use opaque alpha=255.
    let ui_surface_fills: Vec<u8> = dl
        .rects
        .iter()
        .filter(|r| (r.fill_rgba & 0x00ff_ffff) == (theme.ui_surface.to_rgba_u32(0) & 0x00ff_ffff))
        .map(|r| (r.fill_rgba >> 24) as u8)
        .collect();
    assert!(!ui_surface_fills.is_empty());
    assert!(ui_surface_fills.iter().all(|&a| a == 255));
}

#[test]
fn palette_and_switcher_scroll_window_scrollbar_and_hit_test() {
    use phantom_ui::OverlayListHit;
    use phantom_ui::switcher::{SwitcherEntry, SwitcherTarget};

    let mut ui = UiState::new(false);
    let theme = Theme::default();
    ui.palette.toggle();
    ui.palette.show_all_entries = true;

    let dl0 = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let vis = ui.overlay_visible_rows();
    assert!((3..=10).contains(&vis));
    let total = ui.palette.filtered_items().len();
    assert!(total > vis);
    assert!(dl0.text_runs.iter().any(|t| t.text.contains("Change Tab Title")));
    assert!(!dl0.text_runs.iter().any(|t| t.text == "Undo"));

    // Arrow navigation past visible rows scrolls the window to reveal later entries.
    for _ in 0..=vis {
        ui.palette.move_selection_items_in_view(1, vis);
    }
    assert_eq!(ui.palette.selected, vis + 1);
    assert_eq!(ui.palette.scroll_offset, 2);
    let dl1 = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(!dl1.text_runs.iter().any(|t| t.text.contains("Change Tab Title")));

    // Wheel-style scroll_items_by clamps at max_offset and keeps selected inside viewport.
    let max_offset = total - vis;
    assert!(ui.palette.scroll_items_by(1000, vis));
    assert_eq!(ui.palette.scroll_offset, max_offset);
    assert!(ui.palette.selected >= max_offset && ui.palette.selected < total);
    let dl_end = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_end.text_runs.iter().any(|t| t.text == "Undo"));
    assert!(!ui.palette.scroll_items_by(5, vis));

    // Page up/down clamps without wrapping.
    let before_page = ui.palette.selected;
    ui.palette.page_selection_items_in_view(-(vis as isize), vis);
    assert_eq!(ui.palette.selected, before_page - vis);
    ui.palette.page_selection_items_in_view(-1000, vis);
    assert_eq!(ui.palette.selected, 0);
    assert_eq!(ui.palette.scroll_offset, 0);
    ui.palette.page_selection_items_in_view(1000, vis);
    assert_eq!(ui.palette.selected, total - 1);
    assert_eq!(ui.palette.scroll_offset, max_offset);

    // Hit-test scrolled rows, scrollbar, card header, and outside dismiss.
    let _ = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let px = (900.0 - 540.0) * 0.5;
    let py = 28.0;
    assert_eq!(ui.hit_test_overlay_list(px + 40.0, py + 16.0), Some(OverlayListHit::Card));
    assert_eq!(
        ui.hit_test_overlay_list(px + 100.0, py + 52.0),
        Some(OverlayListHit::Item(max_offset))
    );
    assert_eq!(ui.hit_test_overlay_list(10.0, 10.0), Some(OverlayListHit::Outside));
    match ui.hit_test_overlay_list(px + 540.0 - 8.0, py + 44.0 + 10.0) {
        Some(OverlayListHit::Scrollbar(target)) => assert!(target <= max_offset),
        other => panic!("expected scrollbar hit, got {other:?}"),
    }

    // Typing and deleting query reset both selected and scroll_offset.
    ui.palette.push_query("u");
    assert_eq!(ui.palette.selected, 0);
    assert_eq!(ui.palette.scroll_offset, 0);
    ui.palette.move_selection_items_in_view(1, vis);
    ui.palette.pop_query();
    assert_eq!(ui.palette.selected, 0);
    assert_eq!(ui.palette.scroll_offset, 0);

    // Session switcher shares the same scroll window and hit-testing.
    ui.palette.open = false;
    let entries: Vec<SwitcherEntry> = (0..15)
        .map(|i| SwitcherEntry {
            label: format!("Host {i:02}"),
            subtitle: "ssh".into(),
            target: SwitcherTarget::LocalPane(phantom_ui::layout::PaneId(i + 1)),
        })
        .collect();
    ui.switcher.open_with(entries);
    let dl_sw = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let sw_vis = ui.overlay_visible_rows();
    assert!(dl_sw.text_runs.iter().any(|t| t.text.starts_with("Host 00")));
    assert!(!dl_sw.text_runs.iter().any(|t| t.text.starts_with("Host 14")));
    assert!(ui.switcher.scroll_by(100, sw_vis));
    assert_eq!(ui.switcher.scroll_offset, 15 - sw_vis);
    let dl_sw_end = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_sw_end.text_runs.iter().any(|t| t.text.starts_with("Host 14")));
    assert_eq!(
        ui.hit_test_overlay_list(px + 100.0, py + 52.0),
        Some(OverlayListHit::Item(15 - sw_vis))
    );
}

#[test]
fn palette_renders_right_aligned_shortcuts_and_mac_query_editing() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();
    ui.palette.toggle();
    ui.palette.show_all_entries = true;
    let mut shortcuts = std::collections::HashMap::new();
    shortcuts.insert("clear_screen".to_owned(), "⌘K".to_owned());
    ui.palette.set_action_shortcuts(shortcuts);

    let dl = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let label_run = dl
        .text_runs
        .iter()
        .find(|t| t.text == "Clear Screen")
        .expect("Clear Screen label");
    let cmd_run = dl
        .text_runs
        .iter()
        .find(|t| t.text == "⌘" && (t.y - label_run.y).abs() < 12.0)
        .expect("⌘ keycap run");
    let key_run = dl
        .text_runs
        .iter()
        .find(|t| t.text == "K" && (t.y - label_run.y).abs() < 12.0)
        .expect("K keycap run");
    assert!(cmd_run.x > label_run.x + 150.0);
    assert!(key_run.x > cmd_run.x);
    assert!(key_run.x < (900.0 + 540.0) * 0.5);
    assert!(dl.rects.iter().any(|r| {
        r.fill_rgba == theme.background.to_rgba_u32(220)
            && r.border_rgba == theme.ui_border.to_rgba_u32(180)
            && cmd_run.x >= r.rect[0]
            && cmd_run.x <= r.rect[0] + r.rect[2]
    }));

    // Query word delete, select-all replacement, clear, and edge jumps.
    ui.palette.push_query("hello world");
    ui.palette.pop_query_word();
    assert_eq!(ui.palette.query, "hello ");
    ui.palette.select_all_query();
    assert!(ui.palette.query_selected_all);
    ui.palette.push_query("split");
    assert_eq!(ui.palette.query, "split");
    assert!(!ui.palette.query_selected_all);
    ui.palette.select_all_query();
    ui.palette.pop_query();
    assert_eq!(ui.palette.query, "");
    assert!(!ui.palette.query_selected_all);

    ui.palette.push_query("temp");
    ui.palette.clear_query();
    assert_eq!(ui.palette.query, "");
    let total = ui.palette.filtered_items().len();
    ui.palette.jump_to_edge_items_in_view(true, 10);
    assert_eq!(ui.palette.selected, total - 1);
    assert_eq!(ui.palette.scroll_offset, total - 10);
    ui.palette.jump_to_edge_items_in_view(false, 10);
    assert_eq!(ui.palette.selected, 0);
    assert_eq!(ui.palette.scroll_offset, 0);
}

#[test]
fn split_shortcut_symbols_handles_mac_and_cross_platform_formats() {
    use phantom_ui::split_shortcut_symbols;

    assert!(split_shortcut_symbols("").is_empty());
    assert!(split_shortcut_symbols("   ").is_empty());
    assert_eq!(split_shortcut_symbols("⌥⇧⌘W"), vec!["⌥", "⇧", "⌘", "W"]);
    assert_eq!(split_shortcut_symbols("⌘K"), vec!["⌘", "K"]);
    assert_eq!(split_shortcut_symbols("⇧⌘,"), vec!["⇧", "⌘", ","]);
    assert_eq!(split_shortcut_symbols("⌘+"), vec!["⌘", "+"]);
    assert_eq!(split_shortcut_symbols("Cmd++"), vec!["Cmd", "+"]);
    assert_eq!(split_shortcut_symbols("Ctrl+Shift+P"), vec!["Ctrl", "Shift", "P"]);
    assert_eq!(split_shortcut_symbols("Ctrl + Shift + +"), vec!["Ctrl", "Shift", "+"]);
    assert_eq!(split_shortcut_symbols("+"), vec!["+"]);
    assert_eq!(split_shortcut_symbols("⌘F12"), vec!["⌘", "F12"]);
}

#[test]
fn palette_ranking_follows_ghostty_priority_order() {
    let pal = CommandPalette {
        show_all_entries: true,
        custom_entries: vec![
            CustomPaletteEntry {
                title: "Zebra Tool".into(),
                description: "alpha exact description match".into(),
                action: "desc_match".into(),
            },
            CustomPaletteEntry {
                title: "A x L x P x H x A".into(),
                description: String::new(),
                action: "fuzzy_match".into(),
            },
            CustomPaletteEntry {
                title: "Run alpha task".into(),
                description: String::new(),
                action: "substring_match".into(),
            },
            CustomPaletteEntry {
                title: "alpha runner".into(),
                description: String::new(),
                action: "prefix_match".into(),
            },
            CustomPaletteEntry {
                title: "alpha".into(),
                description: String::new(),
                action: "exact_match".into(),
            },
        ],
        query: "alpha".into(),
        ..Default::default()
    };

    let ordered_titles: Vec<String> = pal
        .filtered_items()
        .into_iter()
        .map(|(_, item)| item.label)
        .collect();
    assert_eq!(
        &ordered_titles[..5],
        &[
            "alpha",
            "alpha runner",
            "Run alpha task",
            "A x L x P x H x A",
            "Zebra Tool",
        ]
    );
}

#[test]
fn palette_two_line_rows_keycap_pills_and_empty_state() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();
    ui.palette.toggle();

    // Without descriptions -> compact 30px rows.
    let dl_compact = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let compact_card = dl_compact.rects[0].rect;
    let compact_rows = ui.palette.filtered().len().min(10);
    assert!((compact_card[3] - (52.0 + compact_rows as f32 * 30.0)).abs() < 0.5);

    // With descriptions -> 44px two-line rows + muted subtitle + split keycap pills.
    ui.palette.show_all_entries = true;
    ui.palette
        .action_shortcuts
        .insert("clear_screen".into(), "⌥⇧⌘K".into());
    ui.palette.query = "Clear Screen".into();
    let dl_rich = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let rich_card = dl_rich.rects[0].rect;
    let rich_count = ui.palette.filtered_items().len();
    assert!((rich_card[3] - (52.0 + rich_count as f32 * 44.0)).abs() < 0.5);

    let subtitle = dl_rich
        .text_runs
        .iter()
        .find(|t| t.text.contains("Clear the screen and scrollback."))
        .expect("muted subtitle run");
    assert_eq!(subtitle.rgba, theme.foreground.to_rgba_u32(145));

    for sym in ["⌥", "⇧", "⌘", "K"] {
        assert!(dl_rich.text_runs.iter().any(|t| t.text == sym));
    }

    // Empty filtered results render muted "No matching commands".
    ui.palette.query = "zzzz-definitely-no-match-12345".into();
    let dl_empty = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let empty_msg = dl_empty
        .text_runs
        .iter()
        .find(|t| t.text == "No matching commands")
        .expect("empty state message");
    assert_eq!(empty_msg.rgba, theme.foreground.to_rgba_u32(145));
}

#[test]
fn terminal_inspector_four_tabs_scroll_hit_test_and_opacity() {
    use phantom_ui::inspector::MAX_KEYBOARD_LOG;
    use phantom_ui::{InspectorHit, InspectorTab};

    let mut ui = UiState::new(false);
    let theme = Theme::default();

    // Closed inspector does not hit-test.
    assert!(ui.hit_test_inspector(750.0, 100.0).is_none());

    ui.inspector.open = true;
    ui.inspector.screen_lines = (0..40).map(|i| format!("screen line {i:02}")).collect();
    ui.inspector.modes_lines = vec!["alt_screen=false".into(), "bracketed_paste=true".into()];
    for i in 0..(MAX_KEYBOARD_LOG + 10) {
        ui.inspector.push_keyboard_event(format!("key #{i:02}"));
    }
    assert_eq!(ui.inspector.keyboard_log.len(), MAX_KEYBOARD_LOG);
    assert_eq!(ui.inspector.keyboard_log.front().map(String::as_str), Some("key #10"));
    ui.inspector
        .set_vt_log(vec!["CSI 2 J".into(), "OSC 0 ; title".into()]);

    let dl = ui.build_draw_list(900.0, 420.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl.text_runs.iter().any(|t| t.text == "Terminal Inspector"));
    for label in ["Screen", "Modes", "Keyboard", "VT"] {
        assert!(dl.text_runs.iter().any(|t| t.text == label));
    }
    assert!(dl.text_runs.iter().any(|t| t.text == "screen line 00"));
    assert!(!dl.text_runs.iter().any(|t| t.text == "screen line 39"));

    // All ui_surface fills (panel background) remain strictly opaque alpha=255.
    let ui_surface_rgb = theme.ui_surface.to_rgba_u32(0) & 0x00ff_ffff;
    let ui_surface_alphas: Vec<u8> = dl
        .rects
        .iter()
        .filter(|r| (r.fill_rgba & 0x00ff_ffff) == ui_surface_rgb)
        .map(|r| (r.fill_rgba >> 24) as u8)
        .collect();
    assert!(!ui_surface_alphas.is_empty());
    assert!(ui_surface_alphas.iter().all(|&a| a == 255));

    // Scroll down reveals tail lines; proportional scrollbar is present.
    ui.inspector_scroll(100);
    assert!(ui.inspector.scroll_offset > 0);
    let dl_scrolled = ui.build_draw_list(900.0, 420.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_scrolled.text_runs.iter().any(|t| t.text == "screen line 39"));

    // Panel geometry: close button is top-right; 4 tabs sit at y=iy+36..iy+62.
    let panel = dl_scrolled.rects[0].rect;
    let close_rect = dl_scrolled.rects[1].rect;
    assert_eq!(
        ui.hit_test_inspector(
            close_rect[0] + close_rect[2] * 0.5,
            close_rect[1] + close_rect[3] * 0.5
        ),
        Some(InspectorHit::Close)
    );
    let tab_rects = &dl_scrolled.rects[2..6];
    for (idx, expected) in InspectorTab::ALL.into_iter().enumerate() {
        let r = tab_rects[idx].rect;
        assert_eq!(
            ui.hit_test_inspector(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5),
            Some(InspectorHit::Tab(expected))
        );
    }
    assert_eq!(
        ui.hit_test_inspector(panel[0] + 40.0, panel[1] + 150.0),
        Some(InspectorHit::Panel)
    );
    assert_eq!(ui.hit_test_inspector(10.0, 10.0), Some(InspectorHit::Outside));

    // Switching tabs resets scroll offset and swaps active lines.
    ui.inspector.select_tab(InspectorTab::Modes);
    assert_eq!(ui.inspector.scroll_offset, 0);
    assert_eq!(ui.inspector.active_lines(), vec!["alt_screen=false", "bracketed_paste=true"]);
    ui.inspector.select_tab(InspectorTab::TermIo);
    let dl_vt = ui.build_draw_list(900.0, 420.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_vt.text_runs.iter().any(|t| t.text == "CSI 2 J"));

    // Legacy inspector_open HUD continues to render when inspector.open is false.
    ui.inspector.open = false;
    ui.inspector_open = true;
    ui.inspector_lines = vec!["legacy line".into()];
    let dl_legacy = ui.build_draw_list(900.0, 420.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_legacy.text_runs.iter().any(|t| t.text == "legacy line"));
    assert!(ui.hit_test_inspector(panel[0] + 40.0, panel[1] + 150.0).is_none());
}

#[test]
fn explicit_pane_ids_avoid_collisions_after_divergence() {
    use phantom_ui::layout::PaneId;

    let mut ws = WorkspaceLayout::new();
    ws.set_initial_pane_id(PaneId(1));
    assert_eq!(ws.active_pane(), PaneId(1));

    // Simulate another window having consumed PaneId(2) before splitting here.
    let p3 = ws.split_active_dir_with_id(PaneId(3), SplitAxis::Horizontal, false);
    let p4 = ws.split_active_dir_with_id(PaneId(4), SplitAxis::Vertical, false);
    assert_eq!(p3, PaneId(3));
    assert_eq!(p4, PaneId(4));

    let (vps, _) = ws.compute_active_layout(0.0, 0.0, 1200.0, 800.0, 2.0);
    assert_eq!(vps.len(), 3);
    let mut ids: Vec<u64> = vps.iter().map(|v| v.pane_id.0).collect();
    ids.sort();
    assert_eq!(ids, vec![1, 3, 4]);
    for i in 0..vps.len() {
        for j in (i + 1)..vps.len() {
            let a = vps[i];
            let b = vps[j];
            let overlaps = a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
            assert!(!overlaps, "viewports {a:?} and {b:?} overlap");
        }
    }

    // new_tab_with_id keeps IDs distinct even with gaps.
    let p9 = ws.new_tab_with_id(PaneId(9), "Tab 2", false);
    assert_eq!(p9, PaneId(9));
    assert_eq!(ws.active_pane(), PaneId(9));
}

#[test]
fn scrollbar_drag_clamps_outside_track_and_snaps_scroll_spring() {
    let mut ui = UiState::new(false);
    let theme = Theme::default();
    let p1 = ui.layout.active_pane();

    let info = PaneScrollInfo {
        pane_id: p1,
        total_rows: 200,
        visible_rows: 50,
        viewport_scroll: 40,
    };
    ui.set_pane_scroll(info);
    let _ = ui.build_draw_list(800.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let sb = compute_scrollbar_rect(0.0, 0.0, 800.0, 600.0, 1.0, &info).unwrap();

    // Dragging past bottom or top clamps cleanly regardless of horizontal X position.
    assert_eq!(
        ui.scrollbar_target_for(p1, sb.track_y + sb.track_h + 250.0),
        Some(0)
    );
    assert_eq!(ui.scrollbar_target_for(p1, sb.track_y - 250.0), Some(150));

    // Snapping scroll spring zeroes non-zero offset/velocity once.
    let mut sp = Spring::new(-24.0, 28.0);
    sp.velocity = -120.0;
    sp.set_target(0.0);
    ui.scroll_springs.insert(p1, sp);
    assert!(ui.snap_scroll_spring(p1));
    assert_eq!(ui.scroll_offset_for(p1), 0.0);
    assert!(!ui.snap_scroll_spring(p1));

    // Never mode disables scrollbar drag targeting.
    ui.set_scrollbar_mode("never");
    assert_eq!(
        ui.scrollbar_target_for(p1, sb.track_y + sb.track_h + 250.0),
        None
    );
}

#[test]
fn font_palette_entries_and_custom_size_picker_work() {
    use phantom_ui::switcher::{SwitcherEntry, SwitcherTarget};

    let mut ui = UiState::new(false);
    let theme = Theme::default();
    ui.palette.show_all_entries = true;
    ui.palette.query = "font".into();
    let labels: Vec<String> = ui
        .palette
        .filtered_items()
        .into_iter()
        .map(|(_, item)| item.label)
        .collect();
    assert!(labels.iter().any(|l| l == "Select Font Family…"));
    assert!(labels.iter().any(|l| l == "Set Font Size…"));

    let entries = vec![
        SwitcherEntry {
            label: "13 pt".into(),
            subtitle: "".into(),
            target: SwitcherTarget::FontSize(13.0),
        },
        SwitcherEntry {
            label: "14 pt".into(),
            subtitle: "Current default".into(),
            target: SwitcherTarget::FontSize(14.0),
        },
    ];
    ui.switcher
        .open_with_prompt("Font Size (pt): ", entries, 1, true);
    assert_eq!(ui.switcher.selected, 1);

    let dl = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl.text_runs.iter().any(|t| t.text.starts_with("Font Size (pt): ")));
    assert!(dl.text_runs.iter().any(|t| t.text == "13 pt"));
    assert!(dl.text_runs.iter().any(|t| t.text == "14 pt — Current default"));

    // Custom fractional size & suffix work.
    ui.switcher.push_query("13.5");
    let custom = ui.switcher.filtered();
    assert_eq!(custom[0].label, "13.5 pt");
    assert!(matches!(custom[0].target, SwitcherTarget::FontSize(x) if (x - 13.5).abs() < 0.01));
    assert!(matches!(ui.switcher.accept(), Some(SwitcherTarget::FontSize(x)) if (x - 13.5).abs() < 0.01));

    ui.switcher.open = true;
    ui.switcher.clear_query();
    ui.switcher.push_query("17 pt");
    assert!(matches!(ui.switcher.accept(), Some(SwitcherTarget::FontSize(x)) if (x - 17.0).abs() < 0.01));

    // Existing preset "14" does not duplicate a custom row.
    ui.switcher.open = true;
    ui.switcher.clear_query();
    ui.switcher.push_query("14");
    let hits_14 = ui.switcher.filtered();
    assert_eq!(hits_14.len(), 1);
    assert_eq!(hits_14[0].subtitle, "Current default");

    // Out-of-range sizes do not create custom rows.
    for bad in ["2", "200"] {
        ui.switcher.clear_query();
        ui.switcher.push_query(bad);
        assert!(
            !ui.switcher
                .filtered()
                .iter()
                .any(|e| e.subtitle == "Custom size"),
            "unexpected custom size row for {bad}"
        );
    }
    let dl_empty = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_empty.text_runs.iter().any(|t| t.text == "No matching entries"));
}

#[test]
fn chrome_tab_bar_hit_tests_reorder_close_and_context_menu() {
    use phantom_ui::layout::PaneId;
    use phantom_ui::{TabBarHit, TabContextAction, TabContextMenuHit};

    let mut ui = UiState::new(false);
    let theme = Theme::default();
    let p0 = ui.layout.active_pane();
    ui.layout.tabs[0].title = "One".into();
    let p1 = ui.layout.new_tab("Two");
    let p2 = ui.layout.new_tab("Three");
    ui.layout.select_tab(1);

    let dl = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    let t0 = ui.tab_rect(0).unwrap();
    let t1 = ui.tab_rect(1).unwrap();
    let t2 = ui.tab_rect(2).unwrap();

    // Hit-test tabs, close buttons, '+' button, empty strip, and below strip.
    assert_eq!(ui.hit_test_tab_bar(t0.0 + 12.0, t0.1 + 10.0), Some(TabBarHit::Tab(0)));
    assert_eq!(
        ui.hit_test_tab_bar(t1.0 + t1.2 - 12.0, t1.1 + 12.0),
        Some(TabBarHit::Close(1))
    );
    assert_eq!(
        ui.hit_test_tab_bar(t2.0 + t2.2 + 16.0, 16.0),
        Some(TabBarHit::NewTab)
    );
    assert_eq!(ui.hit_test_tab_bar(850.0, 16.0), Some(TabBarHit::EmptyStrip));
    assert_eq!(ui.hit_test_tab_bar(100.0, 80.0), None);
    assert_eq!(ui.tab_drop_index(t0.0 + 10.0), Some(0));
    assert_eq!(ui.tab_drop_index(t2.0 + t2.2 - 10.0), Some(2));

    // Opaque ui_surface invariant holds with Chrome tab strip.
    for r in &dl.rects {
        if (r.fill_rgba & 0x00ff_ffff) == (theme.ui_surface.to_rgba_u32(0) & 0x00ff_ffff) {
            assert_eq!((r.fill_rgba >> 24) as u8, 255);
        }
    }

    // move_tab_to moves active tab and inactive tab across active while tracking active_tab.
    assert_eq!(ui.layout.move_tab_to(1, 2), 2);
    assert_eq!(ui.layout.active_tab, 2);
    assert_eq!(ui.layout.active_pane(), p1);
    let titles: Vec<&str> = ui.layout.tabs.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, vec!["One", "Three", "Two"]);

    assert_eq!(ui.layout.move_tab_to(0, 2), 2);
    assert_eq!(ui.layout.active_tab, 1);
    assert_eq!(ui.layout.active_pane(), p1);
    let titles2: Vec<&str> = ui.layout.tabs.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles2, vec!["Three", "Two", "One"]);

    // Context menu on last tab disables CloseTabsToRight and keeps other actions enabled.
    ui.open_tab_context_menu(2, 880.0, 28.0);
    let dl_menu = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(dl_menu.text_runs.iter().any(|t| t.text == "Close Tabs to the Right"));
    for r in &dl_menu.rects {
        if (r.fill_rgba & 0x00ff_ffff) == (theme.ui_surface.to_rgba_u32(0) & 0x00ff_ffff) {
            assert_eq!((r.fill_rgba >> 24) as u8, 255);
        }
    }
    // Menu clamped inside right edge of viewport (900px) and closes on keyboard select.
    assert!(ui.move_tab_context_menu_selection(1));
    assert_eq!(
        ui.activate_tab_context_menu_selection(),
        Some((2, TabContextAction::NewTabRight))
    );
    assert!(ui.tab_context_menu.is_none());

    // Re-open menu on last tab and verify clicking outside returns Outside.
    ui.open_tab_context_menu(2, 500.0, 28.0);
    let _ = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert_eq!(ui.hit_test_tab_context_menu(10.0, 500.0), Some(TabContextMenuHit::Outside));
    ui.close_tab_context_menu();

    // close_tab_at closes inactive tab before active while keeping active pane identity.
    let removed = ui.layout.close_tab_at(0).unwrap();
    assert_eq!(removed, vec![p2]);
    assert_eq!(ui.layout.active_tab, 0);
    assert_eq!(ui.layout.active_pane(), p1);
    assert_eq!(ui.layout.close_tab_at(1).unwrap(), vec![p0]);
    assert!(ui.layout.close_tab_at(0).is_none());

    // Single-tab context menu disables Close/Move/Others.
    ui.open_tab_context_menu(0, 100.0, 28.0);
    let _ = ui.build_draw_list(900.0, 600.0, 1.0, &theme, 0.0, 0.0);
    assert!(ui.move_tab_context_menu_selection(1));
    assert_eq!(
        ui.activate_tab_context_menu_selection(),
        Some((0, TabContextAction::NewTabRight))
    );

    // insert_tab_at integrates transferred tab and advances pane ID allocator.
    let p_new = ui.layout.new_tab_at_index_with_id(0, PaneId(42), "Merged");
    assert_eq!(p_new, PaneId(42));
    assert_eq!(ui.layout.tabs[0].title, "Merged");
    assert_eq!(ui.layout.active_pane(), PaneId(42));
    let p_after = ui.layout.new_tab("After");
    assert!(p_after.0 > 42);
}

#[test]
fn restore_dialog_layout_from_parts_switcher_save_and_palette_entries() {
    use phantom_ui::layout::{PaneId, SplitNode, Tab, TabId};
    use phantom_ui::switcher::SwitcherTarget;

    // 1. ConfirmDialog::restore_session singular/plural labels & enter/escape.
    let mut ui = UiState::new(false);
    let single = ConfirmDialog::restore_session(1, 1, 1);
    assert_eq!(single.title, "Restore Previous Session?");
    assert!(single.message.contains("1 window, 1 tab, and 1 pane."));
    assert_eq!(single.action, ConfirmDialogAction::RestoreSession);
    assert_eq!(single.confirm_label, "Restore");
    assert_eq!(single.cancel_label, "Start Fresh");

    let multi = ConfirmDialog::restore_session(2, 3, 6);
    assert!(multi.message.contains("2 windows, 3 tabs, and 6 panes."));
    ui.confirm_dialog = Some(multi);
    assert_eq!(
        ui.confirm_dialog_enter(),
        Some((ConfirmDialogHit::Confirm, ConfirmDialogAction::RestoreSession))
    );
    ui.confirm_dialog = Some(ConfirmDialog::restore_session(2, 3, 6));
    assert_eq!(
        ui.confirm_dialog_escape(),
        Some(ConfirmDialogAction::RestoreSession)
    );

    // 2. WorkspaceLayout::from_parts advances allocators beyond restored IDs.
    let tabs = vec![
        Tab {
            id: TabId(5),
            title: "Editor".into(),
            root: SplitNode::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.35,
                first: Box::new(SplitNode::Leaf(PaneId(10))),
                second: Box::new(SplitNode::Leaf(PaneId(27))),
            },
            active_pane: PaneId(27),
            zoomed_pane: Some(PaneId(27)),
        },
        Tab {
            id: TabId(9),
            title: "Logs".into(),
            root: SplitNode::Leaf(PaneId(14)),
            active_pane: PaneId(14),
            zoomed_pane: None,
        },
    ];
    let mut layout = WorkspaceLayout::from_parts(tabs, 5, 1, 1);
    assert_eq!(layout.active_tab, 1);
    assert_eq!(layout.active_pane(), PaneId(14));
    let new_pane = layout.split_active(SplitAxis::Vertical);
    assert!(new_pane.0 > 27);
    let new_tab_pane = layout.new_tab("Extra");
    assert!(new_tab_pane.0 > new_pane.0);
    assert!(layout.tabs.last().unwrap().id.0 > 9);

    let fallback = WorkspaceLayout::from_parts(Vec::new(), 3, 1, 1);
    assert_eq!(fallback.tabs.len(), 1);
    assert_eq!(fallback.active_tab, 0);

    // 3. SessionSwitcher save-prompt default name, spaces, case-insensitive dedupe, and rename prompts.
    ui.switcher.open_workspace_save_prompt(
        vec![("Backend".into(), "2 windows · 4 panes".into())],
        "Workspace 2",
        "2 windows · 3 tabs · 6 panes",
    );
    let initial_hits = ui.switcher.filtered();
    assert_eq!(initial_hits.len(), 2);
    assert_eq!(initial_hits[0].label, "Save as \"Workspace 2\"");
    assert_eq!(initial_hits[1].label, "Backend");
    assert!(matches!(
        ui.switcher.accept(),
        Some(SwitcherTarget::SaveWorkspaceBundle(ref name)) if name == "Workspace 2"
    ));

    ui.switcher.open_workspace_save_prompt(
        vec![("Backend".into(), "2 windows · 4 panes".into())],
        "Workspace 2",
        "2 windows · 3 tabs · 6 panes",
    );
    ui.switcher.push_query("  My Project  ");
    let hits = ui.switcher.filtered();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].label, "Save as \"My Project\"");
    assert_eq!(hits[0].subtitle, "2 windows · 3 tabs · 6 panes");
    assert!(matches!(
        ui.switcher.accept(),
        Some(SwitcherTarget::SaveWorkspaceBundle(ref name)) if name == "My Project"
    ));

    ui.switcher.open_workspace_save_prompt(
        vec![("Backend".into(), "2 windows · 4 panes".into())],
        "Workspace 2",
        "2 windows · 3 tabs · 6 panes",
    );
    ui.switcher.push_query("backend");
    let dup_hits = ui.switcher.filtered();
    assert_eq!(dup_hits.len(), 1);
    assert_eq!(dup_hits[0].label, "Backend");
    assert!(matches!(
        ui.switcher.accept(),
        Some(SwitcherTarget::SaveWorkspaceBundle(ref name)) if name == "Backend"
    ));

    ui.switcher.open_rename_tab_prompt(1, "Old Tab");
    assert!(ui.switcher.query_selected_all);
    ui.switcher.push_query("Logs Tab");
    assert!(matches!(
        ui.switcher.accept(),
        Some(SwitcherTarget::RenameTab { tab_idx: 1, ref title }) if title == "Logs Tab"
    ));

    ui.switcher.open_rename_terminal_prompt(PaneId(7), "zsh");
    assert!(matches!(
        ui.switcher.accept(),
        Some(SwitcherTarget::RenameTerminal { pane_id: PaneId(7), ref title }) if title == "zsh"
    ));

    ui.switcher.open_rename_window_prompt("Main");
    ui.switcher.clear_query();
    assert_eq!(ui.switcher.filtered()[0].label, "Reset Window Title (Default)");
    assert!(matches!(
        ui.switcher.accept(),
        Some(SwitcherTarget::RenameWindow(ref s)) if s.is_empty()
    ));

    // 4. Palette exposes bundle entries while Ghostty entry count stays 91.
    assert_eq!(GHOSTTY_PALETTE_ENTRIES.len(), 91);
    ui.palette.toggle();
    ui.palette.query = "workspace bundle".into();
    let p_hits = ui.palette.filtered_items();
    let labels: Vec<&str> = p_hits.iter().map(|(_, item)| item.label.as_str()).collect();
    assert!(labels.contains(&"Save Workspace Bundle…"));
    assert!(labels.contains(&"Restore Workspace Bundle…"));
    assert!(p_hits.iter().any(|(_, item)| {
        matches!(
            item.command,
            PaletteCommand::Builtin(PaletteAction::SaveWorkspaceBundle)
        )
    }));
    assert!(p_hits.iter().any(|(_, item)| {
        matches!(
            item.command,
            PaletteCommand::Builtin(PaletteAction::RestoreWorkspaceBundle)
        )
    }));
}
