use std::time::Duration;

use fastrand::Rng;

use crate::geometry::{normalize, slices};
use crate::item::Item;

/// Length of one spin.
pub const SPIN_DURATION: Duration = Duration::from_millis(5000);
const MIN_TURNS: u32 = 5;
const MAX_TURNS: u32 = 7;
/// Share of the slice kept clear on each side of the landing range.
const EDGE_MARGIN: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SpinPlan {
    /// Index into the item list.
    pub winner: usize,
    pub start: f64,
    pub end: f64,
    pub duration: Duration,
}

impl SpinPlan {
    /// Wheel rotation after `elapsed`, decelerating to `end`.
    pub fn angle_at(&self, elapsed: Duration) -> f64 {
        if elapsed >= self.duration {
            return self.end;
        }
        let t = elapsed.as_secs_f64() / self.duration.as_secs_f64();
        self.start + (self.end - self.start) * ease_out_cubic(t)
    }
}

fn ease_out_cubic(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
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
/// `None` when no item can win.
pub(crate) fn plan_spin(items: &[Item], rotation: f64, seed: u64) -> Option<SpinPlan> {
    let mut rng = Rng::with_seed(seed);
    let winner = pick_weighted(items, &mut rng)?;
    let slice = slices(items).into_iter().find(|s| s.item == winner)?;
    let within = EDGE_MARGIN + (1.0 - 2.0 * EDGE_MARGIN) * rng.f64();
    let target = slice.start + slice.sweep * within;
    let start = normalize(rotation);
    let turns = f64::from(rng.u32(MIN_TURNS..=MAX_TURNS));
    Some(SpinPlan {
        winner,
        start,
        end: start + 360.0 * turns + normalize(-target - start),
        duration: SPIN_DURATION,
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
                    let plan = plan_spin(&items, rotation, seed).unwrap();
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
                let at = landing(&items, &plan_spin(&items, 0.0, seed).unwrap());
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
            wins[plan_spin(&items, 0.0, seed.into()).unwrap().winner] += 1;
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
            let plan = plan_spin(&items, 0.0, seed).unwrap();
            assert!(matches!(plan.winner, 0 | 6), "{}", plan.winner);
        }
    }

    #[test]
    fn nothing_to_win() {
        assert_eq!(plan_spin(&[], 0.0, 1), None);
        assert_eq!(plan_spin(&weighted(&[0.0, -1.0, f64::NAN]), 0.0, 1), None);
        let mut off = weighted(&[1.0]);
        off[0].enabled = false;
        assert_eq!(plan_spin(&off, 0.0, 1), None);
    }

    #[test]
    fn wheel_only_turns_forward_and_slows_down() {
        let plan = plan_spin(&weighted(&[1.0; 6]), -200.0, 2).unwrap();
        assert_eq!(plan.start, 160.0);
        assert!(plan.end - plan.start >= 360.0 * f64::from(MIN_TURNS));
        assert_eq!(plan.angle_at(Duration::ZERO), plan.start);
        assert_eq!(plan.angle_at(plan.duration), plan.end);
        assert_eq!(plan.angle_at(plan.duration * 2), plan.end);
        let angles: Vec<f64> = (0..=100)
            .map(|i| plan.angle_at(plan.duration * i / 100))
            .collect();
        let steps: Vec<f64> = angles.windows(2).map(|a| a[1] - a[0]).collect();
        assert!(steps.iter().all(|s| *s > 0.0));
        assert!(steps.windows(2).all(|s| s[1] < s[0]));
    }
}
