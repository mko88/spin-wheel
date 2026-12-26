use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{AfterWin, Removal, SpinWheel, Step};
use crate::celebration::{CloseDelay, WinEffect, WinLook};
use crate::color::{Color, next_color};
use crate::effect::Amount;
use crate::item::{Font, Item, TextSize, clean_name};
use crate::spin::{Slowdown, SpinLook, SpinSeconds, SpinSpeed};

const VERSION: u64 = 1;

const AFTER_WIN: [(AfterWin, &str); 3] = [
    (AfterWin::Ask, "ask"),
    (AfterWin::Keep, "keep"),
    (AfterWin::Remove, "remove"),
];
const EFFECTS: [(WinEffect, &str); 6] = [
    (WinEffect::None, "none"),
    (WinEffect::Confetti, "confetti"),
    (WinEffect::Fireworks, "fireworks"),
    (WinEffect::Rays, "rays"),
    (WinEffect::Lightning, "lightning"),
    (WinEffect::Random, "random"),
];
/// Why saved text gives no wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// Not a saved wheel, or damaged beyond use.
    Broken,
    /// Saved by a newer version of the format.
    NewerVersion,
}

#[derive(Clone, Debug)]
pub struct Loaded {
    pub wheel: SpinWheel,
    /// Some parts were invalid and are left out or have default values.
    pub repaired: bool,
}

impl SpinWheel {
    /// All that is saved, as JSON. A pending removal counts as done, an open
    /// question as "keep". Changed names, moves, redo, the result and the
    /// rotation are left out. Equal text means that there is nothing new to save.
    pub fn to_json(&self) -> String {
        let mut saved = self.to_value();
        saved["version"] = VERSION.into();
        if self.saved_as.is_some() || self.started_new {
            saved["saved_as"] = self.saved_as().into();
        }
        format!("{saved:#}\n")
    }

    /// Settings, items and removals.
    pub(super) fn to_value(&self) -> Value {
        let mut wheel = self.clone();
        wheel.finish_removal();
        let order = wheel.order.iter().enumerate();
        let places: HashMap<u64, usize> = order.map(|(place, id)| (*id, place)).collect();
        let items: Vec<Value> = wheel.items.iter().map(item_to_json).collect();
        let removed: Vec<Value> = wheel
            .removals()
            .map(|r| {
                json!({
                    "item": item_to_json(&r.item),
                    "place": places.get(&r.id),
                    "after_win": r.after_win,
                })
            })
            .collect();
        let look = wheel.win_look;
        let spin = wheel.spin_look;
        json!({
            "settings": {
                "after_win": name_of(&AFTER_WIN, wheel.after_win),
                "effect": name_of(&EFFECTS, look.effect),
                "amount": look.amount.level(),
                "closes_by_itself": look.closes_by_itself,
                "closes_after": look.closes_after.level(),
                "spin_seconds": spin.seconds.level(),
                "spin_speed": spin.speed.level(),
                "spin_slowdown": spin.slowdown.level(),
            },
            "wheel": { "items": items, "removed": removed },
        })
    }

    /// Reads the text of [`to_json`](Self::to_json). Invalid parts do not
    /// affect the others.
    pub fn from_json(text: &str) -> Result<Loaded, LoadError> {
        let saved = parse(text, VERSION)?;
        let mut loaded = Self::from_value(&saved)?;
        loaded.wheel.saved_as = saved["saved_as"].as_str().and_then(clean_name);
        loaded.wheel.started_new = saved.get("saved_as").is_some_and(Value::is_null);
        Ok(loaded)
    }

    /// Reads the outcome of [`to_value`](Self::to_value).
    pub(super) fn from_value(saved: &Value) -> Result<Loaded, LoadError> {
        let items = saved["wheel"]["items"]
            .as_array()
            .ok_or(LoadError::Broken)?;
        let mut reader = Reader::default();
        let kept: Vec<Entry> = items
            .iter()
            .map(|v| Entry {
                item: reader.item(v),
                removal: None,
            })
            .collect();

        let object = saved["wheel"].as_object().ok_or(LoadError::Broken)?;
        let removed = reader.field(object, "removed", Vec::new(), |v| v.as_array().cloned());
        let mut returning: Vec<(usize, Entry)> = removed
            .iter()
            .enumerate()
            .map(|(order, value)| {
                let none = Map::new();
                let object = value.as_object().unwrap_or(&none);
                let place = object.get("place").and_then(Value::as_u64);
                let place = place.and_then(|p| usize::try_from(p).ok());
                let after_win = reader.field(object, "after_win", false, Value::as_bool);
                let entry = Entry {
                    item: reader.item(&value["item"]),
                    removal: Some((order, after_win)),
                };
                (place.unwrap_or(usize::MAX), entry)
            })
            .collect();
        returning.sort_by_key(|(place, _)| *place);
        let mut entries = Vec::with_capacity(kept.len() + returning.len());
        let mut kept = kept.into_iter();
        for (place, entry) in returning {
            while entries.len() < place
                && let Some(item) = kept.next()
            {
                entries.push(item);
            }
            // Behind its place if two have the same.
            reader.repaired |= entries.len() != place;
            entries.push(entry);
        }
        entries.extend(kept);

        let none = Map::new();
        let settings = saved["settings"].as_object();
        reader.repaired |= settings.is_none();
        let settings = settings.unwrap_or(&none);
        let default = WinLook::default();
        let after_win = reader.choice(settings, "after_win", &AFTER_WIN, AfterWin::default());
        let win_look = WinLook {
            effect: reader.choice(settings, "effect", &EFFECTS, default.effect),
            amount: reader.field(settings, "amount", default.amount, |v| {
                Amount::new(level(v, Amount::MIN.level(), Amount::MAX.level())?)
            }),
            closes_by_itself: reader.field(
                settings,
                "closes_by_itself",
                default.closes_by_itself,
                Value::as_bool,
            ),
            closes_after: reader.field(settings, "closes_after", default.closes_after, |v| {
                CloseDelay::new(level(v, CloseDelay::MIN.level(), CloseDelay::MAX.level())?)
            }),
        };
        let default = SpinLook::default();
        let spin_look = SpinLook {
            seconds: reader.field(settings, "spin_seconds", default.seconds, |v| {
                SpinSeconds::new(level(
                    v,
                    SpinSeconds::MIN.level(),
                    SpinSeconds::MAX.level(),
                )?)
            }),
            speed: reader.field(settings, "spin_speed", default.speed, |v| {
                SpinSpeed::new(level(v, SpinSpeed::MIN.level(), SpinSpeed::MAX.level())?)
            }),
            slowdown: reader.field(settings, "spin_slowdown", default.slowdown, |v| {
                Slowdown::new(level(v, Slowdown::MIN.level(), Slowdown::MAX.level())?)
            }),
        };

        let mut wheel = Self {
            next_id: entries.len() as u64,
            after_win,
            win_look,
            spin_look,
            ..Self::default()
        };
        let mut removals = Vec::new();
        for (id, entry) in entries.into_iter().enumerate() {
            let id = id as u64;
            if entry.item.is_some() {
                wheel.order.push(id);
            }
            match (entry.item, entry.removal) {
                (None, _) => {}
                (Some(item), None) => {
                    wheel.items.push(item);
                    wheel.ids.push(id);
                }
                (Some(item), Some((order, after_win))) => removals.push((
                    order,
                    Removal {
                        id,
                        item,
                        after_win,
                    },
                )),
            }
        }
        removals.sort_by_key(|(order, _)| *order);
        wheel.history = removals
            .into_iter()
            .map(|(_, r)| Step::Removal(r))
            .collect();
        if reader.repaired {
            wheel.separate_colors();
        }
        wheel.settle(None);
        Ok(Loaded {
            wheel,
            repaired: reader.repaired,
        })
    }
}

/// Refuses text of another version than `current`.
pub(super) fn parse(text: &str, current: u64) -> Result<Value, LoadError> {
    // Some editors add a byte-order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let saved: Value = serde_json::from_str(text).map_err(|_| LoadError::Broken)?;
    match saved["version"].as_u64() {
        Some(version) if version == current => Ok(saved),
        Some(version) if version > current => Err(LoadError::NewerVersion),
        _ => Err(LoadError::Broken),
    }
}

/// A place on the wheel, left empty by an invalid item.
struct Entry {
    item: Option<Item>,
    /// Position in the list of removals, and whether it was after a win.
    removal: Option<(usize, bool)>,
}

#[derive(Default)]
struct Reader {
    repaired: bool,
    /// Colours of the items read so far.
    colors: Vec<Color>,
}

impl Reader {
    /// `default` if the field is missing, or invalid.
    fn field<T>(
        &mut self,
        object: &Map<String, Value>,
        key: &str,
        default: T,
        read: impl FnOnce(&Value) -> Option<T>,
    ) -> T {
        let Some(value) = object.get(key) else {
            return default;
        };
        read(value).unwrap_or_else(|| {
            self.repaired = true;
            default
        })
    }

    fn choice<T: Copy>(
        &mut self,
        object: &Map<String, Value>,
        key: &str,
        entries: &[(T, &str)],
        default: T,
    ) -> T {
        self.field(object, key, default, |v| {
            let name = v.as_str()?;
            entries.iter().find(|(_, n)| *n == name).map(|(v, _)| *v)
        })
    }

    /// `None` without a usable name.
    fn item(&mut self, value: &Value) -> Option<Item> {
        let name = value["name"].as_str().and_then(clean_name);
        let (Some(object), Some(name)) = (value.as_object(), name) else {
            self.repaired = true;
            return None;
        };
        let color = self.field(object, "color", None, |v| color(v).map(Some));
        self.repaired |= color.is_none();
        let last = self.colors.last().copied();
        let mut item = Item::new(
            name,
            color.unwrap_or_else(|| next_color(&self.colors, last.as_slice())),
        );
        self.colors.push(item.color);
        let chosen = self.field(object, "color_chosen", false, Value::as_bool);
        item.color_chosen = chosen && color.is_some();
        item.font = self.field(object, "font", None, |v| match v {
            Value::Null => Some(None),
            _ => font(v).map(Some),
        });
        item.text_size = self.field(object, "text_size", TextSize::default(), |v| {
            TextSize::new(u8::try_from(v.as_u64()?).ok()?)
        });
        item.weight = self.field(object, "weight", 1.0, |v| v.as_f64().filter(|w| *w >= 0.0));
        item.enabled = self.field(object, "enabled", true, Value::as_bool);
        Some(item)
    }
}

fn item_to_json(item: &Item) -> Value {
    let Color { r, g, b } = item.color;
    let usable = item.weight.is_finite() && item.weight >= 0.0;
    json!({
        "name": item.name,
        "color": format!("#{r:02x}{g:02x}{b:02x}"),
        "color_chosen": item.color_chosen,
        "font": item.font.as_ref().map(|f| json!({
            "family": f.family,
            "weight": f.weight,
            "italic": f.italic,
        })),
        "text_size": item.text_size.percent(),
        "weight": if usable { item.weight } else { 0.0 },
        "enabled": item.enabled,
    })
}

/// Other whole numbers become the nearest valid one.
fn level(value: &Value, least: u8, most: u8) -> Option<u8> {
    let level = value.as_i64()?.clamp(least.into(), most.into());
    u8::try_from(level).ok()
}

fn color(value: &Value) -> Option<Color> {
    let hex = value.as_str()?.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(Color::rgb)
}

fn font(value: &Value) -> Option<Font> {
    let weight = u16::try_from(value["weight"].as_u64()?).ok()?;
    Some(Font {
        family: value["family"].as_str()?.to_owned(),
        weight: Some(weight).filter(|w| (1..=1000).contains(w))?,
        italic: value["italic"].as_bool()?,
    })
}

fn name_of<T: PartialEq>(entries: &[(T, &'static str)], value: T) -> &'static str {
    let entry = entries.iter().find(|(v, _)| *v == value);
    entry.map_or("", |(_, name)| name)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{Change, Direction, EFFECT_DURATION, WinnerStatus};

    const T0: Duration = Duration::ZERO;

    fn load(text: &str) -> SpinWheel {
        let loaded = SpinWheel::from_json(text).unwrap();
        assert!(!loaded.repaired, "{text}");
        loaded.wheel
    }

    fn repair(text: &str) -> SpinWheel {
        let loaded = SpinWheel::from_json(text).unwrap();
        assert!(loaded.repaired, "{text}");
        assert_eq!(load(&loaded.wheel.to_json()).items(), loaded.wheel.items());
        loaded.wheel
    }

    fn names(w: &SpinWheel) -> Vec<&str> {
        w.items().iter().map(|i| i.name.as_str()).collect()
    }

    fn removals(w: &SpinWheel) -> Vec<(Item, bool)> {
        let each = w.removals();
        each.map(|r| (r.item.clone(), r.after_win)).collect()
    }

    fn win(w: &mut SpinWheel, now: Duration, seed: u64) -> Duration {
        let end = now + w.start_spin(now, seed).unwrap();
        assert!(w.update(end));
        end
    }

    /// Removals by hand and after a win, on both sides of the kept items.
    fn used() -> SpinWheel {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e", "f"]);
        w.set_after_win(AfterWin::Remove, T0);
        w.remove_item(3).unwrap();
        let end = win(&mut w, T0, 1);
        w.update(end + EFFECT_DURATION);
        w.remove_item(0).unwrap();
        let end = win(&mut w, end + EFFECT_DURATION, 2);
        w.update(end + EFFECT_DURATION);
        assert_eq!((w.items().len(), w.removals().count()), (2, 4));
        w
    }

    #[test]
    fn every_item_field_survives() {
        let mut items = vec![Item::new("plain", Color::rgb(0x0a0b0c))];
        items.push(Item {
            name: "\"Käse\" \\ 🧀".into(),
            color: Color::rgb(0xfedcba),
            color_chosen: true,
            font: Some(Font {
                family: "Segoe UI".into(),
                weight: 350,
                italic: true,
            }),
            text_size: TextSize::MAX,
            weight: 0.1 + 0.2,
            enabled: false,
        });
        items.push(Item {
            font: Some(Font {
                family: "Arial".into(),
                weight: 1000,
                italic: false,
            }),
            text_size: TextSize::MIN,
            weight: 0.0,
            ..Item::new("c", Color::rgb(0xffffff))
        });
        let mut w = SpinWheel::with_items(items.clone());
        assert_eq!(load(&w.to_json()).items(), items);
        for index in (0..3).rev() {
            w.remove_item(index).unwrap();
        }
        let back = load(&w.to_json());
        assert!(back.items().is_empty());
        assert_eq!(removals(&back), removals(&w));
    }

    #[test]
    fn every_setting_survives() {
        for (after_win, _) in AFTER_WIN {
            for (effect, _) in EFFECTS {
                for amount in (1..=10).filter_map(Amount::new) {
                    for closes_by_itself in [true, false] {
                        let look = WinLook {
                            effect,
                            amount,
                            closes_by_itself,
                            closes_after: CloseDelay::new(amount.level()).unwrap(),
                        };
                        let mut w = SpinWheel::default();
                        w.set_after_win(after_win, T0);
                        w.set_win_look(look, Duration::ZERO);
                        let back = load(&w.to_json());
                        assert_eq!((back.after_win(), back.win_look()), (after_win, look));
                    }
                }
            }
        }
    }

    #[test]
    fn the_text_is_stable() {
        for w in [SpinWheel::default(), used()] {
            let text = w.to_json();
            assert_eq!(load(&text).to_json(), text);
        }
        let text = used().to_json();
        assert!(text.starts_with("{\n") && text.ends_with("}\n"));
    }

    #[test]
    fn undo_and_reset_work_after_a_reload() {
        let w = used();
        let (mut before, mut after) = (w.clone(), load(&w.to_json()));
        assert!(!after.can_redo() && after.winner().is_none());
        while before.can_undo() {
            assert_eq!(before.undo(), after.undo());
            assert_eq!(before.items(), after.items());
        }
        assert!(!after.can_undo());
        assert_eq!(names(&after), ["a", "b", "c", "d", "e", "f"]);

        let (mut before, mut after) = (w.clone(), load(&w.to_json()));
        assert!(before.reset() && after.reset());
        assert_eq!(before.items(), after.items());
        assert_eq!(names(&after).len(), 4);
        assert_eq!(removals(&before), removals(&after));
        // New items go to the end.
        after.add_item("g").unwrap();
        while after.undo().is_some() {}
        assert_eq!(names(&after), ["a", "b", "c", "d", "e", "f", "g"]);
    }

    #[test]
    fn a_file_of_the_first_release_opens() {
        let text = include_str!("../../fixtures/wheel-v0.0.1.json");
        let w = load(text);
        assert_eq!(names(&w), ["Banana", "Käse & Brot", "Fig"]);
        assert_eq!(w.items()[0].color, Color::rgb(0x123456));
        assert!(w.items()[0].color_chosen && !w.items()[1].color_chosen);
        let font = Font {
            family: "Arial".into(),
            weight: 700,
            italic: true,
        };
        assert_eq!(w.items()[1].font, Some(font));
        assert_eq!(w.items()[2].text_size, TextSize::MAX);
        assert_eq!(w.after_win(), AfterWin::Remove);
        let look = WinLook {
            effect: WinEffect::Lightning,
            amount: Amount::new(8).unwrap(),
            closes_by_itself: true,
            closes_after: CloseDelay::new(3).unwrap(),
        };
        assert_eq!(w.win_look(), look);
        let look = SpinLook {
            seconds: SpinSeconds::new(9).unwrap(),
            speed: SpinSpeed::new(2).unwrap(),
            slowdown: Slowdown::new(4).unwrap(),
        };
        assert_eq!(w.spin_look(), look);
        assert!(w.saved_as().is_none());
        assert_eq!(w.to_json(), text);

        let mut undone = w.clone();
        for name in ["Apple", "Elderberry", "Cherry"] {
            assert_eq!(undone.undo().unwrap().name, name);
        }
        assert!(!undone.can_undo());
        let all = [
            "Apple",
            "Banana",
            "Cherry",
            "Käse & Brot",
            "Elderberry",
            "Fig",
        ];
        assert_eq!(names(&undone), all);

        let mut reset = w;
        assert_eq!(reset.won_count(), 2);
        assert!(reset.reset());
        let all = ["Apple", "Banana", "Käse & Brot", "Elderberry", "Fig"];
        assert_eq!(names(&reset), all);
        assert_eq!(reset.undo().unwrap().name, "Cherry");
    }

    #[test]
    fn random_histories_survive() {
        for seed in 0..200 {
            let mut random = fastrand::Rng::with_seed(seed);
            let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
            let mut now = T0;
            for step in 0..60 {
                match random.u8(..9) {
                    7 | 8 if !w.items().is_empty() => {
                        let id = w.item_id(random.usize(..w.items().len())).unwrap();
                        let _ = w.move_item(id, [Direction::Up, Direction::Down][step % 2]);
                    }
                    0 | 1 => w.add_item(&format!("s{step}")).unwrap(),
                    2 if !w.items().is_empty() => {
                        w.remove_item(random.usize(..w.items().len())).unwrap();
                    }
                    3 => drop(w.undo()),
                    4 => drop(w.redo()),
                    5 if random.u8(..4) == 0 => drop(w.reset()),
                    _ => {
                        w.set_after_win(AFTER_WIN[random.usize(..3)].0, now);
                        if w.can_spin() {
                            now = win(&mut w, now, random.u64(..)) + EFFECT_DURATION;
                            w.update(now);
                        }
                    }
                }
                let mut back = load(&w.to_json());
                let mut live = w.clone();
                live.finish_removal();
                assert_eq!(back.items(), live.items());
                assert_eq!(removals(&back), removals(&live));
                // Moves are not saved.
                live.history.retain(|s| !matches!(s, Step::Move { .. }));
                while live.can_undo() {
                    live.undo();
                    back.undo();
                    assert_eq!(names(&back), names(&live), "seed {seed} step {step}");
                }
            }
        }
    }

    #[test]
    fn unfinished_wins() {
        for (after_win, _) in AFTER_WIN {
            let mut w = SpinWheel::with_names(["a", "b", "c"]);
            w.set_after_win(after_win, T0);
            let before = w.to_json();
            let length = w.start_spin(T0, 1).unwrap();
            w.update(length / 2);
            assert_eq!(w.to_json(), before, "mid-spin");
            assert!(w.update(length));
            let text = w.to_json();
            let mut back = load(&text);
            assert!(back.winner().is_none());
            if after_win == AfterWin::Remove {
                assert_eq!(w.winner_status(), Some(WinnerStatus::Removing));
                assert_eq!(back.items().len(), 2);
                assert_eq!(back.undo_change(), w.winner().map(Change::Restore));
                assert!(back.can_reset());
                w.update(length + EFFECT_DURATION);
                assert_eq!(w.to_json(), text);
                assert!(back.reset());
                assert_eq!(names(&back), ["a", "b", "c"]);
            } else {
                assert_eq!(text, before);
            }
        }
    }

    #[test]
    fn an_emptied_list_stays_empty() {
        let mut w = SpinWheel::with_names(["a"]);
        w.remove_item(0).unwrap();
        let back = load(&w.to_json());
        assert!(back.items().is_empty() && back.can_undo());
    }

    #[test]
    fn unusable_text_is_refused() {
        let text = used().to_json();
        for end in 0..text.trim_end().len() {
            let Some(cut) = text.get(..end) else { continue };
            assert_eq!(SpinWheel::from_json(cut).err(), Some(LoadError::Broken));
        }
        for broken in [
            "null",
            "[]",
            "{}",
            r#"{"version": 1}"#,
            r#"{"version": 1, "wheel": {"items": 3}}"#,
            r#"{"version": 0, "wheel": {"items": []}}"#,
            r#"{"version": "1", "wheel": {"items": []}}"#,
            r#"{"wheel": {"items": []}}"#,
        ] {
            assert_eq!(SpinWheel::from_json(broken).err(), Some(LoadError::Broken));
        }
        for newer in [
            r#"{"version": 2}"#,
            r#"{"version": 9, "wheel": {"items": []}}"#,
        ] {
            assert_eq!(
                SpinWheel::from_json(newer).err(),
                Some(LoadError::NewerVersion)
            );
        }
    }

    #[test]
    fn missing_optional_fields_have_defaults() {
        let w = load(
            r##"{"version": 1, "settings": {}, "wheel": {"items": [{"name": "a", "color": "#010203"}]}}"##,
        );
        assert_eq!(w.items(), [Item::new("a", Color::rgb(0x010203))]);
        assert_eq!(w.win_look(), WinLook::default());
    }

    #[test]
    fn one_bad_value_leaves_the_rest() {
        let item = |field: &str| {
            format!(
                r##"{{"version": 1, "settings": {{}}, "wheel": {{"items": [
                {{"name": "a", "color": "#e5484d"}}, {{"name": "b", "color": "#ffb224"{field}}}]}}}}"##
            )
        };
        assert!(!SpinWheel::from_json(&item("")).unwrap().repaired);
        for field in [
            r#""weight": -1"#,
            r#""weight": 1e999"#,
            r#""weight": "3""#,
            r#""weight": null"#,
            r#""enabled": 1"#,
            r#""font": 3"#,
            r#""font": {"family": "x", "weight": 0, "italic": false}"#,
            r#""font": {"family": "x", "weight": 1001, "italic": false}"#,
            r#""font": {"family": "x"}"#,
            r#""color_chosen": "yes""#,
            r#""text_size": 40"#,
            r#""text_size": 210"#,
            r#""text_size": 356"#,
            r#""text_size": 105"#,
            r#""text_size": 99.5"#,
            r#""text_size": -100"#,
            r#""text_size": "150""#,
            r#""text_size": null"#,
        ] {
            let w = repair(&item(&format!(", {field}")));
            assert_eq!(names(&w), ["a", "b"]);
            assert_eq!(w.items()[1], Item::new("b", Color::rgb(0xffb224)));
        }
        for color in ["red", "#12345", "#+12345", "#1234567", "#ééé"] {
            let text = item("").replace("#ffb224", color);
            let w = repair(&text.replace("}]}", r#", "color_chosen": true}]}"#));
            assert_eq!(names(&w), ["a", "b"]);
            assert!(!w.items()[1].color_chosen);
            assert_ne!(w.items()[0].color, w.items()[1].color);
        }
        for name in [r#""""#, r#"" \n ""#, "7", "null"] {
            let w = repair(&item("").replace(r#""b""#, name));
            assert_eq!(names(&w), ["a"]);
        }
        let w = load(&item("").replace(r#""b""#, r#"" b\n c ""#));
        assert_eq!(names(&w), ["a", "b c"]);
    }

    #[test]
    fn spin_settings_survive_and_fall_back_alone() {
        let look = |seconds, speed, slowdown| SpinLook {
            seconds: SpinSeconds::new(seconds).unwrap(),
            speed: SpinSpeed::new(speed).unwrap(),
            slowdown: Slowdown::new(slowdown).unwrap(),
        };
        for i in 0..19 {
            let look = look(2 + i, 1 + i % 10, 10 - i % 10);
            let mut w = SpinWheel::default();
            w.set_spin_look(look);
            assert_eq!(load(&w.to_json()).spin_look(), look);
        }
        let mut w = SpinWheel::with_names(["a"]);
        w.set_spin_look(look(19, 9, 3));
        let text = w.to_json();
        let change = |from: &str, to: &str| {
            assert!(text.contains(from), "{text}");
            text.replace(from, to)
        };
        let seconds = r#""spin_seconds": 19"#;
        for (from, key, expected) in [
            (seconds, "spin_seconds", look(5, 9, 3)),
            (r#""spin_speed": 9"#, "spin_speed", look(19, 7, 3)),
            (r#""spin_slowdown": 3"#, "spin_slowdown", look(19, 9, 8)),
        ] {
            for unusable in ["null", "2.5", r#""7""#] {
                let back = repair(&change(from, &format!(r#""{key}": {unusable}"#)));
                assert_eq!(back.spin_look(), expected);
            }
            assert_eq!(load(&change(from, r#""x": 1"#)).spin_look(), expected);
        }
        for (level, seconds_read) in [("0", 2), ("500", 20)] {
            let back = load(&change(seconds, &format!(r#""spin_seconds": {level}"#)));
            assert_eq!(back.spin_look(), look(seconds_read, 9, 3));
        }
    }

    #[test]
    fn unknown_settings_have_defaults() {
        let mut w = SpinWheel::with_names(["a", "b"]);
        w.set_after_win(AfterWin::Remove, T0);
        let look = WinLook {
            effect: WinEffect::Rays,
            amount: Amount::MAX,
            closes_by_itself: true,
            closes_after: CloseDelay::new(7).unwrap(),
        };
        w.set_win_look(look, Duration::ZERO);
        let default = WinLook::default();
        let text = w.to_json();
        let change = |from: &str, to: &str| {
            assert!(text.contains(from));
            let back = repair(&text.replace(from, to));
            assert_eq!(names(&back), ["a", "b"]);
            (back.after_win(), back.win_look())
        };
        let kept = AfterWin::Remove;
        let effect = default.effect;
        assert_eq!(change(r#""rays""#, "5"), (kept, WinLook { effect, ..look }));
        let amount = default.amount;
        let expected = (kept, WinLook { amount, ..look });
        for unusable in [r#""lots""#, "null", "2.5", "1e999", "[7]"] {
            let to = format!(r#""amount": {unusable}"#);
            assert_eq!(change(r#""amount": 10"#, &to), expected);
        }
        for (level, amount) in [("0", Amount::MIN), ("-3", Amount::MIN), ("99", Amount::MAX)] {
            let text = text.replace(r#""amount": 10"#, &format!(r#""amount": {level}"#));
            assert_eq!(load(&text).win_look(), WinLook { amount, ..look });
        }
        let closes_by_itself = default.closes_by_itself;
        assert_eq!(
            change(r#""closes_by_itself": true"#, r#""closes_by_itself": 0"#),
            (
                kept,
                WinLook {
                    closes_by_itself,
                    ..look
                }
            )
        );
        let closes_after = default.closes_after;
        assert_eq!(
            change(r#""closes_after": 7"#, r#""closes_after": "x""#),
            (
                kept,
                WinLook {
                    closes_after,
                    ..look
                }
            )
        );
        for (level, after) in [("0", CloseDelay::MIN), ("60", CloseDelay::MAX)] {
            let text = text.replace(
                r#""closes_after": 7"#,
                &format!(r#""closes_after": {level}"#),
            );
            assert_eq!(load(&text).win_look().closes_after, after);
        }
        assert_eq!(change(r#""remove""#, r#""burn""#), (AfterWin::Ask, look));
        assert_eq!(change(r#""settings""#, r#""x""#), (AfterWin::Ask, default));
    }

    #[test]
    fn effect_names_never_change() {
        for (effect, name) in [
            (WinEffect::None, "none"),
            (WinEffect::Confetti, "confetti"),
            (WinEffect::Fireworks, "fireworks"),
            (WinEffect::Rays, "rays"),
            (WinEffect::Lightning, "lightning"),
            (WinEffect::Random, "random"),
        ] {
            let mut w = SpinWheel::with_names(["a"]);
            let look = WinLook {
                effect,
                ..WinLook::default()
            };
            w.set_win_look(look, Duration::ZERO);
            let saved: Value = serde_json::from_str(&w.to_json()).unwrap();
            assert_eq!(saved["settings"]["effect"], name);
            let text = format!(
                r##"{{"version": 1, "settings": {{"effect": "{name}"}}, "wheel": {{"items":
                [{{"name": "a", "color": "#e5484d"}}], "removed": []}}}}"##
            );
            assert_eq!(load(&text).win_look().effect, effect);
        }
        assert_eq!(EFFECTS.len(), 6);
    }

    #[test]
    fn files_with_the_old_big_result_setting_load() {
        for big_result in ["true", "false", "3"] {
            let text = format!(
                r##"{{"version": 1, "settings": {{"after_win": "keep", "effect": "rays",
                "amount": 7, "big_result": {big_result}}}, "wheel": {{"items":
                [{{"name": "a", "color": "#e5484d"}}], "removed": []}}}}"##
            );
            let w = load(&text);
            assert_eq!(names(&w), ["a"]);
            assert_eq!(w.after_win(), AfterWin::Keep);
            assert_eq!(
                (w.win_look().effect, w.win_look().amount.level()),
                (WinEffect::Rays, 7)
            );
            assert!(!w.win_look().closes_by_itself);
        }
    }

    #[test]
    fn changed_names_are_saved_without_their_history() {
        let mut w = SpinWheel::with_names(["a", "b"]);
        assert!(w.rename_item(0, "x"));
        w.remove_item(0).unwrap();
        assert!(w.rename_item(1, "y"));
        let mut back = load(&w.to_json());
        assert_eq!(names(&back), ["y"]);
        assert_eq!(back.undo().unwrap().name, "x");
        assert!(!back.can_undo());
    }

    #[test]
    fn broken_places_keep_the_removed_items() {
        let text = used().to_json();
        let saved: Value = serde_json::from_str(&text).unwrap();
        for place in [
            json!(0),
            json!(-1),
            json!(6),
            json!(u64::MAX),
            json!("x"),
            Value::Null,
        ] {
            let mut changed = saved.clone();
            for removal in changed["wheel"]["removed"].as_array_mut().unwrap() {
                removal["place"] = place.clone();
            }
            let mut w = repair(&changed.to_string());
            assert_eq!(removals(&w), removals(&used()));
            while w.undo().is_some() {}
            let mut all = names(&w);
            all.sort_unstable();
            assert_eq!(all, ["a", "b", "c", "d", "e", "f"], "{place}");
        }
    }

    #[test]
    fn a_dropped_item_does_not_move_the_others() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        w.remove_item(2).unwrap();
        let mut w = repair(&w.to_json().replace(r#""a""#, r#""""#));
        w.undo().unwrap();
        assert_eq!(names(&w), ["b", "c", "d"]);
    }

    #[test]
    fn a_byte_order_mark_is_accepted() {
        let text = used().to_json();
        assert_eq!(load(&format!("\u{feff}{text}")).to_json(), text);
    }

    /// Compares sizes, so the speed of the machine does not matter.
    #[test]
    fn many_removals_are_quick() {
        let run = |count: u64| {
            let mut w = SpinWheel::with_names(["a", "b"]);
            w.history = (0..count)
                .map(|i| {
                    Step::Removal(Removal {
                        id: 2 + (i * 7) % count,
                        item: Item::new("x", Color::rgb(0)),
                        after_win: i % 2 == 0,
                    })
                })
                .collect();
            w.next_id = count + 2;
            w.order = (0..w.next_id).collect();
            let started = std::time::Instant::now();
            let text = w.to_json();
            assert_eq!(load(&text).to_json(), text);
            started.elapsed()
        };
        // Eight times as many take 64 times as long if the cost is quadratic.
        let times: Vec<_> = (0..3).map(|_| (run(12_500), run(100_000))).collect();
        let few = times.iter().map(|t| t.0).min().unwrap();
        let many = times.iter().map(|t| t.1).min().unwrap();
        assert!(many < few * 24, "{few:?} {many:?}");
    }

    #[test]
    fn items_added_after_a_reload_come_last() {
        let mut w = SpinWheel::with_names(["a", "b", "c"]);
        while w.remove_item(0).is_some() {}
        let mut w = load(&w.to_json());
        w.add_item("d").unwrap();
        while w.undo().is_some() {}
        assert_eq!(names(&w), ["a", "b", "c", "d"]);
    }

    #[test]
    fn neighbours_differ_when_an_item_is_dropped() {
        let [red, blue] = [0xe5484d, 0x3b82d6].map(Color::rgb);
        let items = [("a", red), ("b", blue), ("c", red), ("d", blue)];
        let w = SpinWheel::with_items(items.map(|(n, c)| Item::new(n, c)).into());
        let w = repair(&w.to_json().replace(r#""b""#, "0"));
        assert_ne!(w.items()[0].color, w.items()[1].color);
    }

    /// Replaces each value of the file in turn.
    #[test]
    fn junk_anywhere_does_not_panic() {
        fn paths(value: &Value, at: &str, out: &mut Vec<String>) {
            out.push(at.to_owned());
            match value {
                Value::Object(o) => o
                    .iter()
                    .for_each(|(k, v)| paths(v, &format!("{at}/{k}"), out)),
                Value::Array(a) => a
                    .iter()
                    .enumerate()
                    .for_each(|(i, v)| paths(v, &format!("{at}/{i}"), out)),
                _ => {}
            }
        }
        let saved: Value = serde_json::from_str(&used().to_json()).unwrap();
        let mut all = Vec::new();
        paths(&saved, "", &mut all);
        let mut loaded = 0;
        for path in &all {
            for junk in [
                json!(null),
                json!(-1),
                json!(1e300),
                json!(true),
                json!("x"),
                json!([[]]),
                json!({"name": 1}),
            ] {
                let mut changed = saved.clone();
                *changed.pointer_mut(path).unwrap() = junk;
                if let Ok(Loaded { mut wheel, .. }) = SpinWheel::from_json(&changed.to_string()) {
                    loaded += 1;
                    let whole = ["/wheel/items", "/wheel/removed"].contains(&path.as_str());
                    assert!(whole || wheel.items().len() + wheel.removals().count() >= 5);
                    load(&wheel.to_json());
                    while wheel.undo().is_some() {}
                    if wheel.can_spin() {
                        win(&mut wheel, T0, 1);
                    }
                }
            }
        }
        assert!(loaded > 300, "{loaded}");
    }
}
