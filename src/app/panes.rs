//! The editor's panes (F19): a tree of panes like the window's `Tile` (F39), each with its
//! own tabs. The active tab is shown in its pane and each other pane shows its own; a tab
//! dragged to the edge of any pane splits that pane, to the middle of another pane moves
//! there, and a pane left without tabs closes.

use ratatui::layout::{Constraint, Layout, Rect};
use serde::{Deserialize, Serialize};

use super::{App, DropZone, Focus, SplitDirection, TabDrag};

/// The most panes the editor splits into; with 8 leaves a tree is 7 deep at most, so a
/// session's tree is bounded by it too.
pub const MAX_PANES: usize = 8;

/// How the editor is split: a leaf is a pane by its number, in reading order (the first is
/// the top-left one); a split shares its room in halves.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum PaneTree {
    Pane(usize),
    Split {
        direction: SplitDirection,
        first: Box<PaneTree>,
        second: Box<PaneTree>,
    },
}

/// The editor in more than one pane (F19): the tree and the tab on screen in each pane (the
/// active pane shows the active tab instead).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid {
    pub tree: PaneTree,
    pub shown: Vec<usize>,
}

impl PaneTree {
    pub fn split(direction: SplitDirection, first: Self, second: Self) -> Self {
        Self::Split {
            direction,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// The panes, in reading order.
    pub fn panes(&self) -> Vec<usize> {
        match self {
            Self::Pane(pane) => vec![*pane],
            Self::Split { first, second, .. } => {
                let mut panes = first.panes();
                panes.extend(second.panes());
                panes
            }
        }
    }

    /// A tree that can be used: two panes or more, not too many, numbered 0, 1, … in
    /// reading order.
    pub fn is_valid(&self) -> bool {
        let panes = self.panes();
        (2..=MAX_PANES).contains(&panes.len()) && panes.iter().copied().eq(0..panes.len())
    }

    /// Each pane in `area`, every split in halves.
    pub fn place(&self, area: Rect) -> Vec<(usize, Rect)> {
        match self {
            Self::Pane(pane) => vec![(*pane, area)],
            Self::Split {
                direction,
                first,
                second,
            } => {
                let halves = [Constraint::Percentage(50), Constraint::Percentage(50)];
                let [one, two] = match direction {
                    SplitDirection::Columns => Layout::horizontal(halves).areas(area),
                    SplitDirection::Rows => Layout::vertical(halves).areas(area),
                };
                let mut placed = first.place(one);
                placed.extend(second.place(two));
                placed
            }
        }
    }

    /// The tree with `new` on the `zone` side of `pane`.
    fn split_pane(self, pane: usize, new: usize, zone: DropZone) -> Self {
        use SplitDirection::{Columns, Rows};
        match self {
            Self::Pane(this) if this == pane => {
                let (old, new) = (Self::Pane(this), Self::Pane(new));
                match zone {
                    DropZone::Left => Self::split(Columns, new, old),
                    DropZone::Right => Self::split(Columns, old, new),
                    DropZone::Top => Self::split(Rows, new, old),
                    DropZone::Bottom => Self::split(Rows, old, new),
                    DropZone::Center => old,
                }
            }
            Self::Pane(_) => self,
            Self::Split {
                direction,
                first,
                second,
            } => Self::split(
                direction,
                first.split_pane(pane, new, zone),
                second.split_pane(pane, new, zone),
            ),
        }
    }

    /// The tree without `pane`: its sibling takes the place of their split.
    fn without(self, pane: usize) -> Option<Self> {
        match self {
            Self::Pane(this) => (this != pane).then_some(self),
            Self::Split {
                direction,
                first,
                second,
            } => match (first.without(pane), second.without(pane)) {
                (Some(first), Some(second)) => Some(Self::split(direction, first, second)),
                (first, second) => first.or(second),
            },
        }
    }

    fn renumbered(self, number: &dyn Fn(usize) -> usize) -> Self {
        match self {
            Self::Pane(pane) => Self::Pane(number(pane)),
            Self::Split {
                direction,
                first,
                second,
            } => Self::split(
                direction,
                first.renumbered(number),
                second.renumbered(number),
            ),
        }
    }
}

impl App {
    /// The pane with the focus: the one that shows the active tab.
    pub fn active_pane(&self) -> usize {
        self.active_tab
            .and_then(|index| self.open_files.get(index))
            .map_or(0, |file| file.pane)
    }

    /// How many panes the editor has.
    pub fn pane_count(&self) -> usize {
        self.grid.as_ref().map_or(1, |grid| grid.shown.len())
    }

    /// The tabs of `pane`, in the order they were opened.
    pub fn pane_tabs(&self, pane: usize) -> Vec<usize> {
        (0..self.open_files.len())
            .filter(|index| self.open_files[*index].pane == pane)
            .collect()
    }

    /// The tab on screen in `pane`.
    pub fn shown_tab(&self, pane: usize) -> Option<usize> {
        if pane == self.active_pane() {
            self.active_tab
        } else {
            let grid = self.grid.as_ref()?;
            grid.shown
                .get(pane)
                .copied()
                .filter(|tab| *tab < self.open_files.len())
        }
    }

    /// Each pane in the editor's `area`: the whole of it without a split.
    pub fn pane_places(&self, area: Rect) -> Vec<(usize, Rect)> {
        match &self.grid {
            Some(grid) if self.active_tab.is_some() => grid.tree.place(area),
            _ => vec![(0, area)],
        }
    }

    /// Shows tab `index` in its pane and gives that pane the focus.
    pub fn select_tab(&mut self, index: usize) {
        let pane = |tab: usize| self.open_files.get(tab).map(|file| file.pane);
        let (from, to) = (self.active_tab.and_then(pane), pane(index));
        // The pane that loses the focus keeps showing what it showed.
        if let Some(grid) = &mut self.grid
            && let (Some(active), Some(from)) = (self.active_tab, from)
            && Some(from) != to
            && let Some(shown) = grid.shown.get_mut(from)
        {
            *shown = active;
        }
        self.active_tab = Some(index);
    }

    /// The pane and the zone a dragged tab would land in, for the preview.
    pub fn tab_drop_zone(&self) -> Option<(usize, DropZone)> {
        self.tab_drag.and_then(|drag| drag.zone)
    }

    /// Whether `tab` dropped on `zone` of `pane` does something: an edge splits the pane
    /// unless the tab is the only one of it or the editor has all its panes; the middle of
    /// another pane takes the tab, of its own pane only without a split.
    pub(super) fn tab_drops_on(&self, tab: usize, pane: usize, zone: DropZone) -> bool {
        let Some(from) = self.open_files.get(tab).map(|file| file.pane) else {
            return false;
        };
        match zone {
            DropZone::Center => pane != from || (self.grid.is_none() && self.open_files.len() > 1),
            _ => (pane != from || self.pane_tabs(from).len() > 1) && self.pane_count() < MAX_PANES,
        }
    }

    /// An edge of a pane splits it: the tab goes to a new pane on that side and the pane it
    /// left shows the tab it showed before. The middle of another pane takes the tab.
    pub(super) fn drop_tab(&mut self, drag: TabDrag, pane: usize, zone: DropZone) {
        let tab = drag.tab;
        if !self.tab_drops_on(tab, pane, zone) || pane >= self.pane_count() {
            return;
        }
        if zone == DropZone::Center {
            if self.grid.is_none() {
                return self.select_tab(tab);
            }
            return self.move_tab(tab, pane, drag.previous);
        }
        let from = self.open_files[tab].pane;
        let mut grid = self.grid.take().unwrap_or(Grid {
            tree: PaneTree::Pane(0),
            shown: vec![tab],
        });
        let new = grid.shown.len();
        grid.tree = grid.tree.split_pane(pane, new, zone);
        grid.shown.push(tab);
        self.grid = Some(grid);
        self.open_files[tab].pane = new;
        self.refill(from, drag.previous);
        self.active_tab = Some(tab);
        self.focus = Focus::Editor;
        self.number_panes();
    }

    /// Moves `tab` to `pane`; the pane it leaves shows another of its tabs, or closes when it
    /// has none left.
    fn move_tab(&mut self, tab: usize, pane: usize, previous: Option<usize>) {
        let from = self.open_files[tab].pane;
        if from == pane {
            return;
        }
        self.open_files[tab].pane = pane;
        self.refill(from, previous);
        self.active_tab = Some(tab);
        self.focus = Focus::Editor;
        self.number_panes();
    }

    /// What `pane` shows after a tab left it: the tab on screen before the drag (`previous`,
    /// when it had the focus), or the one it showed, or its first; without tabs it closes.
    pub(super) fn refill(&mut self, pane: usize, previous: Option<usize>) {
        let left = self.pane_tabs(pane);
        let Some(grid) = &mut self.grid else {
            return;
        };
        match left.first() {
            Some(first) => {
                if let Some(shown) = grid.shown.get_mut(pane) {
                    *shown = [previous, Some(*shown)]
                        .into_iter()
                        .flatten()
                        .find(|tab| left.contains(tab))
                        .unwrap_or(*first);
                }
            }
            None => {
                let tree = std::mem::replace(&mut grid.tree, PaneTree::Pane(0));
                grid.tree = tree.without(pane).unwrap_or(PaneTree::Pane(0));
            }
        }
    }

    /// Numbers the panes 0, 1, … in reading order again after the tree changed; with one
    /// pane left the editor is whole again.
    pub(super) fn number_panes(&mut self) {
        let Some(grid) = self.grid.take() else {
            return;
        };
        let order = grid.tree.panes();
        // A pane the tree does not have (a session's tab) is the first.
        let number = |old: usize| order.iter().position(|pane| *pane == old).unwrap_or(0);
        for file in &mut self.open_files {
            file.pane = number(file.pane);
        }
        let bars = self.tab_bars;
        for (new, old) in order.iter().enumerate() {
            self.tab_bars[new] = bars.get(*old).copied().unwrap_or_default();
        }
        if order.len() < 2 {
            return;
        }
        self.grid = Some(Grid {
            shown: order
                .iter()
                .map(|old| grid.shown.get(*old).copied().unwrap_or(0))
                .collect(),
            tree: grid.tree.renumbered(&number),
        });
    }

    /// `Ctrl+Alt` and an arrow inside the editor: the pane on that side, if there is one.
    pub(super) fn pane_beside(&self, (x, y): (i32, i32)) -> Option<usize> {
        self.grid.as_ref()?;
        let middle = |area: Rect| {
            (
                i32::from(area.x) + i32::from(area.width) / 2,
                i32::from(area.y) + i32::from(area.height) / 2,
            )
        };
        let areas = &self.regions.pane_areas[..self.pane_count()];
        let (fx, fy) = middle(*areas.get(self.active_pane())?);
        areas
            .iter()
            .enumerate()
            .filter(|(pane, area)| *pane != self.active_pane() && !area.is_empty())
            .filter_map(|(pane, area)| {
                let (ax, ay) = middle(*area);
                let (dx, dy) = (ax - fx, ay - fy);
                let along = dx * x + dy * y;
                (along > 0).then_some((along + (dx * y + dy * x).abs() * 2, pane))
            })
            .min_by_key(|(score, _)| *score)
            .map(|(_, pane)| pane)
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.open_files.len() {
            return;
        }
        self.save_file(index);
        self.lsp.close(&self.open_files[index].path);
        self.fullscreen = false;
        if self.completion.is_some() && self.active_tab == Some(index) {
            self.completion = None;
        }
        let pane = self.open_files[index].pane;
        let was_active = self.active_tab == Some(index);
        self.open_files.remove(index);
        let shift = |tab: usize| if tab > index { tab - 1 } else { tab };
        // The tab that takes the place of the closed one in its pane.
        let tabs = self.pane_tabs(pane);
        let neighbour = tabs
            .iter()
            .copied()
            .find(|tab| *tab >= index)
            .or(tabs.last().copied());
        if let Some(grid) = &mut self.grid {
            for shown in &mut grid.shown {
                *shown = if *shown == index {
                    neighbour.unwrap_or(0)
                } else {
                    shift(*shown)
                };
            }
            // A pane without tabs closes: the focus goes to the nearest pane.
            if tabs.is_empty() {
                let nearest = grid
                    .shown
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != pane)
                    .min_by_key(|(other, _)| other.abs_diff(pane))
                    .map(|(_, shown)| *shown);
                self.refill(pane, None);
                self.number_panes();
                self.active_tab = if was_active {
                    nearest
                } else {
                    self.active_tab.map(shift)
                };
                return;
            }
        }
        self.active_tab = match self.active_tab {
            _ if self.open_files.is_empty() => None,
            Some(_) if was_active => neighbour,
            active => active.map(shift),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SplitDirection::{Columns, Rows};

    fn drag(tab: usize, previous: Option<usize>) -> TabDrag {
        TabDrag {
            tab,
            previous,
            zone: None,
        }
    }

    fn app_with(directory: &std::path::Path, names: &[&str]) -> App {
        let mut app = App::new(directory.to_path_buf()).unwrap();
        for name in names {
            std::fs::write(directory.join(name), name).unwrap();
            app.open_file(directory.join(name)).unwrap();
        }
        app
    }

    #[test]
    fn dragging_a_tab_to_an_edge_splits_and_closing_joins() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = app_with(directory.path(), &["a.txt", "b.txt", "c.txt"]);
        // c.txt was on screen; a.txt goes to a pane of its own on the right.
        app.drop_tab(drag(0, Some(2)), 0, DropZone::Right);
        let tree = PaneTree::split(Columns, PaneTree::Pane(0), PaneTree::Pane(1));
        assert_eq!(app.grid.as_ref().unwrap().tree, tree);
        assert_eq!((app.active_tab, app.shown_tab(0)), (Some(0), Some(2)));
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![1, 2], vec![0]));

        // Choosing the tab of the other pane focuses that pane; the panes stay where they are.
        app.select_tab(2);
        assert_eq!((app.active_tab, app.shown_tab(1)), (Some(2), Some(0)));
        assert_eq!(app.active_pane(), 0);
        // A file opened now goes to the pane with the focus.
        std::fs::write(directory.path().join("d.txt"), "d").unwrap();
        app.open_file(directory.path().join("d.txt")).unwrap();
        assert_eq!(app.pane_tabs(0), vec![1, 2, 3]);
        app.close_tab(3);

        // Closing a tab of a pane with more tabs keeps the split, with the indexes moved.
        app.close_tab(1);
        assert_eq!((app.active_tab, app.shown_tab(1)), (Some(1), Some(0)));
        // Closing the last tab of a pane joins the editor again.
        app.close_tab(1);
        assert_eq!((app.active_tab, app.grid.is_none()), (Some(0), true));

        app.open_file(directory.path().join("b.txt")).unwrap();
        app.drop_tab(drag(1, Some(0)), 0, DropZone::Bottom);
        let tree = PaneTree::split(Rows, PaneTree::Pane(0), PaneTree::Pane(1));
        assert_eq!(app.grid.as_ref().unwrap().tree, tree);
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![0], vec![1]));
        // Moving a tab to the other pane leaves its pane empty: one editor again.
        app.drop_tab(drag(1, Some(0)), 0, DropZone::Center);
        assert_eq!((app.active_tab, app.grid.is_none()), (Some(1), true));
        assert_eq!(app.pane_tabs(0), vec![0, 1]);
        assert_eq!(
            DropZone::at(ratatui::layout::Rect::new(10, 10, 100, 40), (12, 30)),
            DropZone::Left
        );
    }

    #[test]
    fn a_pane_keeps_the_tabs_it_does_not_give_away() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = app_with(directory.path(), &["a.txt", "b.txt", "c.txt"]);
        app.drop_tab(drag(2, Some(2)), 0, DropZone::Left);
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![2], vec![0, 1]));
        // b.txt joins c.txt on the left; a.txt stays alone on the right.
        app.drop_tab(drag(1, Some(2)), 0, DropZone::Center);
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![1, 2], vec![0]));
        assert_eq!((app.active_tab, app.shown_tab(1)), (Some(1), Some(0)));
    }

    #[test]
    fn three_editor_panes_split_move_tabs_and_close_when_empty() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = app_with(directory.path(), &["a.txt", "b.txt", "c.txt", "d.txt"]);
        // a.txt to the right of the editor, then b.txt under a.txt: three panes.
        app.drop_tab(drag(0, Some(3)), 0, DropZone::Right);
        app.drop_tab(drag(1, Some(0)), 1, DropZone::Bottom);
        let tree = PaneTree::split(
            Columns,
            PaneTree::Pane(0),
            PaneTree::split(Rows, PaneTree::Pane(1), PaneTree::Pane(2)),
        );
        assert_eq!(app.grid.as_ref().unwrap().tree, tree);
        assert_eq!(app.pane_count(), 3);
        let tabs = (0..3).map(|pane| app.pane_tabs(pane)).collect::<Vec<_>>();
        assert_eq!(tabs, [vec![2, 3], vec![0], vec![1]]);
        // Each pane shows its own tab, the one it showed before when it lost one.
        let shown = (0..3).map(|pane| app.shown_tab(pane)).collect::<Vec<_>>();
        assert_eq!(shown, [Some(3), Some(0), Some(1)]);
        assert_eq!(app.active_pane(), 2);

        // Ctrl+Alt and the arrows go from pane to pane, then on to the panels.
        let area = ratatui::layout::Rect::new(0, 0, 120, 40);
        for (pane, place) in app.grid.as_ref().unwrap().tree.place(area) {
            app.regions.pane_areas[pane] = place;
        }
        app.regions.editor = area;
        app.focus = Focus::Editor;
        app.focus_beside((0, -1));
        assert_eq!((app.active_pane(), app.active_tab), (1, Some(0)));
        app.focus_beside((-1, 0));
        assert_eq!((app.active_pane(), app.active_tab), (0, Some(3)));
        assert_eq!(app.pane_beside((-1, 0)), None, "nothing on the left");
        assert_eq!(app.shown_tab(1), Some(0), "the pane left keeps its tab");

        // The edge of a pane with one tab, by that tab, splits nothing.
        assert!(!app.tab_drops_on(0, 1, DropZone::Left));
        // b.txt to the middle of the first pane: its own pane closes, its sibling takes it.
        app.drop_tab(drag(1, Some(3)), 0, DropZone::Center);
        let tree = PaneTree::split(Columns, PaneTree::Pane(0), PaneTree::Pane(1));
        assert_eq!(app.grid.as_ref().unwrap().tree, tree);
        assert_eq!(
            (app.pane_tabs(0), app.pane_tabs(1)),
            (vec![1, 2, 3], vec![0])
        );
        assert_eq!(app.active_tab, Some(1));
        // Closing the last tab of a pane closes it: the editor is whole again.
        app.close_tab(0);
        assert!(app.grid.is_none());
        assert_eq!(app.pane_tabs(0), vec![0, 1, 2]);
        assert_eq!(app.active_tab, Some(0));
    }

    #[test]
    fn the_editor_splits_into_eight_panes_at_most() {
        let directory = tempfile::tempdir().unwrap();
        let names = (0..10).map(|n| format!("{n}.txt")).collect::<Vec<_>>();
        let names = names.iter().map(String::as_str).collect::<Vec<_>>();
        let mut app = app_with(directory.path(), &names);
        let zones = [
            DropZone::Right,
            DropZone::Bottom,
            DropZone::Left,
            DropZone::Top,
        ];
        for tab in 0..9 {
            let pane = app.open_files[tab].pane;
            app.drop_tab(drag(tab, None), pane, zones[tab % 4]);
        }
        assert_eq!(app.pane_count(), MAX_PANES);
        assert!(app.grid.as_ref().unwrap().tree.is_valid());
        // Every pane has a tab, and the numbers follow the reading order.
        assert!((0..MAX_PANES).all(|pane| !app.pane_tabs(pane).is_empty()));
        let area = ratatui::layout::Rect::new(0, 0, 160, 48);
        let placed = app.grid.as_ref().unwrap().tree.place(area);
        assert_eq!(
            placed.iter().map(|(pane, _)| *pane).collect::<Vec<_>>(),
            (0..MAX_PANES).collect::<Vec<_>>()
        );
        assert!(placed.iter().all(|(_, place)| !place.is_empty()));
    }
}
