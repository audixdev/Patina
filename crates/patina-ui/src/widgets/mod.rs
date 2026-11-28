//! Basic widgets: containers, label, button, single-line text input,
//! scroll container and virtualised list.

mod button;
mod container;
mod label;
mod list;
mod scroll_view;
mod text_input;

pub use button::{Button, ButtonVariant};
pub use container::{Container, Sides};
pub use label::{Label, TextRole};
pub use list::{ListModel, VirtualList};
pub use scroll_view::{SCROLLBAR_W, ScrollView, paint_hscrollbar, paint_scrollbar};
pub use text_input::TextInput;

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
