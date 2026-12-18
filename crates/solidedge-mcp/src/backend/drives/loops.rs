// SPDX-License-Identifier: MIT OR Apache-2.0
//! Loops: every strongly connected component of the graph that holds one (Tarjan's method,
//! with an explicit stack, so a deep chain of formulas cannot overflow the call stack), one
//! shortest loop per component, and the loop a new formula would close.
//!
//! A loop is a list of nodes from one back to itself, each using the next one in its
//! formula: `[a, b, a]` means `a` uses `b` and `b` uses `a`.

use std::collections::{HashMap, VecDeque};

use super::graph::Graph;

/// A component up to this size is searched from every node for its shortest loop; a bigger
/// one from its first node only.
const SEARCH_ALL_UP_TO: usize = 64;

/// The mark of a node not visited yet.
const UNSEEN: usize = usize::MAX;

fn get(values: &[usize], at: usize) -> usize {
    values.get(at).copied().unwrap_or(UNSEEN)
}

fn set(values: &mut [usize], at: usize, value: usize) {
    if let Some(slot) = values.get_mut(at) {
        *slot = value;
    }
}

/// Tarjan's bookkeeping.
struct Tarjan<'g> {
    uses: &'g [Vec<usize>],
    index: Vec<usize>,
    low: Vec<usize>,
    on_stack: Vec<bool>,
    stack: Vec<usize>,
    next: usize,
    found: Vec<Vec<usize>>,
}

impl Tarjan<'_> {
    fn visit(&mut self, node: usize) {
        set(&mut self.index, node, self.next);
        set(&mut self.low, node, self.next);
        self.next = self.next.saturating_add(1);
        self.stack.push(node);
        if let Some(on) = self.on_stack.get_mut(node) {
            *on = true;
        }
    }

    fn edge(&self, node: usize, at: usize) -> Option<usize> {
        self.uses.get(node).and_then(|u| u.get(at)).copied()
    }

    /// Close `node`: when it is a component's root, take the component off the stack.
    fn close(&mut self, node: usize) {
        if get(&self.low, node) != get(&self.index, node) {
            return;
        }
        let mut component = Vec::new();
        while let Some(top) = self.stack.pop() {
            if let Some(on) = self.on_stack.get_mut(top) {
                *on = false;
            }
            component.push(top);
            if top == node {
                break;
            }
        }
        component.sort_unstable();
        self.found.push(component);
    }

    fn run_from(&mut self, root: usize) {
        self.visit(root);
        let mut calls: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&(node, at)) = calls.last() {
            if let Some(target) = self.edge(node, at) {
                if let Some(top) = calls.last_mut() {
                    top.1 = at.saturating_add(1);
                }
                if get(&self.index, target) == UNSEEN {
                    self.visit(target);
                    calls.push((target, 0));
                } else if self.on_stack.get(target).copied().unwrap_or(false) {
                    let low = get(&self.low, node).min(get(&self.index, target));
                    set(&mut self.low, node, low);
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                let low = get(&self.low, parent).min(get(&self.low, node));
                set(&mut self.low, parent, low);
            }
            self.close(node);
        }
    }
}

/// Every component that holds a loop (more than one node, or one node that uses itself),
/// each sorted, in order of their first node.
#[must_use]
pub fn components(graph: &Graph) -> Vec<Vec<usize>> {
    let n = graph.nodes.len();
    let mut tarjan = Tarjan {
        uses: &graph.uses,
        index: vec![UNSEEN; n],
        low: vec![UNSEEN; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        next: 0,
        found: Vec::new(),
    };
    for root in 0..n {
        if get(&tarjan.index, root) == UNSEEN {
            tarjan.run_from(root);
        }
    }
    let mut out: Vec<Vec<usize>> = tarjan
        .found
        .into_iter()
        .filter(|c| match c.as_slice() {
            [one] => graph.uses.get(*one).is_some_and(|u| u.contains(one)),
            other => other.len() > 1,
        })
        .collect();
    out.sort_by_key(|c| c.first().copied().unwrap_or(UNSEEN));
    out
}

/// The shortest way from any of `starts` to `goal` following `uses`, staying among the
/// nodes `allowed` accepts: the nodes from the first start to the last before `goal`.
fn search(
    graph: &Graph,
    starts: &[usize],
    goal: usize,
    allowed: &dyn Fn(usize) -> bool,
) -> Option<Vec<usize>> {
    let mut parent: HashMap<usize, Option<usize>> = HashMap::new();
    let mut queue = VecDeque::new();
    for &start in starts {
        if start == goal {
            return Some(Vec::new());
        }
        if allowed(start) && !parent.contains_key(&start) {
            parent.insert(start, None);
            queue.push_back(start);
        }
    }
    while let Some(node) = queue.pop_front() {
        for &next in graph.uses.get(node).map(Vec::as_slice).unwrap_or_default() {
            if next == goal {
                return Some(chain(&parent, node));
            }
            if allowed(next) && !parent.contains_key(&next) {
                parent.insert(next, Some(node));
                queue.push_back(next);
            }
        }
    }
    None
}

/// The nodes from the first start down to `last`.
fn chain(parent: &HashMap<usize, Option<usize>>, last: usize) -> Vec<usize> {
    let mut out = vec![last];
    let mut at = last;
    // Every step moves one node up the tree of first reaches; the bound is a guard.
    for _ in 0..parent.len() {
        match parent.get(&at).copied().flatten() {
            Some(up) => {
                out.push(up);
                at = up;
            }
            None => break,
        }
    }
    out.reverse();
    out
}

/// The shortest loop through `start` inside `component` (sorted): `[start, ..., start]`.
#[must_use]
pub fn loop_through(graph: &Graph, component: &[usize], start: usize) -> Option<Vec<usize>> {
    let inside = |n: usize| component.binary_search(&n).is_ok();
    let uses = graph.uses.get(start)?;
    let middle = search(graph, uses, start, &inside)?;
    let mut path = vec![start];
    path.extend(middle);
    path.push(start);
    Some(path)
}

/// One shortest loop of `component` (from [`components`]), starting at its first node
/// among the shortest.
#[must_use]
pub fn shortest_loop(graph: &Graph, component: &[usize]) -> Vec<usize> {
    let starts: Vec<usize> = if component.len() <= SEARCH_ALL_UP_TO {
        component.to_vec()
    } else {
        component.iter().take(1).copied().collect()
    };
    let mut best: Option<Vec<usize>> = None;
    for start in starts {
        if let Some(path) = loop_through(graph, component, start)
            && best.as_ref().is_none_or(|b| path.len() < b.len())
        {
            best = Some(path);
        }
    }
    best.unwrap_or_default()
}

/// The loop giving `node` a formula that uses `new_uses` would close, across files too:
/// `[node, ..., node]`, a shortest one; `None` when there is none. The node's present
/// formula is left out (only the new one counts).
#[must_use]
pub fn loop_with(graph: &Graph, node: usize, new_uses: &[usize]) -> Option<Vec<usize>> {
    let middle = search(graph, new_uses, node, &|_| true)?;
    let mut path = vec![node];
    path.extend(middle);
    path.push(node);
    Some(path)
}
