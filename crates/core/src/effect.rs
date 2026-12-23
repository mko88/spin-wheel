use std::time::Duration;

use fastrand::Rng;

use crate::color::{Color, PALETTE};

/// Length of every effect.
pub const EFFECT_DURATION: Duration = Duration::from_secs(4);
/// Most particles any effect uses.
pub const MAX_PARTICLES: usize = 640;
/// Most layers any effect uses.
pub const MAX_LAYERS: usize = 8;

/// Start of the last firework burst; the others spread evenly before it.
const LAST_BURST: f64 = 2.4;
const BURST_LIFE: f64 = 1.2;

/// By amount, from 1 to 10.
const CONFETTI: [usize; 10] = [16, 32, 60, 100, 160, 220, 300, 400, 510, MAX_PARTICLES];
/// Bursts, and sparks in each. Three bursts leave no gap between them.
const FIREWORKS: [(usize, usize); 10] = [
    (3, 9),
    (3, 16),
    (3, 26),
    (4, 34),
    (5, 45),
    (5, 56),
    (6, 60),
    (6, 72),
    (7, 76),
    (7, 90),
];
/// Even, as two colours alternate.
const RAYS: [usize; 10] = [4, 6, 8, 10, 12, 14, 16, 18, 20, 22];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Confetti,
    Fireworks,
    /// Rotating sunburst.
    Rays,
}

/// How much of an effect to show, from 1 to 10.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Amount(u8);

impl Amount {
    pub const MIN: Self = Self(1);
    pub const MAX: Self = Self(10);

    /// `None` out of range.
    pub fn new(level: u8) -> Option<Self> {
        (Self::MIN.0..=Self::MAX.0)
            .contains(&level)
            .then_some(Self(level))
    }

    pub fn level(self) -> u8 {
        self.0
    }

    fn index(self) -> usize {
        usize::from(self.0 - 1)
    }
}

impl Default for Amount {
    fn default() -> Self {
        Self(5)
    }
}

/// The area effects are drawn on. Lengths are in units of its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    /// Width divided by height.
    pub aspect: f64,
    /// Where rays start.
    pub center: (f64, f64),
}

/// Lengths are in units of the stage height, y grows downwards, angles are
/// degrees clockwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub x: f64,
    pub y: f64,
    pub shape: Shape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Centred on the particle.
    Rect { width: f64, height: f64, angle: f64 },
    /// Centred on the particle.
    Dot { radius: f64 },
    /// Wedge with its tip on the particle, `spread` wide.
    Ray {
        length: f64,
        angle: f64,
        spread: f64,
    },
}

/// Particles that share a colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub color: Color,
    /// 0 to 1.
    pub opacity: f64,
}

#[derive(Clone, Debug)]
enum Motion {
    Fall {
        x: f64,
        delay: f64,
        speed: f64,
        sway: f64,
        phase: f64,
        size: f64,
        spin: f64,
    },
    Spark {
        x: f64,
        y: f64,
        start: f64,
        angle: f64,
        reach: f64,
        size: f64,
    },
    Ray {
        angle: f64,
        spread: f64,
    },
}

/// One run of an effect. The same seed gives the same run.
#[derive(Clone, Debug)]
pub struct Effect {
    kind: EffectKind,
    amount: Amount,
    /// With the layer each belongs to.
    motions: Vec<(usize, Motion)>,
}

impl Effect {
    pub fn new(kind: EffectKind, amount: Amount, seed: u64) -> Self {
        let mut rng = Rng::with_seed(seed);
        let motions = match kind {
            EffectKind::Confetti => (0..CONFETTI[amount.index()])
                .map(|i| (i % MAX_LAYERS, fall(&mut rng)))
                .collect(),
            EffectKind::Fireworks => {
                let (count, sparks) = FIREWORKS[amount.index()];
                let interval = LAST_BURST / (count - 1) as f64;
                (0..count)
                    .flat_map(|i| burst_sparks(i, i as f64 * interval, sparks, &mut rng))
                    .collect()
            }
            EffectKind::Rays => {
                let count = RAYS[amount.index()];
                let step = 360.0 / count as f64;
                let ray = |i| Motion::Ray {
                    angle: step * i as f64,
                    spread: step * 0.5,
                };
                (0..count).map(|i| (i % 2, ray(i))).collect()
            }
        };
        Self {
            kind,
            amount,
            motions,
        }
    }

    pub fn kind(&self) -> EffectKind {
        self.kind
    }

    /// At most [`MAX_LAYERS`].
    pub fn layers(&self) -> Vec<Layer> {
        let solid = |color| Layer {
            color,
            opacity: 1.0,
        };
        match self.kind {
            EffectKind::Confetti | EffectKind::Fireworks => {
                PALETTE.into_iter().take(MAX_LAYERS).map(solid).collect()
            }
            EffectKind::Rays => [0xffd54a, 0xffa726]
                .map(|rgb| Layer {
                    color: Color::rgb(rgb),
                    opacity: 0.35 + 0.05 * f64::from(self.amount.level()),
                })
                .to_vec(),
        }
    }

    /// Particles of one layer to draw `elapsed` after the start. Empty from
    /// [`EFFECT_DURATION`] on.
    pub fn particles(&self, layer: usize, elapsed: Duration, stage: Stage) -> Vec<Particle> {
        if elapsed >= EFFECT_DURATION {
            return Vec::new();
        }
        self.motions
            .iter()
            .filter(|(l, _)| *l == layer)
            .filter_map(|(_, motion)| motion.at(elapsed.as_secs_f64(), stage))
            .collect()
    }
}

fn between(rng: &mut Rng, low: f64, high: f64) -> f64 {
    low + (high - low) * rng.f64()
}

fn fall(rng: &mut Rng) -> Motion {
    Motion::Fall {
        x: rng.f64(),
        delay: between(rng, 0.0, 1.4),
        speed: between(rng, 0.45, 0.8),
        sway: between(rng, 0.01, 0.04),
        phase: between(rng, 0.0, 360.0),
        size: between(rng, 0.014, 0.024),
        spin: between(rng, 120.0, 400.0) * if rng.bool() { 1.0 } else { -1.0 },
    }
}

fn burst_sparks(burst: usize, start: f64, sparks: usize, rng: &mut Rng) -> Vec<(usize, Motion)> {
    let x = between(rng, 0.15, 0.85);
    let y = between(rng, 0.15, 0.55);
    let reach = between(rng, 0.2, 0.32);
    (0..sparks)
        .map(|i| {
            let motion = Motion::Spark {
                x,
                y,
                start,
                angle: 360.0 * (i as f64 + rng.f64()) / sparks as f64,
                reach: reach * between(rng, 0.45, 1.0),
                size: between(rng, 0.006, 0.011),
            };
            (burst % MAX_LAYERS, motion)
        })
        .collect()
}

impl Motion {
    fn at(&self, t: f64, stage: Stage) -> Option<Particle> {
        match *self {
            Self::Fall {
                x,
                delay,
                speed,
                sway,
                phase,
                size,
                spin,
            } => {
                let t = t - delay;
                let y = speed * t - 0.05;
                let turn = phase + spin * t;
                (t >= 0.0 && y <= 1.05).then(|| Particle {
                    x: x * stage.aspect + sway * (phase + 140.0 * t).to_radians().sin(),
                    y,
                    shape: Shape::Rect {
                        width: size * turn.to_radians().cos().abs().max(0.15),
                        height: size * 0.6,
                        angle: turn * 0.5,
                    },
                })
            }
            Self::Spark {
                x,
                y,
                start,
                angle,
                reach,
                size,
            } => {
                let t = t - start;
                let left = 1.0 - t / BURST_LIFE;
                let (sin, cos) = angle.to_radians().sin_cos();
                let distance = reach * stage.aspect.min(1.0) * (1.0 - (-4.0 * t).exp());
                (t >= 0.0 && left > 0.0).then_some(Particle {
                    x: x * stage.aspect + cos * distance,
                    y: y + sin * distance + 0.12 * t * t,
                    shape: Shape::Dot {
                        radius: size * left,
                    },
                })
            }
            Self::Ray { angle, spread } => {
                let end = EFFECT_DURATION.as_secs_f64();
                let grown = (t / 0.4).min((end - t) / 0.6).clamp(0.0, 1.0);
                (grown > 0.0).then(|| Particle {
                    x: stage.center.0,
                    y: stage.center.1,
                    shape: Shape::Ray {
                        length: stage.aspect.hypot(1.0) * 0.6 * grown,
                        angle: angle + 25.0 * t,
                        spread,
                    },
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [EffectKind; 3] = [
        EffectKind::Confetti,
        EffectKind::Fireworks,
        EffectKind::Rays,
    ];

    fn amounts() -> impl Iterator<Item = Amount> {
        (1..=10).map(|level| Amount::new(level).unwrap())
    }

    const STAGE: Stage = Stage {
        aspect: 1.6,
        center: (0.8, 0.45),
    };

    fn frame(effect: &Effect, ms: u64) -> Vec<Particle> {
        (0..MAX_LAYERS)
            .flat_map(|l| effect.particles(l, Duration::from_millis(ms), STAGE))
            .collect()
    }

    #[test]
    fn same_seed_same_frames() {
        for kind in KINDS {
            let run = |seed| {
                let e = Effect::new(kind, Amount::default(), seed);
                (0..40).map(|i| frame(&e, i * 100)).collect::<Vec<_>>()
            };
            assert_eq!(run(5), run(5));
            if kind != EffectKind::Rays {
                assert_ne!(run(5), run(6));
            }
        }
    }

    #[test]
    fn amounts_are_whole_numbers_from_1_to_10() {
        assert_eq!(Amount::default().level(), 5);
        for level in 0..=u8::MAX {
            let amount = Amount::new(level);
            assert_eq!(amount.is_some(), (1..=10).contains(&level));
            assert!(amount.is_none_or(|a| a.level() == level));
        }
    }

    #[test]
    fn every_amount_shows_visibly_more_than_the_one_before() {
        // Also on screen, not only in total.
        let drawn =
            |e: &Effect| -> usize { (0..4000).step_by(50).map(|ms| frame(e, ms).len()).sum() };
        for kind in KINDS {
            let runs: Vec<Effect> = amounts().map(|a| Effect::new(kind, a, 1)).collect();
            for pair in runs.windows(2) {
                let [less, more] = [&pair[0], &pair[1]];
                let (before, count) = (less.motions.len(), more.motions.len());
                // A tenth more, and at least two broad rays.
                assert!(count >= before + (before / 10).max(2), "{kind:?} {count}");
                assert!(drawn(more) > drawn(less), "{kind:?} {count}");
                let opacity = |e: &Effect| e.layers()[0].opacity;
                if kind == EffectKind::Rays {
                    assert!(opacity(more) > opacity(less));
                }
            }
            assert!(runs[9].motions.len() >= runs[0].motions.len() * 5);
        }
    }

    #[test]
    fn particles_and_layers_are_capped() {
        for kind in KINDS {
            for amount in amounts() {
                let e = Effect::new(kind, amount, 1);
                assert!(e.motions.len() <= 640);
                assert!(e.layers().len() <= 8);
                assert!(e.layers().iter().all(|l| (0.0..=1.0).contains(&l.opacity)));
                assert!(e.motions.iter().all(|(l, _)| *l < e.layers().len()));
                for ms in (0..5000).step_by(50) {
                    assert!(frame(&e, ms).len() <= e.motions.len());
                }
            }
        }
    }

    #[test]
    fn effects_play_for_seconds_and_fade_out_before_the_end() {
        assert!((2..=6).contains(&EFFECT_DURATION.as_secs()));
        let end = EFFECT_DURATION.as_millis() as u64;
        for kind in KINDS {
            for amount in amounts() {
                for seed in 0..50 {
                    let e = Effect::new(kind, amount, seed);
                    for ms in (500..2500).step_by(100) {
                        assert!(!frame(&e, ms).is_empty(), "{kind:?} {ms}");
                    }
                    for p in frame(&e, end - 1) {
                        let gone = match p.shape {
                            Shape::Rect { height, .. } => p.y - height > 1.0,
                            Shape::Dot { radius } => radius < 1e-3,
                            Shape::Ray { length, .. } => length < 0.01,
                        };
                        assert!(gone, "{kind:?} {p:?}");
                    }
                    assert!(frame(&e, end).is_empty());
                }
            }
        }
    }

    #[test]
    fn values_are_finite_on_any_stage() {
        for kind in KINDS {
            let e = Effect::new(kind, Amount::MAX, 3);
            for aspect in [0.0, 0.3, 1.0, 5.0] {
                let stage = Stage {
                    aspect,
                    center: (aspect / 2.0, 0.5),
                };
                for ms in (0..4000).step_by(40) {
                    for layer in 0..MAX_LAYERS {
                        for p in e.particles(layer, Duration::from_millis(ms), stage) {
                            let sizes = match p.shape {
                                Shape::Rect {
                                    width,
                                    height,
                                    angle,
                                } => [width, height, angle.abs()],
                                Shape::Dot { radius } => [radius, 0.0, 0.0],
                                Shape::Ray {
                                    length,
                                    angle,
                                    spread,
                                } => [length, angle, spread],
                            };
                            assert!(p.x.is_finite() && p.y.is_finite());
                            assert!(sizes.iter().all(|s| s.is_finite() && *s >= 0.0));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn at_most_three_bursts_start_in_any_second() {
        let e = Effect::new(EffectKind::Fireworks, Amount::MAX, 1);
        let mut starts: Vec<f64> = e
            .motions
            .iter()
            .map(|(_, m)| match m {
                Motion::Spark { start, .. } => *start,
                _ => unreachable!(),
            })
            .collect();
        starts.dedup();
        assert!(starts.len() > 3);
        assert!(starts.windows(4).all(|w| w[3] - w[0] > 1.0));
    }

    #[test]
    fn rays_turn_slowly_around_the_centre() {
        let e = Effect::new(EffectKind::Rays, Amount::default(), 1);
        let angles = |ms| -> Vec<f64> {
            frame(&e, ms)
                .iter()
                .map(|p| {
                    assert_eq!((p.x, p.y), STAGE.center);
                    match p.shape {
                        Shape::Ray { angle, .. } => angle,
                        _ => unreachable!(),
                    }
                })
                .collect()
        };
        for (a, b) in angles(1000).iter().zip(angles(2000)) {
            assert!((10.0..60.0).contains(&(b - a)), "{a} {b}");
        }
    }

    #[test]
    fn confetti_covers_the_width_at_varied_speeds() {
        for aspect in [0.6, 1.6, 3.0] {
            let stage = Stage { aspect, ..STAGE };
            let e = Effect::new(EffectKind::Confetti, Amount::default(), 2);
            // At 1.2 s, when most pieces have started and none has left.
            let pairs: Vec<(Particle, Particle)> = e
                .motions
                .iter()
                .filter_map(|(_, m)| Some((m.at(1.2, stage)?, m.at(1.25, stage)?)))
                .collect();
            assert!(pairs.len() > 120);
            let mut tenths = [false; 10];
            for (p, _) in &pairs {
                tenths[(p.x / aspect * 10.0).clamp(0.0, 9.0) as usize] = true;
            }
            assert_eq!(tenths, [true; 10], "{aspect}");
            let speeds = || pairs.iter().map(|(a, b)| (b.y - a.y) / 0.05);
            let (slowest, fastest) = (
                speeds().fold(f64::MAX, f64::min),
                speeds().fold(f64::MIN, f64::max),
            );
            assert!(slowest > 0.2 && fastest > slowest * 1.4);
        }
    }

    #[test]
    fn sparks_spread_out_and_sink() {
        let e = Effect::new(EffectKind::Fireworks, Amount::MIN, 1);
        let first = |ms| -> (f64, f64) {
            let sparks = e.particles(0, Duration::from_millis(ms), STAGE);
            assert_eq!(sparks.len(), FIREWORKS[0].1);
            let (low, high) = sparks
                .iter()
                .fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.x), h.max(p.x)));
            let y = sparks.iter().map(|p| p.y).sum::<f64>() / sparks.len() as f64;
            (high - low, y)
        };
        let ((_, start), (wide, _), (_, end)) = (first(0), first(300), first(1150));
        assert!(wide > 0.15, "{wide}");
        assert!(end - start > 0.08, "{start} {end}");
    }

    #[test]
    fn bursts_have_different_colours() {
        let e = Effect::new(EffectKind::Fireworks, Amount::default(), 1);
        let used = (0..MAX_LAYERS).filter(|l| e.motions.iter().any(|(m, _)| m == l));
        assert_eq!(used.count(), 5);
        let layers = e.layers();
        for (i, layer) in layers.iter().enumerate() {
            assert!(layers[..i].iter().all(|l| l.color != layer.color));
        }
    }
}
