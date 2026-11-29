//! Tree tests: layout, geometry, hit testing, focus, capture, hover,
//! invalidation and idle behaviour. All run on `MonoMeasure`, no GPU.

use super::*;
use crate::event::{ImeEvent, Modifiers, ScrollPhase};
use crate::widget::ActionKind;
use crate::widgets::{Button, Container, Label, ScrollView, TextInput, VirtualList};
use crate::{MonoMeasure, WidgetId};
use std::cell::RefCell;
use std::rc::Rc;
use taffy::{Dimension, FlexDirection, Style};

fn px(v: f32) -> Dimension {
    Dimension::length(v)
}

fn sized(w: f32, h: f32) -> Style {
    Style {
        size: taffy::Size {
            width: px(w),
            height: px(h),
        },
        flex_shrink: 0.0,
        ..Default::default()
    }
}

/// Records every event it receives; optionally focusable / handling.
struct Probe {
    style: Style,
    focusable: bool,
    handles: bool,
    log: Rc<RefCell<Vec<String>>>,
    name: &'static str,
}

impl Probe {
    fn new(name: &'static str, style: Style, log: &Rc<RefCell<Vec<String>>>) -> Self {
        Self {
            style,
            focusable: false,
            handles: false,
            log: log.clone(),
            name,
        }
    }
}

impl Widget for Probe {
    fn style(&self, _t: &Theme) -> Style {
        self.style.clone()
    }
    fn focusable(&self) -> bool {
        self.focusable
    }
    fn event(&mut self, _cx: &mut EventCx, ev: &Event) -> bool {
        let kind = match ev {
            Event::PointerMove { .. } => "move",
            Event::PointerDown { .. } => "down",
            Event::PointerUp { .. } => "up",
            Event::PointerEnter => "enter",
            Event::PointerLeave => "leave",
            Event::Key(_) => "key",
            Event::FocusGained => "focus",
            Event::FocusLost => "blur",
            Event::Wheel { .. } => "wheel",
            _ => "other",
        };
        self.log.borrow_mut().push(format!("{}:{kind}", self.name));
        self.handles
    }
}

fn log() -> Rc<RefCell<Vec<String>>> {
    Rc::new(RefCell::new(Vec::new()))
}

fn take(l: &Rc<RefCell<Vec<String>>>) -> Vec<String> {
    std::mem::take(&mut *l.borrow_mut())
}

fn down(x: f32, y: f32) -> Event {
    Event::PointerDown {
        pos: Point::new(x, y),
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
        clicks: 1,
    }
}

fn up(x: f32, y: f32) -> Event {
    Event::PointerUp {
        pos: Point::new(x, y),
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    }
}

fn mv(x: f32, y: f32) -> Event {
    Event::PointerMove {
        pos: Point::new(x, y),
        modifiers: Modifiers::NONE,
    }
}

fn key(k: NamedKey) -> Event {
    Event::Key(KeyEvent::named(k, Modifiers::NONE))
}

fn ui(w: f32, h: f32) -> Ui {
    let mut ui = Ui::new(Theme::verdigris_dark());
    ui.set_viewport(Size::new(w, h));
    ui
}

/// Root row: [a 100×50] [b grows] ; b contains c (20×20 at padding 10).
fn sample(l: &Rc<RefCell<Vec<String>>>) -> (Ui, WidgetId, WidgetId, WidgetId) {
    let mut ui = ui(400.0, 300.0);
    let root = ui.add(Container::row());
    ui.set_root(root);
    let a = ui.add_to(root, Probe::new("a", sized(100.0, 50.0), l));
    let b = ui.add_to(
        root,
        Probe::new(
            "b",
            Style {
                flex_grow: 1.0,
                padding: taffy::Rect {
                    left: taffy::LengthPercentage::length(10.0),
                    right: taffy::LengthPercentage::length(10.0),
                    top: taffy::LengthPercentage::length(10.0),
                    bottom: taffy::LengthPercentage::length(10.0),
                },
                ..Default::default()
            },
            l,
        ),
    );
    let c = ui.add_to(b, Probe::new("c", sized(20.0, 20.0), l));
    ui.layout(&mut MonoMeasure);
    (ui, a, b, c)
}

#[test]
fn flex_layout_and_window_geometry() {
    let l = log();
    let (ui, a, b, c) = sample(&l);
    assert_eq!(
        ui.rect(ui.root().unwrap()),
        Some(Rect::new(0.0, 0.0, 400.0, 300.0))
    );
    assert_eq!(ui.rect(a), Some(Rect::new(0.0, 0.0, 100.0, 50.0)));
    // Row items stretch vertically by default.
    assert_eq!(ui.rect(b), Some(Rect::new(100.0, 0.0, 300.0, 300.0)));
    assert_eq!(ui.rect(c), Some(Rect::new(110.0, 10.0, 20.0, 20.0)));
}

#[test]
fn viewport_change_relayouts() {
    let l = log();
    let (mut ui, _a, b, _c) = sample(&l);
    ui.paint(&mut MonoMeasure);
    assert!(!ui.needs_paint());
    ui.set_viewport(Size::new(600.0, 300.0));
    assert!(ui.needs_layout());
    ui.layout(&mut MonoMeasure);
    assert_eq!(ui.rect(b).unwrap().w, 500.0);
}

#[test]
fn labels_measure_text() {
    let mut ui = ui(400.0, 300.0);
    let root = ui.add(Container::new(Style {
        flex_direction: FlexDirection::Column,
        align_items: taffy::AlignItems::START,
        ..Default::default()
    }));
    ui.set_root(root);
    let lab = ui.add_to(root, Label::new("hello"));
    ui.layout(&mut MonoMeasure);
    let body = ui.theme().type_scale.body;
    let r = ui.rect(lab).unwrap();
    assert_eq!(r.w, 5.0 * body.size * 0.6);
    assert_eq!(r.h, body.line_height);
    // Changing the text re-measures.
    ui.update::<Label, _>(lab, |l| l.set_text("hi"));
    assert!(ui.needs_layout());
    ui.layout(&mut MonoMeasure);
    // taffy rounds layout to whole pixels.
    assert_eq!(ui.rect(lab).unwrap().w, (2.0 * body.size * 0.6).round());
}

#[test]
fn hit_testing_finds_deepest_and_respects_order() {
    let l = log();
    let (mut ui, a, b, c) = sample(&l);
    assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(a));
    assert_eq!(ui.hit_test(Point::new(115.0, 15.0)), Some(c));
    assert_eq!(ui.hit_test(Point::new(200.0, 200.0)), Some(b));
    assert_eq!(ui.hit_test(Point::new(10.0, 100.0)), ui.root());
    assert_eq!(ui.hit_test(Point::new(500.0, 10.0)), None);
    // A later sibling overlapping an earlier one wins.
    let over = ui.add(Probe::new(
        "over",
        Style {
            position: taffy::Position::Absolute,
            inset: taffy::Rect {
                left: taffy::LengthPercentageAuto::length(0.0),
                top: taffy::LengthPercentageAuto::length(0.0),
                right: taffy::LengthPercentageAuto::auto(),
                bottom: taffy::LengthPercentageAuto::auto(),
            },
            ..sized(50.0, 50.0)
        },
        &l,
    ));
    ui.add_child(ui.root().unwrap(), over);
    ui.layout(&mut MonoMeasure);
    assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(over));
}

#[test]
fn scroll_offset_shifts_and_clips_children() {
    let mut ui = ui(200.0, 100.0);
    let root = ui.add(Container::column());
    ui.set_root(root);
    let sv = ui.add_to(
        root,
        ScrollView::new(Style {
            flex_grow: 1.0,
            ..Default::default()
        }),
    );
    let l = log();
    let items: Vec<WidgetId> = (0..10)
        .map(|_| ui.add_to(sv, Probe::new("row", sized(200.0, 30.0), &l)))
        .collect();
    ui.layout(&mut MonoMeasure);
    assert_eq!(ui.widget::<ScrollView>(sv).unwrap().max_offset(), 200.0);
    assert_eq!(ui.hit_test(Point::new(5.0, 95.0)), Some(items[3]));
    ui.update::<ScrollView, _>(sv, |s| s.scroll_to(45.0));
    ui.layout(&mut MonoMeasure);
    assert_eq!(ui.rect(items[0]).unwrap().y, -45.0);
    // Row 0 is clipped away above the view: (5, 0) is row 1 (y = -15..15).
    assert_eq!(ui.hit_test(Point::new(5.0, 0.0)), Some(items[1]));
    let scene = ui.paint(&mut MonoMeasure);
    let _ = scene;
}

#[test]
fn wheel_scroll_animates_then_goes_idle() {
    let mut ui = ui(200.0, 100.0);
    let root = ui.add(Container::column());
    ui.set_root(root);
    let sv = ui.add_to(
        root,
        ScrollView::new(Style {
            flex_grow: 1.0,
            ..Default::default()
        }),
    );
    let l = log();
    for _ in 0..10 {
        ui.add_to(sv, Probe::new("row", sized(200.0, 30.0), &l));
    }
    let mut m = MonoMeasure;
    ui.paint(&mut m);
    assert_eq!(ui.next_wakeup(), None, "idle before input");
    ui.dispatch(
        Event::Wheel {
            pos: Point::new(10.0, 10.0),
            dx: 0.0,
            dy: 60.0,
            phase: ScrollPhase::Wheel,
            modifiers: Modifiers::NONE,
        },
        &mut m,
    );
    assert!(ui.next_wakeup().is_some(), "animation scheduled");
    let mut now = Instant::now();
    let mut frames = 0;
    while ui.next_wakeup().is_some() {
        now += Duration::from_millis(16);
        ui.tick(now, &mut m);
        ui.paint(&mut m);
        frames += 1;
        assert!(frames < 100, "animation never settled");
    }
    assert_eq!(ui.widget::<ScrollView>(sv).unwrap().offset(), 60.0);
    assert!(!ui.needs_paint());
    assert_eq!(ui.next_wakeup(), None, "idle again: no timers, no frames");
}

#[test]
fn invalidation_only_when_something_changed() {
    let l = log();
    let (mut ui, a, _b, _c) = sample(&l);
    let mut m = MonoMeasure;
    ui.paint(&mut m);
    assert!(!ui.needs_paint());
    assert_eq!(ui.damage(), Rect::ZERO);
    // Moving over a probe that does not request paint changes nothing.
    ui.dispatch(mv(10.0, 10.0), &mut m);
    assert!(!ui.needs_paint());
    // A widget asking for paint marks its rect as damaged.
    ui.request_paint(a);
    assert!(ui.needs_paint());
    assert_eq!(ui.damage(), Rect::new(0.0, 0.0, 100.0, 50.0));
    ui.paint(&mut m);
    assert!(!ui.needs_paint());
}

#[test]
fn hover_enter_leave_and_bubbling() {
    let l = log();
    let (mut ui, a, _b, c) = sample(&l);
    let mut m = MonoMeasure;
    ui.dispatch(mv(115.0, 15.0), &mut m);
    // Enter goes root-first to each newly hovered node; move bubbles c → b.
    assert_eq!(take(&l), ["b:enter", "c:enter", "c:move", "b:move"]);
    assert_eq!(ui.hovered(), Some(c));
    ui.dispatch(mv(10.0, 10.0), &mut m);
    assert_eq!(take(&l), ["b:leave", "c:leave", "a:enter", "a:move"]);
    assert_eq!(ui.hovered(), Some(a));
    ui.pointer_left(&mut m);
    assert_eq!(take(&l), ["a:leave"]);
}

#[test]
fn pointer_capture_follows_the_handler() {
    let l = log();
    let (mut ui, a, _b, _c) = sample(&l);
    let mut m = MonoMeasure;
    // `a` does not handle down: nothing is captured.
    ui.dispatch(down(10.0, 10.0), &mut m);
    assert_eq!(ui.captured(), None);
    ui.dispatch(up(10.0, 10.0), &mut m);
    ui.update::<Probe, _>(a, |p| p.handles = true);
    take(&l);
    ui.dispatch(down(10.0, 10.0), &mut m);
    assert_eq!(ui.captured(), Some(a));
    // Moves go to the captured widget even outside it.
    ui.dispatch(mv(300.0, 200.0), &mut m);
    ui.dispatch(up(300.0, 200.0), &mut m);
    assert_eq!(ui.captured(), None);
    let events = take(&l);
    assert!(events.contains(&"a:move".to_string()), "{events:?}");
    assert!(events.contains(&"a:up".to_string()), "{events:?}");
}

#[test]
fn button_clicks_only_when_released_inside() {
    let mut ui = ui(300.0, 100.0);
    let root = ui.add(Container::row());
    ui.set_root(root);
    let btn = ui.add_to(root, Button::new("Go"));
    let mut m = MonoMeasure;
    ui.layout(&mut m);
    let r = ui.rect(btn).unwrap();
    let (cx, cy) = (r.x + 2.0, r.y + 2.0);
    ui.dispatch(down(cx, cy), &mut m);
    assert!(ui.widget::<Button>(btn).unwrap().is_pressed());
    assert_eq!(ui.focused(), Some(btn), "click focuses");
    ui.dispatch(mv(299.0, 99.0), &mut m);
    assert!(!ui.widget::<Button>(btn).unwrap().is_pressed());
    ui.dispatch(up(299.0, 99.0), &mut m);
    assert!(
        ui.take_actions()
            .iter()
            .all(|a| a.kind == ActionKind::Focused),
        "released outside: no click"
    );
    ui.dispatch(down(cx, cy), &mut m);
    ui.dispatch(up(cx, cy), &mut m);
    assert_eq!(
        ui.take_actions(),
        vec![Action {
            source: btn,
            kind: ActionKind::Clicked
        }]
    );
    ui.dispatch(key(NamedKey::Space), &mut m);
    assert_eq!(ui.take_actions().len(), 1, "Space activates");
}

#[test]
fn tab_order_wraps_and_shows_focus_ring() {
    let mut ui = ui(400.0, 100.0);
    let root = ui.add(Container::row());
    ui.set_root(root);
    let b1 = ui.add_to(root, Button::new("One"));
    let group = ui.add_to(root, Container::row());
    let input = ui.add_to(group, TextInput::new());
    let _label = ui.add_to(group, Label::new("not focusable"));
    let b2 = ui.add_to(root, Button::new("Two"));
    let mut m = MonoMeasure;
    ui.layout(&mut m);
    assert_eq!(ui.focus_order(), vec![b1, input, b2]);
    let shift_tab = Event::Key(KeyEvent::named(NamedKey::Tab, Modifiers::SHIFT));
    ui.dispatch(key(NamedKey::Tab), &mut m);
    assert_eq!(ui.focused(), Some(b1));
    assert!(ui.focus_visible());
    ui.dispatch(key(NamedKey::Tab), &mut m);
    assert_eq!(ui.focused(), Some(input));
    assert!(ui.ime_allowed(), "text input enables the IME");
    ui.dispatch(key(NamedKey::Tab), &mut m);
    ui.dispatch(key(NamedKey::Tab), &mut m);
    assert_eq!(ui.focused(), Some(b1), "wraps");
    ui.dispatch(shift_tab, &mut m);
    assert_eq!(ui.focused(), Some(b2));
    // A focus ring is painted on the overlay layer.
    let scene = ui.paint(&mut m);
    assert!(ui.rect(b2).unwrap().right() <= 400.0, "row shrinks to fit");
    let ring = &scene.layers[layers::OVERLAY].quads;
    assert!(
        ring.iter()
            .any(|q| q.border_color == ui.theme().colors.focus_ring)
    );
    // Pointer interaction hides it again.
    let r = ui.rect(b1).unwrap();
    ui.dispatch(down(r.x + 1.0, r.y + 1.0), &mut m);
    assert!(!ui.focus_visible());
    assert_eq!(ui.focused(), Some(b1));
}

#[test]
fn focus_events_and_key_bubbling() {
    let l = log();
    let (mut ui, a, b, c) = sample(&l);
    ui.update::<Probe, _>(b, |p| p.focusable = true);
    ui.update::<Probe, _>(c, |p| p.focusable = true);
    let mut m = MonoMeasure;
    ui.dispatch(down(115.0, 15.0), &mut m);
    assert_eq!(ui.focused(), Some(c));
    take(&l);
    ui.dispatch(down(200.0, 200.0), &mut m);
    assert_eq!(ui.focused(), Some(b));
    let ev: Vec<String> = take(&l)
        .into_iter()
        .filter(|e| !e.ends_with("enter") && !e.ends_with("leave"))
        .collect();
    assert_eq!(&ev[..3], ["c:blur", "b:focus", "b:down"]);
    // Clicking non-focusable chrome keeps focus.
    ui.dispatch(down(10.0, 10.0), &mut m);
    assert_eq!(ui.focused(), Some(b));
    ui.set_focus(Some(c), &mut m);
    take(&l);
    ui.dispatch(key(NamedKey::Enter), &mut m);
    assert_eq!(take(&l), ["c:key", "b:key"], "unhandled keys bubble");
    let _ = a;
}

#[test]
fn text_input_typing_ime_and_actions() {
    let mut ui = ui(400.0, 100.0);
    let root = ui.add(Container::row());
    ui.set_root(root);
    let input = ui.add_to(root, TextInput::new().placeholder("Search"));
    let mut m = MonoMeasure;
    ui.set_focus(Some(input), &mut m);
    for ch in ["a", "b"] {
        ui.dispatch(Event::Key(KeyEvent::character(ch, Modifiers::NONE)), &mut m);
    }
    ui.dispatch(
        Event::Ime(ImeEvent::Preedit("に".into(), Some((3, 3)))),
        &mut m,
    );
    assert_eq!(ui.widget::<TextInput>(input).unwrap().preedit(), Some("に"));
    // Keys are swallowed while composing.
    ui.dispatch(key(NamedKey::Backspace), &mut m);
    ui.dispatch(Event::Ime(ImeEvent::Commit("日".into())), &mut m);
    ui.dispatch(key(NamedKey::Enter), &mut m);
    let t = ui.widget::<TextInput>(input).unwrap();
    assert_eq!(t.text(), "ab日");
    assert_eq!(t.preedit(), None);
    let kinds: Vec<ActionKind> = ui
        .take_actions()
        .into_iter()
        .map(|a| a.kind)
        .filter(|k| *k != ActionKind::Focused)
        .collect();
    assert_eq!(
        kinds,
        [
            ActionKind::TextChanged,
            ActionKind::TextChanged,
            ActionKind::TextChanged,
            ActionKind::Submitted
        ]
    );
    // Painting reports the caret as the IME area.
    ui.paint(&mut m);
    let area = ui.ime_area().expect("ime area");
    let r = ui.rect(input).unwrap();
    assert!(r.contains(Point::new(area.x, area.y + 1.0)));
}

#[test]
fn text_input_mouse_selection() {
    let mut ui = ui(400.0, 100.0);
    let root = ui.add(Container::row());
    ui.set_root(root);
    let input = ui.add_to(root, TextInput::new().with_text("hello world"));
    let mut m = MonoMeasure;
    ui.layout(&mut m);
    let r = ui.rect(input).unwrap();
    let adv = ui.theme().type_scale.body.size * 0.6;
    let text_x = r.x + ui.theme().spacing.md + 1.0;
    let y = r.y + r.h / 2.0;
    ui.dispatch(down(text_x + 2.0 * adv, y), &mut m);
    ui.dispatch(mv(text_x + 7.0 * adv, y), &mut m);
    ui.dispatch(up(text_x + 7.0 * adv, y), &mut m);
    assert_eq!(ui.widget::<TextInput>(input).unwrap().selection(), 2..7);
    // Double click selects a word.
    ui.dispatch(down(text_x + 8.0 * adv, y), &mut m);
    ui.dispatch(up(text_x + 8.0 * adv, y), &mut m);
    ui.dispatch(down(text_x + 8.0 * adv, y), &mut m);
    ui.dispatch(up(text_x + 8.0 * adv, y), &mut m);
    assert_eq!(ui.widget::<TextInput>(input).unwrap().selection(), 6..11);
}

#[test]
fn virtual_list_paints_only_visible_rows() {
    let mut ui = ui(300.0, 220.0);
    let root = ui.add(Container::column());
    ui.set_root(root);
    let items: Vec<String> = (0..1_000_000).map(|i| format!("item {i}")).collect();
    let list = ui.add_to(root, VirtualList::new("Items", items));
    let mut m = MonoMeasure;
    let scene = ui.paint(&mut m);
    let row_h = ui.widget::<VirtualList>(list).unwrap().row_height();
    let visible = (220.0 / row_h).ceil() as usize;
    assert_eq!(scene.text_count(), visible);
    assert_eq!(scene.texts().next().unwrap().text, "item 0");
    // Keyboard: End jumps to the last row and scrolls it into view.
    ui.set_focus(Some(list), &mut m);
    ui.dispatch(key(NamedKey::End), &mut m);
    let l = ui.widget::<VirtualList>(list).unwrap();
    assert_eq!(l.selected(), Some(999_999));
    assert_eq!(l.offset(), 1_000_000.0 * row_h - 220.0);
    let scene = ui.paint(&mut m);
    assert!(scene.text_count() <= visible + 1);
    assert!(scene.texts().any(|t| t.text == "item 999999"));
    assert_eq!(
        ui.take_actions().last().map(|a| a.kind.clone()),
        Some(ActionKind::SelectionChanged(999_999))
    );
    ui.dispatch(key(NamedKey::Home), &mut m);
    ui.dispatch(key(NamedKey::ArrowDown), &mut m);
    ui.dispatch(key(NamedKey::Enter), &mut m);
    let kinds: Vec<ActionKind> = ui.take_actions().into_iter().map(|a| a.kind).collect();
    assert_eq!(
        kinds,
        [
            ActionKind::SelectionChanged(0),
            ActionKind::SelectionChanged(1),
            ActionKind::Activated(1)
        ]
    );
    // Click selects the row under the pointer.
    let r = ui.rect(list).unwrap();
    ui.dispatch(down(r.x + 5.0, r.y + 2.5 * row_h), &mut m);
    assert_eq!(ui.widget::<VirtualList>(list).unwrap().selected(), Some(2));
}

#[test]
fn remove_cleans_up_subtree_and_state() {
    let l = log();
    let (mut ui, _a, b, c) = sample(&l);
    let mut m = MonoMeasure;
    ui.update::<Probe, _>(c, |p| p.focusable = true);
    ui.set_focus(Some(c), &mut m);
    let before = ui.len();
    ui.remove(b);
    assert_eq!(ui.len(), before - 2);
    assert!(!ui.contains(b) && !ui.contains(c));
    assert_eq!(ui.focused(), None);
    assert!(ui.widget::<Probe>(c).is_none(), "stale id");
    // The slot is reused with a new generation; the old id stays dead.
    let d = ui.add(Probe::new("d", sized(1.0, 1.0), &l));
    assert!(d.index == b.index || d.index == c.index);
    assert!(ui.contains(d) && !ui.contains(b) && !ui.contains(c));
    ui.layout(&mut m);
}

#[test]
fn theme_switch_restyles_and_repaints() {
    let mut ui = ui(300.0, 100.0);
    let root = ui.add(Container::row().background(|c| c.window_bg));
    ui.set_root(root);
    let mut m = MonoMeasure;
    let dark = ui.paint(&mut m);
    ui.set_theme(Theme::verdigris_light());
    assert!(ui.needs_paint());
    let light = ui.paint(&mut m);
    assert_ne!(
        dark.layers[0].quads[0].color,
        light.layers[0].quads[0].color
    );
    assert_eq!(light.layers[0].quads[0].color, ui.theme().colors.window_bg);
}

#[test]
fn accessibility_tree_mirrors_widgets() {
    let mut ui = ui(400.0, 200.0);
    let root = ui.add(Container::column());
    ui.set_root(root);
    let btn = ui.add_to(root, Button::new("Save"));
    let input = ui.add_to(root, TextInput::new().with_text("héllo"));
    let list = ui.add_to(
        root,
        VirtualList::new("Files", vec!["a".to_string(), "b".to_string()]),
    );
    let mut m = MonoMeasure;
    ui.layout(&mut m);
    ui.set_focus(Some(list), &mut m);
    ui.dispatch(key(NamedKey::ArrowDown), &mut m);
    let tree = ui.accessibility(2.0, "Patina");
    let find = |id: accesskit::NodeId| {
        tree.nodes
            .iter()
            .find(|(n, _)| *n == id)
            .map(|(_, node)| node)
            .unwrap_or_else(|| panic!("node {id:?} missing"))
    };
    let window = find(crate::a11y::WINDOW);
    assert_eq!(window.role(), accesskit::Role::Window);
    let b = find(crate::a11y::widget_id(btn));
    assert_eq!(b.role(), accesskit::Role::Button);
    assert_eq!(b.label(), Some("Save"));
    let br = ui.rect(btn).unwrap();
    assert_eq!(b.bounds().unwrap().x1, br.right() as f64 * 2.0);
    let t = find(crate::a11y::widget_id(input));
    assert_eq!(t.role(), accesskit::Role::TextInput);
    assert_eq!(t.value(), Some("héllo"));
    let sel = t.text_selection().unwrap();
    assert_eq!(sel.focus.character_index, 5, "character index, not bytes");
    let lst = find(crate::a11y::widget_id(list));
    assert_eq!(lst.role(), accesskit::Role::List);
    assert_eq!(lst.size_of_set(), Some(2));
    assert_eq!(lst.children().len(), 2, "visible rows exposed");
    // Focus is reported on the selected row.
    let row0 = crate::a11y::virtual_id(list.index, 0);
    assert_eq!(tree.focus, row0);
    assert_eq!(find(row0).is_selected(), Some(true));
    // AT click on the second row selects it.
    ui.a11y_action(
        &accesskit::ActionRequest {
            action: accesskit::Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: crate::a11y::virtual_id(list.index, 1),
            data: None,
        },
        &mut m,
    );
    assert_eq!(ui.widget::<VirtualList>(list).unwrap().selected(), Some(1));
    // AT focus request moves focus and shows the ring.
    ui.a11y_action(
        &accesskit::ActionRequest {
            action: accesskit::Action::Focus,
            target_tree: accesskit::TreeId::ROOT,
            target_node: crate::a11y::widget_id(btn),
            data: None,
        },
        &mut m,
    );
    assert_eq!(ui.focused(), Some(btn));
    assert!(ui.focus_visible());
}

#[test]
fn icons_in_buttons_and_list_rows() {
    use crate::widgets::ListModel;
    use std::borrow::Cow;
    struct Files;
    impl ListModel for Files {
        fn len(&self) -> usize {
            100
        }
        fn label(&self, i: usize) -> Cow<'_, str> {
            Cow::Owned(format!("f{i}"))
        }
        fn icon(&self, i: usize) -> Option<crate::Icon> {
            i.is_multiple_of(2).then_some(crate::Icon::Folder)
        }
    }
    let mut ui = ui(300.0, 110.0);
    let root = ui.add(Container::column());
    ui.set_root(root);
    let plain = ui.add_to(root, Button::new("Go"));
    let with_icon = ui.add_to(root, Button::new("Go").icon(crate::Icon::Sun));
    let _list = ui.add_to(root, VirtualList::new("Files", Files));
    let mut m = MonoMeasure;
    let scene = ui.paint(&mut m);
    let (a, b) = (ui.rect(plain).unwrap(), ui.rect(with_icon).unwrap());
    assert_eq!(b.w - a.w, 16.0 + ui.theme().spacing.sm, "icon + gap");
    let list_icons = scene
        .layers
        .iter()
        .flat_map(|l| &l.icons)
        .filter(|i| i.icon == crate::Icon::Folder)
        .count();
    let rows = scene.texts().filter(|t| t.text.starts_with('f')).count();
    assert!(rows > 0);
    assert_eq!(list_icons, rows.div_ceil(2), "every even visible row");
    assert!(
        scene
            .layers
            .iter()
            .flat_map(|l| &l.icons)
            .any(|i| i.icon == crate::Icon::Sun)
    );
}

fn grow() -> Style {
    Style {
        flex_grow: 1.0,
        ..Default::default()
    }
}

#[test]
fn split_lays_out_tracks_and_drags_its_sash() {
    use crate::widgets::{Axis, Split, Track};
    let l = log();
    let mut ui = ui(1004.0, 300.0);
    let root = ui.add(Container::row());
    ui.set_root(root);
    let split = ui.add_to(
        root,
        Split::new(
            Axis::Horizontal,
            vec![Track::Fixed(200.0), Track::Flex(1.0)],
        ),
    );
    let a = ui.add_to(split, Probe::new("a", grow(), &l));
    let b = ui.add_to(split, Probe::new("b", grow(), &l));
    ui.layout(&mut MonoMeasure);
    assert_eq!(ui.rect(a).unwrap(), Rect::new(0.0, 0.0, 200.0, 300.0));
    assert_eq!(ui.rect(b).unwrap(), Rect::new(204.0, 0.0, 800.0, 300.0));
    // The sash is the split itself.
    assert_eq!(ui.hit_test(Point::new(202.0, 50.0)), Some(split));
    ui.dispatch(mv(202.0, 50.0), &mut MonoMeasure);
    assert_eq!(ui.cursor(), CursorIcon::ResizeHorizontal);
    ui.dispatch(down(202.0, 50.0), &mut MonoMeasure);
    ui.dispatch(mv(302.0, 50.0), &mut MonoMeasure);
    ui.dispatch(up(302.0, 50.0), &mut MonoMeasure);
    ui.layout(&mut MonoMeasure);
    assert_eq!(ui.rect(a).unwrap().w, 300.0);
    assert!(
        ui.take_actions()
            .iter()
            .any(|a| a.kind == ActionKind::Resized)
    );
    // Hiding a pane (child and track) gives its space to the other.
    ui.set_hidden(a, true);
    ui.update::<Split, _>(split, |s| s.set_track_hidden(0, true));
    ui.layout(&mut MonoMeasure);
    assert_eq!(ui.rect(b).unwrap(), Rect::new(0.0, 0.0, 1004.0, 300.0));
    assert!(ui.rect(a).unwrap().is_empty());
}

#[test]
fn posted_events_and_timers() {
    let l = log();
    let (mut ui, a, _b, c) = sample(&l);
    ui.update::<Probe, _>(c, |p| p.handles = false);
    ui.post(
        c,
        Event::Command {
            id: "x".into(),
            arg: None,
        },
    );
    assert!(ui.has_posted());
    assert!(take(&l).is_empty(), "delivered only on flush");
    ui.flush_posted(&mut MonoMeasure);
    // Unhandled commands bubble: c, then b, then the root (a container).
    assert_eq!(take(&l), vec!["c:other", "b:other"]);
    // Timers: a widget asking for one gets Event::Timer when it is due.
    struct T(Rc<RefCell<Vec<String>>>);
    impl Widget for T {
        fn event(&mut self, cx: &mut EventCx, ev: &Event) -> bool {
            match ev {
                Event::FocusGained => cx.request_timer(Duration::from_millis(5)),
                Event::Timer => self.0.borrow_mut().push("timer".into()),
                _ => {}
            }
            true
        }
        fn focusable(&self) -> bool {
            true
        }
    }
    let t = ui.add_to(a, T(l.clone()));
    ui.set_focus(Some(t), &mut MonoMeasure);
    let due = ui.next_wakeup().expect("timer wakeup");
    ui.tick(due - Duration::from_millis(1), &mut MonoMeasure);
    assert!(take(&l).is_empty());
    ui.tick(due, &mut MonoMeasure);
    assert_eq!(take(&l), vec!["timer"]);
    assert_eq!(ui.next_wakeup(), None, "idle again");
}

#[test]
fn popup_floats_and_dismisses() {
    use crate::widgets::{Anchor, Menu, MenuItem, Popup};
    let l = log();
    let (mut ui, _a, b, _c) = sample(&l);
    let root = ui.root().unwrap();
    let popup = ui.add_to(
        root,
        Popup::new("Menu", Anchor::At(Point::new(390.0, 10.0))),
    );
    let menu = ui.add_to(
        popup,
        Menu::new(
            "Menu",
            vec![MenuItem::command("Close", "Ctrl+W"), MenuItem::Separator],
        ),
    );
    ui.layout(&mut MonoMeasure);
    let m = ui.rect(menu).unwrap();
    // Moved left so it stays inside the 400-px window.
    assert!(m.right() <= 400.0 && m.w > 100.0, "{m:?}");
    // The menu paints on a higher stacking level than the tree below.
    let scene = ui.paint(&mut MonoMeasure);
    assert!(scene.layers.len() > crate::scene::layers::PER_LEVEL);
    // A press on the menu item activates it; a press outside dismisses.
    let item = Point::new(m.x + 20.0, m.y + 12.0);
    ui.dispatch(down(item.x, item.y), &mut MonoMeasure);
    ui.dispatch(up(item.x, item.y), &mut MonoMeasure);
    assert!(
        ui.take_actions()
            .iter()
            .any(|a| a.kind == ActionKind::Activated(0))
    );
    ui.dispatch(down(5.0, 290.0), &mut MonoMeasure);
    let acts = ui.take_actions();
    assert!(
        acts.iter()
            .any(|a| a.source == popup && a.kind == ActionKind::Dismissed)
    );
    assert!(
        !take(&l).iter().any(|e| e.starts_with("b:down")),
        "backdrop eats the press"
    );
    let _ = b;
}

#[test]
fn tooltips_show_after_a_rest_and_hide_on_input() {
    let mut ui = ui(400.0, 300.0);
    let root = ui.add(Container::row());
    ui.set_root(root);
    let b = ui.add_to(
        root,
        Button::new("Split Editor")
            .icon(crate::Icon::Search)
            .icon_only(),
    );
    ui.layout(&mut MonoMeasure);
    let c = ui.rect(b).unwrap().center();
    ui.dispatch(mv(c.x, c.y), &mut MonoMeasure);
    assert_eq!(ui.tooltip(), None);
    let due = ui.next_wakeup().expect("tooltip timer");
    ui.tick(due, &mut MonoMeasure);
    assert_eq!(ui.tooltip(), Some("Split Editor"));
    let scene = ui.paint(&mut MonoMeasure);
    assert!(scene.texts().any(|t| t.text == "Split Editor"));
    ui.dispatch(key(NamedKey::Escape), &mut MonoMeasure);
    assert_eq!(ui.tooltip(), None);
    assert_eq!(ui.next_wakeup(), None);
}

#[test]
fn clipping_widgets_clip_their_own_painting() {
    struct Rows(bool);
    impl Widget for Rows {
        fn style(&self, _t: &Theme) -> Style {
            sized(100.0, 30.0)
        }
        fn clips_children(&self) -> bool {
            self.0
        }
        fn paint(&mut self, cx: &mut PaintCx) {
            let r = cx.rect();
            let style = crate::widgets::TextRole::Body.style(cx.theme());
            // A row that starts inside and ends below the widget.
            cx.scene().text(
                Point::new(r.x, r.bottom() - 5.0),
                "row",
                style,
                patina_theme::Color::hex(0xffffff),
                50.0,
            );
        }
    }
    let mut ui = ui(200.0, 200.0);
    let root = ui.add(Container::column());
    ui.set_root(root);
    let a = ui.add_to(root, Rows(true));
    let b = ui.add_to(root, Rows(false));
    let scene = ui.paint(&mut MonoMeasure);
    let clips: Vec<Rect> = scene.texts().map(|t| t.clip).collect();
    assert_eq!(clips[0], ui.rect(a).unwrap(), "clipped to its own rect");
    assert_eq!(clips[1], Rect::new(0.0, 0.0, 200.0, 200.0), "not clipped");
    let _ = b;
}

#[test]
fn action_timers_fire_once_and_wake_the_loop() {
    let mut u = ui(100.0, 100.0);
    let root = u.add(Container::column());
    u.set_root(root);
    assert_eq!(u.next_wakeup(), None);
    u.request_action_timer(root, std::time::Duration::from_millis(50));
    // Replaced, not stacked.
    u.request_action_timer(root, std::time::Duration::from_millis(100));
    let due = u.next_wakeup().expect("a wakeup for the timer");
    u.fire_action_timers(Instant::now());
    assert!(u.take_actions().is_empty(), "not due yet");
    u.tick(due, &mut MonoMeasure);
    let a = u.take_actions();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].kind, ActionKind::Timer);
    assert_eq!(u.next_wakeup(), None);
}

#[test]
fn tree_rows_offer_context_menus() {
    use crate::widgets::{Tree, TreeModel};
    struct M;
    impl TreeModel for M {
        fn len(&self) -> usize {
            3
        }
        fn label(&self, _: usize) -> std::borrow::Cow<'_, str> {
            "row".into()
        }
        fn depth(&self, _: usize) -> usize {
            0
        }
        fn expandable(&self, _: usize) -> bool {
            false
        }
        fn expanded(&self, _: usize) -> bool {
            false
        }
        fn muted(&self, i: usize) -> bool {
            i == 1
        }
    }
    let mut u = ui(200.0, 200.0);
    let t = u.add(Tree::new("t", M));
    u.set_root(t);
    u.layout(&mut MonoMeasure);
    u.dispatch(
        Event::PointerDown {
            pos: Point::new(20.0, 30.0),
            button: PointerButton::Secondary,
            modifiers: Modifiers::NONE,
            clicks: 1,
        },
        &mut MonoMeasure,
    );
    let acts: Vec<ActionKind> = u.take_actions().into_iter().map(|a| a.kind).collect();
    assert!(acts.contains(&ActionKind::ContextMenu(1)), "{acts:?}");
    // Muted rows paint in the muted color.
    let s = u.paint(&mut MonoMeasure);
    let muted = u.theme().colors.text_muted;
    assert!(s.layers[0].texts.iter().any(|t| t.color == muted));
}
