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
