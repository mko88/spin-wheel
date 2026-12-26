use super::{SpinWheel, Step, Undone};

/// Where an item moves in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

impl SpinWheel {
    /// False at that end of the list, during a spin or when the item is not on
    /// the wheel.
    pub fn can_move(&self, id: u64, direction: Direction) -> bool {
        self.neighbour(id, direction).is_some()
    }

    fn neighbour(&self, id: u64, direction: Direction) -> Option<u64> {
        let index = self.editable(id)?;
        self.item_id(match direction {
            Direction::Up => index.checked_sub(1)?,
            Direction::Down => index + 1,
        })
    }

    /// Changes places with the item above or below. Removed items keep their
    /// places, and the result stays. Moves of one item in a row are one step to
    /// undo. False when [`can_move`](Self::can_move) is.
    pub fn move_item(&mut self, id: u64, direction: Direction) -> bool {
        let Some(other) = self.neighbour(id, direction) else {
            return false;
        };
        self.undone.clear();
        self.exchange(id, [other]);
        match self.history.last_mut() {
            Some(Step::Move { id: last, past }) if *last == id => {
                // There and back is no change.
                if past.last() == Some(&other) {
                    past.pop();
                } else {
                    past.push(other);
                }
                if past.is_empty() {
                    self.history.pop();
                }
            }
            _ => self.history.push(Step::Move {
                id,
                past: vec![other],
            }),
        }
        true
    }

    pub(super) fn undo_move(&mut self, id: u64, past: Vec<u64>) {
        self.exchange(id, past.iter().rev().copied());
        self.undone.push(Undone::Move { id, past });
    }

    pub(super) fn redo_move(&mut self, id: u64, past: Vec<u64>) {
        self.exchange(id, past.iter().copied());
        self.history.push(Step::Move { id, past });
    }

    /// Changes places with each of `others` in turn, all on the wheel.
    fn exchange(&mut self, id: u64, others: impl IntoIterator<Item = u64>) {
        let under = self.under_pointer();
        for other in others {
            if let (Some(a), Some(b)) = (self.place(id), self.place(other)) {
                self.order.swap(a, b);
            }
            if let (Some(a), Some(b)) = (self.item_index(id), self.item_index(other)) {
                self.ids.swap(a, b);
                self.items.swap(a, b);
            }
        }
        self.separate_colors();
        self.settle(under);
    }

    /// Place in the list with the removed items.
    pub(crate) fn place(&self, id: u64) -> Option<usize> {
        self.order.iter().position(|i| *i == id)
    }

    /// How many of `ids`, which are in list order, come before `id`.
    pub(super) fn count_before(&self, ids: impl Iterator<Item = u64>, id: u64) -> usize {
        let mut ids = ids.peekable();
        let before = self.order.iter().take_while(|i| **i != id);
        before.filter(|i| ids.next_if_eq(*i).is_some()).count()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::time::Duration;

    use super::Direction::{Down, Up};
    use super::*;
    use crate::{
        AfterWin, Change, Color, EFFECT_DURATION, Font, Item, SavedWheels, SpinState, TextSize,
        WinnerStatus,
    };

    const T0: Duration = Duration::ZERO;

    fn names(w: &SpinWheel) -> String {
        let names: Vec<&str> = w.items().iter().map(|i| i.name.as_str()).collect();
        names.join(" ")
    }

    fn id(w: &SpinWheel, name: &str) -> u64 {
        let index = w.items().iter().position(|i| i.name == name);
        w.item_id(index.unwrap()).unwrap()
    }

    fn go(w: &mut SpinWheel, name: &str, direction: Direction) {
        assert!(w.move_item(id(w, name), direction), "{name}");
        assert_sound(w);
    }

    fn remove(w: &mut SpinWheel, name: &str) {
        let index = w.item_index(id(w, name)).unwrap();
        assert!(w.remove_item(index).is_some());
        assert_sound(w);
    }

    fn reload(w: &SpinWheel) -> SpinWheel {
        let text = w.to_json();
        let loaded = SpinWheel::from_json(&text).unwrap();
        assert!(!loaded.repaired);
        assert_eq!(loaded.wheel.to_json(), text);
        assert_sound(&loaded.wheel);
        loaded.wheel
    }

    /// Removes the item as the winner.
    fn win(w: &mut SpinWheel, name: &str, now: Duration) -> Duration {
        w.set_after_win(AfterWin::Ask, now);
        for seed in 0.. {
            let mut next = w.clone();
            let end = now + next.start_spin(now, seed).unwrap();
            assert!(next.update(end));
            if next.winner().unwrap().name == name {
                assert!(next.remove_winner());
                *w = next;
                assert_sound(w);
                return end;
            }
        }
        unreachable!()
    }

    /// Every item is on the wheel or removed, at one place of the list.
    fn assert_sound(w: &SpinWheel) {
        let mut known: Vec<u64> = w.ids.clone();
        known.extend(w.removals().map(|r| r.id));
        let unique: HashSet<u64> = known.iter().copied().collect();
        assert_eq!(unique.len(), known.len());
        assert_eq!(w.order.len(), known.len());
        assert!(w.order.iter().all(|id| unique.contains(id)));
        assert_eq!(w.ids.len(), w.items.len());
        let on_wheel = w.order.iter().filter(|id| w.ids.contains(id));
        assert!(on_wheel.eq(&w.ids));
        if w.state() != SpinState::Spinning && !w.slices().is_empty() {
            let off = |s: &crate::Slice| {
                let off = (w.angle(T0) + s.mid() + 180.0).rem_euclid(360.0) - 180.0;
                off.abs()
            };
            assert!(w.slices().iter().any(|s| off(s) < 1e-9));
        }
    }

    #[test]
    fn items_move_one_step_and_stop_at_the_ends() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        assert!(w.can_move(id(&w, "a"), Down) && !w.can_move(id(&w, "a"), Up));
        assert!(!w.can_move(id(&w, "d"), Down) && w.can_move(id(&w, "d"), Up));
        assert!(!w.move_item(id(&w, "a"), Up) && !w.move_item(id(&w, "d"), Down));
        assert!(!w.move_item(99, Up) && !w.can_undo());
        go(&mut w, "a", Down);
        assert_eq!(names(&w), "b a c d");
        go(&mut w, "d", Up);
        go(&mut w, "d", Up);
        go(&mut w, "d", Up);
        assert_eq!(names(&w), "d b a c");
        assert!(!w.can_move(id(&w, "d"), Up));

        let mut one = SpinWheel::with_names(["a"]);
        assert!(!one.move_item(0, Up) && !one.move_item(0, Down));
        // Not during a spin.
        w.start_spin(T0, 1).unwrap();
        assert!(!w.can_move(id(&w, "b"), Up) && !w.move_item(id(&w, "b"), Up));
        assert_eq!(names(&w), "d b a c");
    }

    #[test]
    fn an_item_moves_with_everything_it_has() {
        let mut items = crate::item::weighted(&[1.0, 3.0, 0.5, 0.0]);
        for (i, item) in items.iter_mut().enumerate() {
            item.name = format!("n{i}");
            item.color = Color::rgb(i as u32);
            item.color_chosen = i % 2 == 0;
            item.enabled = i != 2;
            item.text_size = TextSize::new(100 + 10 * i as u8).unwrap();
        }
        items[1].font = Some(Font {
            family: "Arial".into(),
            weight: 700,
            italic: true,
        });
        let mut w = SpinWheel::with_items(items.clone());
        go(&mut w, "n1", Down);
        go(&mut w, "n3", Up);
        go(&mut w, "n0", Down);
        let expected: Vec<Item> = [2, 0, 3, 1].map(|i| items[i].clone()).into();
        assert_eq!(w.items(), expected);
        assert_eq!(reload(&w).items(), expected);
    }

    #[test]
    fn touching_colours_still_differ_after_a_move() {
        // More items than colours.
        let mut w = SpinWheel::with_names((0..30).map(|_| "x"));
        for step in 0..200 {
            let id = w.item_id(step * 7 % 30).unwrap();
            let _ = w.move_item(id, if step % 3 == 0 { Up } else { Down });
            let items = w.items();
            for i in 0..30 {
                assert_ne!(items[i].color, items[(i + 1) % 30].color, "{step} {i}");
            }
        }
    }

    #[test]
    fn moves_share_the_history_with_removals_and_names() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        let mut history = vec![names(&w)];
        let steps: [&dyn Fn(&mut SpinWheel); 6] = [
            &|w| go(w, "d", Up),
            &|w| remove(w, "b"),
            // Past the removed one.
            &|w| {
                go(w, "d", Up);
                go(w, "d", Down);
                go(w, "d", Up);
            },
            &|w| assert!(w.rename_item(id(w, "d"), "e")),
            &|w| {
                go(w, "a", Down);
            },
            &|w| remove(w, "a"),
        ];
        for step in steps {
            step(&mut w);
            history.push(names(&w));
        }
        for _ in 0..2 {
            for before in history.iter().rev().skip(1) {
                assert!(w.undo().is_some());
                assert_sound(&w);
                assert_eq!(&names(&w), before);
            }
            assert!(!w.can_undo());
            for after in history.iter().skip(1) {
                assert!(w.redo().is_some());
                assert_sound(&w);
                assert_eq!(&names(&w), after);
            }
            assert!(!w.can_redo());
        }
        w.undo().unwrap();
        assert!(w.can_redo());
        go(&mut w, "c", Down);
        assert!(!w.can_redo());
    }

    #[test]
    fn moves_of_one_item_in_a_row_are_one_step() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        for _ in 0..3 {
            go(&mut w, "a", Down);
        }
        assert_eq!(names(&w), "b c d a");
        assert_eq!(w.undo_change(), Some(Change::Move(&w.items()[3])));
        assert_eq!(w.undo().unwrap().name, "a");
        assert_eq!(names(&w), "a b c d");
        assert!(!w.can_undo());
        assert_eq!(w.redo_change(), Some(Change::Move(&w.items()[0])));
        assert_eq!(w.redo().unwrap().name, "a");
        assert_eq!(names(&w), "b c d a");
        go(&mut w, "b", Down);
        w.undo().unwrap();
        w.undo().unwrap();
        assert_eq!(names(&w), "a b c d");

        // There and back leaves nothing to undo.
        go(&mut w, "b", Down);
        go(&mut w, "b", Down);
        go(&mut w, "b", Up);
        go(&mut w, "b", Up);
        assert!(!w.can_undo());
    }

    #[test]
    fn removed_items_keep_their_places() {
        let start = || {
            let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e"]);
            remove(&mut w, "b");
            let now = win(&mut w, "c", T0);
            assert_eq!(names(&w), "a d e");
            (w, now)
        };
        // Across both removed ones.
        let (mut w, _) = start();
        go(&mut w, "d", Up);
        assert_eq!(names(&w), "d a e");
        for mut w in [w.clone(), reload(&w)] {
            assert!(w.reset());
            assert_sound(&w);
            assert_eq!(names(&w), "d c a e");
        }
        // Here the move is taken back first.
        let mut undone = w.clone();
        for expected in ["a d e", "a c d e", "a b c d e"] {
            assert!(undone.undo().is_some());
            assert_eq!(names(&undone), expected);
        }
        // After a restart there is no move to undo, but the order stays.
        let mut undone = reload(&w);
        for expected in ["d c a e", "d b c a e"] {
            assert!(undone.undo().is_some());
            assert_sound(&undone);
            assert_eq!(names(&undone), expected);
        }
        assert!(!undone.can_undo());

        // A move undone after the others are back.
        let (mut w, _) = start();
        go(&mut w, "a", Down);
        go(&mut w, "a", Down);
        assert_eq!(names(&w), "d e a");
        assert!(w.reset());
        assert_eq!(names(&w), "d c e a");
        assert_eq!(w.undo().unwrap().name, "a");
        assert_sound(&w);
        assert_eq!(names(&w), "a c d e");
        w.redo().unwrap();
        assert_eq!(names(&w), "d c e a");
        // A new item is last.
        w.add_item("f").unwrap();
        while w.undo().is_some() {}
        assert_eq!(names(&w), "a b c d e f");
    }

    #[test]
    fn many_removals_survive_moves_and_restarts() {
        let all: Vec<String> = (0..31).map(|i| format!("n{i}")).collect();
        let mut w = SpinWheel::with_names(all.iter().map(String::as_str));
        let mut now = T0;
        // 6 items stay.
        for i in (0..31).filter(|i| i % 6 != 3 && *i != 0) {
            if i % 4 == 0 {
                remove(&mut w, &all[i]);
            } else {
                now = win(&mut w, &all[i], now);
            }
        }
        assert_eq!(w.items().len(), 6);
        let removed = w.removals().count();
        assert_eq!(removed, 25);
        go(&mut w, "n0", Down);
        go(&mut w, "n27", Up);
        go(&mut w, "n27", Up);
        go(&mut w, "n9", Up);
        let shown = names(&w);
        let mut w = reload(&reload(&w));
        assert_eq!((names(&w), w.removals().count()), (shown, removed));
        go(&mut w, "n3", Down);

        let mut reset = w.clone();
        assert!(reset.reset());
        for w in [&mut w, &mut reset] {
            while w.undo().is_some() {
                assert_sound(w);
            }
            let back = names(w);
            let mut back: Vec<&str> = back.split(' ').collect();
            // Nobody but the moved items has another place.
            for (i, name) in back.iter().enumerate() {
                if !["n0", "n3", "n9", "n15", "n21", "n27"].contains(name) {
                    assert_eq!(*name, all[i]);
                }
            }
            back.sort_unstable();
            let mut all: Vec<&str> = all.iter().map(String::as_str).collect();
            all.sort_unstable();
            assert_eq!(back, all);
        }
    }

    #[test]
    fn a_move_leaves_the_result_and_the_pointer() {
        for mode in [AfterWin::Ask, AfterWin::Keep, AfterWin::Remove] {
            let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
            w.set_after_win(mode, T0);
            let end = w.start_spin(T0, 1).unwrap();
            assert!(w.update(end));
            let (winner, status) = (w.winner().unwrap().clone(), w.winner_status());
            for i in 0..4 {
                let id = w.item_id(i).unwrap();
                let _ = w.move_item(id, Down);
                assert_sound(&w);
                assert_eq!(w.winner(), Some(&winner));
                assert_eq!(w.winner_status(), status);
                assert!(w.big_result(end).is_some());
                let under = w.under_pointer().and_then(|id| w.item_index(id));
                assert_eq!(w.items()[under.unwrap()], winner);
            }
            if mode == AfterWin::Remove {
                // The pending removal is cancelled first, then the moves go.
                assert_eq!(w.undo().unwrap(), winner);
                assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
                while w.undo().is_some() {}
                assert_eq!(names(&w), "a b c d");
            }
        }
    }

    #[test]
    fn a_moved_item_is_a_change_of_the_saved_wheel() {
        let mut wheels = SavedWheels::default();
        let mut w = SpinWheel::with_names(["a", "b", "c"]);
        assert!(w.save_as(&mut wheels, "x"));
        wheels.mark_stored(wheels.change());
        go(&mut w, "b", Up);
        assert!(!wheels.is_up_to_date(&w) && !wheels.can_discard(&w));
        assert!(wheels.is_changed(&w) && wheels.can_restore(&w));
        go(&mut w, "b", Down);
        assert!(wheels.is_up_to_date(&w));
        // Also with one won in between.
        win(&mut w, "b", T0);
        go(&mut w, "c", Up);
        assert!(!wheels.is_up_to_date(&w));
        go(&mut w, "c", Down);
        assert!(wheels.is_up_to_date(&w));
        go(&mut w, "c", Up);
        assert!(w.save_as(&mut wheels, "x"));
        assert!(w.load(wheels.find("x").unwrap()));
        assert_sound(&w);
        assert_eq!(names(&w), "c b a");
    }

    #[test]
    fn the_same_order_has_the_same_odds() {
        let items = || {
            let mut items = crate::item::weighted(&[1.0, 3.0, 0.5, 2.0]);
            for (item, name) in items.iter_mut().zip(["a", "b", "c", "d"]) {
                item.name = name.into();
            }
            items
        };
        let mut moved = SpinWheel::with_items(items());
        go(&mut moved, "a", Down);
        go(&mut moved, "d", Up);
        let mut plain = items();
        plain.swap(0, 1);
        plain.swap(2, 3);
        let plain = SpinWheel::with_items(plain);
        assert_eq!(names(&moved), names(&plain));
        let winner = |w: &SpinWheel, seed| {
            let mut w = w.clone();
            let end = w.start_spin(T0, seed).unwrap();
            assert!(w.update(end));
            w.winner().unwrap().name.clone()
        };
        let mut wins = [0; 4];
        for seed in 0..4000 {
            let name = winner(&moved, seed);
            assert_eq!(name, winner(&plain, seed));
            wins[["a", "b", "c", "d"]
                .iter()
                .position(|n| **n == name)
                .unwrap()] += 1;
        }
        // As their weights.
        for (count, weight) in wins.into_iter().zip([1.0, 3.0, 0.5, 2.0]) {
            let share = f64::from(count) / 4000.0;
            assert!((share - weight / 6.5).abs() < 0.03, "{wins:?}");
        }
    }

    /// Independent record: names by place, and what undo takes back.
    #[derive(Clone, Default)]
    struct Record {
        list: Vec<(String, bool)>,
        steps: Vec<Did>,
        undone: Vec<Did>,
    }

    #[derive(Clone)]
    enum Did {
        Removed(u32, bool),
        /// Places as they were changed.
        Moved(u32, Vec<(usize, usize)>),
        Named(u32, String),
    }

    /// The part of a name that never changes.
    fn key(name: &str) -> u32 {
        name.split('.').next().unwrap().parse().unwrap()
    }

    impl Record {
        fn at(&self, item: u32) -> usize {
            self.list.iter().position(|(n, _)| key(n) == item).unwrap()
        }

        fn shown(&self) -> String {
            let shown = self.list.iter().filter(|(_, on)| *on);
            shown.map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(" ")
        }

        fn apply(&mut self, did: Did, back: bool) -> Did {
            match did {
                Did::Removed(item, _) => {
                    let at = self.at(item);
                    self.list[at].1 = back;
                    did
                }
                Did::Moved(item, mut swaps) => {
                    swaps.reverse();
                    for (a, b) in &swaps {
                        self.list.swap(*a, *b);
                    }
                    Did::Moved(item, swaps)
                }
                Did::Named(item, name) => {
                    let at = self.at(item);
                    Did::Named(item, std::mem::replace(&mut self.list[at].0, name))
                }
            }
        }
    }

    #[test]
    fn random_sequences_with_moves_lose_nothing() {
        for seed in 0..150 {
            let mut random = fastrand::Rng::with_seed(seed);
            let start: Vec<String> = (0..5).map(|i| i.to_string()).collect();
            let mut w = SpinWheel::with_names(start.iter().map(String::as_str));
            w.set_after_win(AfterWin::Ask, T0);
            let mut record = Record {
                list: start.into_iter().map(|n| (n, true)).collect(),
                ..Record::default()
            };
            let mut next = 5;
            let mut now = T0;
            for step in 0..150 {
                let count = w.items().len();
                let picked = (count > 0).then(|| random.usize(..count));
                match (random.u8(..13), picked) {
                    (0, _) => {
                        w.add_item(&next.to_string()).unwrap();
                        record.list.push((next.to_string(), true));
                        record.undone.clear();
                        next += 1;
                    }
                    (1, Some(index)) => {
                        let item = key(&w.remove_item(index).unwrap().name);
                        let did = record.apply(Did::Removed(item, false), false);
                        record.steps.push(did);
                        record.undone.clear();
                    }
                    (2 | 3, Some(_)) => {
                        now += w.start_spin(now, random.u64(..)).unwrap();
                        assert!(w.update(now));
                        let item = key(&w.winner().unwrap().name);
                        assert!(w.remove_winner());
                        now += EFFECT_DURATION;
                        let did = record.apply(Did::Removed(item, true), false);
                        record.steps.push(did);
                        record.undone.clear();
                    }
                    (4, Some(index)) => {
                        let item = key(&w.items()[index].name);
                        let name = format!("{item}.{step}");
                        assert!(w.rename_item(w.item_id(index).unwrap(), &name));
                        let did = record.apply(Did::Named(item, name), false);
                        record.steps.push(did);
                        record.undone.clear();
                    }
                    (5..=8, Some(index)) => {
                        let direction = if random.bool() { Up } else { Down };
                        let other = match direction {
                            Up => index.checked_sub(1),
                            Down => Some(index + 1).filter(|i| *i < count),
                        };
                        let place = |i: usize| record.at(key(&w.items()[i].name));
                        let swap = other.map(|other| (place(index), place(other)));
                        let item = key(&w.items()[index].name);
                        let id = w.item_id(index).unwrap();
                        assert_eq!(w.move_item(id, direction), swap.is_some());
                        if let Some((a, b)) = swap {
                            record.list.swap(a, b);
                            record.undone.clear();
                            match record.steps.last_mut() {
                                Some(Did::Moved(last, swaps)) if *last == item => {
                                    if swaps.last() == Some(&(b, a)) {
                                        swaps.pop();
                                    } else {
                                        swaps.push((a, b));
                                    }
                                    if swaps.is_empty() {
                                        record.steps.pop();
                                    }
                                }
                                _ => record.steps.push(Did::Moved(item, vec![(a, b)])),
                            }
                        }
                    }
                    (9 | 10, _) => {
                        assert_eq!(w.undo().is_some(), !record.steps.is_empty());
                        if let Some(did) = record.steps.pop() {
                            let did = record.apply(did, true);
                            record.undone.push(did);
                        }
                    }
                    (11, _) => {
                        assert_eq!(w.redo().is_some(), !record.undone.is_empty());
                        if let Some(did) = record.undone.pop() {
                            let did = record.apply(did, false);
                            record.steps.push(did);
                        }
                    }
                    (_, _) if random.u8(..4) == 0 => {
                        let won = |d: &Did| matches!(d, Did::Removed(_, true));
                        let any = record.steps.iter().any(won);
                        assert_eq!(w.reset(), any);
                        if any {
                            record.undone.clear();
                        }
                        let back: Vec<Did> = record.steps.extract_if(.., |d| won(d)).collect();
                        for did in back {
                            record.apply(did, true);
                        }
                    }
                    (_, _) if random.u8(..3) == 0 => {
                        w = reload(&w);
                        record.undone.clear();
                        record.steps.retain(|d| matches!(d, Did::Removed(..)));
                    }
                    _ => {}
                }
                assert_sound(&w);
                assert_eq!(names(&w), record.shown(), "seed {seed} step {step}");
                let back = reload(&w);
                assert_eq!(names(&back), record.shown());
                assert_eq!(back.items(), w.items());
            }
            while w.undo().is_some() {
                assert_sound(&w);
            }
            assert_eq!(w.items().len(), record.list.len());
        }
    }
}
