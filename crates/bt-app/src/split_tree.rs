//! OxideTerm Recursive Split-Pane Layout Engine (up to 16 panes per terminal tab).
//!
//! Supports horizontal/vertical splits, ratio resizing, pane removal with automatic tree collapse,
//! pane zooming, detaching a pane to a new tab, and batch-tiling 2..=16 terminals into a balanced grid.

use uuid::Uuid;

pub const MAX_PANES_PER_TAB: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    /// Side-by-side left/right panes.
    Horizontal,
    /// Stacked top/bottom panes.
    Vertical,
}

#[derive(Debug, Clone)]
pub enum SplitNode {
    Leaf(Uuid),
    Split {
        axis: SplitAxis,
        /// Fraction `[0.15, 0.85]` allocated to `first`.
        ratio: f32,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

impl SplitNode {
    pub fn single(pane_id: Uuid) -> Self {
        Self::Leaf(pane_id)
    }

    pub fn pane_count(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    pub fn pane_ids(&self) -> Vec<Uuid> {
        let mut out = Vec::new();
        self.collect_ids(&mut out);
        out
    }

    fn collect_ids(&self, out: &mut Vec<Uuid>) {
        match self {
            Self::Leaf(id) => out.push(*id),
            Self::Split { first, second, .. } => {
                first.collect_ids(out);
                second.collect_ids(out);
            }
        }
    }

    /// Splits `target_pane` along `axis`, inserting `new_pane` as the second child.
    /// Returns `false` if the tab already reached `MAX_PANES_PER_TAB` or `target_pane` was not found.
    pub fn split_pane(&mut self, target_pane: Uuid, new_pane: Uuid, axis: SplitAxis) -> bool {
        if self.pane_count() >= MAX_PANES_PER_TAB {
            return false;
        }
        self.split_pane_inner(target_pane, new_pane, axis)
    }

    fn split_pane_inner(&mut self, target_pane: Uuid, new_pane: Uuid, axis: SplitAxis) -> bool {
        match self {
            Self::Leaf(id) if *id == target_pane => {
                let existing = *id;
                *self = Self::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf(existing)),
                    second: Box::new(Self::Leaf(new_pane)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split_pane_inner(target_pane, new_pane, axis)
                    || second.split_pane_inner(target_pane, new_pane, axis)
            }
        }
    }

    /// Removes `target_pane` from the split tree, collapsing its parent split node into the sibling.
    /// Returns `None` if `target_pane` was the sole remaining leaf.
    pub fn remove_pane(self, target_pane: Uuid) -> Option<Self> {
        match self {
            Self::Leaf(id) => {
                if id == target_pane {
                    None
                } else {
                    Some(Self::Leaf(id))
                }
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let contains_first = first.pane_ids().contains(&target_pane);
                if contains_first {
                    match first.remove_pane(target_pane) {
                        Some(new_first) => Some(Self::Split {
                            axis,
                            ratio,
                            first: Box::new(new_first),
                            second,
                        }),
                        None => Some(*second),
                    }
                } else {
                    match second.remove_pane(target_pane) {
                        Some(new_second) => Some(Self::Split {
                            axis,
                            ratio,
                            first,
                            second: Box::new(new_second),
                        }),
                        None => Some(*first),
                    }
                }
            }
        }
    }

    /// Adjusts the split ratio of the immediate split node containing `pane_id`.
    #[allow(dead_code)]
    pub fn adjust_ratio_for(&mut self, pane_id: Uuid, delta: f32) -> bool {
        match self {
            Self::Leaf(_) => false,
            Self::Split {
                ratio,
                first,
                second,
                ..
            } => {
                if matches!(first.as_ref(), Self::Leaf(id) if *id == pane_id) {
                    *ratio = (*ratio + delta).clamp(0.15, 0.85);
                    return true;
                }
                if matches!(second.as_ref(), Self::Leaf(id) if *id == pane_id) {
                    *ratio = (*ratio - delta).clamp(0.15, 0.85);
                    return true;
                }
                first.adjust_ratio_for(pane_id, delta) || second.adjust_ratio_for(pane_id, delta)
            }
        }
    }

    /// Builds a balanced grid layout for OxideTerm's "Batch Tile Open Terminals" (2..=16 panes).
    pub fn from_balanced_grid(panes: &[Uuid]) -> Option<Self> {
        let slice = &panes[..panes.len().min(MAX_PANES_PER_TAB)];
        if slice.is_empty() {
            return None;
        }
        Some(build_balanced(slice, SplitAxis::Horizontal))
    }
}

fn build_balanced(slice: &[Uuid], axis: SplitAxis) -> SplitNode {
    if slice.len() == 1 {
        return SplitNode::Leaf(slice[0]);
    }
    let mid = slice.len() / 2;
    let next_axis = match axis {
        SplitAxis::Horizontal => SplitAxis::Vertical,
        SplitAxis::Vertical => SplitAxis::Horizontal,
    };
    let ratio = mid as f32 / slice.len() as f32;
    SplitNode::Split {
        axis,
        ratio,
        first: Box::new(build_balanced(&slice[..mid], next_axis)),
        second: Box::new(build_balanced(&slice[mid..], next_axis)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_remove_and_balanced_grid_work() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let c = Uuid::new_v4();
        let mut tree = SplitNode::single(a);
        assert!(tree.split_pane(a, b, SplitAxis::Horizontal));
        assert!(tree.split_pane(b, c, SplitAxis::Vertical));
        assert_eq!(tree.pane_count(), 3);
        assert_eq!(tree.pane_ids(), vec![a, b, c]);

        let tree = tree.remove_pane(b).unwrap();
        assert_eq!(tree.pane_ids(), vec![a, c]);

        let ids: Vec<Uuid> = (0..6).map(|_| Uuid::new_v4()).collect();
        let grid = SplitNode::from_balanced_grid(&ids).unwrap();
        assert_eq!(grid.pane_count(), 6);
        assert_eq!(grid.pane_ids(), ids);
    }
}
