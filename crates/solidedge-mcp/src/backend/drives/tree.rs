// SPDX-License-Identifier: MIT OR Apache-2.0
//! Trees of what drives an entry (upstream: what its formula uses, and so on) and of what
//! follows it (downstream), depth first with an explicit stack. A node reached a second time
//! is a row marked [`TreeRow::repeat`] and is not expanded again, so a loop or a shared
//! source cannot make the tree grow without end.

use std::collections::HashSet;

use super::graph::Graph;

/// Which way a tree goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// What drives the root: the nodes its formula uses.
    Up,
    /// What follows the root: the nodes whose formulas use it.
    Down,
}

/// One row of a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRow {
    /// Its level: 0 for the root.
    pub depth: usize,
    /// Its node.
    pub node: usize,
    /// Whether the node was shown above (it is not expanded again).
    pub repeat: bool,
    /// How many nodes below it are left out because of the depth.
    pub hidden: usize,
}

/// A tree, as rows in the order they are shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    /// The rows.
    pub rows: Vec<TreeRow>,
    /// Whether rows were left out because of `max_rows`.
    pub cut: bool,
}

fn next_of(graph: &Graph, node: usize, direction: Direction) -> &[usize] {
    let lists = match direction {
        Direction::Up => &graph.uses,
        Direction::Down => &graph.used_by,
    };
    lists.get(node).map(Vec::as_slice).unwrap_or_default()
}

/// The tree from `root` going `direction`; `limits`: the most levels below the root, and the
/// most rows.
#[must_use]
pub fn tree(graph: &Graph, root: usize, direction: Direction, limits: (usize, usize)) -> Tree {
    let (depth, max_rows) = limits;
    let mut out = Tree::default();
    let mut seen = HashSet::new();
    let mut stack = vec![(root, 0usize)];
    while let Some((node, level)) = stack.pop() {
        if out.rows.len() >= max_rows {
            out.cut = true;
            break;
        }
        let repeat = !seen.insert(node);
        let next = next_of(graph, node, direction);
        let expand = !repeat && level < depth;
        let hidden = if !repeat && !expand { next.len() } else { 0 };
        out.rows.push(TreeRow { depth: level, node, repeat, hidden });
        if expand {
            let below = level.saturating_add(1);
            stack.extend(next.iter().rev().map(|&n| (n, below)));
        }
    }
    out
}
