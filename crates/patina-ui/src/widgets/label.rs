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

/// Static text: one line clipped to its box, or wrapped at word
/// boundaries with [`Label::wrap`] (explicit newlines always break).
pub struct Label {
    text: String,
    role: TextRole,
    color: ColorFn,
    style: taffy::Style,
    wrap: bool,
}

/// Breaks `text` into lines no wider than `max_w`: at spaces, or inside a
/// word that is wider than a line on its own. Newlines always break.
pub fn wrap_text(
    text: &str,
    max_w: f32,
    style: &TextStyle,
    measure: &mut dyn crate::text::TextMeasure,
) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_word_bounds() {
            let candidate = format!("{line}{word}");
            if line.is_empty() || measure.width(candidate.trim_end(), style) <= max_w {
                line = candidate;
                // A single word wider than the line: break by graphemes.
                if measure.width(line.trim_end(), style) > max_w && !word.trim().is_empty() {
                    let mut part = String::new();
                    for g in line.graphemes(true) {
                        let next = format!("{part}{g}");
                        if !part.is_empty() && measure.width(&next, style) > max_w {
                            out.push(std::mem::take(&mut part));
                            part.push_str(g);
                        } else {
                            part = next;
                        }
                    }
                    line = part;
                }
                continue;
            }
            out.push(line.trim_end().to_owned());
            line = if word.trim().is_empty() {
                String::new()
            } else {
                word.to_owned()
            };
        }
        out.push(line.trim_end().to_owned());
    }
    out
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
            wrap: false,
        }
    }

    /// Wrap at word boundaries to the available width.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self.style.min_size.width = taffy::LengthPercentageAuto::length(0.0);
        self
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
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        let style = self.role.style(cx.theme());
        let max_w = known.width.or(match available.width {
            taffy::AvailableSpace::Definite(w) => Some(w),
            _ => None,
        });
        match max_w {
            Some(w) if self.wrap || self.text.contains('\n') => {
                let lines = wrap_text(&self.text, w.max(1.0), &style, cx.text());
                let widest = lines
                    .iter()
                    .map(|l| cx.text().width(l, &style))
                    .fold(0.0, f32::max);
                Size::new(widest.min(w), lines.len() as f32 * style.line_height)
            }
            _ => Size::new(cx.text().width(&self.text, &style), style.line_height),
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let style = self.role.style(cx.theme());
        let color = (self.color)(&cx.theme().colors);
        let lines = if self.wrap || self.text.contains('\n') {
            wrap_text(&self.text, r.w.max(1.0), &style, cx.text())
        } else {
            vec![self.text.clone()]
        };
        let total = lines.len() as f32 * style.line_height;
        let mut y = r.y + ((r.h - total) / 2.0).max(0.0);
        let scene = cx.scene();
        let prev = scene.push_clip(r);
        for l in &lines {
            scene.text(Point::new(r.x, y), l, style, color, r.w);
            y += style.line_height;
        }
        scene.set_clip(prev);
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::Label
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        cx.node().set_value(self.text.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MonoMeasure;
    use crate::text::TextMeasure;

    #[test]
    fn wraps_at_words_and_breaks_long_ones() {
        let style = TextRole::Body.style(&Theme::default());
        let cw = MonoMeasure.width("x", &style);
        let lines = wrap_text("open the folder now", cw * 10.0, &style, &mut MonoMeasure);
        assert_eq!(lines, vec!["open the", "folder now"]);
        let lines = wrap_text("abcdefghijklmnop", cw * 5.0, &style, &mut MonoMeasure);
        assert_eq!(lines, vec!["abcde", "fghij", "klmno", "p"]);
        let lines = wrap_text("a\nb", cw * 50.0, &style, &mut MonoMeasure);
        assert_eq!(lines, vec!["a", "b"]);
    }
}
