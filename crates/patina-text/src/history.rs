//! Undo tree.
//!
//! Every edit is a node holding its change sets (forward and inverse) and
//! the selections before and after it. Undo walks to the parent, redo to the
//! most recently created or visited child, so no edit is ever lost:
//! undoing and then typing starts a new branch. [`History::earlier`] and
//! [`History::later`] walk states in creation order across branches (like
//! vim's `g-` / `g+`).
//!
//! Consecutive edits of the same kind (typing, deleting) can be grouped into
//! one node; the editor decides when a group is open.

use crate::{Buffer, ChangeSet, Selections};

/// What kind of edit a node holds; only `Typing` and `Deleting` group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Deleting,
    Other,
}

#[derive(Debug, Clone)]
struct Node {
    parent: Option<usize>,
    /// Child that redo follows.
    redo_child: Option<usize>,
    /// (forward, inverse) pairs, applied in order.
    edits: Vec<(ChangeSet, ChangeSet)>,
    before: Selections,
    after: Selections,
    kind: EditKind,
}

#[derive(Debug, Clone)]
pub struct History {
    /// Node 0 is the root (the initial state, no edits). Indices are
    /// creation order.
    nodes: Vec<Node>,
    current: usize,
    saved: Option<usize>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub fn new() -> Self {
        Self {
            nodes: vec![Node {
                parent: None,
                redo_child: None,
                edits: Vec::new(),
                before: Selections::default(),
                after: Selections::default(),
                kind: EditKind::Other,
            }],
            current: 0,
            saved: Some(0),
        }
    }

    /// Records an applied edit. With `merge`, it joins the current node if
    /// that node has the same kind and nothing branched off it yet.
    pub fn record(
        &mut self,
        forward: ChangeSet,
        inverse: ChangeSet,
        before: Selections,
        after: Selections,
        kind: EditKind,
        merge: bool,
    ) {
        let cur = &mut self.nodes[self.current];
        let can_merge = merge
            && self.current != 0
            && kind != EditKind::Other
            && cur.kind == kind
            && cur.redo_child.is_none()
            && self.saved != Some(self.current);
        if can_merge {
            cur.edits.push((forward, inverse));
            cur.after = after;
            return;
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            parent: Some(self.current),
            redo_child: None,
            edits: vec![(forward, inverse)],
            before,
            after,
            kind,
        });
        self.nodes[self.current].redo_child = Some(id);
        self.current = id;
    }

    pub fn can_undo(&self) -> bool {
        self.current != 0
    }

    pub fn can_redo(&self) -> bool {
        self.nodes[self.current].redo_child.is_some()
    }

    /// Undoes the current node; returns the selections to restore.
    pub fn undo(&mut self, buf: &mut Buffer) -> Option<Selections> {
        let node = &self.nodes[self.current];
        let parent = node.parent?;
        for (_, inv) in node.edits.iter().rev() {
            inv.apply(buf);
        }
        let sel = node.before.clone();
        self.nodes[parent].redo_child = Some(self.current);
        self.current = parent;
        Some(sel)
    }

    /// Redoes the child the last undo came from (or the newest branch).
    pub fn redo(&mut self, buf: &mut Buffer) -> Option<Selections> {
        let child = self.nodes[self.current].redo_child?;
        Some(self.enter_child(child, buf))
    }

    fn enter_child(&mut self, child: usize, buf: &mut Buffer) -> Selections {
        debug_assert_eq!(self.nodes[child].parent, Some(self.current));
        for (fwd, _) in &self.nodes[child].edits {
            fwd.apply(buf);
        }
        self.nodes[self.current].redo_child = Some(child);
        self.current = child;
        self.nodes[child].after.clone()
    }

    /// Goes to the state created just before the current one, possibly on
    /// another branch.
    pub fn earlier(&mut self, buf: &mut Buffer) -> Option<Selections> {
        let target = self.current.checked_sub(1)?;
        self.goto(target, buf)
    }

    /// Goes to the state created just after the current one.
    pub fn later(&mut self, buf: &mut Buffer) -> Option<Selections> {
        let target = self.current + 1;
        (target < self.nodes.len())
            .then(|| self.goto(target, buf))
            .flatten()
    }

    /// Moves to any state: undo up to the common ancestor, then redo down.
    pub fn goto(&mut self, target: usize, buf: &mut Buffer) -> Option<Selections> {
        if target >= self.nodes.len() || target == self.current {
            return None;
        }
        let ancestors = |mut n: usize| {
            let mut v = vec![n];
            while let Some(p) = self.nodes[n].parent {
                v.push(p);
                n = p;
            }
            v
        };
        let target_path = ancestors(target); // target ... root
        let mut sel = None;
        while !target_path.contains(&self.current) {
            sel = self.undo(buf);
        }
        let lca_pos = target_path
            .iter()
            .position(|&n| n == self.current)
            .expect("root is on every path");
        for &n in target_path[..lca_pos].iter().rev() {
            sel = Some(self.enter_child(n, buf));
        }
        sel
    }

    /// Marks the current state as saved; the next edit starts a new node.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.current);
    }

    /// Whether the text differs from the last saved state.
    pub fn is_modified(&self) -> bool {
        self.saved != Some(self.current)
    }

    /// Number of states (nodes including the root).
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Always false: the root state always exists.
    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn current(&self) -> usize {
        self.current
    }
}
