//! sRGB colors and WCAG contrast.

/// An sRGB color with straight (non-premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// `0xRRGGBB`, opaque.
    pub const fn hex(rgb: u32) -> Self {
        Self::rgba((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0xff)
    }

    /// Same color with alpha `a` (0–255).
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn is_transparent(self) -> bool {
        self.a == 0
    }

    /// Linear-light RGBA in 0..=1 (alpha unchanged), for sRGB render targets.
    pub fn to_linear(self) -> [f32; 4] {
        [
            srgb_to_linear(self.r),
            srgb_to_linear(self.g),
            srgb_to_linear(self.b),
            self.a as f32 / 255.0,
        ]
    }

    /// sRGB-encoded RGBA in 0..=1, for non-sRGB render targets.
    pub fn to_srgb_f32(self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }

    /// WCAG 2.x relative luminance (alpha ignored).
    pub fn relative_luminance(self) -> f64 {
        let f = |c: u8| {
            let c = c as f64 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(self.r) + 0.7152 * f(self.g) + 0.0722 * f(self.b)
    }
}

fn srgb_to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG contrast ratio between two opaque colors (1.0 to 21.0).
pub fn contrast_ratio(a: Color, b: Color) -> f64 {
    let (la, lb) = (a.relative_luminance(), b.relative_luminance());
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_alpha() {
        let c = Color::hex(0x12_34_56);
        assert_eq!((c.r, c.g, c.b, c.a), (0x12, 0x34, 0x56, 0xff));
        assert_eq!(c.with_alpha(7).a, 7);
        assert!(Color::TRANSPARENT.is_transparent());
    }

    #[test]
    fn contrast_extremes() {
        let r = contrast_ratio(Color::hex(0x000000), Color::hex(0xffffff));
        assert!((r - 21.0).abs() < 1e-9);
        assert!((contrast_ratio(Color::hex(0x777777), Color::hex(0x777777)) - 1.0).abs() < 1e-9);
        // Symmetric.
        let (a, b) = (Color::hex(0x5fc4a8), Color::hex(0x171a19));
        assert_eq!(contrast_ratio(a, b), contrast_ratio(b, a));
    }

    #[test]
    fn linear_conversion() {
        assert_eq!(Color::hex(0x000000).to_linear(), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(Color::hex(0xffffff).to_linear(), [1.0, 1.0, 1.0, 1.0]);
        let mid = Color::hex(0x808080).to_linear()[0];
        assert!((mid - 0.2158).abs() < 1e-3);
    }
}
