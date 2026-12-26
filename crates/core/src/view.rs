use std::time::Duration;

use crate::geometry::normalize;
use crate::item::Item;
use crate::wheel::SpinWheel;

/// Length of the animation after items come or go.
pub const RESIZE_DURATION: Duration = Duration::from_millis(400);

/// A slice as drawn, in unrotated wheel degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownSlice<'a> {
    /// See [`SpinWheel::item_id`]. The item may have left the wheel already.
    pub id: u64,
    pub item: &'a Item,
    pub start: f64,
    pub sweep: f64,
    /// Sweep once nothing moves, 0 if the item has left.
    pub rest: f64,
    /// Angle for the label: 0 or 360 on a full circle, otherwise the centre
    /// line.
    pub label: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    start: f64,
    sweep: f64,
    label: f64,
}

impl Span {
    fn empty(at: f64) -> Self {
        Self {
            start: at,
            sweep: 0.0,
            label: at,
        }
    }

    fn end(&self) -> f64 {
        self.start + self.sweep
    }

    fn towards(&self, to: &Self, t: f64) -> Self {
        Self {
            start: mix(self.start, to.start, t),
            sweep: mix(self.sweep, to.sweep, t),
            label: mix(self.label, to.label, t),
        }
    }
}

#[derive(Clone, Debug)]
struct Share {
    id: u64,
    item: Item,
    from: Span,
    to: Span,
    leaving: bool,
}

impl Share {
    fn shown(&self, t: f64) -> ShownSlice<'_> {
        let span = self.from.towards(&self.to, t);
        ShownSlice {
            id: self.id,
            item: &self.item,
            start: span.start,
            sweep: span.sweep,
            rest: self.to.sweep,
            label: span.label,
        }
    }
}

/// What to draw for a [`SpinWheel`]: slices move to their new places when
/// items come or go. When items change places, the picture changes at once.
///
/// Call [`sync`](Self::sync) after every change of the wheel. The wheel itself
/// is always up to date; only the picture lags behind.
#[derive(Clone, Debug)]
pub struct WheelView {
    /// In wheel order.
    shares: Vec<Share>,
    started: Option<Duration>,
    /// Rotation to add at the start of the animation. Fades to 0.
    turn: f64,
    /// Angle of the wheel at the last sync.
    angle: f64,
}

impl WheelView {
    pub fn new(wheel: &SpinWheel, now: Duration) -> Self {
        let shares = targets(wheel)
            .into_iter()
            .map(|(id, item, span)| Share {
                id,
                item: item.clone(),
                from: span,
                to: span,
                leaving: false,
            })
            .collect();
        Self {
            shares,
            started: None,
            turn: 0.0,
            angle: wheel.angle(now),
        }
    }

    /// Takes over the state of the wheel. New places are animated from what is
    /// shown at `now`; names, colours and fonts change at once.
    pub fn sync(&mut self, wheel: &SpinWheel, now: Duration) {
        let targets = targets(wheel);
        let old_angle = std::mem::replace(&mut self.angle, wheel.angle(now));
        let current = self.shares.iter().filter(|s| !s.leaving);
        if current
            .map(|s| (s.id, s.to.start, s.to.sweep))
            .eq(targets.iter().map(|(id, _, to)| (*id, to.start, to.sweep)))
        {
            let shares = self.shares.iter_mut().filter(|s| !s.leaving);
            for (share, (_, item, _)) in shares.zip(&targets) {
                share.item.clone_from(item);
            }
            return;
        }

        // Slices that change places would cross and leave gaps.
        let old = self.shares.iter().map(|s| s.id);
        let old = old.filter(|id| targets.iter().any(|t| t.0 == *id));
        let new = targets.iter().map(|t| t.0);
        if !old.eq(new.filter(|id| self.shares.iter().any(|s| s.id == *id))) {
            *self = Self::new(wheel, now);
            return;
        }

        let t = self.progress(now);
        let shown: Vec<(u64, Span)> = self
            .shares
            .iter()
            .map(|s| (s.id, s.from.towards(&s.to, t)))
            .filter(|(_, span)| span.sweep > 0.0)
            .collect();
        let mut ids: Vec<u64> = shown.iter().map(|(id, _)| *id).collect();
        ids.extend(targets.iter().map(|(id, _, _)| *id));
        // Those of a wheel that was replaced come first.
        ids.sort_by_cached_key(|id| wheel.place(*id));
        ids.dedup();

        let old = std::mem::take(&mut self.shares);
        let (mut from_end, mut to_end) = (0.0, 0.0);
        for id in ids {
            let from = shown.iter().find(|(i, _)| *i == id).map(|(_, span)| *span);
            let target = targets.iter().find(|(i, _, _)| *i == id);
            let mut from = from.unwrap_or(Span::empty(from_end));
            let mut to = target.map_or(Span::empty(to_end), |(_, _, span)| *span);
            (from_end, to_end) = (from.end(), to.end());
            // On a full circle 0 and 360 are the same: take the shorter way.
            if from.sweep >= 360.0 {
                from.label = if to.label > 180.0 { 360.0 } else { 0.0 };
            } else if to.sweep >= 360.0 && from.label > 180.0 {
                to.label = 360.0;
            }
            let item = target.map(|(_, item, _)| *item);
            let item = item.or_else(|| old.iter().find(|s| s.id == id).map(|s| &s.item));
            self.shares.extend(item.map(|item| Share {
                id,
                item: item.clone(),
                from,
                to,
                leaving: target.is_none(),
            }));
        }

        // The rotation that keeps the pointer on the centre of the item where it
        // comes to rest. If it was elsewhere, it goes there the shorter way.
        let turn = self.turn * (1.0 - t);
        let on_item = wheel.under_pointer().and_then(|id| {
            let share = self.shares.iter().find(|s| s.id == id)?;
            Some(share.to.label - share.from.label)
        });
        let wanted = on_item.unwrap_or(turn);
        let exact = old_angle + turn - self.angle;
        let off = (exact - wanted + 180.0).rem_euclid(360.0) - 180.0;
        self.turn = wanted + off;
        // From half a turn away both ways are as short: turn the wheel less.
        let other = self.turn - 360.0 * off.signum();
        if off.abs() > 180.0 - 1e-6 && other.abs() < self.turn.abs() {
            self.turn = other;
        }
        self.started = Some(now);
    }

    /// Slices to draw at `now`. The number and order only change in
    /// [`sync`](Self::sync) and when the animation ends.
    pub fn slices(&self, now: Duration) -> Vec<ShownSlice<'_>> {
        let moving = self.is_moving(now);
        let t = self.progress(now);
        self.shares
            .iter()
            .filter(|s| moving || !s.leaving)
            .map(|s| s.shown(t))
            .collect()
    }

    /// One of [`slices`](Self::slices), without working out the others.
    pub fn slice(&self, index: usize, now: Duration) -> Option<ShownSlice<'_>> {
        let share = if self.is_moving(now) {
            self.shares.get(index)
        } else {
            self.shares.iter().filter(|s| !s.leaving).nth(index)
        };
        Some(share?.shown(self.progress(now)))
    }

    /// The slice of one item.
    pub fn slice_of(&self, id: u64, now: Duration) -> Option<ShownSlice<'_>> {
        let share = self.shares.iter().find(|s| s.id == id)?;
        let shown = !share.leaving || self.is_moving(now);
        shown.then(|| share.shown(self.progress(now)))
    }

    /// Rotation to draw `wheel` with, in `0.0..360.0`.
    pub fn angle(&self, wheel: &SpinWheel, now: Duration) -> f64 {
        normalize(wheel.angle(now) + self.turn * (1.0 - self.progress(now)))
    }

    /// Whether slices need a new frame all the time.
    pub fn is_moving(&self, now: Duration) -> bool {
        self.next_change(now).is_some()
    }

    /// Time from `now` until the slices are at rest.
    pub fn next_change(&self, now: Duration) -> Option<Duration> {
        let end = self.started? + RESIZE_DURATION;
        end.checked_sub(now).filter(|left| !left.is_zero())
    }

    /// 0 to 1, eased at both ends.
    fn progress(&self, now: Duration) -> f64 {
        let Some(left) = self.next_change(now) else {
            return 1.0;
        };
        let t = 1.0 - left.as_secs_f64() / RESIZE_DURATION.as_secs_f64();
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a * (1.0 - t) + b * t
}

/// Id, item and final place of every slice.
fn targets(wheel: &SpinWheel) -> Vec<(u64, &Item, Span)> {
    wheel
        .slices()
        .iter()
        .filter_map(|s| {
            let span = Span {
                start: s.start,
                sweep: s.sweep,
                label: s.mid(),
            };
            Some((wheel.item_id(s.item)?, &wheel.items()[s.item], span))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EFFECT_DURATION;
    use crate::color::{Color, PALETTE};
    use crate::wheel::{AfterWin, Change, Direction, SpinState};

    const T0: Duration = Duration::from_secs(9);
    const MS: Duration = Duration::from_millis(1);

    fn assert_covers_the_circle(view: &WheelView, now: Duration) {
        let slices = view.slices(now);
        let mut end = 0.0;
        assert_eq!(view.slice(slices.len(), now), None);
        for (i, s) in slices.iter().enumerate() {
            assert_eq!(view.slice(i, now), Some(*s));
            assert_eq!(view.slice_of(s.id, now), Some(*s));
            assert!(s.rest >= 0.0);
            assert!((s.start - end).abs() < 1e-6 && s.sweep >= 0.0, "{s:?}");
            end = s.start + s.sweep;
        }
        assert!((end - 360.0).abs() < 1e-6, "{end}");
    }

    fn assert_at_rest(view: &WheelView, wheel: &SpinWheel, now: Duration) {
        assert!(!view.is_moving(now));
        for (i, s) in view.slices(now).iter().enumerate() {
            assert_eq!(view.slice(i, now), Some(*s));
            assert_eq!(s.rest, s.sweep);
        }
        for s in view.shares.iter().filter(|s| s.leaving) {
            assert_eq!(view.slice_of(s.id, now), None);
        }
        let shown: Vec<_> = view
            .slices(now)
            .iter()
            .map(|s| (Some(s.id), s.item.clone(), s.start, s.sweep))
            .collect();
        let real: Vec<_> = wheel
            .slices()
            .iter()
            .map(|s| {
                let item = wheel.items()[s.item].clone();
                (wheel.item_id(s.item), item, s.start, s.sweep)
            })
            .collect();
        assert_eq!(shown, real);
        assert_eq!(view.angle(wheel, now), wheel.angle(now));
    }

    fn turned(a: f64, b: f64) -> f64 {
        ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs()
    }

    /// Largest move of any edge or of the wheel between two moments.
    fn jump(a: &[ShownSlice], b: &[ShownSlice]) -> f64 {
        let place = |all: &[ShownSlice], id| {
            all.iter()
                .find(|s| s.id == id)
                .map(|s| (s.start, s.start + s.sweep, s.label))
        };
        a.iter()
            .filter_map(|s| Some((place(a, s.id)?, place(b, s.id)?)))
            .map(|(a, b)| {
                let label = turned(a.2, b.2);
                (a.0 - b.0).abs().max((a.1 - b.1).abs()).max(label)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn removed_slice_shrinks_while_the_others_widen() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        let mut view = WheelView::new(&w, T0);
        assert_at_rest(&view, &w, T0);
        w.remove_item(1).unwrap();
        view.sync(&w, T0);
        let sweeps = |ms: u32| -> Vec<f64> {
            let slices = view.slices(T0 + MS * ms);
            slices.iter().map(|s| s.sweep).collect()
        };
        assert_eq!(sweeps(0), [90.0; 4]);
        let half = sweeps(200);
        assert!((half[1] - 45.0).abs() < 1e-6 && (half[0] - 105.0).abs() < 1e-6);
        assert!(sweeps(50)[1] > 80.0 && sweeps(350)[1] < 10.0);
        for ms in 0..400 {
            assert_covers_the_circle(&view, T0 + MS * ms);
            assert!(view.is_moving(T0 + MS * ms));
            assert!(sweeps(ms + 1).len() < 4 || sweeps(ms + 1)[1] < sweeps(ms)[1] + 1e-9);
        }
        assert_eq!(view.next_change(T0), Some(RESIZE_DURATION));
        assert_at_rest(&view, &w, T0 + RESIZE_DURATION);
        assert_eq!(view.next_change(T0 + RESIZE_DURATION), None);
    }

    #[test]
    fn undo_redo_reset_and_add_animate_too() {
        let mut w = SpinWheel::with_names(["a", "b", "c"]);
        let length = w.start_spin(T0, 1).unwrap();
        let mut now = T0 + length;
        assert!(w.update(now) && w.remove_winner());
        let mut view = WheelView::new(&w, now);
        let steps: [fn(&mut SpinWheel); 6] = [
            |w| assert!(w.undo().is_some()),
            |w| assert!(w.redo().is_some()),
            |w| assert!(w.reset()),
            |w| w.add_item("d").unwrap(),
            |w| assert!(w.remove_item(3).is_some()),
            |w| assert!(w.undo().is_some()),
        ];
        for step in steps {
            let count = view.slices(now).len();
            step(&mut w);
            view.sync(&w, now);
            assert!(view.is_moving(now));
            assert_eq!(view.slices(now).len(), count.max(w.items().len()));
            let moving = view.slices(now);
            let changing = moving.iter().filter(|s| s.sweep == 0.0).count();
            assert_eq!(changing, w.items().len().saturating_sub(count));
            now += RESIZE_DURATION;
            assert_at_rest(&view, &w, now);
        }
    }

    #[test]
    fn items_change_places_at_once() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        let mut view = WheelView::new(&w, T0);
        assert!(w.move_item(2, Direction::Up));
        view.sync(&w, T0);
        assert_at_rest(&view, &w, T0);
        assert!(w.undo().is_some());
        view.sync(&w, T0);
        assert_at_rest(&view, &w, T0);
        // Also while others move, and next to a slice that is leaving.
        w.remove_item(1).unwrap();
        view.sync(&w, T0);
        let now = T0 + MS * 100;
        assert!(view.is_moving(now) && w.move_item(2, Direction::Up));
        view.sync(&w, now);
        assert_at_rest(&view, &w, now);
        // One that comes back finds its new neighbours.
        assert!(w.undo().is_some());
        view.sync(&w, now);
        assert!(w.undo().is_some());
        view.sync(&w, now);
        assert!(view.is_moving(now));
        for ms in 0..=400 {
            assert_covers_the_circle(&view, now + MS * ms);
        }
        assert_at_rest(&view, &w, now + RESIZE_DURATION);
    }

    #[test]
    fn styles_change_at_once_without_animation() {
        let mut w = SpinWheel::with_names(["a", "b"]);
        let mut view = WheelView::new(&w, T0);
        assert!(w.set_item_color(0, PALETTE[7]));
        view.sync(&w, T0);
        assert_at_rest(&view, &w, T0);

        w.remove_item(1).unwrap();
        view.sync(&w, T0);
        let now = T0 + MS * 100;
        let before = view.angle(&w, now);
        assert!(w.set_item_color(0, Color::rgb(0x123456)));
        view.sync(&w, now);
        assert_eq!(view.slices(now)[0].item.color, Color::rgb(0x123456));
        assert!(view.slices(now)[1].sweep > 0.0);
        assert_eq!(view.next_change(now), Some(MS * 300));
        assert_eq!(view.angle(&w, now), before);
    }

    #[test]
    fn labels_move_smoothly_to_and_from_a_full_circle() {
        for index in [0, 1] {
            let mut w = SpinWheel::with_names(["a", "b"]);
            let mut view = WheelView::new(&w, T0);
            let mut now = T0;
            for undo in [false, true] {
                if undo {
                    w.undo().unwrap();
                } else {
                    w.remove_item(index).unwrap();
                }
                view.sync(&w, now);
                for _ in 0..400 {
                    let before = view.slices(now);
                    now += MS;
                    // The long way round would be faster.
                    assert!(jump(&before, &view.slices(now)) < 0.8);
                    for s in view.slices(now) {
                        let from_start = (s.label - s.start).rem_euclid(360.0);
                        assert!(from_start <= s.sweep + 1e-6 || s.sweep >= 360.0, "{s:?}");
                    }
                }
                assert_at_rest(&view, &w, now);
            }
        }
    }

    #[test]
    fn a_full_circle_opens_the_short_way() {
        for (fresh, label) in [(false, 360.0), (true, 0.0)] {
            for (add, middle) in [(false, 270.0), (true, 90.0)] {
                let mut w = SpinWheel::with_names(["a", "b"]);
                let mut view = WheelView::new(&w, T0);
                w.remove_item(0).unwrap();
                view.sync(&w, T0);
                let mut now = T0 + RESIZE_DURATION;
                if fresh {
                    view = WheelView::new(&w, now);
                }
                assert_eq!(view.slices(now)[0].label, label);
                if add {
                    w.add_item("c").unwrap();
                } else {
                    w.undo().unwrap();
                }
                view.sync(&w, now);
                for _ in 0..400 {
                    let shown = view.slices(now);
                    now += MS;
                    assert!(jump(&shown, &view.slices(now)) < 0.8);
                }
                assert!(view.slices(now).iter().any(|s| s.label == middle));
                assert_at_rest(&view, &w, now);
            }
        }
    }

    #[test]
    fn the_last_item_can_go_and_come_back() {
        let mut w = SpinWheel::with_names(["a"]);
        let mut view = WheelView::new(&w, T0);
        w.remove_item(0).unwrap();
        view.sync(&w, T0);
        assert_eq!(view.slices(T0)[0].sweep, 360.0);
        assert!(view.slices(T0 + RESIZE_DURATION).is_empty());
        w.undo().unwrap();
        let now = T0 + RESIZE_DURATION;
        view.sync(&w, now);
        assert_eq!(view.slices(now)[0].sweep, 0.0);
        assert_at_rest(&view, &w, now + RESIZE_DURATION);
    }

    #[test]
    fn spinning_during_the_animation_does_not_jump() {
        for seed in 0..200 {
            let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e"]);
            w.set_after_win(AfterWin::Remove, T0);
            let mut view = WheelView::new(&w, T0);
            let length = w.start_spin(T0, seed).unwrap();
            view.sync(&w, T0);
            let mut now = T0 + length;
            assert!(w.update(now));
            view.sync(&w, now);
            let before = (view.angle(&w, now), view.slices(now).len());
            // Removes the pending winner and spins, then again part way.
            let length = w.start_spin(now, seed + 1).unwrap();
            view.sync(&w, now);
            assert!(turned(view.angle(&w, now), before.0) < 1e-6);
            assert_eq!(view.slices(now).len(), before.1);
            assert_eq!(w.state(), SpinState::Spinning);
            for _ in 0..500 {
                let (a, s) = (view.angle(&w, now), view.slices(now));
                assert_covers_the_circle(&view, now);
                now += MS;
                assert!(jump(&s, &view.slices(now)) < 1.0);
                assert!(turned(view.angle(&w, now), a) < 4.0);
            }
            now += length;
            assert!(w.update(now));
            view.sync(&w, now);
            assert_at_rest(&view, &w, now);
        }
    }

    /// Degrees from the centre of the slice, where its name is, to the pointer.
    fn off_pointer(view: &WheelView, wheel: &SpinWheel, id: u64, now: Duration) -> f64 {
        let at = normalize(-view.angle(wheel, now));
        let label = view.slice_of(id, now).unwrap().label;
        (at - label + 180.0).rem_euclid(360.0) - 180.0
    }

    fn on_pointer(view: &WheelView, wheel: &SpinWheel, id: u64, now: Duration) -> bool {
        off_pointer(view, wheel, id, now).abs() < 1e-6
    }

    #[test]
    fn random_edits_flow_from_what_is_shown() {
        let (mut stayed, mut slid) = (0, 0);
        for seed in 0..150 {
            let mut random = fastrand::Rng::with_seed(seed);
            let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e", "f"]);
            let mut now = T0;
            let mut view = WheelView::new(&w, now);
            for step in 0..200 {
                let before = view.slices(now).len();
                let (angle, slices) = (view.angle(&w, now), view.clone());
                let slices = slices.slices(now);
                let is_move = |c: Option<Change>| matches!(c, Some(Change::Move(_)));
                let choice = random.u8(..10);
                let moves = match choice {
                    4 => is_move(w.undo_change()),
                    5 => is_move(w.redo_change()),
                    9 => true,
                    _ => false,
                };
                match choice {
                    9 => {
                        let id = w.item_id(random.usize(..w.items().len())).unwrap();
                        let _ = w.move_item(id, [Direction::Up, Direction::Down][step % 2]);
                    }
                    0 | 1 => w.add_item("x").unwrap(),
                    2 | 3 if w.items().len() > 2 => {
                        w.remove_item(random.usize(..w.items().len())).unwrap();
                    }
                    4 => drop(w.undo()),
                    5 if w.items().len() > 3 => drop(w.redo()),
                    6 => drop(w.reset()),
                    7 if w.items().len() > 2 => drop(w.remove_winner()),
                    8 if w.items().len() > 2 => {
                        let modes = [AfterWin::Ask, AfterWin::Remove];
                        w.set_after_win(modes[random.usize(..2)], now);
                        let length = w.start_spin(now, random.u64(..)).unwrap();
                        view.sync(&w, now);
                        now += length;
                        w.update(now);
                        view.sync(&w, now);
                        continue;
                    }
                    _ => {}
                }
                view.sync(&w, now);
                if moves {
                    // At rest, unless nothing changed place.
                    assert_covers_the_circle(&view, now);
                    if !view.is_moving(now) {
                        assert_at_rest(&view, &w, now);
                    }
                    continue;
                }
                // Nothing jumps. The pointer stays on its item, or goes to the
                // next one without turning back.
                assert!(turned(view.angle(&w, now), angle) < 1e-6);
                let after = view.slices(now);
                assert!(after.len() >= before.min(2));
                assert!(jump(&slices, &after) < 1e-6, "seed {seed} step {step}");
                let rest = w.under_pointer().unwrap();
                let mut off = off_pointer(&view, &w, rest, now);
                for _ in 0..random.u32(..12) {
                    now += MS * 50;
                    assert_covers_the_circle(&view, now);
                    let next = off_pointer(&view, &w, rest, now);
                    let nearer = next.abs() <= off.abs() + 1e-6;
                    // Half a turn away, both ways are as short.
                    let same_way = next * off > -1e-6 || off.abs() > 179.0;
                    assert!(nearer && same_way, "seed {seed} step {step} {off} {next}");
                    if view.is_moving(now) {
                        *(if off.abs() < 1e-6 {
                            &mut stayed
                        } else {
                            &mut slid
                        }) += 1;
                    }
                    off = next;
                }
                if !view.is_moving(now) {
                    assert_at_rest(&view, &w, now);
                    assert!(on_pointer(&view, &w, rest, now), "seed {seed} step {step}");
                }
            }
        }
        assert!(stayed > 1000 && slid > 1000, "{stayed} {slid}");
    }

    /// Spins until the winner fits. Returns its landing time.
    fn win(w: &mut SpinWheel, now: Duration, seed: u64, fits: impl Fn(u64) -> bool) -> Duration {
        for seed in seed.. {
            let mut next = w.clone();
            let end = now + next.start_spin(now, seed).unwrap();
            assert!(next.update(end));
            if fits(next.item_id(next.winner_index().unwrap()).unwrap()) {
                *w = next;
                return end;
            }
        }
        unreachable!()
    }

    #[test]
    fn pointer_stays_on_the_winner_when_many_items_return() {
        let mut half_turns = 0;
        for seed in 0..50 {
            let mut w = SpinWheel::with_names(vec!["x"; 12]);
            w.set_after_win(AfterWin::Remove, T0);
            let mut now = T0;
            for _ in 0..10 {
                now = win(&mut w, now, seed, |id| id > 1);
                assert!(w.dismiss(now));
            }
            now = win(&mut w, now, seed, |id| id == 1);
            let mut view = WheelView::new(&w, now);
            assert!(w.reset());
            view.sync(&w, now);
            assert_eq!(view.slices(now).len(), 12);
            half_turns += u32::from(view.turn.abs() > 180.0);
            for ms in 0..=400 {
                assert!(on_pointer(&view, &w, 1, now + MS * ms), "{seed} {ms}");
            }
        }
        assert!(half_turns > 10, "{half_turns}");
    }

    #[test]
    fn the_wheel_turns_to_a_neighbour_while_the_gap_closes() {
        for count in 2..12 {
            for seed in 0..20 {
                let mut w = SpinWheel::with_names(vec!["x"; count]);
                w.set_after_win(AfterWin::Remove, T0);
                let end = T0 + w.start_spin(T0, seed).unwrap();
                assert!(w.update(end));
                let mut view = WheelView::new(&w, end);
                let id = w.winner_index().and_then(|i| w.item_id(i)).unwrap();
                assert!(on_pointer(&view, &w, id, end));
                assert_eq!(w.next_update(end), Some(EFFECT_DURATION));
                let now = end + EFFECT_DURATION;
                assert!(w.update(now));
                assert!(w.big_result(now).is_none());
                view.sync(&w, now);
                assert_eq!(view.slice_of(id, now).unwrap().rest, 0.0);

                // Together with the slices, and no longer.
                assert_eq!(view.next_change(now), Some(RESIZE_DURATION));
                let rest = w.under_pointer().unwrap();
                assert_ne!(rest, id);
                let mut off = off_pointer(&view, &w, rest, now);
                assert!(off.abs() <= 180.0 / (count - 1) as f64 + 180.0 / count as f64);
                for ms in 0..400 {
                    let (from, to) = (now + MS * ms, now + MS * (ms + 1));
                    let next = off_pointer(&view, &w, rest, to);
                    assert!(next.abs() < off.abs(), "{count} {seed} {ms}");
                    assert!(turned(view.angle(&w, to), view.angle(&w, from)) < 0.8);
                    off = next;
                }
                assert!(on_pointer(&view, &w, rest, now + RESIZE_DURATION));
                assert_at_rest(&view, &w, now + RESIZE_DURATION);
            }
        }
    }

    #[test]
    fn a_spin_while_the_wheel_turns_to_a_neighbour_does_not_jump() {
        for seed in 0..60 {
            for part in [1, 100, 200, 300, 399] {
                let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e"]);
                let mut now = T0 + w.start_spin(T0, seed).unwrap();
                assert!(w.update(now));
                let mut view = WheelView::new(&w, now);
                assert!(w.remove_winner());
                view.sync(&w, now);
                now += MS * part;
                let (angle, slices) = (view.angle(&w, now), view.clone());
                let length = w.start_spin(now, seed + 1).unwrap();
                view.sync(&w, now);
                assert!(turned(view.angle(&w, now), angle) < 1e-6);
                assert!(jump(&slices.slices(now), &view.slices(now)) < 1e-6);
                let end = now + length;
                for _ in 0..450 {
                    let before = view.angle(&w, now);
                    now += MS;
                    assert!(turned(view.angle(&w, now), before) < 4.0);
                }
                assert!(w.update(end));
                view.sync(&w, end);
                let winner = w.winner_index().and_then(|i| w.item_id(i)).unwrap();
                assert!(on_pointer(&view, &w, winner, end));
                assert_at_rest(&view, &w, end);
            }
        }
    }
}
