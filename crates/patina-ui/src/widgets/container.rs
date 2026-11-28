use super::ColorFn;
use crate::geom::Rect;
use crate::widget::{A11yCx, PaintCx, Widget};
use patina_theme::Theme;

/// Which edges get a 1-px separator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sides {
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
    pub left: bool,
}

impl Sides {
    pub const TOP: Sides = Sides {
        top: true,
        right: false,
        bottom: false,
        left: false,
    };
    pub const RIGHT: Sides = Sides {
        top: false,
        right: true,
        bottom: false,
        left: false,
    };
    pub const BOTTOM: Sides = Sides {
        top: false,
        right: false,
        bottom: true,
        left: false,
    };
}

/// A flexbox node with an optional background, separators and radius.
pub struct Container {
    style: taffy::Style,
    background: Option<ColorFn>,
    separators: Sides,
    radius: f32,
    clips: bool,
    role: accesskit::Role,
    label: Option<String>,
}

impl Container {
    pub fn new(style: taffy::Style) -> Self {
        Self {
            style,
            background: None,
            separators: Sides::default(),
            radius: 0.0,
            clips: false,
            role: accesskit::Role::GenericContainer,
            label: None,
        }
    }

    /// A flex column.
    pub fn column() -> Self {
        Self::new(taffy::Style {
            flex_direction: taffy::FlexDirection::Column,
            ..Default::default()
        })
    }

    /// A flex row.
    pub fn row() -> Self {
        Self::new(taffy::Style {
            flex_direction: taffy::FlexDirection::Row,
            ..Default::default()
        })
    }

    /// Mutates the flexbox style in place (builder style).
    pub fn with_style(mut self, f: impl FnOnce(&mut taffy::Style)) -> Self {
        f(&mut self.style);
        self
    }

    pub fn background(mut self, c: ColorFn) -> Self {
        self.background = Some(c);
        self
    }

    pub fn separators(mut self, s: Sides) -> Self {
        self.separators = s;
        self
    }

    pub fn radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }

    pub fn clip(mut self) -> Self {
        self.clips = true;
        self
    }

    /// Accessibility role and label (landmarks such as the side bar).
    pub fn semantics(mut self, role: accesskit::Role, label: &str) -> Self {
        self.role = role;
        self.label = Some(label.to_owned());
        self
    }
}

impl Widget for Container {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        self.style.clone()
    }

    fn clips_children(&self) -> bool {
        self.clips
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let colors = &cx.theme().colors;
        let bg = self.background.map(|f| f(colors));
        let sep = colors.border;
        let s = self.separators;
        let scene = cx.scene();
        if let Some(bg) = bg {
            scene.rounded(r, self.radius, bg);
        }
        if s.top {
            scene.fill(Rect::new(r.x, r.y, r.w, 1.0), sep);
        }
        if s.bottom {
            scene.fill(Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0), sep);
        }
        if s.left {
            scene.fill(Rect::new(r.x, r.y, 1.0, r.h), sep);
        }
        if s.right {
            scene.fill(Rect::new(r.right() - 1.0, r.y, 1.0, r.h), sep);
        }
    }

    fn role(&self) -> accesskit::Role {
        self.role
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        if let Some(l) = &self.label {
            cx.node().set_label(l.as_str());
        }
    }
}
