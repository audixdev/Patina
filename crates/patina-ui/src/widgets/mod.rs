//! Widgets: containers, label, button, single-line text input, scroll
//! container, virtualised list and tree, split panes, tabs, popups and
//! menus.

mod button;
mod container;
mod label;
mod list;
mod popup;
mod scroll_view;
mod split;
mod tabs;
mod text_input;
mod tree;

pub use button::{Button, ButtonVariant};
pub use container::{Container, Sides};
pub use label::{Label, TextRole, wrap_text};
pub use list::{ListModel, VirtualList};
pub use popup::{Anchor, Menu, MenuItem, Popup};
pub use scroll_view::{
    SCROLLBAR_W, ScrollView, ScrollbarDrag, hthumb, paint_hscrollbar, paint_scrollbar, vthumb,
};
pub use split::{Axis, Split, Track};
pub use tabs::{Tab, TabBar};
pub use text_input::TextInput;
pub use tree::{Tree, TreeModel};

use patina_theme::{Color, Colors};

/// Picks a color token from the theme, e.g. `|c| c.surface`.
pub type ColorFn = fn(&Colors) -> Color;

pub(crate) fn px(v: f32) -> taffy::LengthPercentage {
    taffy::LengthPercentage::length(v)
}

pub(crate) fn pad(h: f32, v: f32) -> taffy::Rect<taffy::LengthPercentage> {
    taffy::Rect {
        left: px(h),
        right: px(h),
        top: px(v),
        bottom: px(v),
    }
}
