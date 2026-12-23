use std::time::Duration;

use fastrand::Rng;

use crate::effect::{Amount, EFFECT_DURATION, Effect, EffectKind};
use crate::item::Item;
use crate::level::level;

/// Length of the big result's scale-in.
pub const POP_DURATION: Duration = Duration::from_millis(280);

/// Effect to play after a win.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WinEffect {
    None,
    #[default]
    Confetti,
    Fireworks,
    Rays,
    Lightning,
    /// One of the others each time.
    Random,
}

level! {
    /// Seconds until the big result closes by itself, from 1 to 10.
    CloseDelay, 1..=10, 4
}

/// How a win is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinLook {
    pub effect: WinEffect,
    pub amount: Amount,
    /// Close the big result after `closes_after`, unless a question is open.
    /// Otherwise it stays until it is dismissed.
    pub closes_by_itself: bool,
    pub closes_after: CloseDelay,
}

impl WinLook {
    /// `None` when it stays.
    pub(crate) fn closing(&self) -> Option<Duration> {
        let after = Duration::from_secs(self.closes_after.level().into());
        self.closes_by_itself.then_some(after)
    }
}

/// The large result over the wheel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BigResult<'a> {
    pub item: &'a Item,
    pub preview: bool,
    /// Scale-in factor, 1 when done.
    pub scale: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct Preview {
    /// Item to show while there is no winner.
    pub id: Option<u64>,
    /// Shown when there is neither.
    pub sample: Item,
}

#[derive(Clone, Debug)]
pub(crate) struct Celebration {
    big_result: bool,
    effect: Option<Effect>,
    preview: Option<Preview>,
    /// Length of a preview's big result.
    length: Duration,
    started: Duration,
}

impl Celebration {
    pub fn new(look: WinLook, preview: Option<Preview>, now: Duration, seed: u64) -> Self {
        let mut rng = Rng::with_seed(seed);
        let kinds = [
            EffectKind::Confetti,
            EffectKind::Fireworks,
            EffectKind::Rays,
            EffectKind::Lightning,
        ];
        let kind = match look.effect {
            WinEffect::None => None,
            WinEffect::Confetti => Some(EffectKind::Confetti),
            WinEffect::Fireworks => Some(EffectKind::Fireworks),
            WinEffect::Rays => Some(EffectKind::Rays),
            WinEffect::Lightning => Some(EffectKind::Lightning),
            WinEffect::Random => rng.choice(kinds),
        };
        Self {
            big_result: true,
            effect: kind.map(|k| Effect::new(k, look.amount, rng.u64(..))),
            preview,
            length: look.closing().unwrap_or(EFFECT_DURATION),
            started: now,
        }
    }

    pub fn elapsed(&self, now: Duration) -> Duration {
        now.saturating_sub(self.started)
    }

    pub fn effect(&self, now: Duration) -> Option<&Effect> {
        self.effect
            .as_ref()
            .filter(|effect| self.elapsed(now) < effect.duration())
    }

    pub fn has_big_result(&self) -> bool {
        self.big_result
    }

    /// The effect plays on.
    pub fn close_big_result(&mut self) {
        self.big_result = false;
    }

    pub fn stop_lightning(&mut self, now: Duration) {
        let elapsed = self.elapsed(now);
        if let Some(effect) = &mut self.effect {
            effect.stop_lightning(elapsed);
        }
    }

    pub fn is_showing(&self, now: Duration) -> bool {
        self.shows_big_result(now) || self.effect(now).is_some()
    }

    pub fn shows_big_result(&self, now: Duration) -> bool {
        self.big_result && (self.preview.is_none() || self.elapsed(now) < self.length)
    }

    /// When the big result of a preview closes.
    pub fn preview_end(&self) -> Option<Duration> {
        self.preview.is_some().then_some(self.started + self.length)
    }

    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    pub fn is_animating(&self, now: Duration) -> bool {
        self.effect(now).is_some() || (self.big_result && self.elapsed(now) < POP_DURATION)
    }

    /// Eases out past 1 and back.
    pub fn scale(&self, now: Duration) -> f64 {
        let t = self.elapsed(now).as_secs_f64() / POP_DURATION.as_secs_f64();
        if t >= 1.0 {
            return 1.0;
        }
        let back = t - 1.0;
        let eased = 1.0 + 2.7 * back.powi(3) + 1.7 * back.powi(2);
        0.4 + 0.6 * eased
    }

    /// Time until something stops moving or closes by itself.
    pub fn next_change(&self, now: Duration) -> Option<Duration> {
        let elapsed = self.elapsed(now);
        let pop = self.big_result.then_some(POP_DURATION);
        let effect = self.effect.as_ref().map(Effect::duration);
        let preview = self.preview.is_some().then_some(self.length);
        [pop, effect, preview]
            .into_iter()
            .flatten()
            .filter(|at| *at > elapsed)
            .min()
            .map(|at| at - elapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;

    const T0: Duration = Duration::from_secs(50);

    fn start(effect: WinEffect, closes: Option<u8>, preview: bool) -> Celebration {
        let look = WinLook {
            effect,
            closes_by_itself: closes.is_some(),
            closes_after: closes.and_then(CloseDelay::new).unwrap_or_default(),
            ..WinLook::default()
        };
        let item = preview.then(|| Preview {
            id: None,
            sample: Item::new("p", Color::rgb(0)),
        });
        Celebration::new(look, item, T0, 1)
    }

    #[test]
    fn defaults() {
        let look = WinLook::default();
        assert_eq!(look.effect, WinEffect::Confetti);
        assert_eq!(look.amount, Amount::default());
        assert!(!look.closes_by_itself);
        assert_eq!(look.closes_after.level(), 4);
    }

    #[test]
    fn random_uses_every_effect_and_repeats_for_a_seed() {
        let look = WinLook {
            effect: WinEffect::Random,
            ..WinLook::default()
        };
        let kind = |seed| {
            let c = Celebration::new(look, None, T0, seed);
            c.effect(T0).unwrap().kind()
        };
        let mut seen = [0; 4];
        for seed in 0..300 {
            assert_eq!(kind(seed), kind(seed));
            seen[kind(seed) as usize] += 1;
        }
        assert!(seen.iter().all(|n| *n > 60), "{seen:?}");
    }

    #[test]
    fn everything_comes_to_rest() {
        for effect in [
            WinEffect::None,
            WinEffect::Confetti,
            WinEffect::Fireworks,
            WinEffect::Rays,
            WinEffect::Lightning,
            WinEffect::Random,
        ] {
            for closes in [None, Some(1), Some(10)] {
                for preview in [true, false] {
                    let c = start(effect, closes, preview);
                    let length = Duration::from_secs(closes.unwrap_or(4).into());
                    let plays = match c.effect(T0).map(Effect::kind) {
                        None => 0,
                        Some(EffectKind::Fireworks) => 6,
                        Some(_) => 4,
                    };
                    let plays = Duration::from_secs(plays);
                    assert_eq!(c.effect(T0 + plays / 2).is_some(), !plays.is_zero());
                    let end = T0 + plays.max(length).max(POP_DURATION);
                    assert_eq!(c.effect(T0).is_some(), effect != WinEffect::None);
                    assert!(c.shows_big_result(T0));
                    assert!(!c.is_animating(end));
                    assert!(c.effect(end).is_none());
                    assert_eq!(c.next_change(end), None);
                    assert_eq!(c.shows_big_result(T0 + length), !preview);
                    // The reported times cover every change.
                    let mut now = T0;
                    while let Some(wait) = c.next_change(now) {
                        let before = now + wait - Duration::from_nanos(1);
                        assert_eq!(c.is_animating(now), c.is_animating(before));
                        assert_eq!(c.shows_big_result(now), c.shows_big_result(before));
                        now += wait;
                    }
                    assert!(!c.is_animating(now));
                    assert_eq!(c.shows_big_result(now), c.shows_big_result(end));
                }
            }
        }
    }

    #[test]
    fn pop_is_short_and_ends_at_full_size() {
        assert!((150..=400).contains(&POP_DURATION.as_millis()));
        let c = start(WinEffect::None, None, false);
        assert!((c.scale(T0) - 0.4).abs() < 1e-9);
        assert_eq!(c.scale(T0 + POP_DURATION), 1.0);
        for i in 0..=100 {
            let s = c.scale(T0 + POP_DURATION * i / 100);
            assert!((0.39..1.1).contains(&s), "{s}");
        }
    }
}
