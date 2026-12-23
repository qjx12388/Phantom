#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal, // side-by-side (left | right)
    Vertical,   // stacked (top / bottom)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Debug)]
pub enum SplitNode {
    Leaf(PaneId),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneViewport {
    pub pane_id: PaneId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub focused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SashRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub axis: SplitAxis,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub root: SplitNode,
    pub active_pane: PaneId,
    pub zoomed_pane: Option<PaneId>,
}

impl SplitNode {
    pub fn collect_panes(&self, out: &mut Vec<PaneId>) {
        match self {
            SplitNode::Leaf(id) => out.push(*id),
            SplitNode::Split { first, second, .. } => {
                first.collect_panes(out);
                second.collect_panes(out);
            }
        }
    }

    pub fn contains_pane(&self, target: PaneId) -> bool {
        match self {
            SplitNode::Leaf(id) => *id == target,
            SplitNode::Split { first, second, .. } => {
                first.contains_pane(target) || second.contains_pane(target)
            }
        }
    }

    pub fn split_leaf(&mut self, target: PaneId, new_pane: PaneId, axis: SplitAxis) -> bool {
        self.split_leaf_dir(target, new_pane, axis, false)
    }

    pub fn split_leaf_dir(
        &mut self,
        target: PaneId,
        new_pane: PaneId,
        axis: SplitAxis,
        insert_first: bool,
    ) -> bool {
        match self {
            SplitNode::Leaf(id) if *id == target => {
                let prev = *id;
                let (first, second) = if insert_first {
                    (new_pane, prev)
                } else {
                    (prev, new_pane)
                };
                *self = SplitNode::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(SplitNode::Leaf(first)),
                    second: Box::new(SplitNode::Leaf(second)),
                };
                true
            }
            SplitNode::Leaf(_) => false,
            SplitNode::Split { first, second, .. } => {
                first.split_leaf_dir(target, new_pane, axis, insert_first)
                    || second.split_leaf_dir(target, new_pane, axis, insert_first)
            }
        }
    }

    pub fn equalize(&mut self) {
        if let SplitNode::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            *ratio = 0.5;
            first.equalize();
            second.equalize();
        }
    }

    pub fn resize_divider(&mut self, target: PaneId, dir: FocusDir, delta: f32) -> bool {
        let want_axis = match dir {
            FocusDir::Left | FocusDir::Right => SplitAxis::Horizontal,
            FocusDir::Up | FocusDir::Down => SplitAxis::Vertical,
        };
        let signed = match dir {
            FocusDir::Left | FocusDir::Up => -delta,
            FocusDir::Right | FocusDir::Down => delta,
        };
        match self {
            SplitNode::Leaf(_) => false,
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let in_first = first.contains_pane(target);
                let in_second = second.contains_pane(target);
                if !in_first && !in_second {
                    return false;
                }
                let child_resized = if in_first {
                    first.resize_divider(target, dir, delta)
                } else {
                    second.resize_divider(target, dir, delta)
                };
                if child_resized {
                    return true;
                }
                if *axis == want_axis {
                    *ratio = (*ratio + signed).clamp(0.15, 0.85);
                    return true;
                }
                false
            }
        }
    }

    pub fn remove_leaf(self, target: PaneId) -> (Option<SplitNode>, bool) {
        match self {
            SplitNode::Leaf(id) => {
                if id == target {
                    (None, true)
                } else {
                    (Some(SplitNode::Leaf(id)), false)
                }
            }
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let (first_next, removed_first) = first.remove_leaf(target);
                if removed_first {
                    return match first_next {
                        Some(node) => (
                            Some(SplitNode::Split {
                                axis,
                                ratio,
                                first: Box::new(node),
                                second,
                            }),
                            true,
                        ),
                        None => (Some(*second), true),
                    };
                }
                let (second_next, removed_second) = second.remove_leaf(target);
                if removed_second {
                    return match second_next {
                        Some(node) => (
                            Some(SplitNode::Split {
                                axis,
                                ratio,
                                first: Box::new(match first_next {
                                    Some(n) => n,
                                    None => return (None, true),
                                }),
                                second: Box::new(node),
                            }),
                            true,
                        ),
                        None => (first_next, true),
                    };
                }
                (
                    Some(SplitNode::Split {
                        axis,
                        ratio,
                        first: Box::new(first_next.unwrap()),
                        second: Box::new(second_next.unwrap()),
                    }),
                    false,
                )
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_ratio_at_sash(
        &mut self,
        sash_idx: usize,
        cur_idx: &mut usize,
        mouse_x: f32,
        mouse_y: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        gap: f32,
    ) -> bool {
        match self {
            SplitNode::Leaf(_) => false,
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                if *cur_idx == sash_idx {
                    let next_ratio = match axis {
                        SplitAxis::Horizontal => (mouse_x - x) / (w - gap).max(1.0),
                        SplitAxis::Vertical => (mouse_y - y) / (h - gap).max(1.0),
                    };
                    *ratio = next_ratio.clamp(0.15, 0.85);
                    return true;
                }
                *cur_idx += 1;
                let r = ratio.clamp(0.15, 0.85);
                match axis {
                    SplitAxis::Horizontal => {
                        let w1 = ((w - gap) * r).max(1.0);
                        let x2 = x + w1 + gap;
                        let w2 = (w - w1 - gap).max(1.0);
                        first.set_ratio_at_sash(sash_idx, cur_idx, mouse_x, mouse_y, x, y, w1, h, gap)
                            || second.set_ratio_at_sash(
                                sash_idx, cur_idx, mouse_x, mouse_y, x2, y, w2, h, gap,
                            )
                    }
                    SplitAxis::Vertical => {
                        let h1 = ((h - gap) * r).max(1.0);
                        let y2 = y + h1 + gap;
                        let h2 = (h - h1 - gap).max(1.0);
                        first.set_ratio_at_sash(sash_idx, cur_idx, mouse_x, mouse_y, x, y, w, h1, gap)
                            || second.set_ratio_at_sash(
                                sash_idx, cur_idx, mouse_x, mouse_y, x, y2, w, h2, gap,
                            )
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn layout(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        gap: f32,
        active: PaneId,
        panes: &mut Vec<PaneViewport>,
        sashes: &mut Vec<SashRect>,
    ) {
        match self {
            SplitNode::Leaf(id) => {
                panes.push(PaneViewport {
                    pane_id: *id,
                    x,
                    y,
                    w: w.max(0.0),
                    h: h.max(0.0),
                    focused: *id == active,
                });
            }
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let r = ratio.clamp(0.15, 0.85);
                match axis {
                    SplitAxis::Horizontal => {
                        let w1 = ((w - gap) * r).max(1.0);
                        let sx = x + w1;
                        let x2 = sx + gap;
                        let w2 = (w - w1 - gap).max(1.0);
                        sashes.push(SashRect {
                            x: sx,
                            y,
                            w: gap,
                            h,
                            axis: *axis,
                        });
                        first.layout(x, y, w1, h, gap, active, panes, sashes);
                        second.layout(x2, y, w2, h, gap, active, panes, sashes);
                    }
                    SplitAxis::Vertical => {
                        let h1 = ((h - gap) * r).max(1.0);
                        let sy = y + h1;
                        let y2 = sy + gap;
                        let h2 = (h - h1 - gap).max(1.0);
                        sashes.push(SashRect {
                            x,
                            y: sy,
                            w,
                            h: gap,
                            axis: *axis,
                        });
                        first.layout(x, y, w, h1, gap, active, panes, sashes);
                        second.layout(x, y2, w, h2, gap, active, panes, sashes);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct LayoutBounds {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    gap: f32,
}

pub struct WorkspaceLayout {
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub split_preserve_zoom: bool,
    next_pane_id: u64,
    next_tab_id: u64,
    last_bounds: std::sync::Mutex<Option<LayoutBounds>>,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceLayout {
    pub fn new() -> Self {
        let first_pane = PaneId(1);
        let first_tab = Tab {
            id: TabId(1),
            title: "Shell".into(),
            root: SplitNode::Leaf(first_pane),
            active_pane: first_pane,
            zoomed_pane: None,
        };
        Self {
            tabs: vec![first_tab],
            active_tab: 0,
            split_preserve_zoom: false,
            next_pane_id: 2,
            next_tab_id: 2,
            last_bounds: std::sync::Mutex::new(None),
        }
    }

    pub fn from_parts(
        tabs: Vec<Tab>,
        active_tab: usize,
        next_pane_id: u64,
        next_tab_id: u64,
    ) -> Self {
        if tabs.is_empty() {
            return Self::new();
        }
        let mut max_pane_id = 0u64;
        let mut max_tab_id = 0u64;
        let mut ids = Vec::new();
        for tab in &tabs {
            max_tab_id = max_tab_id.max(tab.id.0);
            ids.clear();
            tab.root.collect_panes(&mut ids);
            for pid in &ids {
                max_pane_id = max_pane_id.max(pid.0);
            }
            max_pane_id = max_pane_id.max(tab.active_pane.0);
            if let Some(zp) = tab.zoomed_pane {
                max_pane_id = max_pane_id.max(zp.0);
            }
        }
        let active_tab = active_tab.min(tabs.len() - 1);
        Self {
            tabs,
            active_tab,
            split_preserve_zoom: false,
            next_pane_id: next_pane_id.max(max_pane_id.saturating_add(1)),
            next_tab_id: next_tab_id.max(max_tab_id.saturating_add(1)),
            last_bounds: std::sync::Mutex::new(None),
        }
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active_tab]
    }

    pub fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active_tab]
    }

    pub fn active_pane(&self) -> PaneId {
        self.active_tab().active_pane
    }

    pub fn set_initial_pane_id(&mut self, pane_id: PaneId) {
        if let Some(tab) = self.tabs.first_mut()
            && matches!(tab.root, SplitNode::Leaf(_))
        {
            tab.root = SplitNode::Leaf(pane_id);
            tab.active_pane = pane_id;
            if tab.zoomed_pane.is_some() {
                tab.zoomed_pane = Some(pane_id);
            }
        }
        self.next_pane_id = self.next_pane_id.max(pane_id.0 + 1);
    }

    pub fn new_tab(&mut self, title: impl Into<String>) -> PaneId {
        self.new_tab_at_position(title, false)
    }

    pub fn new_tab_at_position(&mut self, title: impl Into<String>, at_current: bool) -> PaneId {
        let pane_id = PaneId(self.next_pane_id);
        self.new_tab_with_id(pane_id, title, at_current)
    }

    pub fn new_tab_with_id(
        &mut self,
        pane_id: PaneId,
        title: impl Into<String>,
        at_current: bool,
    ) -> PaneId {
        self.next_pane_id = self.next_pane_id.max(pane_id.0 + 1);
        let tab_id = TabId(self.next_tab_id);
        self.next_tab_id += 1;
        let tab = Tab {
            id: tab_id,
            title: title.into(),
            root: SplitNode::Leaf(pane_id),
            active_pane: pane_id,
            zoomed_pane: None,
        };
        if at_current && !self.tabs.is_empty() {
            let insert_idx = (self.active_tab + 1).min(self.tabs.len());
            self.tabs.insert(insert_idx, tab);
            self.active_tab = insert_idx;
        } else {
            self.tabs.push(tab);
            self.active_tab = self.tabs.len() - 1;
        }
        pane_id
    }

    pub fn move_tab(&mut self, delta: isize) -> usize {
        let len = self.tabs.len();
        if len <= 1 || delta == 0 {
            return self.active_tab;
        }
        let target = (self.active_tab as isize + delta).rem_euclid(len as isize) as usize;
        self.move_tab_to(self.active_tab, target)
    }

    pub fn move_tab_to(&mut self, from: usize, to: usize) -> usize {
        let len = self.tabs.len();
        if from >= len || to >= len || from == to {
            return self.active_tab;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if self.active_tab == from {
            self.active_tab = to;
        } else if from < self.active_tab && self.active_tab <= to {
            self.active_tab -= 1;
        } else if to <= self.active_tab && self.active_tab < from {
            self.active_tab += 1;
        }
        to
    }

    pub fn insert_tab_at(&mut self, idx: usize, tab: Tab) -> usize {
        let mut ids = Vec::new();
        tab.root.collect_panes(&mut ids);
        for pid in ids {
            self.next_pane_id = self.next_pane_id.max(pid.0 + 1);
        }
        self.next_tab_id = self.next_tab_id.max(tab.id.0 + 1);
        let insert_idx = idx.min(self.tabs.len());
        self.tabs.insert(insert_idx, tab);
        self.active_tab = insert_idx;
        insert_idx
    }

    pub fn new_tab_at_index_with_id(
        &mut self,
        insert_idx: usize,
        pane_id: PaneId,
        title: impl Into<String>,
    ) -> PaneId {
        self.next_pane_id = self.next_pane_id.max(pane_id.0 + 1);
        let tab_id = TabId(self.next_tab_id);
        self.next_tab_id += 1;
        let tab = Tab {
            id: tab_id,
            title: title.into(),
            root: SplitNode::Leaf(pane_id),
            active_pane: pane_id,
            zoomed_pane: None,
        };
        let pos = insert_idx.min(self.tabs.len());
        self.tabs.insert(pos, tab);
        self.active_tab = pos;
        pane_id
    }

    pub fn split_active(&mut self, axis: SplitAxis) -> PaneId {
        self.split_active_dir(axis, false)
    }

    pub fn split_active_dir(&mut self, axis: SplitAxis, insert_first: bool) -> PaneId {
        let new_id = PaneId(self.next_pane_id);
        self.split_active_dir_with_id(new_id, axis, insert_first)
    }

    pub fn split_active_dir_with_id(
        &mut self,
        pane_id: PaneId,
        axis: SplitAxis,
        insert_first: bool,
    ) -> PaneId {
        self.next_pane_id = self.next_pane_id.max(pane_id.0 + 1);
        let tab = self.active_tab_mut();
        tab.zoomed_pane = None;
        let target = tab.active_pane;
        tab.root.split_leaf_dir(target, pane_id, axis, insert_first);
        tab.active_pane = pane_id;
        pane_id
    }

    pub fn toggle_zoom_split(&mut self) -> bool {
        let tab = self.active_tab_mut();
        let mut panes = Vec::new();
        tab.root.collect_panes(&mut panes);
        if panes.len() <= 1 {
            tab.zoomed_pane = None;
            return false;
        }
        if tab.zoomed_pane.is_some() {
            tab.zoomed_pane = None;
            false
        } else {
            tab.zoomed_pane = Some(tab.active_pane);
            true
        }
    }

    pub fn is_zoomed(&self) -> bool {
        self.active_tab().zoomed_pane.is_some()
    }

    pub fn equalize_splits(&mut self) {
        self.active_tab_mut().root.equalize();
    }

    pub fn resize_active_split(&mut self, dir: FocusDir, delta: f32) -> bool {
        let tab = self.active_tab_mut();
        let target = tab.active_pane;
        tab.root.resize_divider(target, dir, delta)
    }

    pub fn set_split_ratio_at_sash(&mut self, sash_idx: usize, mouse_x: f32, mouse_y: f32) -> bool {
        let Some(bounds) = *self.last_bounds.lock().unwrap_or_else(|e| e.into_inner()) else {
            return false;
        };
        self.set_split_ratio_at_sash_in_bounds(
            sash_idx,
            mouse_x,
            mouse_y,
            bounds.x,
            bounds.y,
            bounds.w,
            bounds.h,
            bounds.gap,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_split_ratio_at_sash_in_bounds(
        &mut self,
        sash_idx: usize,
        mouse_x: f32,
        mouse_y: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        gap: f32,
    ) -> bool {
        let tab = self.active_tab_mut();
        if let Some(zoomed) = tab.zoomed_pane
            && tab.root.contains_pane(zoomed)
        {
            return false;
        }
        let mut cur_idx = 0;
        tab.root
            .set_ratio_at_sash(sash_idx, &mut cur_idx, mouse_x, mouse_y, x, y, w, h, gap)
    }

    pub fn focus_cycle_split(&mut self, delta: isize) -> Option<PaneId> {
        let preserve_zoom = self.split_preserve_zoom;
        let tab = self.active_tab_mut();
        let mut panes = Vec::new();
        tab.root.collect_panes(&mut panes);
        if panes.len() <= 1 {
            return None;
        }
        let cur_idx = panes
            .iter()
            .position(|&id| id == tab.active_pane)
            .unwrap_or(0);
        let next_idx = (cur_idx as isize + delta).rem_euclid(panes.len() as isize) as usize;
        let next = panes[next_idx];
        if preserve_zoom && tab.zoomed_pane.is_some() {
            tab.zoomed_pane = Some(next);
        } else {
            tab.zoomed_pane = None;
        }
        tab.active_pane = next;
        Some(next)
    }

    pub fn close_active_tab(&mut self) -> Option<Vec<PaneId>> {
        self.close_tab_at(self.active_tab)
    }

    pub fn close_tab_at(&mut self, idx: usize) -> Option<Vec<PaneId>> {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(idx);
        if idx < self.active_tab {
            self.active_tab -= 1;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        let mut removed = Vec::new();
        tab.root.collect_panes(&mut removed);
        Some(removed)
    }

    pub fn close_pane(&mut self, target: PaneId) -> bool {
        let tabs_len = self.tabs.len();
        if let Some((idx, tab)) = self.tabs.iter_mut().enumerate().find(|(_, t)| {
            let mut v = Vec::new();
            t.root.collect_panes(&mut v);
            v.contains(&target)
        }) {
            let old_root = core::mem::replace(&mut tab.root, SplitNode::Leaf(PaneId(0)));
            let (next_root, _) = old_root.remove_leaf(target);
            match next_root {
                Some(root) => {
                    tab.root = root;
                    let mut v = Vec::new();
                    tab.root.collect_panes(&mut v);
                    if tab.zoomed_pane == Some(target) || v.len() <= 1 {
                        tab.zoomed_pane = None;
                    }
                    if tab.active_pane == target
                        && let Some(&first) = v.first()
                    {
                        tab.active_pane = first;
                    }
                    true
                }
                None => {
                    if tabs_len <= 1 {
                        // Last pane in last tab: signal app to exit cleanly.
                        tab.root = SplitNode::Leaf(target);
                        false
                    } else {
                        self.tabs.remove(idx);
                        if self.active_tab >= self.tabs.len() {
                            self.active_tab = self.tabs.len() - 1;
                        }
                        true
                    }
                }
            }
        } else {
            false
        }
    }

    pub fn select_tab(&mut self, idx: usize) {
        if idx < self.tabs.len() {
            self.active_tab = idx;
        }
    }

    pub fn next_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active_tab = (self.active_tab + 1) % self.tabs.len();
        }
    }

    pub fn prev_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active_tab = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
        }
    }

    pub fn compute_active_layout(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        gap: f32,
    ) -> (Vec<PaneViewport>, Vec<SashRect>) {
        *self.last_bounds.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(LayoutBounds { x, y, w, h, gap });
        let tab = self.active_tab();
        if let Some(zoomed) = tab.zoomed_pane
            && tab.root.contains_pane(zoomed)
        {
            return (
                vec![PaneViewport {
                    pane_id: zoomed,
                    x,
                    y,
                    w: w.max(0.0),
                    h: h.max(0.0),
                    focused: zoomed == tab.active_pane,
                }],
                Vec::new(),
            );
        }
        let mut panes = Vec::new();
        let mut sashes = Vec::new();
        tab.root
            .layout(x, y, w, h, gap, tab.active_pane, &mut panes, &mut sashes);
        (panes, sashes)
    }

    pub fn focus_direction(&mut self, dir: FocusDir, w: f32, h: f32) -> Option<PaneId> {
        let tab = self.active_tab();
        let mut panes = Vec::new();
        let mut sashes = Vec::new();
        tab.root
            .layout(0.0, 0.0, w, h, 2.0, tab.active_pane, &mut panes, &mut sashes);
        let cur = panes.iter().find(|p| p.focused)?;
        let cx = cur.x + cur.w * 0.5;
        let cy = cur.y + cur.h * 0.5;

        let best = panes
            .iter()
            .filter(|p| p.pane_id != cur.pane_id)
            .filter(|p| {
                let px = p.x + p.w * 0.5;
                let py = p.y + p.h * 0.5;
                match dir {
                    FocusDir::Left => px < cx - 1.0,
                    FocusDir::Right => px > cx + 1.0,
                    FocusDir::Up => py < cy - 1.0,
                    FocusDir::Down => py > cy + 1.0,
                }
            })
            .min_by(|a, b| {
                let da = (a.x + a.w * 0.5 - cx).powi(2) + (a.y + a.h * 0.5 - cy).powi(2);
                let db = (b.x + b.w * 0.5 - cx).powi(2) + (b.y + b.h * 0.5 - cy).powi(2);
                da.total_cmp(&db)
            })?;

        let id = best.pane_id;
        let preserve_zoom = self.split_preserve_zoom;
        let tab = self.active_tab_mut();
        if preserve_zoom && tab.zoomed_pane.is_some() {
            tab.zoomed_pane = Some(id);
        } else {
            tab.zoomed_pane = None;
        }
        tab.active_pane = id;
        Some(id)
    }
}
