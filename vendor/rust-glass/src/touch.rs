//! Turns a finger into what widgets understand: a tap is a click, a finger that moves over a
//! scroll area scrolls it, and one that rests is a click with the secondary button.
//!
//! The widgets see only ordinary pointer input. A press is reported at once, so a button
//! answers without delay, and is taken back when the finger turns out to scroll.

use std::collections::VecDeque;

use crate::context::{Context, Id, Sense};
use crate::geometry::{Vec2, vec2};
use crate::input::{Event, TouchPhase};

/// A finger that moved less than this, in points, has not moved.
const SLOP: f32 = 9.0;
/// Seconds until a finger that rests opens the menu of what is below it.
const HOLD: f64 = 0.5;
/// How fast content that was flicked slows down, per second. This is the
/// glide of a phone scroll view: a flick keeps most of its speed for the
/// first beat instead of dying where the finger lifted.
const FRICTION: f32 = 0.95;
/// Slowest and fastest movement after a flick, in points per second.
const SPEED: (f32, f32) = (12.0, 6000.0);
/// A release faster than this glides on by itself, in points per second.
const FLING: f32 = 40.0;
/// The speed of a flick is measured over this many seconds.
const MEASURED: f64 = 0.15;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Mode {
    #[default]
    Idle,
    /// Down, and not known yet what for.
    Pressed,
    /// Moves a slider, or whatever else it went down on.
    Drags,
    Scrolls,
    /// Stopped content that was still moving, which is not a click.
    Caught,
    /// Has done what it was for. Nothing happens until it is up.
    Done,
    /// Up, and the content moves on.
    Flung,
}

/// The finger that is followed. Others are ignored while it is down.
#[derive(Debug, Default)]
pub(crate) struct Touch {
    mode: Mode,
    finger: Option<u64>,
    start: Vec2,
    at: Vec2,
    since: f64,
    /// What is scrolled, and on which axis.
    scrolls: Option<(usize, Id)>,
    /// Recent movement: when, and the finger's position along the scroll axis.
    moves: VecDeque<(f64, f32)>,
    speed: f32,
    last: f64,
    /// The pointer still has to leave after a tap, once its release was seen.
    leaves: bool,
    /// The last input came from a finger.
    pub used: bool,
}

impl Touch {
    fn busy(&self) -> bool {
        self.mode != Mode::Idle || self.leaves
    }
    /// What the finger scrolls now, or did when it was lifted.
    pub fn target(&self) -> Option<(usize, Id)> {
        self.scrolls.filter(|_| matches!(self.mode, Mode::Scrolls | Mode::Flung))
    }
    /// Whether `id` follows the finger, and if so whether that is still down.
    pub fn moves(&self, id: Id) -> Option<bool> {
        self.target().filter(|t| t.1 == id).map(|_| self.mode == Mode::Scrolls)
    }
    /// The content has reached its end.
    pub fn stop(&mut self) {
        if self.mode == Mode::Flung {
            self.mode = Mode::Idle;
        }
    }
    /// Seconds until something happens without input: 0 while content moves by itself.
    pub fn next(&self, time: f64) -> Option<f64> {
        match self.mode {
            _ if self.leaves => Some(0.0),
            Mode::Flung => Some(0.0),
            Mode::Pressed => Some((self.since + HOLD - time).max(0.0)),
            _ => None,
        }
    }
    /// Release speed along the scroll axis, from where the finger actually
    /// was: displacement over the measured window. Summing per-event steps
    /// instead made the result depend on how the platform batches touch
    /// events into frames: when every sample carries the same frame
    /// timestamp (as winit's batches do on iOS, especially while rendering
    /// slowly) the steps still add up, but positions stay truthful either
    /// way, and a single-batch flick falls back to its whole-gesture speed.
    fn measured(&self, now: f64) -> f32 {
        let axis = self.scrolls.map(|(a, _)| a).unwrap_or(1);
        let start = if axis == 0 { self.start.x } else { self.start.y };
        let mut first: Option<(f64, f32)> = None;
        let mut last: Option<(f64, f32)> = None;
        for m in &self.moves {
            if now - m.0 <= MEASURED {
                if first.is_none() {
                    first = Some(*m);
                }
                last = Some(*m);
            }
        }
        let Some(last) = last else { return 0.0 };
        let (t0, p0) = first.expect("last implies first");
        let span = last.0 - t0;
        let v = if span > 0.004 {
            (last.1 - p0) / span as f32
        } else {
            // One batch carried the whole gesture: average over its duration.
            let took = (now - self.since).max(1.0 / 60.0) as f32;
            (last.1 - start) / took
        };
        v.clamp(-SPEED.1, SPEED.1)
    }
}

fn along(axis: usize, v: f32) -> Vec2 {
    if axis == 0 { vec2(v, 0.0) } else { vec2(0.0, v) }
}

impl Context {
    /// `events` with those of fingers replaced, or `None` when there is nothing to replace.
    pub(crate) fn touch_events(&mut self, events: &[Event], time: f64) -> Option<Vec<Event>> {
        let any = events.iter().any(|e| matches!(e, Event::Touch { .. }));
        if !any {
            // A mouse or trackpad next to the touch screen.
            if events.iter().any(|e| matches!(e, Event::PointerMoved(_) | Event::PointerDown)) {
                self.touch.used = false;
            }
            if !self.touch.busy() {
                return None;
            }
        }
        let mut out = Vec::with_capacity(events.len() + 4);
        if self.touch.leaves && !self.input.down && !self.input.pending() {
            self.touch.leaves = false;
            out.push(Event::PointerLeft);
        }
        for e in events {
            match e {
                Event::Touch { id, phase, at } => self.finger(*id, *phase, *at, time, &mut out),
                Event::Focus(false) => {
                    // The release that comes with it must not click.
                    if self.touch.finger.take().is_some() {
                        self.touch.mode = Mode::Idle;
                        out.extend([Event::PointerCancel, Event::PointerLeft]);
                    }
                    out.push(e.clone());
                }
                _ => out.push(e.clone()),
            }
        }
        let t = &mut self.touch;
        if t.mode == Mode::Flung {
            // Real frame time, like the springs: clamping this to a 50ms step
            // made the glide cover half its distance (or less) whenever the
            // device rendered below 20 fps, so a flick died where it lifted.
            let dt = (time - t.last).clamp(0.0, 0.25) as f32;
            let slower = (-FRICTION * dt).exp();
            let way = t.speed * (1.0 - slower) / FRICTION;
            t.speed *= slower;
            if let Some((axis, _)) = t.scrolls {
                out.push(Event::Scroll(along(axis, way)));
            }
            if t.speed.abs() < SPEED.0 {
                t.mode = Mode::Idle;
            }
        }
        t.last = time;
        if t.mode == Mode::Pressed && time - t.since >= HOLD {
            let start = t.start;
            if self.pressed_sense(start) != Some(Sense::Drag) {
                self.touch.mode = Mode::Done;
                self.touch.leaves = true;
                out.extend([Event::PointerCancel, Event::SecondaryDown]);
            } else {
                self.touch.mode = Mode::Drags;
            }
        }
        Some(out)
    }

    fn finger(&mut self, id: u64, phase: TouchPhase, at: Vec2, time: f64, out: &mut Vec<Event>) {
        if phase == TouchPhase::Down {
            if self.touch.finger.is_some() {
                return;
            }
            let caught = self.touch.mode == Mode::Flung;
            self.touch.mode = if caught { Mode::Caught } else { Mode::Pressed };
            self.touch.finger = Some(id);
            (self.touch.start, self.touch.at, self.touch.since) = (at, at, time);
            self.touch.moves.clear();
            self.touch.leaves = false;
            self.touch.used = true;
            if !caught {
                out.extend([Event::PointerMoved(at), Event::PointerDown]);
            }
            return;
        }
        if self.touch.finger != Some(id) {
            return;
        }
        match phase {
            TouchPhase::Down => {}
            TouchPhase::Move => {
                let by = at - self.touch.at;
                self.touch.at = at;
                match self.touch.mode {
                    Mode::Pressed | Mode::Caught => {
                        let way = at - self.touch.start;
                        if way.length() < SLOP {
                            return;
                        }
                        let axis = (way.y.abs() >= way.x.abs()) as usize;
                        let pressed = self.touch.mode == Mode::Pressed;
                        if let Some(id) = self.scrolls_at(self.touch.start, axis) {
                            if pressed {
                                out.extend([Event::PointerCancel, Event::PointerLeft]);
                            }
                            self.touch.mode = Mode::Scrolls;
                            self.touch.scrolls = Some((axis, id));
                            // The step that crossed the slop counts towards
                            // the flick too, or a quick swipe that lifts at
                            // once measures almost no speed and stops dead.
                            let step = if axis == 0 { by.x } else { by.y };
                            let pos = if axis == 0 { at.x } else { at.y };
                            self.touch.moves.push_back((time, pos));
                            out.push(Event::Scroll(along(axis, step)));
                        } else if pressed {
                            self.touch.mode = Mode::Drags;
                            out.push(Event::PointerMoved(at));
                        } else {
                            self.touch.mode = Mode::Done;
                        }
                    }
                    Mode::Drags => out.push(Event::PointerMoved(at)),
                    Mode::Scrolls => {
                        let Some((axis, _)) = self.touch.scrolls else { return };
                        let by = if axis == 0 { by.x } else { by.y };
                        out.push(Event::Scroll(along(axis, by)));
                        let pos = if axis == 0 { at.x } else { at.y };
                        self.touch.moves.push_back((time, pos));
                        while self.touch.moves.front().is_some_and(|m| time - m.0 > MEASURED) {
                            self.touch.moves.pop_front();
                        }
                    }
                    Mode::Idle | Mode::Done | Mode::Flung => {}
                }
            }
            TouchPhase::Up => {
                self.touch.finger = None;
                let was = std::mem::take(&mut self.touch.mode);
                match was {
                    Mode::Pressed | Mode::Drags => {
                        out.push(Event::PointerUp);
                        self.touch.leaves = true;
                    }
                    Mode::Scrolls => {
                        self.touch.speed = self.touch.measured(time);
                        self.touch.last = time;
                        if self.touch.speed.abs() > FLING && !self.theme.reduce_motion {
                            self.touch.mode = Mode::Flung;
                        }
                    }
                    _ => {}
                }
            }
            TouchPhase::Cancel => {
                self.touch.finger = None;
                self.touch.mode = Mode::Idle;
                out.extend([Event::PointerCancel, Event::PointerLeft]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{Order, Response};
    use crate::geometry::Rect;

    const FRAME: f64 = 1.0 / 60.0;

    /// A list that scrolls, with a row to press, a slider and a shelf that scrolls sideways.
    struct Screen {
        ctx: Context,
        time: f64,
        scrolled: Vec2,
        clicks: usize,
        menus: usize,
        slid: f32,
    }

    impl Screen {
        fn new() -> Self {
            let mut s = Self { ctx: Context::new(), time: 0.0, scrolled: Vec2::ZERO, clicks: 0, menus: 0, slid: 0.0 };
            s.frame(&[]);
            s.frame(&[]);
            s
        }
        fn frame(&mut self, events: &[Event]) {
            self.time += FRAME;
            self.ctx.begin_frame(vec2(390.0, 844.0), 1.0, self.time, events);
            let all = self.ctx.screen;
            let layer = self.ctx.layer(Id::new("page"), Order::Content);
            let part = |top: f32| Rect::from_min_size(vec2(0.0, top), vec2(390.0, 100.0));
            self.scrolled += self.ctx.scroll_area_axes(Id::new("list"), all, layer, false, true);
            self.scrolled += self.ctx.scroll_area_axes(Id::new("shelf"), part(200.0), layer, true, false);
            let row: Response = self.ctx.interact(Id::new("row"), part(0.0), all, layer, Sense::Click);
            let slider = self.ctx.interact(Id::new("slider"), part(100.0), all, layer, Sense::Drag);
            self.ctx.interact(Id::new("card"), part(200.0), all, layer, Sense::Click);
            self.clicks += row.clicked as usize;
            self.menus += row.secondary_clicked as usize;
            if slider.held {
                self.slid += slider.delta.x;
            }
            self.ctx.end_frame();
        }
        fn touch(&mut self, phase: TouchPhase, x: f32, y: f32) {
            self.frame(&[Event::Touch { id: 7, phase, at: vec2(x, y) }]);
        }
        fn frames(&mut self, n: usize) {
            for _ in 0..n {
                self.frame(&[]);
            }
        }
    }

    #[test]
    fn a_tap_clicks_once_and_leaves_nothing_hovered() {
        let mut s = Screen::new();
        s.touch(TouchPhase::Down, 50.0, 50.0);
        s.touch(TouchPhase::Move, 52.0, 53.0);
        s.touch(TouchPhase::Up, 52.0, 53.0);
        s.frames(4);
        assert_eq!((s.clicks, s.menus, s.scrolled), (1, 0, Vec2::ZERO));
        assert!(s.ctx.input.pointer.is_none() && !s.ctx.input.down);
    }

    #[test]
    fn a_tap_within_one_frame_clicks_too() {
        let mut s = Screen::new();
        let at = vec2(50.0, 50.0);
        s.frame(&[Event::Touch { id: 1, phase: TouchPhase::Down, at }, Event::Touch { id: 1, phase: TouchPhase::Up, at }]);
        s.frames(4);
        assert_eq!(s.clicks, 1);
    }

    #[test]
    fn a_finger_that_scrolls_does_not_click_and_the_list_moves_on() {
        let mut s = Screen::new();
        s.touch(TouchPhase::Down, 50.0, 80.0);
        for i in 1..=6 {
            s.touch(TouchPhase::Move, 50.0, 80.0 - 12.0 * i as f32);
        }
        let held = s.scrolled.y;
        assert!(held < -60.0, "the finger carries the list from the first step on, {held}");
        s.touch(TouchPhase::Up, 50.0, 8.0);
        s.frames(20);
        assert!(s.scrolled.y < held - 60.0, "goes on by itself, {}", s.scrolled.y);
        s.frames(300);
        let end = s.scrolled.y;
        s.frames(20);
        assert_eq!(s.scrolled.y, end, "and comes to rest");
        assert_eq!(s.clicks, 0);
    }

    #[test]
    fn a_finger_stops_a_moving_list_without_a_click() {
        let mut s = Screen::new();
        s.touch(TouchPhase::Down, 50.0, 90.0);
        for i in 1..=6 {
            s.touch(TouchPhase::Move, 50.0, 90.0 - 14.0 * i as f32);
        }
        s.touch(TouchPhase::Up, 50.0, 6.0);
        s.frames(3);
        s.touch(TouchPhase::Down, 50.0, 50.0);
        let at = s.scrolled;
        s.touch(TouchPhase::Up, 50.0, 50.0);
        s.frames(5);
        assert_eq!((s.scrolled, s.clicks), (at, 0));
    }

    #[test]
    fn each_direction_goes_to_what_scrolls_that_way() {
        let mut s = Screen::new();
        s.touch(TouchPhase::Down, 200.0, 250.0);
        s.touch(TouchPhase::Move, 180.0, 252.0);
        s.touch(TouchPhase::Move, 160.0, 254.0);
        assert_eq!(s.scrolled, vec2(-40.0, 0.0));
        s.touch(TouchPhase::Cancel, 160.0, 254.0);
        s.touch(TouchPhase::Down, 200.0, 250.0);
        s.touch(TouchPhase::Move, 202.0, 230.0);
        s.touch(TouchPhase::Move, 202.0, 210.0);
        assert_eq!(s.scrolled, vec2(-40.0, -40.0));
    }

    #[test]
    fn a_slider_moves_sideways_and_the_page_with_it_up_and_down() {
        let mut s = Screen::new();
        s.touch(TouchPhase::Down, 100.0, 150.0);
        s.touch(TouchPhase::Move, 120.0, 150.0);
        s.touch(TouchPhase::Move, 140.0, 190.0);
        assert_eq!((s.slid, s.scrolled), (40.0, Vec2::ZERO));
        s.touch(TouchPhase::Up, 140.0, 190.0);
        s.frames(3);
        s.touch(TouchPhase::Down, 100.0, 150.0);
        s.touch(TouchPhase::Move, 100.0, 130.0);
        s.touch(TouchPhase::Move, 140.0, 110.0);
        assert_eq!((s.slid, s.scrolled.y), (40.0, -40.0));
    }

    #[test]
    fn a_finger_that_rests_opens_the_menu() {
        let mut s = Screen::new();
        s.touch(TouchPhase::Down, 50.0, 50.0);
        s.frames(20);
        assert_eq!(s.menus, 0);
        s.frames(20);
        assert_eq!(s.menus, 1);
        s.touch(TouchPhase::Up, 50.0, 50.0);
        s.frames(5);
        assert_eq!((s.clicks, s.menus), (0, 1));
    }

    #[test]
    fn leaving_the_app_with_a_finger_down_is_no_click() {
        let mut s = Screen::new();
        s.touch(TouchPhase::Down, 50.0, 50.0);
        s.frame(&[Event::Focus(false)]);
        s.frames(5);
        assert_eq!((s.clicks, s.menus), (0, 0));
    }
}
