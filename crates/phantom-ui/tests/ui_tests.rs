use phantom_ui::anim::Spring;
use phantom_ui::layout::{FocusDir, SplitAxis, WorkspaceLayout};
use phantom_ui::palette::{CommandPalette, PaletteAction};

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
