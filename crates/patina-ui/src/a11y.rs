//! Widget tree → AccessKit tree.
//!
//! Node ids: the window is [`WINDOW`]; a widget is `index + 1` with its
//! generation in bits 32..62; virtual children (list rows, text runs) set
//! bit 63 and carry the widget index and item number.

use crate::ui::Ui;
use crate::widget::{A11yCx, WidgetId};
use accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};

pub const WINDOW: NodeId = NodeId(1 << 62);
const VIRTUAL: u64 = 1 << 63;

pub fn widget_id(id: WidgetId) -> NodeId {
    NodeId((((id.generation as u64) & 0x3fff_ffff) << 32) | (id.index as u64 + 1))
}

pub fn virtual_id(index: u32, item: u32) -> NodeId {
    // 31 bits of index, 32 bits of item.
    NodeId(VIRTUAL | (((index as u64) & 0x7fff_ffff) << 32) | item as u64)
}

/// The item of a virtual child's node id (see [`crate::A11yCx::child_id`]).
pub fn virtual_item(id: NodeId) -> Option<u32> {
    match decode(id) {
        Some((_, item)) => item,
        None => None,
    }
}

/// (widget index, virtual item) for a node id.
pub fn decode(id: NodeId) -> Option<(u32, Option<u32>)> {
    let v = id.0;
    if v == WINDOW.0 {
        None
    } else if v & VIRTUAL != 0 {
        Some((((v >> 32) & 0x7fff_ffff) as u32, Some(v as u32)))
    } else {
        let index = (v & 0xffff_ffff) as u32;
        index.checked_sub(1).map(|i| (i, None))
    }
}

pub fn build(ui: &Ui, scale: f64, window_label: &str) -> TreeUpdate {
    let mut nodes = Vec::new();
    let mut window = Node::new(Role::Window);
    window.set_label(window_label);
    window.set_children(ui.root().map(widget_id).into_iter().collect::<Vec<_>>());
    nodes.push((WINDOW, window));
    let mut focus = WINDOW;
    let mut stack: Vec<WidgetId> = ui.root().into_iter().collect();
    while let Some(id) = stack.pop() {
        let Some((widget, rect, children)) = ui.a11y_parts(id) else {
            continue;
        };
        let mut node = Node::new(widget.role());
        let mut extra = Vec::new();
        let mut cx = A11yCx {
            node: &mut node,
            rect,
            index: id.index,
            scale,
            extra: &mut extra,
            virtual_children: Vec::new(),
            focus_item: None,
        };
        let bounds = cx.bounds(rect);
        cx.node.set_bounds(bounds);
        if widget.focusable() {
            cx.node.add_action(accesskit::Action::Focus);
        }
        widget.accessibility(&mut cx);
        let mut kids = std::mem::take(&mut cx.virtual_children);
        let focus_item = cx.focus_item;
        kids.extend(children.iter().map(|&c| widget_id(c)));
        node.set_children(kids);
        if ui.focused() == Some(id) {
            focus = match focus_item {
                Some(item) => virtual_id(id.index, item),
                None => widget_id(id),
            };
        }
        nodes.push((widget_id(id), node));
        nodes.extend(extra);
        stack.extend(children.iter().rev());
    }
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(WINDOW)),
        tree_id: TreeId::ROOT,
        focus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        let w = WidgetId {
            index: 41,
            generation: 7,
        };
        assert_eq!(decode(widget_id(w)), Some((41, None)));
        assert_eq!(decode(virtual_id(41, 99_999)), Some((41, Some(99_999))));
        assert_eq!(decode(WINDOW), None);
        assert_ne!(widget_id(w), WINDOW);
        assert_ne!(virtual_id(0, 0), WINDOW);
    }
}
