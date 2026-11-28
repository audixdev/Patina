//! Scroll physics shared by scroll containers: smooth wheel scrolling and
//! touchpad momentum. Pure state + time, so it is unit-tested directly.

use crate::event::ScrollPhase;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Idle,
    /// Easing towards `target` (wheel notches).
    Smooth,
    /// Coasting with `velocity` after a touchpad fling.
    Momentum,
}

/// One scroll axis.
#[derive(Clone, Debug)]
pub struct Scroller {
    offset: f32,
    target: f32,
    max: f32,
    /// Pixels per second (momentum and fling estimate).
    velocity: f32,
    mode: Mode,
    last_tick: Option<Instant>,
    last_move: Option<Instant>,
}

impl Default for Scroller {
    fn default() -> Self {
        Self {
            offset: 0.0,
            target: 0.0,
            max: 0.0,
            velocity: 0.0,
            mode: Mode::Idle,
            last_tick: None,
            last_move: None,
        }
    }
}

/// Exponential approach rate for smooth wheel scrolling (1/s): ~95 % of
/// the distance in ~170 ms.
const SMOOTH_RATE: f32 = 18.0;
/// Momentum friction (1/s).
const FRICTION: f32 = 4.0;
/// Below this speed momentum stops (px/s).
const MIN_VELOCITY: f32 = 30.0;
/// Flings slower than this do not start momentum (px/s).
const FLING_THRESHOLD: f32 = 200.0;
const MAX_DT: Duration = Duration::from_millis(50);

impl Scroller {
    pub fn offset(&self) -> f32 {
        self.offset
    }

    pub fn max(&self) -> f32 {
        self.max
    }

    pub fn is_animating(&self) -> bool {
        self.mode != Mode::Idle
    }

    /// Sets the scroll range (content − viewport) and clamps.
    pub fn set_max(&mut self, max: f32) {
        self.max = max.max(0.0);
        self.offset = self.offset.clamp(0.0, self.max);
        self.target = self.target.clamp(0.0, self.max);
    }

    /// Jumps to `offset` immediately, stopping any animation.
    pub fn scroll_to(&mut self, offset: f32) {
        self.offset = offset.clamp(0.0, self.max);
        self.target = self.offset;
        self.mode = Mode::Idle;
        self.velocity = 0.0;
    }

    /// Scrolls the minimum amount so `[top, bottom)` is inside a viewport
    /// of height `view`. Returns true if the offset changed.
    pub fn ensure_visible(&mut self, top: f32, bottom: f32, view: f32) -> bool {
        let before = self.offset;
        let goal = if top < self.offset {
            top
        } else if bottom > self.offset + view {
            bottom - view
        } else {
            return false;
        };
        self.scroll_to(goal);
        self.offset != before
    }

    /// Applies a wheel or touchpad delta. Returns true if animation frames
    /// are needed. With `reduced_motion`, wheel scrolling jumps.
    pub fn wheel(
        &mut self,
        dy: f32,
        phase: ScrollPhase,
        now: Instant,
        reduced_motion: bool,
    ) -> bool {
        match phase {
            ScrollPhase::Wheel => {
                // Accumulate onto the pending target so fast notches add up.
                let base = if self.mode == Mode::Smooth {
                    self.target
                } else {
                    self.offset
                };
                self.target = (base + dy).clamp(0.0, self.max);
                self.velocity = 0.0;
                if reduced_motion {
                    self.offset = self.target;
                    self.mode = Mode::Idle;
                    return false;
                }
                self.mode = Mode::Smooth;
                self.last_tick = Some(now);
                true
            }
            ScrollPhase::Moved => {
                // Direct manipulation: follow the fingers exactly.
                if let Some(t) = self.last_move {
                    let dt = now.saturating_duration_since(t).as_secs_f32();
                    if dt > 0.0 && dt < 0.1 {
                        let v = dy / dt;
                        // Light smoothing of the fling estimate.
                        self.velocity = 0.6 * v + 0.4 * self.velocity;
                    } else {
                        self.velocity = 0.0;
                    }
                }
                self.last_move = Some(now);
                self.offset = (self.offset + dy).clamp(0.0, self.max);
                self.target = self.offset;
                self.mode = Mode::Idle;
                false
            }
            ScrollPhase::Ended => {
                self.offset = (self.offset + dy).clamp(0.0, self.max);
                self.target = self.offset;
                self.last_move = None;
                if self.velocity.abs() >= FLING_THRESHOLD && !reduced_motion {
                    self.mode = Mode::Momentum;
                    self.last_tick = Some(now);
                    true
                } else {
                    self.velocity = 0.0;
                    self.mode = Mode::Idle;
                    false
                }
            }
        }
    }

    /// Advances the animation to `now`. Returns true while still animating.
    pub fn tick(&mut self, now: Instant) -> bool {
        let dt = self
            .last_tick
            .map(|t| now.saturating_duration_since(t).min(MAX_DT))
            .unwrap_or(Duration::from_millis(16))
            .as_secs_f32();
        self.last_tick = Some(now);
        match self.mode {
            Mode::Idle => false,
            Mode::Smooth => {
                let k = 1.0 - (-dt * SMOOTH_RATE).exp();
                self.offset += (self.target - self.offset) * k;
                if (self.target - self.offset).abs() < 0.5 {
                    self.offset = self.target;
                    self.mode = Mode::Idle;
                }
                self.is_animating()
            }
            Mode::Momentum => {
                self.offset += self.velocity * dt;
                self.velocity *= (-dt * FRICTION).exp();
                let clamped = self.offset.clamp(0.0, self.max);
                let hit_edge = clamped != self.offset;
                self.offset = clamped;
                self.target = clamped;
                if hit_edge || self.velocity.abs() < MIN_VELOCITY {
                    self.velocity = 0.0;
                    self.mode = Mode::Idle;
                }
                self.is_animating()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Scroller, start: Instant, frames: u32) -> (u32, Instant) {
        let mut t = start;
        for i in 0..frames {
            t += Duration::from_millis(16);
            if !s.tick(t) {
                return (i + 1, t);
            }
        }
        (frames, t)
    }

    #[test]
    fn smooth_wheel_converges_and_stops() {
        let mut s = Scroller::default();
        s.set_max(1000.0);
        let t0 = Instant::now();
        assert!(s.wheel(120.0, ScrollPhase::Wheel, t0, false));
        let (frames, _) = run(&mut s, t0, 200);
        assert_eq!(s.offset(), 120.0);
        assert!(!s.is_animating());
        assert!(frames < 40, "took {frames} frames");
    }

    #[test]
    fn wheel_notches_accumulate_and_clamp() {
        let mut s = Scroller::default();
        s.set_max(100.0);
        let t0 = Instant::now();
        s.wheel(60.0, ScrollPhase::Wheel, t0, false);
        s.wheel(60.0, ScrollPhase::Wheel, t0, false);
        run(&mut s, t0, 200);
        assert_eq!(s.offset(), 100.0);
        s.wheel(-500.0, ScrollPhase::Wheel, t0, true);
        assert_eq!(s.offset(), 0.0, "reduced motion jumps");
    }

    #[test]
    fn touchpad_fling_coasts_then_stops() {
        let mut s = Scroller::default();
        s.set_max(10_000.0);
        let mut t = Instant::now();
        for _ in 0..5 {
            t += Duration::from_millis(10);
            assert!(!s.wheel(20.0, ScrollPhase::Moved, t, false));
        }
        let before = s.offset();
        assert_eq!(before, 100.0);
        assert!(s.wheel(0.0, ScrollPhase::Ended, t, false));
        let (frames, _) = run(&mut s, t, 1000);
        assert!(s.offset() > before + 100.0, "coasted to {}", s.offset());
        assert!(!s.is_animating());
        assert!(frames < 200);
    }

    #[test]
    fn slow_release_does_not_coast() {
        let mut s = Scroller::default();
        s.set_max(1000.0);
        let t = Instant::now();
        s.wheel(1.0, ScrollPhase::Moved, t, false);
        s.wheel(
            1.0,
            ScrollPhase::Moved,
            t + Duration::from_millis(50),
            false,
        );
        assert!(!s.wheel(0.0, ScrollPhase::Ended, t, false));
    }

    #[test]
    fn ensure_visible_minimal_scroll() {
        let mut s = Scroller::default();
        s.set_max(1000.0);
        assert!(!s.ensure_visible(10.0, 30.0, 100.0));
        assert!(s.ensure_visible(150.0, 170.0, 100.0));
        assert_eq!(s.offset(), 70.0);
        assert!(s.ensure_visible(20.0, 40.0, 100.0));
        assert_eq!(s.offset(), 20.0);
    }
}
