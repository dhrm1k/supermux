use crate::keys::Direction;

pub type PaneId = usize;

#[derive(Clone, Copy)]
pub enum Axis {
    Columns,
    Rows,
}

#[derive(Clone, Copy)]
pub struct Rect {
    pub row: u16,
    pub col: u16,
    pub rows: u16,
    pub cols: u16,
}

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

    pub fn remove(self, closed: PaneId) -> Option<Self> {
        match self {
            Self::Pane(id) => (id != closed).then_some(self),
            Self::Split(axis, first, second) => match (first.remove(closed), second.remove(closed))
            {
                (Some(first), Some(second)) => {
                    Some(Self::Split(axis, Box::new(first), Box::new(second)))
                }
                (first, second) => first.or(second),
            },
        }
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
