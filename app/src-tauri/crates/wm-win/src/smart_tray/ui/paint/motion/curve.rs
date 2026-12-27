//! 按经过的时间过渡，帧率和鼠标消息频率不参与位移计算。
use std::time::Instant;

use super::Feedback;

struct Ease {
    from: f32,
    target: f32,
    start: Instant,
    ms: f32,
    rebound: bool,
}

impl Ease {
    fn new(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            target: value,
            start: now,
            ms: 0.,
            rebound: false,
        }
    }

    fn moving(&self, now: Instant) -> bool {
        self.ms > 0. && now.saturating_duration_since(self.start).as_secs_f32() * 1000. < self.ms
    }

    fn value(&self, now: Instant) -> f32 {
        if !self.moving(now) {
            return self.target;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32() * 1000. / self.ms;
        let tail = (1. - t).powi(2) * if self.rebound { 1. - 2.45 * t } else { 1. - t };
        self.target + (self.from - self.target) * tail
    }

    fn set(&mut self, next: f32, now: Instant, ms: f32, rebound: bool) -> bool {
        if self.target == next {
            return false;
        }
        self.from = self.value(now);
        self.target = next;
        self.ms = ms;
        self.rebound = rebound;
        self.start = now;
        true
    }
}

pub struct Track {
    hover: Ease,
    pressure: Ease,
}

impl Track {
    pub fn new(now: Instant) -> Self {
        Self {
            hover: Ease::new(0., now),
            pressure: Ease::new(0., now),
        }
    }

    pub fn at(&self, now: Instant) -> Feedback {
        Feedback {
            hover: self.hover.value(now),
            pressure: self.pressure.value(now),
        }
    }

    // 只响应进出。控件内移动指针不会重启计时器，也不产生新的绘制帧。
    pub fn hover(&mut self, inside: bool, now: Instant) -> bool {
        if inside {
            self.hover.set(1., now, 112., false)
        } else {
            self.hover.set(0., now, 145., false)
        }
    }

    pub fn press(&mut self, down: bool, now: Instant) -> bool {
        if down {
            self.pressure.set(1., now, 75., false)
        } else {
            self.pressure.set(0., now, 175., true)
        }
    }

    pub fn advance(&self, now: Instant) -> bool {
        self.hover.moving(now) || self.pressure.moving(now)
    }

    pub fn idle(&self) -> bool {
        self.hover.target == 0. && self.pressure.target == 0.
    }
}

struct Control {
    id: i32,
    track: Track,
    moving: bool,
}

#[derive(Default)]
pub struct Timeline(Vec<Control>);

impl Timeline {
    pub const fn empty() -> Self {
        Self(Vec::new())
    }

    pub fn frame(&self, id: i32, now: Instant) -> Option<Feedback> {
        self.0.iter().find(|c| c.id == id).map(|c| c.track.at(now))
    }

    pub fn remove(&mut self, id: i32) -> bool {
        self.0.retain(|c| c.id != id);
        self.0.iter().any(|c| c.moving)
    }

    pub fn change(
        &mut self,
        id: i32,
        start: bool,
        now: Instant,
        apply: impl FnOnce(&mut Track, Instant) -> bool,
    ) -> bool {
        if let Some(c) = self.0.iter_mut().find(|c| c.id == id) {
            let changed = apply(&mut c.track, now);
            c.moving |= changed;
            changed
        } else if start {
            let mut track = Track::new(now);
            let changed = apply(&mut track, now);
            if changed {
                self.0.push(Control {
                    id,
                    track,
                    moving: true,
                });
            }
            changed
        } else {
            false
        }
    }

    // 退场的最后一帧也要刷回静态底板。停在按住或悬停状态时只保留状态，不续计时器。
    pub fn tick(&mut self, now: Instant) -> (Vec<i32>, bool) {
        let mut dirty = Vec::new();
        let mut running = false;
        self.0.retain_mut(|c| {
            if !c.moving {
                return true;
            }
            dirty.push(c.id);
            c.moving = c.track.advance(now);
            running |= c.moving;
            c.moving || !c.track.idle()
        });
        (dirty, running)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn moving_within_one_control_does_not_restart_animation() {
        let now = Instant::now();
        let mut t = Track::new(now);
        assert!(t.hover(true, now));
        for i in 1..1000 {
            assert!(!t.hover(true, now + Duration::from_millis(i)));
        }
        assert!(!t.advance(now + Duration::from_millis(113)));
    }

    #[test]
    fn release_rebounds_once_and_retargeting_is_continuous() {
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let mut t = Track::new(now);
        assert!(t.press(true, now));
        let held = t.at(at(29)).pressure;
        assert!(held > 0. && held < 1.);
        assert!(t.press(false, at(29)));
        assert!((t.at(at(29)).pressure - held).abs() < 0.00001);
        assert!((-0.09..0.).contains(&t.at(at(140)).pressure));
        assert!(!t.advance(at(205)));
        assert_eq!(t.at(at(205)).pressure, 0.);
        assert!(t.idle());
    }

    #[test]
    fn settled_controls_do_not_redraw_or_keep_the_clock_alive() {
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let mut timeline = Timeline::empty();
        let enter = |track: &mut Track, now| track.hover(true, now);
        assert!(timeline.change(1, true, now, enter));
        assert_eq!(timeline.tick(at(32)), (vec![1], true));
        assert_eq!(timeline.tick(at(130)), (vec![1], false));
        assert_eq!(timeline.tick(at(144)), (vec![], false));
        assert!(timeline.change(2, true, at(153), enter));
        assert_eq!(timeline.tick(at(161)), (vec![2], true));
        assert!(!timeline.remove(2));
        assert!(timeline.frame(2, at(163)).is_none());
        assert!(timeline.change(1, false, at(168), |t, n| t.hover(false, n)));
        assert_eq!(timeline.tick(at(330)), (vec![1], false));
        assert!(timeline.frame(1, at(331)).is_none());
        assert_eq!(timeline.tick(at(334)), (vec![], false));
    }
}
