//! Icons: a small, curated subset of Lucide (ISC; some icons derived from
//! Feather, MIT), stored as SVG in `assets/icons/lucide/` and rasterised on
//! demand with resvg into the glyph atlas as alpha masks, so they are tinted
//! like text and cached per size. See `THIRD_PARTY_NOTICES`.
//!
//! To add an icon: copy the SVG from the same `lucide-static` version
//! (`assets/icons/lucide/README.md`) and add a variant below.

use resvg::{tiny_skia, usvg};

macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        /// A bundled icon.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant),* }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),*];

            /// The Lucide name (also the file name without `.svg`).
            pub fn name(self) -> &'static str {
                match self { $(Icon::$variant => $file),* }
            }

            fn svg(self) -> &'static str {
                match self {
                    $(Icon::$variant => include_str!(concat!("../../../assets/icons/lucide/", $file, ".svg"))),*
                }
            }
        }
    };
}

icons! {
    Blocks => "blocks",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronRight => "chevron-right",
    File => "file",
    Files => "files",
    Folder => "folder",
    GitBranch => "git-branch",
    Moon => "moon",
    Search => "search",
    Settings => "settings",
    Sun => "sun",
    X => "x",
}

impl Icon {
    /// Glyph-atlas id (custom glyph ids are `u16`).
    pub(crate) fn id(self) -> u16 {
        Icon::ALL.iter().position(|&i| i == self).expect("listed") as u16
    }

    pub(crate) fn from_id(id: u16) -> Option<Icon> {
        Icon::ALL.get(id as usize).copied()
    }

    /// Looks an icon up by its Lucide name (for codicon-style references
    /// later; decision D1).
    pub fn from_name(name: &str) -> Option<Icon> {
        Icon::ALL.iter().copied().find(|i| i.name() == name)
    }
}

/// Rasterises `icon` into a `width × height` alpha mask (row-major).
pub(crate) fn rasterize(icon: Icon, width: u16, height: u16) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let tree = usvg::Tree::from_str(icon.svg(), &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(width as u32, height as u32)?;
    let size = tree.size();
    let t = tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(&tree, t, &mut pixmap.as_mut());
    Some(pixmap.pixels().iter().map(|p| p.alpha()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_and_rasterises() {
        for &icon in Icon::ALL {
            for size in [16u16, 24, 40] {
                let mask = rasterize(icon, size, size)
                    .unwrap_or_else(|| panic!("{} did not rasterise", icon.name()));
                assert_eq!(mask.len(), size as usize * size as usize);
                let ink = mask.iter().filter(|&&a| a > 0).count();
                assert!(ink > size as usize, "{} at {size}px is blank", icon.name());
                assert!(ink < mask.len(), "{} at {size}px is solid", icon.name());
            }
        }
    }

    #[test]
    fn ids_and_names_round_trip() {
        for &icon in Icon::ALL {
            assert_eq!(Icon::from_id(icon.id()), Some(icon));
            assert_eq!(Icon::from_name(icon.name()), Some(icon));
        }
        assert_eq!(Icon::from_name("nope"), None);
    }
}
