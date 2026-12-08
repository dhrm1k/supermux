use crate::keys::Direction;

pub type PaneId = usize;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Columns,
    Rows,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub row: u16,
    pub col: u16,
    pub rows: u16,
    pub cols: u16,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Layout {
    pub panes: Vec<(PaneId, Rect)>,
    pub dividers: Vec<(Axis, Rect)>,
}

pub enum Node {
    Pane(PaneId),
    Split(Axis, Box<Node>, Box<Node>),
}

impl Node {
    pub fn ids(&self, ids: &mut Vec<PaneId>) {
        match self {
            Self::Pane(id) => ids.push(*id),
            Self::Split(_, first, second) => {
                first.ids(ids);
                second.ids(ids);
            }
        }
    }

    pub fn split(&mut self, focused: PaneId, new: PaneId, axis: Axis) {
        match self {
            Self::Pane(id) if *id == focused => {
                *self = Self::Split(
                    axis,
                    Box::new(Self::Pane(focused)),
                    Box::new(Self::Pane(new)),
                );
            }
            Self::Pane(_) => {}
            Self::Split(_, first, second) => {
                first.split(focused, new, axis);
                second.split(focused, new, axis);
            }
        }
    }

    pub fn contains(&self, id: PaneId) -> bool {
        match self {
            Self::Pane(leaf) => *leaf == id,
            Self::Split(_, first, second) => first.contains(id) || second.contains(id),
        }
    }

    pub fn first(&self) -> PaneId {
        match self {
            Self::Pane(id) => *id,
            Self::Split(_, first, _) => first.first(),
        }
    }

    pub fn remove(mut self, closed: PaneId) -> Option<Self> {
        if matches!(self, Self::Pane(id) if id == closed) {
            return None;
        }
        self.remove_leaf(closed);
        Some(self)
    }

    fn remove_leaf(&mut self, closed: PaneId) -> bool {
        let Self::Split(_, first, second) = self else {
            return false;
        };
        let remove_first = matches!(first.as_ref(), Self::Pane(id) if *id == closed);
        let remove_second = matches!(second.as_ref(), Self::Pane(id) if *id == closed);
        if remove_first || remove_second {
            let Self::Split(_, first, second) = std::mem::replace(self, Self::Pane(closed)) else {
                unreachable!("matched split above");
            };
            *self = if remove_first { *second } else { *first };
            return true;
        }
        first.remove_leaf(closed) || second.remove_leaf(closed)
    }

    pub fn arrange(&self, area: Rect, focused: PaneId) -> Layout {
        let mut layout = Layout {
            panes: Vec::new(),
            dividers: Vec::new(),
        };
        if !self.place(area, &mut layout) {
            layout.panes.clear();
            layout.dividers.clear();
            layout.panes.push((focused, area));
        }
        layout
    }

    fn place(&self, area: Rect, layout: &mut Layout) -> bool {
        match self {
            Self::Pane(id) => {
                layout.panes.push((*id, area));
                true
            }
            Self::Split(axis, first, second) => {
                let (a, divider, b) = match axis {
                    Axis::Columns if area.cols >= 3 => {
                        let first_width = area.cols / 2;
                        (
                            Rect {
                                cols: first_width,
                                ..area
                            },
                            Rect {
                                col: area.col + first_width,
                                cols: 1,
                                ..area
                            },
                            Rect {
                                col: area.col + first_width + 1,
                                cols: area.cols - first_width - 1,
                                ..area
                            },
                        )
                    }
                    Axis::Rows if area.rows >= 3 => {
                        let first_height = area.rows / 2;
                        (
                            Rect {
                                rows: first_height,
                                ..area
                            },
                            Rect {
                                row: area.row + first_height,
                                rows: 1,
                                ..area
                            },
                            Rect {
                                row: area.row + first_height + 1,
                                rows: area.rows - first_height - 1,
                                ..area
                            },
                        )
                    }
                    _ => return false,
                };
                layout.dividers.push((*axis, divider));
                first.place(a, layout) && second.place(b, layout)
            }
        }
    }
}

impl Layout {
    pub fn neighbor(&self, focused: PaneId, direction: Direction) -> Option<PaneId> {
        let (_, origin) = self.panes.iter().find(|(id, _)| *id == focused)?;
        self.panes
            .iter()
            .filter_map(|(id, candidate)| {
                let (distance, start, end, other_start, other_end) = match direction {
                    Direction::Left => (
                        origin.col.checked_sub(candidate.col + candidate.cols),
                        origin.row,
                        origin.row + origin.rows,
                        candidate.row,
                        candidate.row + candidate.rows,
                    ),
                    Direction::Right => (
                        candidate.col.checked_sub(origin.col + origin.cols),
                        origin.row,
                        origin.row + origin.rows,
                        candidate.row,
                        candidate.row + candidate.rows,
                    ),
                    Direction::Up => (
                        origin.row.checked_sub(candidate.row + candidate.rows),
                        origin.col,
                        origin.col + origin.cols,
                        candidate.col,
                        candidate.col + candidate.cols,
                    ),
                    Direction::Down => (
                        candidate.row.checked_sub(origin.row + origin.rows),
                        origin.col,
                        origin.col + origin.cols,
                        candidate.col,
                        candidate.col + candidate.cols,
                    ),
                };
                let overlap = end.min(other_end).saturating_sub(start.max(other_start));
                (overlap != 0).then_some((distance?, std::cmp::Reverse(overlap), *id))
            })
            .min()
            .map(|(_, _, id)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_nested_pane_expands_sibling_and_preserves_other_split() {
        let area = Rect {
            row: 1,
            col: 0,
            rows: 20,
            cols: 80,
        };
        let mut root = Node::Pane(1);
        root.split(1, 2, Axis::Columns);
        root.split(1, 3, Axis::Rows);

        let before = root.arrange(area, 1).panes;
        let root = root.remove(1).unwrap();
        let after = root.arrange(area, 3).panes;

        assert!(!root.contains(1));
        assert_eq!(root.first(), 3);
        assert!(after[0] == (3, Rect { cols: 40, ..area }));
        assert!(after[1] == before[2]);
        assert!(root.remove(2).unwrap().remove(3).is_none());
    }
}
