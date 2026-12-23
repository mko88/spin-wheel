use std::time::Duration;

use crate::color::{Color, next_color};
use crate::geometry::{Slice, normalize, slices};
use crate::item::{Item, is_valid_name};
use crate::spin::{SpinPlan, plan_spin};

/// Why an item was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    BlankName,
    Spinning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpinState {
    /// No result to show.
    Idle,
    Spinning,
    /// Stopped on [`SpinWheel::winner`].
    Finished,
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Idle,
    Spinning { plan: SpinPlan, started: Duration },
    Finished { winner: usize },
}

/// The wheel: its items, rotation and current spin.
///
/// Items cannot change during a spin. Changing them afterwards clears the
/// result, and recolours as few items as needed to keep touching slices
/// distinguishable.
#[derive(Clone, Debug)]
pub struct SpinWheel {
    items: Vec<Item>,
    rotation: f64,
    phase: Phase,
}

impl Default for SpinWheel {
    fn default() -> Self {
        Self::with_items(Vec::new())
    }
}

impl SpinWheel {
    pub fn with_items(items: Vec<Item>) -> Self {
        Self {
            items,
            rotation: 0.0,
            phase: Phase::Idle,
        }
    }

    /// Items with palette colours and weight 1. Blank names are skipped.
    pub fn with_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut wheel = Self::default();
        for name in names {
            let _ = wheel.add_item(name);
        }
        wheel
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Slices of the unrotated wheel. Items that cannot win have none.
    pub fn slices(&self) -> Vec<Slice> {
        slices(&self.items)
    }

    /// Appends an item. Whitespace runs in `name` collapse to one space.
    pub fn add_item(&mut self, name: &str) -> Result<(), AddError> {
        if !self.can_edit() {
            return Err(AddError::Spinning);
        }
        if !is_valid_name(name) {
            return Err(AddError::BlankName);
        }
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let ring = self.ring();
        let neighbours: Vec<Color> = [ring.first(), ring.last()]
            .into_iter()
            .flatten()
            .map(|i| self.items[*i].color)
            .collect();
        let color = next_color(&self.colors(), &neighbours);
        self.items.push(Item::new(name, color));
        self.separate_colors();
        self.phase = Phase::Idle;
        Ok(())
    }

    /// `None` during a spin or when `index` is out of range.
    pub fn remove_item(&mut self, index: usize) -> Option<Item> {
        if !self.can_edit() || index >= self.items.len() {
            return None;
        }
        self.phase = Phase::Idle;
        let removed = self.items.remove(index);
        self.separate_colors();
        Some(removed)
    }

    fn colors(&self) -> Vec<Color> {
        self.items.iter().map(|i| i.color).collect()
    }

    /// Indices of the items that have a slice, in wheel order.
    fn ring(&self) -> Vec<usize> {
        self.slices().iter().map(|s| s.item).collect()
    }

    /// Recolours every second item of each run of equal neighbours.
    fn separate_colors(&mut self) {
        let ring = self.ring();
        let n = ring.len();
        if n < 2 {
            return;
        }
        let color = |items: &[Item], at: usize| items[ring[at % n]].color;
        // Start at a run boundary, so no run wraps past the end of the walk.
        let first = (0..n)
            .find(|i| color(&self.items, *i) != color(&self.items, i + n - 1))
            .unwrap_or(0);
        for at in first + 1..=first + n {
            let previous = color(&self.items, at - 1);
            if color(&self.items, at) == previous {
                let avoid = [previous, color(&self.items, at + 1)];
                self.items[ring[at % n]].color = next_color(&self.colors(), &avoid);
            }
        }
    }

    pub fn can_edit(&self) -> bool {
        self.state() != SpinState::Spinning
    }

    pub fn can_spin(&self) -> bool {
        self.state() != SpinState::Spinning && self.items.iter().any(|i| i.effective_weight() > 0.0)
    }

    /// Starts a spin and returns its length, or `None` when
    /// [`can_spin`](Self::can_spin) is false. `seed` decides the outcome.
    pub fn start_spin(&mut self, now: Duration, seed: u64) -> Option<Duration> {
        if !self.can_spin() {
            return None;
        }
        let plan = plan_spin(&self.items, self.rotation, seed)?;
        self.phase = Phase::Spinning { plan, started: now };
        Some(plan.duration)
    }

    /// Ends the spin once its length has passed. Returns true when it ends.
    pub fn update(&mut self, now: Duration) -> bool {
        match self.phase {
            Phase::Spinning { plan, started } if now.saturating_sub(started) >= plan.duration => {
                self.rotation = normalize(plan.end);
                self.phase = Phase::Finished {
                    winner: plan.winner,
                };
                true
            }
            _ => false,
        }
    }

    /// Wheel rotation at `now`, in `0.0..360.0`.
    pub fn angle(&self, now: Duration) -> f64 {
        match self.phase {
            Phase::Spinning { plan, started } => {
                normalize(plan.angle_at(now.saturating_sub(started)))
            }
            _ => self.rotation,
        }
    }

    pub fn state(&self) -> SpinState {
        match self.phase {
            Phase::Idle => SpinState::Idle,
            Phase::Spinning { .. } => SpinState::Spinning,
            Phase::Finished { .. } => SpinState::Finished,
        }
    }

    /// Index of the winning item, once finished.
    pub fn winner_index(&self) -> Option<usize> {
        match self.phase {
            Phase::Finished { winner } => Some(winner),
            _ => None,
        }
    }

    /// The winning item, once finished.
    pub fn winner(&self) -> Option<&Item> {
        self.items.get(self.winner_index()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::slice_at;

    const T0: Duration = Duration::from_secs(1000);

    #[test]
    fn full_spin() {
        let mut w = SpinWheel::with_names(["a", "b", "c"]);
        assert_eq!(w.state(), SpinState::Idle);
        for seed in 0..50 {
            let before = w.angle(T0);
            let length = w.start_spin(T0, seed).unwrap();
            assert_eq!(w.state(), SpinState::Spinning);
            assert_eq!(w.winner_index(), None);
            assert_eq!(w.angle(T0), before);
            assert!(!w.update(T0 + length / 2));
            let last = w.angle(T0 + length);
            assert!(w.update(T0 + length));
            assert!(!w.update(T0 + length));
            assert_eq!(w.state(), SpinState::Finished);
            assert_eq!(w.angle(T0 + length * 9), last);
            assert_eq!(slice_at(&w.slices(), last), w.winner_index());
            assert_eq!(w.winner(), w.items().get(w.winner_index().unwrap()));
        }
    }

    #[test]
    fn spinning_blocks_spins_and_edits() {
        let mut w = SpinWheel::with_names(["a", "b"]);
        w.start_spin(T0, 1).unwrap();
        let half = T0 + Duration::from_secs(2);
        let angle = w.angle(half);
        assert!(!w.can_spin() && !w.can_edit());
        assert_eq!(w.start_spin(half, 2), None);
        assert_eq!(w.add_item("c"), Err(AddError::Spinning));
        assert_eq!(w.remove_item(0), None);
        assert_eq!(w.items().len(), 2);
        assert_eq!(w.angle(half), angle);
    }

    #[test]
    fn editing_clears_the_result_and_keeps_the_angle() {
        for add in [true, false] {
            let mut w = SpinWheel::with_names(["a", "b"]);
            let length = w.start_spin(T0, 1).unwrap();
            w.update(T0 + length);
            let angle = w.angle(T0);
            assert_eq!(w.add_item(" "), Err(AddError::BlankName));
            assert_eq!(w.state(), SpinState::Finished);
            if add {
                w.add_item("c").unwrap();
            } else {
                w.remove_item(0).unwrap();
            }
            assert_eq!(w.state(), SpinState::Idle);
            assert_eq!(w.winner(), None);
            assert_eq!(w.angle(T0), angle);
        }
    }

    #[test]
    fn add_and_remove() {
        let long = "x".repeat(10_000);
        let mut w = SpinWheel::with_names(["one", " ", "two", &long]);
        w.add_item("  ice \n cream ").unwrap();
        w.add_item("two").unwrap();
        let names: Vec<&str> = w.items().iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["one", "two", &long, "ice cream", "two"]);
        assert_eq!(w.remove_item(0).unwrap().name, "one");
        assert_eq!(w.remove_item(4), None);
        assert_eq!(w.items().len(), 4);
    }

    fn assert_neighbours_differ(w: &SpinWheel) {
        let slices = w.slices();
        for (i, s) in slices.iter().enumerate() {
            let next = &slices[(i + 1) % slices.len()];
            if s.item != next.item {
                assert_ne!(w.items()[s.item].color, w.items()[next.item].color);
            }
        }
    }

    #[test]
    fn edits_keep_neighbour_colours_apart() {
        let mut random = fastrand::Rng::with_seed(4);
        let mut recoloured = 0;
        for start in [0, 2, 3, 13, 14, 40] {
            let mut w = SpinWheel::with_names(vec!["x"; start]);
            assert_neighbours_differ(&w);
            for _ in 0..2000 {
                let mut expected = w.items().to_vec();
                if expected.is_empty() || (expected.len() < 45 && random.bool()) {
                    w.add_item("x").unwrap();
                    assert_eq!(w.items()[..expected.len()], expected);
                } else {
                    let n = expected.len();
                    let at = random.usize(..n);
                    let clash =
                        n > 2 && expected[(at + 1) % n].color == expected[(at + n - 1) % n].color;
                    w.remove_item(at).unwrap();
                    expected.remove(at);
                    let changed = w
                        .items()
                        .iter()
                        .zip(&expected)
                        .filter(|(a, b)| a != b)
                        .count();
                    assert_eq!(changed, usize::from(clash && n > 3));
                    recoloured += changed;
                }
                assert_neighbours_differ(&w);
            }
        }
        assert!(recoloured > 0);
    }

    #[test]
    fn edits_separate_runs_of_equal_colours() {
        for n in 2..9 {
            let mut items = crate::item::weighted(&vec![1.0; n + 1]);
            items[1].weight = 0.0;
            let mut w = SpinWheel::with_items(items.clone());
            w.remove_item(n).unwrap();
            assert_neighbours_differ(&w);
            let changed = w
                .items()
                .iter()
                .filter(|i| i.color != items[0].color)
                .count();
            let slices = n - 1;
            assert_eq!(changed, if slices < 2 { 0 } else { slices.div_ceil(2) });
        }
    }

    #[test]
    fn spin_lasts_seconds() {
        let mut w = SpinWheel::with_names(["a", "b"]);
        let length = w.start_spin(T0, 1).unwrap();
        assert!((3..=10).contains(&length.as_secs()), "{length:?}");
        assert!(!w.update(T0 + Duration::from_secs(2)));
        assert_eq!(w.state(), SpinState::Spinning);
    }

    #[test]
    fn name_validity_matches_add() {
        for name in ["", " ", "\t \n", "\u{3000}", "a", " a b "] {
            let added = SpinWheel::default().add_item(name).is_ok();
            assert_eq!(is_valid_name(name), added, "{name:?}");
        }
    }

    #[test]
    fn empty_and_single_item() {
        let mut w = SpinWheel::default();
        assert!(!w.can_spin());
        assert_eq!(w.start_spin(T0, 1), None);
        w.add_item("only").unwrap();
        assert!(w.can_spin());
        let length = w.start_spin(T0, 1).unwrap();
        w.update(T0 + length);
        assert_eq!(w.winner().unwrap().name, "only");
        w.remove_item(0).unwrap();
        assert!(!w.can_spin());
    }

    #[test]
    fn items_without_weight_cannot_spin() {
        let mut w = SpinWheel::with_items(crate::item::weighted(&[0.0, f64::NAN]));
        assert!(!w.can_spin());
        assert_eq!(w.start_spin(T0, 1), None);
        assert_eq!(w.state(), SpinState::Idle);
    }

    #[test]
    fn same_seed_same_spin() {
        let spin = || {
            let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
            let length = w.start_spin(T0, 77).unwrap();
            w.update(T0 + length);
            (w.winner_index(), w.angle(T0))
        };
        assert_eq!(spin(), spin());
    }
}
