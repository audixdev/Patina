use super::ColorFn;
use crate::geom::{Point, Size};
use crate::text::TextStyle;
use crate::widget::{A11yCx, MeasureCx, PaintCx, Widget};
use patina_theme::{FontRole, Theme};

/// Which step of the type scale a label uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    Caption,
    Body,
    BodyStrong,
    Title,
    Heading,
    Code,
}

impl TextRole {
    pub fn style(self, theme: &Theme) -> TextStyle {
        let t = &theme.type_scale;
        match self {
            TextRole::Caption => TextStyle::from_step(FontRole::Ui, t.caption),
            TextRole::Body => TextStyle::from_step(FontRole::Ui, t.body),
            TextRole::BodyStrong => TextStyle::from_step(FontRole::Ui, t.body_strong),
            TextRole::Title => TextStyle::from_step(FontRole::Ui, t.title),
            TextRole::Heading => TextStyle::from_step(FontRole::Ui, t.heading),
            TextRole::Code => TextStyle::from_step(FontRole::Mono, t.code),
        }
    }
}

/// A single line of static text. Clipped to its box (no wrapping yet).
pub struct Label {
    text: String,
    role: TextRole,
    color: ColorFn,
    style: taffy::Style,
}

impl Label {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            role: TextRole::Body,
            color: |c| c.text,
            style: taffy::Style {
                flex_shrink: 1.0,
                ..Default::default()
            },
        }
    }

    pub fn role(mut self, role: TextRole) -> Self {
        self.role = role;
        self
    }

    pub fn color(mut self, c: ColorFn) -> Self {
        self.color = c;
        self
    }

    pub fn muted(self) -> Self {
        self.color(|c| c.text_muted)
    }

    pub fn with_style(mut self, f: impl FnOnce(&mut taffy::Style)) -> Self {
        f(&mut self.style);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Changes the text. Call through `Ui::update`, which re-lays-out.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }
}

impl Widget for Label {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        self.style.clone()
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
        let style = self.role.style(cx.theme());
        Size::new(cx.text().width(&self.text, &style), style.line_height)
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let style = self.role.style(cx.theme());
        let color = (self.color)(&cx.theme().colors);
        let y = r.y + ((r.h - style.line_height) / 2.0).max(0.0);
        let scene = cx.scene();
        let prev = scene.push_clip(r);
        scene.text(Point::new(r.x, y), &self.text, style, color, r.w);
        scene.set_clip(prev);
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::Label
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        cx.node().set_value(self.text.as_str());
    }
}
