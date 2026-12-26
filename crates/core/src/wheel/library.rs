use serde_json::{Value, json};

use super::saved::parse;
use super::{LoadError, SpinWheel};
use crate::color::Color;
use crate::item::{Item, clean_name};

const VERSION: u64 = 1;
/// For a wheel whose name cannot be read.
const UNNAMED: &str = "Wheel";

/// A wheel kept under a name: its items and settings. Using it does not change
/// it.
#[derive(Clone, Debug)]
pub struct SavedWheel {
    name: String,
    wheel: SpinWheel,
    /// The change of the list that put it there.
    change: u64,
}

impl SavedWheel {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn items(&self) -> &[Item] {
        self.wheel.items()
    }

    fn is_like(&self, fresh: &SpinWheel) -> bool {
        let settings = |w: &SpinWheel| (w.after_win, w.win_look, w.spin_look);
        let items = |w: &SpinWheel| -> Vec<Item> {
            let mut items = w.items.clone();
            for item in items.iter_mut().filter(|i| !i.color_chosen) {
                item.color = Color::rgb(0);
            }
            items
        };
        settings(&self.wheel) == settings(fresh) && items(&self.wheel) == items(fresh)
    }
}

/// The wheels saved for reuse, ordered by name. Names that differ only in
/// case or spacing are the same. A wheel put here counts as saved once the
/// caller has stored the list.
#[derive(Clone, Debug, Default)]
pub struct SavedWheels {
    wheels: Vec<SavedWheel>,
    /// Number of the latest change.
    change: u64,
    /// The latest change that is stored.
    stored: u64,
}

#[derive(Clone, Debug)]
pub struct LoadedWheels {
    pub wheels: SavedWheels,
    /// Some parts were invalid and are left out or have default values.
    pub repaired: bool,
}

impl SavedWheels {
    pub fn wheels(&self) -> &[SavedWheel] {
        &self.wheels
    }

    pub fn find(&self, name: &str) -> Option<&SavedWheel> {
        let name = clean_name(name)?;
        self.place(&name).ok().map(|at| &self.wheels[at])
    }

    /// Number of the latest change, for [`mark_stored`](Self::mark_stored).
    pub fn change(&self) -> u64 {
        self.change
    }

    /// The text of [`to_json`](Self::to_json) as of this change is stored.
    pub fn mark_stored(&mut self, change: u64) {
        self.stored = self.stored.max(change);
    }

    fn is_stored(&self, saved: &SavedWheel) -> bool {
        saved.change <= self.stored
    }

    /// For each wheel, whether [`SpinWheel::load`] would give the items and
    /// settings that `wheel` has, counting those removed after a win. Automatic
    /// colours may differ.
    fn matching(&self, wheel: &SpinWheel) -> Vec<bool> {
        let fresh = wheel.fresh();
        self.wheels.iter().map(|w| w.is_like(&fresh)).collect()
    }

    /// Keeps a copy of `wheel` in place of one with the same name. Items removed
    /// after a win are in it, those removed by hand are not. False for a blank
    /// name.
    pub fn save(&mut self, name: &str, wheel: &SpinWheel) -> bool {
        let Some(name) = clean_name(name) else {
            return false;
        };
        let place = self.place(&name);
        self.change += 1;
        let saved = SavedWheel {
            name,
            wheel: wheel.fresh(),
            change: self.change,
        };
        match place {
            Ok(at) => self.wheels[at] = saved,
            Err(at) => self.wheels.insert(at, saved),
        }
        true
    }

    /// Whether the saved wheel that `wheel` is a copy of has all its changes and
    /// is stored.
    pub fn is_up_to_date(&self, wheel: &SpinWheel) -> bool {
        let saved = wheel.saved_as().and_then(|name| self.find(name));
        saved.is_some_and(|saved| self.is_stored(saved) && saved.is_like(&wheel.fresh()))
    }

    /// Whether `wheel` differs from the saved wheel that it is a copy of, stored
    /// or not. Items removed after a win do not count.
    pub fn is_changed(&self, wheel: &SpinWheel) -> bool {
        let saved = wheel.saved_as().and_then(|name| self.find(name));
        saved.is_some_and(|saved| !saved.is_like(&wheel.fresh()))
    }

    /// Whether loading the saved wheel that `wheel` is a copy of would change it.
    pub fn can_restore(&self, wheel: &SpinWheel) -> bool {
        let saved = wheel.saved_as().and_then(|name| self.find(name));
        let changed = wheel.won_count() > 0 || self.is_changed(wheel);
        saved.is_some() && wheel.can_edit() && changed
    }

    /// Whether nothing is lost when `wheel` goes: it is empty or like a stored
    /// one.
    pub fn can_discard(&self, wheel: &SpinWheel) -> bool {
        let like = self.matching(wheel).into_iter().zip(&self.wheels);
        wheel.is_blank() || like.into_iter().any(|(like, w)| like && self.is_stored(w))
    }

    /// Whether [`can_discard`](Self::can_discard) will hold once the list is
    /// stored.
    pub fn can_discard_once_stored(&self, wheel: &SpinWheel) -> bool {
        wheel.is_blank() || self.matching(wheel).contains(&true)
    }

    /// Takes `wheel` for a copy of the saved wheel that it is like, unless it has
    /// a name, was started as a new one or has no items.
    pub fn recognize(&self, wheel: &mut SpinWheel) {
        let empty = wheel.fresh().items.is_empty();
        if wheel.saved_as.is_none() && !wheel.started_new && !empty {
            let like = self.matching(wheel).iter().position(|m| *m);
            wheel.saved_as = like.map(|at| self.wheels[at].name.clone());
        }
    }

    /// False if there is none with this name.
    pub fn delete(&mut self, name: &str) -> bool {
        let place = clean_name(name).and_then(|name| self.place(&name).ok());
        self.change += u64::from(place.is_some());
        place.map(|at| self.wheels.remove(at)).is_some()
    }

    /// Where the name is, or would go.
    fn place(&self, name: &str) -> Result<usize, usize> {
        let key = name.to_lowercase();
        self.wheels
            .binary_search_by(|w| w.name.to_lowercase().cmp(&key))
    }

    /// Equal text means that there is nothing new to save.
    pub fn to_json(&self) -> String {
        let wheels: Vec<Value> = self
            .wheels
            .iter()
            .map(|saved| {
                let mut value = saved.wheel.to_value();
                value["name"] = saved.name.as_str().into();
                value
            })
            .collect();
        format!("{:#}\n", json!({ "version": VERSION, "wheels": wheels }))
    }

    /// Reads the stored text of [`to_json`](Self::to_json). Invalid parts do not
    /// affect the others.
    pub fn from_json(text: &str) -> Result<LoadedWheels, LoadError> {
        let saved = parse(text, VERSION)?;
        let entries = saved["wheels"].as_array().ok_or(LoadError::Broken)?;
        let mut wheels = Self::default();
        let mut repaired = false;
        for entry in entries {
            let Ok(loaded) = SpinWheel::from_value(entry) else {
                repaired = true;
                continue;
            };
            let name = entry["name"].as_str().and_then(clean_name);
            repaired |= loaded.repaired || name.is_none();
            let name = name.unwrap_or_else(|| UNNAMED.into());
            let free = wheels.free_name(&name);
            repaired |= free != name;
            wheels.save(&free, &loaded.wheel);
        }
        wheels.mark_stored(wheels.change());
        Ok(LoadedWheels { wheels, repaired })
    }

    /// `name`, with a number if it is taken.
    fn free_name(&self, name: &str) -> String {
        let mut free = name.to_owned();
        let mut n = 2;
        while self.place(&free).is_ok() {
            free = format!("{name} ({n})");
            n += 1;
        }
        free
    }
}

impl SpinWheel {
    /// Name of the saved wheel that this one was loaded from or last saved as.
    /// That one may have changed or be gone.
    pub fn saved_as(&self) -> Option<&str> {
        self.saved_as.as_deref()
    }

    /// Like [`SavedWheels::save`]. This wheel is a copy of that one from then on.
    pub fn save_as(&mut self, wheels: &mut SavedWheels, name: &str) -> bool {
        let saved = wheels.save(name, self);
        if saved {
            self.saved_as = clean_name(name);
        }
        saved
    }

    /// Starts an empty wheel with the current settings. The rest is as for
    /// [`load`](Self::load).
    pub fn start_new(&mut self) -> bool {
        let done = self.can_edit();
        if done {
            self.replace_items(Vec::new());
            self.saved_as = None;
            self.started_new = true;
        }
        done
    }

    /// Puts the items and settings of a saved wheel in place of the current
    /// ones. The result and all that undo, redo and reset could bring back are
    /// gone. False during a spin.
    pub fn load(&mut self, saved: &SavedWheel) -> bool {
        if !self.can_edit() {
            return false;
        }
        let SpinWheel {
            items,
            after_win,
            win_look,
            spin_look,
            ..
        } = saved.wheel.clone();
        self.replace_items(items);
        self.after_win = after_win;
        self.win_look = win_look;
        self.spin_look = spin_look;
        self.saved_as = Some(saved.name.clone());
        true
    }

    fn replace_items(&mut self, items: Vec<Item>) {
        self.clear_result();
        self.history.clear();
        self.undone.clear();
        // New ids: these are not the items from before.
        let first = self.next_id;
        self.next_id += items.len() as u64;
        self.ids = (first..self.next_id).collect();
        self.order.clone_from(&self.ids);
        self.items = items;
        self.settle(None);
    }

    /// Without items, also to bring back.
    fn is_blank(&self) -> bool {
        self.items.is_empty() && self.history.is_empty()
    }

    /// The items and settings as before the first win, without history or
    /// result.
    fn fresh(&self) -> Self {
        let mut wheel = self.clone();
        // Also ends a spin and drops a pending removal.
        wheel.clear_result();
        wheel.reset();
        Self {
            after_win: wheel.after_win,
            win_look: wheel.win_look,
            spin_look: wheel.spin_look,
            ..Self::with_items(wheel.items)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        AfterWin, Amount, CloseDelay, Direction, EFFECT_DURATION, Font, RESIZE_DURATION, Slowdown,
        SpinLook, SpinSeconds, SpinSpeed, SpinState, TextSize, WheelView, WinEffect, WinLook,
    };

    const T0: Duration = Duration::ZERO;

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.name.as_str()).collect()
    }

    fn listed(wheels: &SavedWheels) -> Vec<&str> {
        wheels.wheels().iter().map(SavedWheel::name).collect()
    }

    /// Everything differs from the defaults.
    fn styled() -> SpinWheel {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        assert!(w.set_item_color(1, Color::rgb(0x123456)));
        assert!(w.set_item_text_size(2, TextSize::MAX));
        let font = Font {
            family: "Arial".into(),
            weight: 700,
            italic: true,
        };
        assert!(w.set_item_font(3, Some(font)));
        w.set_after_win(AfterWin::Remove, T0);
        let look = WinLook {
            effect: WinEffect::Rays,
            amount: Amount::MAX,
            closes_by_itself: true,
            closes_after: CloseDelay::new(7).unwrap(),
        };
        w.set_win_look(look, T0);
        w.set_spin_look(SpinLook {
            seconds: SpinSeconds::MAX,
            speed: SpinSpeed::MIN,
            slowdown: Slowdown::MIN,
        });
        w
    }

    /// Spins and removes the winner.
    fn win(w: &mut SpinWheel, now: Duration, seed: u64) -> Duration {
        let end = now + w.start_spin(now, seed).unwrap();
        assert!(w.update(end));
        let closed = end + EFFECT_DURATION * 3;
        assert!(w.update(closed));
        closed
    }

    fn saved(wheel: &SpinWheel) -> SavedWheels {
        let mut wheels = SavedWheels::default();
        assert!(wheels.save("x", wheel));
        store(&mut wheels);
        wheels
    }

    fn store(wheels: &mut SavedWheels) {
        wheels.mark_stored(wheels.change());
    }

    fn assert_same(a: &SpinWheel, b: &SpinWheel) {
        assert_eq!(a.items(), b.items());
        assert_eq!(a.after_win(), b.after_win());
        assert_eq!((a.win_look(), a.spin_look()), (b.win_look(), b.spin_look()));
    }

    #[test]
    fn a_saved_wheel_can_be_used_again_and_again() {
        let original = styled();
        let wheels = saved(&original);
        let text = wheels.to_json();
        let mut w = SpinWheel::with_names(["other"]);
        for round in 0..3 {
            assert!(w.load(&wheels.wheels()[0]));
            assert_same(&w, &original);
            let mut now = T0;
            for seed in 0..3 {
                now = win(&mut w, now, seed + round);
            }
            assert_eq!(w.items().len(), 1);
            w.rename_item(w.item_id(0).unwrap(), "changed");
            assert_eq!(wheels.to_json(), text);
        }
    }

    #[test]
    fn items_won_are_saved_and_items_removed_by_hand_are_not() {
        let mut w = styled();
        w.remove_item(0).unwrap();
        let before = names(w.items()).join(" ");
        let now = win(&mut w, T0, 1);
        assert_eq!(w.items().len(), 2);
        assert_eq!(names(saved(&w).wheels()[0].items()).join(" "), before);

        // Mid-spin, and with the removal pending.
        let end = now + w.start_spin(now, 2).unwrap();
        assert_eq!(w.state(), SpinState::Spinning);
        assert_eq!(names(saved(&w).wheels()[0].items()).join(" "), before);
        assert!(w.update(end));
        assert_eq!(names(saved(&w).wheels()[0].items()).join(" "), before);
        // The wheel itself goes on.
        assert!(w.update(end + EFFECT_DURATION * 3));
        assert_eq!(w.items().len(), 1);
    }

    #[test]
    fn loading_starts_afresh() {
        let wheels = saved(&SpinWheel::with_names(["x", "y"]));
        let mut w = styled();
        w.remove_item(0).unwrap();
        w.remove_item(0).unwrap();
        w.undo().unwrap();
        let end = w.start_spin(T0, 1).unwrap();
        assert!(!w.load(&wheels.wheels()[0]));
        assert_eq!(w.state(), SpinState::Spinning);
        assert!(w.update(end));
        let old: Vec<u64> = (0..3).map(|i| w.item_id(i).unwrap()).collect();
        assert!(w.load(&wheels.wheels()[0]));
        assert_eq!(names(w.items()), ["x", "y"]);
        assert_eq!((w.state(), w.winner_status()), (SpinState::Idle, None));
        assert!(!w.can_undo() && !w.can_redo() && !w.can_reset());
        assert!(!w.is_celebrating(end) && w.next_update(end).is_none());
        assert!(old.iter().all(|id| w.item_index(*id).is_none()));
        // On the centre of the first slice.
        let middle = w.slices()[0].mid();
        let off = (w.angle(end) + middle + 180.0).rem_euclid(360.0) - 180.0;
        assert!(off.abs() < 1e-9, "{off}");
        // The current wheel is saved and read as before.
        w.add_item("z").unwrap();
        w.remove_item(1).unwrap();
        let mut back = SpinWheel::from_json(&w.to_json()).unwrap().wheel;
        assert_eq!(back.undo().unwrap().name, "y");
        assert_eq!(names(back.items()), ["x", "y", "z"]);
    }

    #[test]
    fn an_empty_wheel_can_be_saved_and_loaded() {
        let wheels = saved(&SpinWheel::default());
        let mut w = styled();
        assert!(w.load(&wheels.wheels()[0]));
        assert!(w.items().is_empty() && !w.can_spin());
        w.add_item("a").unwrap();
        assert!(w.can_spin());
    }

    #[test]
    fn the_view_moves_from_the_old_items_to_the_new() {
        for count in [0, 1, 2, 9] {
            let new: Vec<String> = (0..count).map(|i| format!("n{i}")).collect();
            let new = SpinWheel::with_names(new.iter().map(String::as_str));
            let mut w = styled();
            let mut view = WheelView::new(&w, T0);
            assert!(w.load(&saved(&new).wheels()[0]));
            view.sync(&w, T0);
            for step in 0..=10 {
                let sweep: f64 = view
                    .slices(RESIZE_DURATION * step / 10)
                    .iter()
                    .map(|s| s.sweep)
                    .sum();
                assert!(count == 0 || (sweep - 360.0).abs() < 1e-6, "{sweep}");
            }
            let shown = view.slices(RESIZE_DURATION);
            let shown: Vec<&str> = shown.iter().map(|s| s.item.name.as_str()).collect();
            assert_eq!(shown, names(w.items()));
            assert_eq!(view.angle(&w, RESIZE_DURATION), w.angle(RESIZE_DURATION));
        }
    }

    #[test]
    fn names_are_ordered_and_unique() {
        let one = SpinWheel::with_names(["1"]);
        let two = SpinWheel::with_names(["1", "2"]);
        let mut wheels = SavedWheels::default();
        for name in ["pub", "Quiz", "  Christmas \n party ", "äpfel"] {
            assert!(wheels.save(name, &one));
        }
        assert_eq!(listed(&wheels), ["Christmas party", "pub", "Quiz", "äpfel"]);
        assert!(!wheels.save(" \t", &one) && !wheels.delete("") && wheels.find(" ").is_none());

        // The new spelling counts.
        assert!(wheels.save("QUIZ", &two));
        assert_eq!(listed(&wheels), ["Christmas party", "pub", "QUIZ", "äpfel"]);
        assert_eq!(wheels.find(" quiz ").unwrap().items().len(), 2);

        assert!(wheels.delete("christmas  PARTY") && !wheels.delete("Christmas party"));
        assert_eq!(listed(&wheels), ["pub", "QUIZ", "äpfel"]);
    }

    #[test]
    fn a_wheel_in_use_matches_until_it_is_changed() {
        let wheels = saved(&styled());
        let matches = |w: &SpinWheel| wheels.matching(w) == [true];
        let mut used = SpinWheel::default();
        assert!(!matches(&used));
        assert!(used.load(&wheels.wheels()[0]) && matches(&used));
        let mut now = T0;
        for seed in 0..3 {
            now = win(&mut used, now, seed);
            assert!(matches(&used));
        }
        assert!(used.reset() && matches(&used));

        let id = |i: usize| used.item_id(i).unwrap();
        let ids = [id(0), id(1)];
        let changes: [&dyn Fn(&mut SpinWheel); 8] = [
            &|w| assert!(w.move_item(ids[0], Direction::Down)),
            &|w| w.add_item("e").unwrap(),
            &|w| drop(w.remove_item(0)),
            &|w| assert!(w.rename_item(ids[0], "z")),
            &|w| assert!(w.set_item_color(ids[1], Color::rgb(0))),
            &|w| assert!(w.set_item_text_size(ids[0], TextSize::MIN)),
            &|w| w.set_after_win(AfterWin::Keep, T0),
            &|w| w.set_spin_look(SpinLook::default()),
        ];
        for (i, change) in changes.iter().enumerate() {
            let mut w = used.clone();
            change(&mut w);
            assert!(!matches(&w), "{i}");
            assert_eq!(saved(&w).matching(&w), [true], "{i}");
        }
    }

    #[test]
    fn a_wheel_knows_what_it_is_a_copy_of() {
        let mut wheels = SavedWheels::default();
        let mut w = styled();
        assert!(w.saved_as().is_none() && !wheels.is_up_to_date(&w));
        assert!(!wheels.can_discard(&w));
        assert!(!w.save_as(&mut wheels, " ") && w.saved_as().is_none());
        assert!(w.save_as(&mut wheels, " my  wheel "));
        assert_eq!(w.saved_as(), Some("my wheel"));
        store(&mut wheels);
        assert!(wheels.is_up_to_date(&w) && wheels.can_discard(&w));
        win(&mut w, T0, 1);
        assert!(wheels.is_up_to_date(&w));

        w.add_item("e").unwrap();
        assert_eq!(w.saved_as(), Some("my wheel"));
        assert!(!wheels.is_up_to_date(&w) && !wheels.can_discard(&w));
        // Survives a restart, but is no part of the list.
        let back = SpinWheel::from_json(&w.to_json()).unwrap();
        assert!(!back.repaired);
        assert_eq!(back.wheel.saved_as(), Some("my wheel"));
        assert!(!wheels.to_json().contains("saved_as"));

        assert!(w.save_as(&mut wheels, "other"));
        store(&mut wheels);
        assert!(wheels.is_up_to_date(&w));
        assert!(w.load(wheels.find("my wheel").unwrap()));
        assert_eq!(w.saved_as(), Some("my wheel"));
        // Without the saved one, the name is left to save it again.
        assert!(wheels.delete("my wheel"));
        assert_eq!(w.saved_as(), Some("my wheel"));
        assert!(!wheels.is_up_to_date(&w) && !wheels.can_discard(&w));
    }

    #[test]
    fn a_wheel_is_saved_once_the_list_is_stored() {
        let mut wheels = saved(&SpinWheel::with_names(["a"]));
        let mut w = styled();
        assert!(!wheels.can_discard_once_stored(&w));
        assert!(w.save_as(&mut wheels, "new"));
        let first = wheels.change();
        assert!(!wheels.is_up_to_date(&w) && !wheels.can_discard(&w));
        assert!(wheels.can_discard_once_stored(&w) && !wheels.is_changed(&w));
        // The others are stored as before.
        let mut other = SpinWheel::default();
        assert!(other.load(wheels.find("x").unwrap()));
        assert!(wheels.is_up_to_date(&other) && wheels.can_discard(&other));

        // Only up to the change that was stored.
        w.add_item("e").unwrap();
        assert!(wheels.is_changed(&w) && !wheels.can_discard_once_stored(&w));
        assert!(w.save_as(&mut wheels, "new"));
        wheels.mark_stored(first);
        assert!(!wheels.is_up_to_date(&w) && !wheels.can_discard(&w));
        assert!(wheels.delete("x"));
        assert!(!wheels.is_up_to_date(&other) && !wheels.can_discard(&other));
        wheels.mark_stored(wheels.change());
        wheels.mark_stored(first);
        assert!(wheels.is_up_to_date(&w) && wheels.can_discard(&w));

        // What was read is stored.
        let back = SavedWheels::from_json(&wheels.to_json()).unwrap().wheels;
        assert!(back.is_up_to_date(&w) && back.can_discard(&w));
        // There is nothing to lose.
        assert!(SavedWheels::default().can_discard(&SpinWheel::default()));
    }

    #[test]
    fn a_wheel_can_be_put_back_as_saved() {
        let mut wheels = SavedWheels::default();
        let mut w = styled();
        assert!(!wheels.can_restore(&w));
        assert!(w.save_as(&mut wheels, "x"));
        assert!(!wheels.can_restore(&w));
        store(&mut wheels);
        assert!(!wheels.can_restore(&w));
        // After a win.
        let now = win(&mut w, T0, 1);
        assert!(wheels.is_up_to_date(&w) && wheels.can_restore(&w));
        assert!(w.load(wheels.find("x").unwrap()));
        assert!(!wheels.can_restore(&w));
        // After a change.
        w.add_item("e").unwrap();
        assert!(wheels.can_restore(&w));
        let end = now + w.start_spin(now, 1).unwrap();
        assert!(!wheels.can_restore(&w));
        assert!(w.update(end));
        assert!(w.load(wheels.find("x").unwrap()));
        assert!(!wheels.can_restore(&w));
        // Nothing to go back to.
        w.add_item("e").unwrap();
        assert!(wheels.delete("x"));
        assert!(!wheels.can_restore(&w));
    }

    #[test]
    fn a_wheel_without_a_name_is_recognized() {
        let wheels = saved(&styled());
        let mut w = styled();
        wheels.recognize(&mut w);
        assert_eq!(w.saved_as(), Some("x"));
        let mut other = SpinWheel::with_names(["a"]);
        wheels.recognize(&mut other);
        assert!(other.saved_as().is_none());
        assert!(other.save_as(&mut SavedWheels::default(), "y"));
        assert!(other.load(&wheels.wheels()[0]));
        other.saved_as = Some("y".into());
        wheels.recognize(&mut other);
        assert_eq!(other.saved_as(), Some("y"));
    }

    #[test]
    fn a_new_wheel_stays_without_a_name() {
        let restart = |wheels: &SavedWheels, w: &SpinWheel| {
            let loaded = SpinWheel::from_json(&w.to_json()).unwrap();
            assert!(!loaded.repaired);
            let mut back = loaded.wheel;
            assert_eq!(back.to_json(), w.to_json());
            wheels.recognize(&mut back);
            back
        };
        let mut wheels = saved(&SpinWheel::with_names(["a"]));
        assert!(wheels.save("empty", &SpinWheel::default()));
        store(&mut wheels);
        // Not started with "New wheel".
        assert!(restart(&wheels, &SpinWheel::default()).saved_as().is_none());

        let mut w = SpinWheel::with_names(["b"]);
        assert!(w.start_new());
        for _ in 0..2 {
            w = restart(&wheels, &w);
            assert!(w.saved_as().is_none());
        }
        // Like a saved one only by chance.
        w.add_item("a").unwrap();
        for _ in 0..2 {
            w = restart(&wheels, &w);
            assert!(w.saved_as().is_none() && wheels.can_discard(&w));
        }
        // It can get a name.
        assert!(w.save_as(&mut wheels, "mine"));
        assert_eq!(restart(&wheels, &w).saved_as(), Some("mine"));
        assert!(w.start_new() && w.load(wheels.find("x").unwrap()));
        assert_eq!(restart(&wheels, &w).saved_as(), Some("x"));
    }

    #[test]
    fn a_wheel_of_the_first_release_is_recognized() {
        let text = include_str!("../../fixtures/wheel-v0.0.1.json");
        let mut w = SpinWheel::from_json(text).unwrap().wheel;
        let wheels = saved(&w);
        wheels.recognize(&mut w);
        assert_eq!(w.saved_as(), Some("x"));
    }

    #[test]
    fn a_new_wheel_is_empty_and_keeps_the_settings() {
        let mut wheels = SavedWheels::default();
        let mut w = styled();
        assert!(w.save_as(&mut wheels, "x"));
        let end = w.start_spin(T0, 1).unwrap();
        assert!(!w.start_new() && w.items().len() == 4);
        assert!(w.update(end));
        assert!(w.start_new());
        assert!(w.items().is_empty() && w.saved_as().is_none());
        assert_eq!(w.state(), SpinState::Idle);
        assert!(!w.can_undo() && !w.can_reset() && !w.is_celebrating(end));
        assert_eq!(w.spin_look(), styled().spin_look());
        assert_eq!(w.after_win(), AfterWin::Remove);
        assert!(wheels.can_discard(&w) && !wheels.is_up_to_date(&w));
        // What can still be undone would be lost.
        w.add_item("a").unwrap();
        w.remove_item(0).unwrap();
        assert!(!wheels.can_discard(&w));
    }

    #[test]
    fn items_won_are_counted() {
        let mut w = styled();
        w.remove_item(0).unwrap();
        assert_eq!(w.won_count(), 0);
        let now = win(&mut w, T0, 1);
        assert_eq!(w.won_count(), 1);
        let end = now + w.start_spin(now, 2).unwrap();
        assert!(w.update(end));
        // The second is about to be removed.
        assert_eq!((w.won_count(), w.items().len()), (2, 2));
        assert!(w.reset());
        assert_eq!((w.won_count(), w.items().len()), (0, 3));
    }

    #[test]
    fn everything_survives_as_text() {
        let mut wheels = saved(&styled());
        assert!(wheels.save("empty", &SpinWheel::default()));
        assert!(wheels.save("\"Käse\" 🧀", &SpinWheel::with_names(["a"])));
        let text = wheels.to_json();
        assert!(text.starts_with("{\n") && text.ends_with("}\n"));
        let back = SavedWheels::from_json(&format!("\u{feff}{text}")).unwrap();
        assert!(!back.repaired);
        assert_eq!(back.wheels.to_json(), text);
        assert_eq!(listed(&back.wheels), listed(&wheels));
        let mut w = SpinWheel::default();
        assert!(w.load(back.wheels.find("x").unwrap()));
        assert_same(&w, &styled());

        let none = SavedWheels::from_json(&SavedWheels::default().to_json()).unwrap();
        assert!(!none.repaired && none.wheels.wheels().is_empty());
    }

    #[test]
    fn unusable_text_is_refused() {
        let text = saved(&styled()).to_json();
        for broken in [
            &text[..text.len() / 2],
            "",
            "[]",
            r#"{"version": 1}"#,
            r#"{"version": 1, "wheels": {}}"#,
            r#"{"version": 0, "wheels": []}"#,
            &styled().to_json(),
        ] {
            let error = SavedWheels::from_json(broken).err();
            assert_eq!(error, Some(LoadError::Broken), "{broken}");
        }
        let newer = SavedWheels::from_json(r#"{"version": 2}"#).err();
        assert_eq!(newer, Some(LoadError::NewerVersion));
    }

    #[test]
    fn a_bad_entry_leaves_the_others() {
        let mut wheels = SavedWheels::default();
        for name in ["a", "b", "c"] {
            assert!(wheels.save(name, &styled()));
        }
        let good: Value = serde_json::from_str(&wheels.to_json()).unwrap();
        let read = |path: &str, value: Value| {
            let mut changed = good.clone();
            *changed.pointer_mut(path).unwrap() = value;
            let loaded = SavedWheels::from_json(&changed.to_string()).unwrap();
            assert!(loaded.repaired, "{path}");
            let again = SavedWheels::from_json(&loaded.wheels.to_json()).unwrap();
            assert!(!again.repaired);
            loaded.wheels
        };
        assert_eq!(listed(&read("/wheels/1", json!(3))), ["a", "c"]);
        assert_eq!(listed(&read("/wheels/1/wheel", json!(3))), ["a", "c"]);
        assert_eq!(
            listed(&read("/wheels/1/name", json!(3))),
            ["a", "c", "Wheel"]
        );
        assert_eq!(
            listed(&read("/wheels/1/name", json!(" "))),
            ["a", "c", "Wheel"]
        );
        // None is lost to another of the same name.
        let same = read("/wheels/1/name", json!("A"));
        assert_eq!(listed(&same), ["a", "A (2)", "c"]);
        let fewer = read("/wheels/1/wheel/items/0", json!(3));
        assert_eq!(fewer.find("b").unwrap().items().len(), 3);
        assert_eq!(fewer.find("a").unwrap().items().len(), 4);
    }
}
