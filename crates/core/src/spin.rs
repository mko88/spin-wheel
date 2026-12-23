use std::time::Duration;

use fastrand::Rng;

use crate::geometry::{normalize, slices};
use crate::item::Item;
use crate::level::level;

level! {
    /// Length of a spin in seconds.
    SpinSeconds, 2..=20, 5
}

level! {
    /// Top speed, from slow to as fast as looks right with the items.
    SpinSpeed, 1..=10, 7
}

level! {
    /// Share of the spin spent slowing down.
    Slowdown, 1..=10, 8
}

/// How the wheel spins. Applies from the next spin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpinLook {
    pub seconds: SpinSeconds,
    pub speed: SpinSpeed,
    pub slowdown: Slowdown,
}

/// Turns per second.
const SLOWEST: f64 = 1.0;
const FASTEST: f64 = 4.6;
/// Most the lowest speed may be, as a share of the highest. The second one is
/// for short spins, which need [`LEAST_TURNS`].
const SLOWEST_SHARE: (f64, f64) = (0.3, 0.7);
/// Turns at top speed for the whole spin. With fewer, some places cannot be
/// reached.
const LEAST_TURNS: f64 = 2.5;
/// With many items the top speed goes no lower than this.
const LEAST_TOP: f64 = 1.2;
/// Frames per second for which the direction must stay clear.
const FRAMES: f64 = 60.0;
/// Most of a slice that may pass in one frame. From half a slice on, the wheel
/// seems to turn backwards.
const SLICE_PER_FRAME: f64 = 0.45;
/// Share of the spin spent speeding up, and its limit in seconds.
const SPEED_UP: f64 = 0.15;
const LONGEST_SPEED_UP: f64 = 1.0;
/// Shares of the spin at the lowest and highest slowdown.
const SLOW_DOWN: (f64, f64) = (0.2, 0.85);
/// Average speed while slowing down, as a share of the top speed. It is lower
/// when the wheel rolls out for longer.
const EVEN: f64 = 0.5;
const LONG_TAIL: f64 = 0.25;
/// Only when nothing else reaches the place.
const LONGEST_TAIL: f64 = 0.15;
/// Weight of the shape against the length of the slowdown.
const SHAPE: f64 = 0.3;
/// Share of the slice kept clear on each side of the landing range.
const EDGE_MARGIN: f64 = 0.1;

/// Position of a level in its range, 0 to 1.
fn part(level: u8) -> f64 {
    f64::from(level - 1) / 9.0
}

impl SpinLook {
    /// Seconds spent speeding up and slowing down. What is left goes at top
    /// speed.
    fn ramps(self) -> (f64, f64) {
        let total = f64::from(self.seconds.level());
        let (least, most) = SLOW_DOWN;
        let slow = least + (most - least) * part(self.slowdown.level());
        ((SPEED_UP * total).min(LONGEST_SPEED_UP), slow * total)
    }

    /// Top speed in turns per second with this many slices.
    fn top_speed(self, slices: usize) -> f64 {
        let clear = FRAMES * SLICE_PER_FRAME / slices.max(1) as f64;
        let fastest = clear.clamp(LEAST_TOP, FASTEST);
        let short = LEAST_TURNS / f64::from(self.seconds.level());
        let slowest = SLOWEST
            .min(SLOWEST_SHARE.0 * fastest)
            .max(short.min(SLOWEST_SHARE.1 * fastest));
        slowest + (fastest - slowest) * part(self.speed.level())
    }
}

/// The end of a spin.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slowing {
    /// Seconds.
    length: f64,
    /// Average speed as a share of the top speed.
    average: f64,
}

impl Slowing {
    /// Loses `lost` seconds at top speed, in about `wanted` seconds.
    fn new(lost: f64, wanted: f64, least: f64, most: f64) -> Option<Self> {
        if lost <= 0.0 {
            return None;
        }
        let average = (1.0 - lost / wanted).clamp(LONG_TAIL, EVEN);
        let length = lost / (1.0 - average);
        let slowing = if length > most {
            Self {
                length: most,
                average: 1.0 - lost / most,
            }
        } else {
            Self { length, average }
        };
        (slowing.length >= least && slowing.average >= LONGEST_TAIL).then_some(slowing)
    }

    /// How far it is from an even slowdown of `wanted` seconds.
    fn cost(self, wanted: f64) -> f64 {
        (self.length / wanted).ln().abs() + SHAPE * (EVEN / self.average).ln()
    }

    /// Seconds at top speed that cover what is covered in the last `left`
    /// seconds. Speed and acceleration are continuous at both ends.
    fn rest(self, left: f64) -> f64 {
        let (y, a) = (left / self.length, self.power());
        self.length * y.powf(a + 1.0) * (1.0 - y * a / (a + 2.0))
    }

    /// The speed goes with `(a + 1) y^a - a y^(a + 1)`, `y` from 1 to 0.
    fn power(self) -> f64 {
        2.0 / self.average - 2.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SpinPlan {
    /// Index into the item list.
    pub winner: usize,
    pub start: f64,
    pub end: f64,
    pub duration: Duration,
    /// Degrees per second.
    top: f64,
    /// Seconds.
    speed_up: f64,
    slowing: Slowing,
}

impl SpinPlan {
    /// Wheel rotation after `elapsed`: speeds up, holds and slows down to `end`.
    pub fn angle_at(&self, elapsed: Duration) -> f64 {
        if elapsed >= self.duration {
            return self.end;
        }
        let (at, top) = (elapsed.as_secs_f64(), self.top);
        let left = self.duration.as_secs_f64() - at;
        if at < self.speed_up {
            self.start + top * ramp(at, self.speed_up)
        } else if left < self.slowing.length {
            self.end - top * self.slowing.rest(left)
        } else {
            self.start + top * (at - self.speed_up / 2.0)
        }
    }
}

/// Seconds at full speed that cover what a smooth start of `length` covers in
/// `at`. Speed and acceleration are continuous at both ends.
fn ramp(at: f64, length: f64) -> f64 {
    let x = at / length;
    length * x.powi(3) * (1.0 - x / 2.0)
}

/// Item index, chosen in proportion to effective weight.
fn pick_weighted(items: &[Item], rng: &mut Rng) -> Option<usize> {
    let total: f64 = items.iter().map(Item::effective_weight).sum();
    let mut left = rng.f64() * total;
    let mut last = None;
    for (index, weight) in items.iter().map(Item::effective_weight).enumerate() {
        if weight > 0.0 {
            if left < weight {
                return Some(index);
            }
            left -= weight;
            last = Some(index);
        }
    }
    last
}

/// Picks the winner, then the rotation that puts the pointer inside its slice.
/// The part turn that this takes goes into the slowdown, not the speed. `None`
/// when no item can win.
pub(crate) fn plan_spin(
    items: &[Item],
    rotation: f64,
    look: SpinLook,
    seed: u64,
) -> Option<SpinPlan> {
    let mut rng = Rng::with_seed(seed);
    let winner = pick_weighted(items, &mut rng)?;
    let slices = slices(items);
    let slice = slices.iter().find(|s| s.item == winner)?;
    let within = EDGE_MARGIN + (1.0 - 2.0 * EDGE_MARGIN) * rng.f64();
    let target = slice.start + slice.sweep * within;
    let start = normalize(rotation);
    let duration = Duration::from_secs(look.seconds.level().into());
    let total = duration.as_secs_f64();
    let speed = look.top_speed(slices.len());
    let (speed_up, wanted) = look.ramps();
    let part = normalize(-target - start) / 360.0;
    let (least, most) = (SLOW_DOWN.0 * total, total - speed_up);
    let (turns, slowing) = (0..=(speed * total) as u32)
        .filter_map(|whole| {
            let turns = f64::from(whole) + part;
            let lost = total - speed_up / 2.0 - turns / speed;
            Some((turns, Slowing::new(lost, wanted, least, most)?))
        })
        .min_by(|a, b| a.1.cost(wanted).total_cmp(&b.1.cost(wanted)))?;
    Some(SpinPlan {
        winner,
        start,
        end: start + 360.0 * turns,
        duration,
        top: 360.0 * speed,
        speed_up,
        slowing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::slice_at;
    use crate::item::weighted;

    /// Pointer position within the winning slice, 0 to 1.
    fn landing(items: &[Item], plan: &SpinPlan) -> f64 {
        let s = slices(items)
            .into_iter()
            .find(|s| s.item == plan.winner)
            .unwrap();
        (normalize(-plan.end) - s.start) / s.sweep
    }

    /// Distance from the pointer to the nearer slice edge, as a share of the sweep.
    fn edge_distance(items: &[Item], plan: &SpinPlan) -> f64 {
        let at = landing(items, plan);
        at.min(1.0 - at)
    }

    #[test]
    fn final_angle_always_lands_on_the_winner() {
        let mut random = Rng::with_seed(99);
        for count in [1, 2, 3, 5, 8, 13, 50, 250, 1000] {
            let sets: [Vec<f64>; 4] = [
                vec![1.0; count],
                (0..count).map(|_| random.f64() * 10.0 + 0.01).collect(),
                (0..count)
                    .map(|i| if i % 3 == 1 { 0.0 } else { 1.0 + i as f64 })
                    .collect(),
                (0..count)
                    .map(|i| if i % 2 == 0 { 1e-300 } else { f64::MAX })
                    .collect(),
            ];
            for set in sets {
                let items = weighted(&set);
                let slices = slices(&items);
                let mut rotation = 0.0;
                for seed in 0..200 {
                    let plan = plan_spin(&items, rotation, SpinLook::default(), seed).unwrap();
                    assert_eq!(slice_at(&slices, plan.end), Some(plan.winner));
                    assert_eq!(slice_at(&slices, normalize(plan.end)), Some(plan.winner));
                    assert!(edge_distance(&items, &plan) > 0.099);
                    rotation = plan.end;
                }
            }
        }
    }

    #[test]
    fn landing_position_varies_within_the_slice() {
        for count in [1, 4] {
            let items = weighted(&vec![1.0; count]);
            let mut thirds = [0u32; 3];
            for seed in 0..3000 {
                let at = landing(
                    &items,
                    &plan_spin(&items, 0.0, SpinLook::default(), seed).unwrap(),
                );
                thirds[((at - 0.1) / 0.8 * 3.0).clamp(0.0, 2.0) as usize] += 1;
            }
            assert!(thirds.iter().all(|n| *n > 800), "{thirds:?}");
        }
    }

    #[test]
    fn wins_follow_the_weights() {
        let items = weighted(&[1.0, 2.0, 0.0, 3.0, 4.0]);
        let n = 100_000u32;
        let mut wins = [0u32; 5];
        for seed in 0..n {
            wins[plan_spin(&items, 0.0, SpinLook::default(), seed.into())
                .unwrap()
                .winner] += 1;
        }
        for (item, won) in items.iter().zip(wins) {
            let share = f64::from(won) / f64::from(n);
            assert!((share - item.weight / 10.0).abs() < 0.01, "{wins:?}");
        }
    }

    #[test]
    fn excluded_items_never_win() {
        let mut items = weighted(&[1.0, 0.0, 5.0, -3.0, f64::NAN, f64::INFINITY, 1.0]);
        items[2].enabled = false;
        for seed in 0..20_000 {
            let plan = plan_spin(&items, 0.0, SpinLook::default(), seed).unwrap();
            assert!(matches!(plan.winner, 0 | 6), "{}", plan.winner);
        }
    }

    #[test]
    fn nothing_to_win() {
        assert_eq!(plan_spin(&[], 0.0, SpinLook::default(), 1), None);
        assert_eq!(
            plan_spin(
                &weighted(&[0.0, -1.0, f64::NAN]),
                0.0,
                SpinLook::default(),
                1
            ),
            None
        );
        let mut off = weighted(&[1.0]);
        off[0].enabled = false;
        assert_eq!(plan_spin(&off, 0.0, SpinLook::default(), 1), None);
    }

    fn looks() -> impl Iterator<Item = SpinLook> {
        (2..=20).flat_map(|seconds| {
            (1..=10).flat_map(move |speed| {
                (1..=10).map(move |slowdown| SpinLook {
                    seconds: SpinSeconds::new(seconds).unwrap(),
                    speed: SpinSpeed::new(speed).unwrap(),
                    slowdown: Slowdown::new(slowdown).unwrap(),
                })
            })
        })
    }

    #[test]
    fn every_setting_lands_exactly_without_a_jump() {
        for (i, look) in looks().enumerate() {
            let items = weighted(&vec![1.0; [1, 2, 8, 30, 200][i % 5]]);
            let plan = plan_spin(&items, i as f64 * 7.3, look, i as u64).unwrap();
            assert_eq!(slice_at(&slices(&items), plan.end), Some(plan.winner));
            assert_eq!(plan.duration.as_secs(), u64::from(look.seconds.level()));
            assert_eq!(plan.angle_at(Duration::ZERO), plan.start);
            assert_eq!(plan.angle_at(plan.duration), plan.end);
            assert_eq!(plan.angle_at(plan.duration * 2), plan.end);
            assert!(plan.speed_up + plan.slowing.length <= plan.duration.as_secs_f64() + 1e-9);

            let n = 2000;
            let step = plan.duration.as_secs_f64() / f64::from(n);
            let angles: Vec<f64> = (0..=n)
                .map(|i| plan.angle_at(plan.duration * i / n))
                .collect();
            let speeds: Vec<f64> = angles.windows(2).map(|a| (a[1] - a[0]) / step).collect();
            let top = plan.top;
            assert!(speeds.iter().all(|v| *v >= 0.0 && *v <= top * 1.000_001));
            // From rest, and to rest.
            assert!(speeds[0] < top * 0.001 && speeds[speeds.len() - 1] < top * 0.001);
            // The steepest parts of the two ramps.
            let a = plan.slowing.power();
            let slope = (a + 1.0) * ((a - 1.0) / a).powf(a - 1.0);
            let most = (1.5 / plan.speed_up).max(slope / plan.slowing.length) * top * step;
            for pair in speeds.windows(2) {
                assert!((pair[1] - pair[0]).abs() <= most * 1.001 + 1e-6, "{look:?}");
            }
            let peak = speeds.iter().position(|v| *v > top * 0.999).unwrap();
            assert!(speeds[..peak].is_sorted());
            let last = speeds.iter().rposition(|v| *v > top * 0.999).unwrap();
            // Rounding aside.
            assert!(speeds[last..].windows(2).all(|s| s[1] <= s[0] + 1e-9));
        }
    }

    const COUNTS: [usize; 11] = [1, 2, 3, 8, 12, 16, 20, 24, 30, 100, 400];

    /// Highest speed seen, in turns per second.
    fn seen_top(plan: &SpinPlan) -> f64 {
        let step = Duration::from_millis(2);
        let frames = plan.duration.as_millis() as u32 / 2;
        (0..frames)
            .map(|i| (plan.angle_at(step * (i + 1)) - plan.angle_at(step * i)) / 0.72)
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_higher_speed_is_always_clearly_faster() {
        for count in COUNTS {
            let items = weighted(&vec![1.0; count]);
            for seconds in [2, 3, 4, 5, 8, 20] {
                for (i, slowdown) in [1, 4, 8, 10].into_iter().enumerate() {
                    for seed in 0..4 {
                        let tops: Vec<f64> = (1..=10)
                            .map(|speed| {
                                let look = SpinLook {
                                    seconds: SpinSeconds::new(seconds).unwrap(),
                                    speed: SpinSpeed::new(speed).unwrap(),
                                    slowdown: Slowdown::new(slowdown).unwrap(),
                                };
                                let seed = seed * 4 + i as u64;
                                let start = seed as f64 * 31.0;
                                let plan = plan_spin(&items, start, look, seed).unwrap();
                                let top = seen_top(&plan);
                                let wanted = look.top_speed(count);
                                assert!((top / wanted - 1.0).abs() < 0.001, "{count} {look:?}");
                                top
                            })
                            .collect();
                        let step = if seconds < 4 { 0.039 } else { 0.06 };
                        assert!(
                            tops.windows(2).all(|t| t[1] - t[0] > step),
                            "{count} {seconds} {tops:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_slowdown_is_as_chosen() {
        let (mut near, mut all) = (0, 0);
        for (i, look) in looks().enumerate() {
            let (_, wanted) = look.ramps();
            for count in COUNTS {
                let items = weighted(&vec![1.0; count]);
                let plan = plan_spin(&items, 0.0, look, i as u64).unwrap();
                let share = plan.slowing.length / wanted;
                // The extremes are short spins at the lowest speeds.
                assert!((0.3..4.3).contains(&share), "{share} {count} {look:?}");
                assert!((LONGEST_TAIL..=EVEN).contains(&plan.slowing.average));
                if look.seconds == SpinSeconds::default() && look.speed.level() >= 7 && count <= 8 {
                    assert!((0.85..1.4).contains(&share), "{share} {count} {look:?}");
                }
                near += usize::from((0.9..1.1).contains(&share));
                all += 1;
                let turns = (plan.end - plan.start) / 360.0;
                assert!(turns >= 0.35, "{turns} {count} {look:?}");
            }
        }
        assert!(near * 100 > all * 85, "{near} {all}");
    }

    #[test]
    fn a_higher_slowdown_is_never_shorter() {
        for count in COUNTS {
            let items = weighted(&vec![1.0; count]);
            for (seconds, speed) in [(2, 1), (2, 10), (3, 5), (5, 1), (5, 7), (20, 10)] {
                for seed in 0..10 {
                    let lengths: Vec<f64> = (1..=10)
                        .map(|slowdown| SpinLook {
                            seconds: SpinSeconds::new(seconds).unwrap(),
                            speed: SpinSpeed::new(speed).unwrap(),
                            slowdown: Slowdown::new(slowdown).unwrap(),
                        })
                        .map(|look| plan_spin(&items, 0.0, look, seed).unwrap().slowing.length)
                        .collect();
                    assert!(
                        lengths.is_sorted_by(|a, b| *b > a - 1e-9),
                        "{count} {seconds} {speed} {lengths:?}"
                    );
                    // Little is left to choose in short, slow spins.
                    if seconds >= 5 {
                        assert!(lengths[9] > lengths[0] * 1.4, "{count} {speed} {lengths:?}");
                    }
                    if seconds >= 5 && speed >= 7 {
                        assert!(lengths[9] > lengths[0] * 2.0, "{count} {speed} {lengths:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_direction_stays_clear_at_60_frames() {
        for (i, look) in looks().enumerate() {
            for count in [1, 2, 6, 8, 12, 20, 24] {
                let items = weighted(&vec![1.0; count]);
                let plan = plan_spin(&items, 0.0, look, i as u64).unwrap();
                let slice = 360.0 / count as f64;
                assert!(plan.top / 60.0 <= slice * 0.501, "{count} {look:?}");
            }
        }
    }

    #[test]
    fn every_slowdown_differs() {
        let slow: Vec<f64> = (1..=10)
            .map(|n| SpinLook {
                slowdown: Slowdown::new(n).unwrap(),
                ..SpinLook::default()
            })
            .map(|look| look.ramps().1)
            .collect();
        assert!(slow.windows(2).all(|s| s[1] > s[0] + 0.3), "{slow:?}");
    }

    #[test]
    fn the_default_is_close_to_five_to_seven_turns() {
        for seed in 0..200 {
            let items = weighted(&[1.0; 8]);
            let plan = plan_spin(&items, 0.0, SpinLook::default(), seed).unwrap();
            assert!(
                (6.0..=8.0).contains(&(plan.end / 360.0)),
                "{}",
                plan.end / 360.0
            );
        }
    }

    #[test]
    fn wins_are_fair_whatever_the_settings() {
        let items = weighted(&[1.0, 2.0, 3.0, 4.0]);
        for look in looks().step_by(97) {
            for seed in 0..300 {
                let plan = plan_spin(&items, 0.0, look, seed).unwrap();
                let usual = plan_spin(&items, 0.0, SpinLook::default(), seed).unwrap();
                assert_eq!(plan.winner, usual.winner);
            }
        }
    }
}
