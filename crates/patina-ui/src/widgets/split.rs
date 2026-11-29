//! Split panes: children laid out in a row or column of tracks (CSS grid
//! underneath), with a draggable sash in the gap between neighbours.
//!
//! Tracks are fixed (`Fixed(px)`, e.g. a side bar) or flexible
//! (`Flex(weight)`, sharing what is left). Dragging a sash resizes the two
//! tracks next to it and emits [`ActionKind::Resized`]; read the new
//! tracks with [`Split::tracks`]. Hidden children: hide the child with
//! `Ui::set_hidden` *and* the track with [`Split::set_track_hidden`].

use crate::event::{Event, PointerButton};
use crate::geom::{Point, Rect};
use crate::widget::{ActionKind, CursorIcon, EventCx, LayoutInfo, PaintCx, Widget};
use patina_theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    Fixed(f32),
    Flex(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Children side by side; sashes are vertical.
    Horizontal,
    /// Children stacked; sashes are horizontal.
    Vertical,
}

struct Drag {
    /// Index of the visible track before the sash.
    before: usize,
    start: f32,
    sizes: Vec<f32>,
    tracks: Vec<Track>,
}

pub struct Split {
    axis: Axis,
    tracks: Vec<Track>,
    hidden: Vec<bool>,
    /// Minimum size of any pane while dragging.
    pub min_pane: f32,
    gap: f32,
    size: f32,
    drag: Option<Drag>,
    hover_sash: Option<usize>,
    style: taffy::Style,
}

impl Split {
    pub fn new(axis: Axis, tracks: Vec<Track>) -> Self {
        let n = tracks.len();
        Self {
            axis,
            tracks,
            hidden: vec![false; n],
            min_pane: 80.0,
            gap: 4.0,
            size: 0.0,
            drag: None,
            hover_sash: None,
            style: taffy::Style {
                flex_grow: 1.0,
                min_size: taffy::Size {
                    width: taffy::LengthPercentageAuto::length(0.0),
                    height: taffy::LengthPercentageAuto::length(0.0),
                },
                ..Default::default()
            },
        }
    }

    pub fn with_style(mut self, f: impl FnOnce(&mut taffy::Style)) -> Self {
        f(&mut self.style);
        self
    }

    pub fn axis(&self) -> Axis {
        self.axis
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Replaces the tracks (one per child). Call through `Ui::update`
    /// followed by `Ui::request_layout`.
    pub fn set_tracks(&mut self, tracks: Vec<Track>) {
        self.hidden.resize(tracks.len(), false);
        self.tracks = tracks;
        self.drag = None;
    }

    pub fn set_track(&mut self, i: usize, t: Track) {
        if let Some(x) = self.tracks.get_mut(i) {
            *x = t;
        }
    }

    pub fn insert_track(&mut self, i: usize, t: Track) {
        let i = i.min(self.tracks.len());
        self.tracks.insert(i, t);
        self.hidden.insert(i, false);
        self.drag = None;
    }

    pub fn remove_track(&mut self, i: usize) {
        if i < self.tracks.len() {
            self.tracks.remove(i);
            self.hidden.remove(i);
            self.drag = None;
        }
    }

    pub fn set_track_hidden(&mut self, i: usize, hidden: bool) {
        if let Some(h) = self.hidden.get_mut(i) {
            *h = hidden;
        }
        self.drag = None;
    }

    /// Makes all flexible tracks equal.
    pub fn even_out(&mut self) {
        for t in &mut self.tracks {
            if let Track::Flex(w) = t {
                *w = 1.0;
            }
        }
    }

    fn visible(&self) -> Vec<usize> {
        (0..self.tracks.len())
            .filter(|&i| !self.hidden[i])
            .collect()
    }

    /// Flex weights normalised so they sum to at least 1 (a grid with
    /// `fr` sums below 1 leaves space unused).
    fn norm(&self, w: f32, sum: f32) -> f32 {
        if sum < 1.0 && sum > 0.0 { w / sum } else { w }
    }

    /// Sizes of the visible tracks along the axis for a total `size`,
    /// matching the grid's distribution.
    fn sizes(&self, tracks: &[Track], size: f32) -> Vec<f32> {
        let vis = self.visible();
        let gaps = self.gap * vis.len().saturating_sub(1) as f32;
        let fixed: f32 = vis
            .iter()
            .map(|&i| match tracks[i] {
                Track::Fixed(px) => px,
                Track::Flex(_) => 0.0,
            })
            .sum();
        let flex_sum: f32 = vis
            .iter()
            .map(|&i| match tracks[i] {
                Track::Flex(w) => w,
                Track::Fixed(_) => 0.0,
            })
            .sum();
        let free = (size - gaps - fixed).max(0.0);
        vis.iter()
            .map(|&i| match tracks[i] {
                Track::Fixed(px) => px,
                Track::Flex(w) if flex_sum > 0.0 => {
                    free * self.norm(w, flex_sum) / flex_sum.max(1.0)
                }
                Track::Flex(_) => 0.0,
            })
            .collect()
    }

    fn along(&self, p: Point) -> f32 {
        match self.axis {
            Axis::Horizontal => p.x,
            Axis::Vertical => p.y,
        }
    }

    fn start_of(&self, r: Rect) -> f32 {
        match self.axis {
            Axis::Horizontal => r.x,
            Axis::Vertical => r.y,
        }
    }

    /// Sash rectangles (between visible tracks), window coordinates.
    pub fn sash_rects(&self, r: Rect) -> Vec<Rect> {
        let sizes = self.sizes(&self.tracks, self.size);
        let mut pos = self.start_of(r);
        let mut out = Vec::new();
        for (k, s) in sizes.iter().enumerate() {
            pos += s;
            if k + 1 < sizes.len() {
                out.push(match self.axis {
                    Axis::Horizontal => Rect::new(pos, r.y, self.gap, r.h),
                    Axis::Vertical => Rect::new(r.x, pos, r.w, self.gap),
                });
                pos += self.gap;
            }
        }
        out
    }

    fn sash_at(&self, r: Rect, p: Point) -> Option<usize> {
        self.sash_rects(r)
            .iter()
            .position(|s| s.inset_xy(-1.0, -1.0).contains(p))
    }

    fn drag_to(&mut self, p: Point) -> bool {
        let Some(d) = &self.drag else { return false };
        let vis = self.visible();
        let (a, b) = (vis[d.before], vis[d.before + 1]);
        let (sa, sb) = (d.sizes[d.before], d.sizes[d.before + 1]);
        let min = self.min_pane.min((sa + sb) / 2.0);
        let delta = (self.along(p) - d.start).clamp(min - sa, sb - min);
        let mut tracks = d.tracks.clone();
        match (d.tracks[a], d.tracks[b]) {
            (Track::Fixed(_), Track::Fixed(_)) => {
                tracks[a] = Track::Fixed(sa + delta);
                tracks[b] = Track::Fixed(sb - delta);
            }
            (Track::Fixed(_), Track::Flex(_)) => tracks[a] = Track::Fixed(sa + delta),
            (Track::Flex(_), Track::Fixed(_)) => tracks[b] = Track::Fixed(sb - delta),
            (Track::Flex(wa), Track::Flex(wb)) => {
                let w = wa + wb;
                let total = (sa + sb).max(1.0);
                tracks[a] = Track::Flex(w * (sa + delta) / total);
                tracks[b] = Track::Flex(w * (sb - delta) / total);
            }
        }
        let changed = tracks != self.tracks;
        self.tracks = tracks;
        changed
    }
}

impl Widget for Split {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        use taffy::style_helpers::{flex, length};
        let mut s = self.style.clone();
        s.display = taffy::Display::Grid;
        let vis = self.visible();
        let flex_sum: f32 = vis
            .iter()
            .map(|&i| match self.tracks[i] {
                Track::Flex(w) => w,
                Track::Fixed(_) => 0.0,
            })
            .sum();
        let tracks: Vec<taffy::GridTemplateComponent<String>> = vis
            .iter()
            .map(|&i| match self.tracks[i] {
                Track::Fixed(px) => length(px),
                Track::Flex(w) => flex(self.norm(w, flex_sum)),
            })
            .collect();
        let one: Vec<taffy::GridTemplateComponent<String>> = vec![flex(1.0)];
        match self.axis {
            Axis::Horizontal => {
                s.grid_template_columns = tracks;
                s.grid_template_rows = one;
                s.gap.width = taffy::LengthPercentage::length(self.gap);
            }
            Axis::Vertical => {
                s.grid_template_rows = tracks;
                s.grid_template_columns = one;
                s.gap.height = taffy::LengthPercentage::length(self.gap);
            }
        }
        s
    }

    fn layout(&mut self, info: &LayoutInfo) {
        self.size = match self.axis {
            Axis::Horizontal => info.size.w,
            Axis::Vertical => info.size.h,
        };
    }

    fn cursor(&self) -> CursorIcon {
        // Children cover everything but the sashes, so when the split
        // itself is hovered the pointer is over a sash.
        match self.axis {
            Axis::Horizontal => CursorIcon::ResizeHorizontal,
            Axis::Vertical => CursorIcon::ResizeVertical,
        }
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        let r = cx.rect();
        match event {
            Event::PointerDown {
                pos,
                button: PointerButton::Primary,
                clicks,
                ..
            } => {
                let Some(i) = self.sash_at(r, *pos) else {
                    return false;
                };
                if *clicks >= 2 {
                    // Double click: share the two panes evenly.
                    let vis = self.visible();
                    if let (Track::Flex(wa), Track::Flex(wb)) =
                        (self.tracks[vis[i]], self.tracks[vis[i + 1]])
                    {
                        let w = (wa + wb) / 2.0;
                        self.tracks[vis[i]] = Track::Flex(w);
                        self.tracks[vis[i + 1]] = Track::Flex(w);
                        cx.request_layout();
                        cx.emit(ActionKind::Resized);
                    }
                    return true;
                }
                self.drag = Some(Drag {
                    before: i,
                    start: self.along(*pos),
                    sizes: self.sizes(&self.tracks, self.size),
                    tracks: self.tracks.clone(),
                });
                cx.request_paint();
                true
            }
            Event::PointerMove { pos, .. } => {
                if self.drag.is_some() && cx.has_capture() {
                    if self.drag_to(*pos) {
                        cx.request_layout();
                        cx.emit(ActionKind::Resized);
                    }
                    return true;
                }
                let h = self.sash_at(r, *pos);
                if h != self.hover_sash {
                    self.hover_sash = h;
                    cx.request_paint();
                }
                false
            }
            Event::PointerUp { .. } if self.drag.is_some() => {
                self.drag = None;
                cx.request_paint();
                true
            }
            Event::PointerLeave => {
                if self.hover_sash.take().is_some() {
                    cx.request_paint();
                }
                false
            }
            _ => false,
        }
    }

    fn paint_over(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let c = &cx.theme().colors;
        let (line, active) = (c.border, c.focus_ring);
        let dragging = self.drag.as_ref().map(|d| d.before);
        let sashes = self.sash_rects(r);
        let scene = cx.scene();
        for (i, s) in sashes.iter().enumerate() {
            let hot = dragging == Some(i) || (dragging.is_none() && self.hover_sash == Some(i));
            if hot {
                scene.fill(*s, active);
                continue;
            }
            let mid = match self.axis {
                Axis::Horizontal => Rect::new((s.x + s.w / 2.0).floor(), s.y, 1.0, s.h),
                Axis::Vertical => Rect::new(s.x, (s.y + s.h / 2.0).floor(), s.w, 1.0),
            };
            scene.fill(mid, line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_drag() {
        let mut s = Split::new(
            Axis::Horizontal,
            vec![Track::Fixed(200.0), Track::Flex(1.0)],
        );
        s.size = 1004.0;
        assert_eq!(s.sizes(&s.tracks, s.size), vec![200.0, 800.0]);
        let r = Rect::new(0.0, 0.0, 1004.0, 500.0);
        assert_eq!(s.sash_rects(r), vec![Rect::new(200.0, 0.0, 4.0, 500.0)]);
        assert_eq!(s.sash_at(r, Point::new(202.0, 10.0)), Some(0));
        assert_eq!(s.sash_at(r, Point::new(100.0, 10.0)), None);
        s.drag = Some(Drag {
            before: 0,
            start: 202.0,
            sizes: s.sizes(&s.tracks, s.size),
            tracks: s.tracks.clone(),
        });
        assert!(s.drag_to(Point::new(252.0, 10.0)));
        assert_eq!(s.tracks[0], Track::Fixed(250.0));
        // Clamped to the minimum pane size.
        s.drag_to(Point::new(5000.0, 10.0));
        assert_eq!(s.tracks[0], Track::Fixed(1000.0 - 80.0));
    }

    #[test]
    fn flex_pairs_keep_their_total_weight() {
        let mut s = Split::new(Axis::Vertical, vec![Track::Flex(1.0), Track::Flex(1.0)]);
        s.size = 404.0;
        s.drag = Some(Drag {
            before: 0,
            start: 202.0,
            sizes: s.sizes(&s.tracks, s.size),
            tracks: s.tracks.clone(),
        });
        s.drag_to(Point::new(0.0, 302.0));
        let (Track::Flex(a), Track::Flex(b)) = (s.tracks[0], s.tracks[1]) else {
            panic!()
        };
        assert!((a + b - 2.0).abs() < 1e-5);
        assert!((a / b - 3.0).abs() < 1e-4, "{a} {b}");
        // Hidden tracks take no space and have no sash.
        s.set_track_hidden(1, true);
        assert_eq!(s.sizes(&s.tracks, 404.0), vec![404.0]);
        assert!(s.sash_rects(Rect::new(0.0, 0.0, 10.0, 404.0)).is_empty());
    }
}
