use super::{TextRole, pad};
use crate::event::{Event, NamedKey, PointerButton};
use crate::geom::{Point, Rect, Size};
use crate::icons::Icon;
use crate::widget::{A11yCx, ActionKind, EventCx, MeasureCx, PaintCx, Widget};
use patina_theme::Theme;

/// Icon size in buttons and list rows (logical px).
pub(crate) const ICON_SIZE: f32 = 16.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Accent background: the main action of a view.
    Primary,
    #[default]
    Secondary,
}

/// A push button. Emits [`ActionKind::Clicked`] on pointer release inside
/// the button, Enter or Space while focused, or an AccessKit click.
pub struct Button {
    label: String,
    icon: Option<Icon>,
    label_hidden: bool,
    variant: ButtonVariant,
    /// Pressed and the pointer is still inside.
    pressed: bool,
    /// A toggle button's state (`None`: a plain push button).
    toggled: Option<bool>,
    /// Text shown instead of the label (which stays the accessible name
    /// and the tooltip), e.g. "Aa" for "Match Case".
    short: Option<String>,
    compact: bool,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            label_hidden: false,
            variant: ButtonVariant::Secondary,
            pressed: false,
            toggled: None,
            short: None,
            compact: false,
        }
    }

    /// A toggle button (drawn checked when `on`). Clicks still emit
    /// `Clicked`; the owner flips the state with [`Button::set_toggled`].
    pub fn toggle(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn set_toggled(&mut self, on: bool) {
        self.toggled = Some(on);
    }

    pub fn toggled(&self) -> Option<bool> {
        self.toggled
    }

    /// Shows `text` instead of the label; the label becomes the tooltip.
    pub fn short(mut self, text: impl Into<String>) -> Self {
        self.short = Some(text.into());
        self
    }

    /// Less padding (tool bars).
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn primary(mut self) -> Self {
        self.variant = ButtonVariant::Primary;
        self
    }

    /// Shows `icon` before the label (or alone, if the label is empty; the
    /// label is still used as the accessible name).
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn set_icon(&mut self, icon: Option<Icon>) {
        self.icon = icon;
    }

    fn content_width(&self, text_w: f32, theme: &Theme) -> f32 {
        match self.icon {
            Some(_) if text_w > 0.0 => ICON_SIZE + theme.spacing.sm + text_w,
            Some(_) => ICON_SIZE,
            None => text_w,
        }
    }

    fn shown_label(&self) -> &str {
        if let Some(s) = &self.short {
            return s;
        }
        if self.icon.is_some() && self.label_hidden {
            ""
        } else {
            &self.label
        }
    }

    /// Icon only; the label stays as the accessible name.
    pub fn icon_only(mut self) -> Self {
        self.label_hidden = true;
        self
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    pub fn is_pressed(&self) -> bool {
        self.pressed
    }
}

impl Widget for Button {
    fn style(&self, theme: &Theme) -> taffy::Style {
        let (h, v) = if self.compact {
            (theme.spacing.sm, theme.spacing.xxs)
        } else {
            (theme.spacing.lg, theme.spacing.xs)
        };
        taffy::Style {
            padding: pad(h, v),
            flex_shrink: 0.0,
            align_self: Some(taffy::AlignSelf::CENTER),
            ..Default::default()
        }
    }

    fn measures(&self) -> bool {
        true
    }

    fn measure(
        &mut self,
        cx: &mut MeasureCx,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        let style = TextRole::Body.style(cx.theme());
        let tw = cx.text().width(self.shown_label(), &style);
        Size::new(self.content_width(tw, cx.theme()), style.line_height)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        match event {
            Event::PointerDown {
                button: PointerButton::Primary,
                ..
            } => {
                self.pressed = true;
                cx.request_paint();
                true
            }
            Event::PointerMove { pos, .. } if cx.has_capture() => {
                let inside = cx.rect().contains(*pos);
                if inside != self.pressed {
                    self.pressed = inside;
                    cx.request_paint();
                }
                true
            }
            Event::PointerUp {
                pos,
                button: PointerButton::Primary,
                ..
            } => {
                let fire = self.pressed && cx.rect().contains(*pos);
                self.pressed = false;
                cx.request_paint();
                if fire {
                    cx.emit(ActionKind::Clicked);
                }
                true
            }
            Event::Key(k) if k.is(NamedKey::Enter) || k.is(NamedKey::Space) => {
                cx.emit(ActionKind::Clicked);
                true
            }
            Event::A11yAction {
                action: accesskit::Action::Click,
                ..
            } => {
                cx.emit(ActionKind::Clicked);
                true
            }
            Event::PointerEnter | Event::PointerLeave => {
                cx.request_paint();
                false
            }
            _ => false,
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let theme = cx.theme();
        let c = &theme.colors;
        let hovered = cx.is_hovered();
        let (bg, fg) = match self.variant {
            ButtonVariant::Primary => (
                if self.pressed {
                    c.accent_pressed
                } else if hovered {
                    c.accent_hover
                } else {
                    c.accent
                },
                c.text_on_accent,
            ),
            ButtonVariant::Secondary => (
                if self.pressed {
                    c.button_bg_pressed
                } else if hovered {
                    c.button_bg_hover
                } else {
                    c.button_bg
                },
                c.text,
            ),
        };
        let checked = self.toggled == Some(true);
        let (bg, ring) = if checked {
            (
                if hovered {
                    c.button_bg_hover
                } else {
                    c.list_active
                },
                Some(c.accent),
            )
        } else {
            (bg, None)
        };
        let radius = theme.radii.md;
        let style = TextRole::Body.style(theme);
        let gap = theme.spacing.sm;
        let label = self.shown_label().to_owned();
        let tw = cx.text().width(&label, &style);
        let cw = self.content_width(tw, cx.theme());
        let x0 = r.x + ((r.w - cw) / 2.0).max(0.0);
        let ty = r.y + ((r.h - style.line_height) / 2.0).max(0.0);
        let icon = self.icon;
        let scene = cx.scene();
        match ring {
            Some(ring) => scene.bordered(r, radius, bg, 1.0, ring),
            None => scene.rounded(r, radius, bg),
        }
        let prev = scene.push_clip(r);
        let mut x = x0;
        if let Some(icon) = icon {
            let iy = r.y + ((r.h - ICON_SIZE) / 2.0).max(0.0);
            scene.icon(Rect::new(x, iy, ICON_SIZE, ICON_SIZE), icon, fg);
            x += ICON_SIZE + gap;
        }
        scene.text(Point::new(x, ty), &label, style, fg, tw);
        scene.set_clip(prev);
    }

    fn tooltip(&self, _pos: Point, _rect: Rect) -> Option<String> {
        ((self.label_hidden || self.short.is_some()) && !self.label.is_empty())
            .then(|| self.label.clone())
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::Button
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        let n = cx.node();
        n.set_label(self.label.as_str());
        n.add_action(accesskit::Action::Click);
        if let Some(on) = self.toggled {
            n.set_toggled(if on {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            });
        }
    }
}
