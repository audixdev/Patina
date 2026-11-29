//! The [`Widget`] trait and the contexts widgets receive (ADR 0003).

use crate::clipboard::Clipboard;
use crate::event::Event;
use crate::geom::{Point, Rect, Size};
use crate::scene::Scene;
use crate::text::TextMeasure;
use patina_theme::Theme;
use std::any::Any;

/// A handle to a node in the [`crate::Ui`] tree. Stale handles (to removed
/// nodes) are detected by the generation counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WidgetId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

/// Pointer cursor shape requested by the hovered widget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorIcon {
    #[default]
    Default,
    Pointer,
    Text,
    ResizeHorizontal,
    ResizeVertical,
    NotAllowed,
}

/// What a widget reports to the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionKind {
    /// A button was activated (pointer, keyboard or assistive technology).
    Clicked,
    /// The text of an input changed.
    TextChanged,
    /// Enter was pressed in an input.
    Submitted,
    /// A list's selected row changed.
    SelectionChanged(usize),
    /// A list row was activated (double click or Enter).
    Activated(usize),
    /// The caret or selection of a text widget moved without a text change.
    CaretMoved,
    /// A split's pane sizes changed by dragging a sash.
    Resized,
    /// A tab was clicked (or chosen by assistive technology).
    TabSelected(usize),
    /// A tab's close button (or a middle click) asked to close it.
    TabClosed(usize),
    /// A tab was dragged to another position in the same bar.
    TabMoved { from: usize, to: usize },
    /// A tab was dragged out of its bar and released at
    /// [`crate::Ui::pointer`] (e.g. onto another editor group).
    TabDropped(usize),
    /// A popup was dismissed (Escape, or a click outside it).
    Dismissed,
    /// A tree row was expanded (`true`) or collapsed.
    Expanded(usize, bool),
    /// Keyboard focus moved to the action's source widget.
    Focused,
    /// A context menu was asked for on a row (secondary click at
    /// [`crate::Ui::pointer`], or Shift+F10 on the selected row).
    ContextMenu(usize),
    /// An app timer requested with [`crate::Ui::request_action_timer`].
    Timer,
    /// The pointer rested over content long enough for a hover (editors).
    PointerRested,
    /// The pointer left what a shown hover was for.
    HoverEnded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub source: WidgetId,
    pub kind: ActionKind,
}

/// Interaction state of a widget, as seen while handling an event or
/// painting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WidgetState {
    pub focused: bool,
    /// The pointer is over this widget or one of its descendants.
    pub hovered: bool,
    /// This widget holds the pointer capture (a press started on it).
    pub captured: bool,
    /// Focus was reached by keyboard, so a focus ring should show.
    pub focus_visible: bool,
}

/// Requests a widget makes while handling an event or painting. Applied by
/// the tree after the call returns.
#[derive(Default)]
pub(crate) struct Requests {
    pub paint: bool,
    pub layout: bool,
    pub focus: bool,
    pub resign_focus: bool,
    pub release_pointer: bool,
    pub anim: bool,
    pub actions: Vec<ActionKind>,
    pub ime_area: Option<Rect>,
    pub timer: Option<std::time::Duration>,
}

macro_rules! common_cx_methods {
    () => {
        pub fn id(&self) -> WidgetId {
            self.id
        }

        /// This widget's border box in window coordinates.
        pub fn rect(&self) -> Rect {
            self.rect
        }

        pub fn theme(&self) -> &Theme {
            self.theme
        }

        pub fn text(&mut self) -> &mut dyn TextMeasure {
            &mut *self.text
        }

        pub fn state(&self) -> WidgetState {
            self.state
        }

        pub fn is_focused(&self) -> bool {
            self.state.focused
        }

        pub fn is_hovered(&self) -> bool {
            self.state.hovered
        }

        pub fn has_capture(&self) -> bool {
            self.state.captured
        }

        /// Ask for another [`Event::AnimFrame`] at the next frame.
        pub fn request_anim_frame(&mut self) {
            self.req.anim = true;
        }

        /// Deliver [`Event::Timer`] to this widget after `after` (replaces
        /// an earlier timer of this widget). No frames run meanwhile.
        pub fn request_timer(&mut self, after: std::time::Duration) {
            self.req.timer = Some(after);
        }
    };
}

pub struct EventCx<'a> {
    pub(crate) id: WidgetId,
    pub(crate) rect: Rect,
    pub(crate) state: WidgetState,
    pub(crate) theme: &'a Theme,
    pub(crate) text: &'a mut dyn TextMeasure,
    pub(crate) req: &'a mut Requests,
    pub(crate) clipboard: &'a mut dyn Clipboard,
}

impl EventCx<'_> {
    common_cx_methods!();

    /// The clipboard and primary selection.
    pub fn clipboard(&mut self) -> &mut dyn Clipboard {
        &mut *self.clipboard
    }

    /// Repaint (this widget's appearance changed).
    pub fn request_paint(&mut self) {
        self.req.paint = true;
    }

    /// Re-run layout (this widget's style or intrinsic size changed).
    pub fn request_layout(&mut self) {
        self.req.layout = true;
        self.req.paint = true;
    }

    pub fn request_focus(&mut self) {
        self.req.focus = true;
    }

    pub fn resign_focus(&mut self) {
        self.req.resign_focus = true;
    }

    /// Give up the pointer capture before the button is released.
    pub fn release_pointer(&mut self) {
        self.req.release_pointer = true;
    }

    /// Report an action to the application.
    pub fn emit(&mut self, kind: ActionKind) {
        self.req.actions.push(kind);
    }
}

pub struct PaintCx<'a> {
    pub(crate) id: WidgetId,
    pub(crate) rect: Rect,
    pub(crate) state: WidgetState,
    pub(crate) theme: &'a Theme,
    pub(crate) text: &'a mut dyn TextMeasure,
    pub(crate) req: &'a mut Requests,
    pub(crate) scene: &'a mut Scene,
}

impl PaintCx<'_> {
    common_cx_methods!();

    pub fn scene(&mut self) -> &mut Scene {
        self.scene
    }

    /// Where the IME candidate window should appear (the caret), in window
    /// coordinates. Only honoured for the focused widget.
    pub fn set_ime_area(&mut self, r: Rect) {
        self.req.ime_area = Some(r);
    }
}

pub struct MeasureCx<'a> {
    pub(crate) theme: &'a Theme,
    pub(crate) text: &'a mut dyn TextMeasure,
}

impl MeasureCx<'_> {
    pub fn theme(&self) -> &Theme {
        self.theme
    }

    pub fn text(&mut self) -> &mut dyn TextMeasure {
        &mut *self.text
    }
}

/// Result of layout for one node, passed to [`Widget::layout`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutInfo {
    /// The node's own size (border box).
    pub size: Size,
    /// Extent of its children (including its own end padding), which can be
    /// larger than `size` for scroll containers.
    pub content: Size,
}

/// Accessibility context: fill in `node`, optionally add virtual children
/// (rows of a virtualised list, the text run of an input).
pub struct A11yCx<'a> {
    pub(crate) node: &'a mut accesskit::Node,
    pub(crate) rect: Rect,
    pub(crate) index: u32,
    pub(crate) scale: f64,
    pub(crate) extra: &'a mut Vec<(accesskit::NodeId, accesskit::Node)>,
    pub(crate) virtual_children: Vec<accesskit::NodeId>,
    pub(crate) focus_item: Option<u32>,
}

impl A11yCx<'_> {
    pub fn node(&mut self) -> &mut accesskit::Node {
        self.node
    }

    /// The widget's rectangle (logical window coordinates).
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Converts a logical rectangle to AccessKit (physical) coordinates.
    pub fn bounds(&self, r: Rect) -> accesskit::Rect {
        let s = self.scale;
        accesskit::Rect::new(
            r.x as f64 * s,
            r.y as f64 * s,
            r.right() as f64 * s,
            r.bottom() as f64 * s,
        )
    }

    /// The AccessKit id of virtual child `item` of this widget.
    pub fn child_id(&self, item: u32) -> accesskit::NodeId {
        crate::a11y::virtual_id(self.index, item)
    }

    /// Adds a virtual child (appended before real children).
    pub fn push_child(&mut self, item: u32, node: accesskit::Node) {
        let id = self.child_id(item);
        self.virtual_children.push(id);
        self.extra.push((id, node));
    }

    /// When this widget is focused, report virtual child `item` as the
    /// focused node (e.g. a list's selected row).
    pub fn set_focus_item(&mut self, item: u32) {
        self.focus_item = Some(item);
    }
}

/// A node in the retained tree. All methods have defaults, so a plain
/// container only needs `style`.
pub trait Widget: Any {
    /// Flexbox style. Called on insertion, after `request_layout`, after
    /// `Ui::update` and on theme changes.
    fn style(&self, _theme: &Theme) -> taffy::Style {
        taffy::Style::default()
    }

    /// Whether `measure` should be called (leaf widgets with intrinsic size).
    fn measures(&self) -> bool {
        false
    }

    /// Content size (without padding and border, which taffy adds).
    fn measure(
        &mut self,
        _cx: &mut MeasureCx,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        Size::ZERO
    }

    /// Called after every layout pass with the node's final size.
    fn layout(&mut self, _info: &LayoutInfo) {}

    /// After `layout`: the style depends on the layout result and changed
    /// (e.g. a popup moving inside the window). The tree restyles and lays
    /// out once more.
    fn wants_restyle(&self) -> bool {
        false
    }

    /// Returns true if the event was handled (stops bubbling).
    fn event(&mut self, _cx: &mut EventCx, _event: &Event) -> bool {
        false
    }

    /// Paints this widget below its children.
    fn paint(&mut self, _cx: &mut PaintCx) {}

    /// Paints above its children (scrollbars, overlays).
    fn paint_over(&mut self, _cx: &mut PaintCx) {}

    fn focusable(&self) -> bool {
        false
    }

    /// Whether the IME should be enabled while this widget has focus.
    fn accepts_text_input(&self) -> bool {
        false
    }

    fn cursor(&self) -> CursorIcon {
        CursorIcon::Default
    }

    /// Text shown after the pointer rests over this widget at `pos`
    /// (window coordinates). The deepest hovered widget with one wins.
    fn tooltip(&self, _pos: Point, _rect: Rect) -> Option<String> {
        None
    }

    /// Children are shifted by minus this offset (scroll containers).
    fn scroll_offset(&self) -> Point {
        Point::ZERO
    }

    /// Children are clipped to this widget's rectangle.
    fn clips_children(&self) -> bool {
        false
    }

    /// Hit testing sees through this widget (its children still get hit):
    /// non-modal popups.
    fn pointer_transparent(&self) -> bool {
        false
    }

    /// This widget and its subtree paint one stacking level above their
    /// parent (popups, menus, tooltips), and are not clipped by ancestors.
    fn floats(&self) -> bool {
        false
    }

    /// Scroll containers: bring `target` (a descendant's rectangle, window
    /// coordinates) into view; `own` is this widget's rectangle. Returns
    /// whether the offset changed. Called when Tab moves focus.
    fn scroll_into_view(&mut self, _target: Rect, _own: Rect) -> bool {
        false
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::GenericContainer
    }

    /// Fill in accessibility properties beyond role, bounds and children.
    fn accessibility(&self, _cx: &mut A11yCx) {}
}

/// Downcasting helpers for `dyn Widget`.
pub(crate) fn downcast_ref<T: Widget>(w: &dyn Widget) -> Option<&T> {
    (w as &dyn Any).downcast_ref::<T>()
}

pub(crate) fn downcast_mut<T: Widget>(w: &mut dyn Widget) -> Option<&mut T> {
    (w as &mut dyn Any).downcast_mut::<T>()
}
