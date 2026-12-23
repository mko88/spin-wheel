use std::time::Duration;

use fastrand::Rng;

use crate::color::{Color, PALETTE};

/// Length of every effect.
pub const EFFECT_DURATION: Duration = Duration::from_secs(4);
/// Most particles any effect uses.
pub const MAX_PARTICLES: usize = 320;
/// Most layers any effect uses.
pub const MAX_LAYERS: usize = 8;

/// Start of the last firework burst; the others spread evenly before it.
const LAST_BURST: f64 = 2.4;
const BURST_LIFE: f64 = 1.2;
const SPARKS: usize = 45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Confetti,
    Fireworks,
    /// Rotating sunburst.
    Rays,
}

/// How much of an effect to show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Amount {
    Subtle,
    #[default]
    Normal,
    Lots,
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
    /// With the layer each belongs to.
    motions: Vec<(usize, Motion)>,
}

impl Effect {
    pub fn new(kind: EffectKind, amount: Amount, seed: u64) -> Self {
        let mut rng = Rng::with_seed(seed);
        let pick = |subtle, normal, lots| match amount {
            Amount::Subtle => subtle,
            Amount::Normal => normal,
            Amount::Lots => lots,
        };
        let motions = match kind {
            EffectKind::Confetti => (0..pick(80, 160, MAX_PARTICLES))
                .map(|i| (i % MAX_LAYERS, fall(&mut rng)))
                .collect(),
            EffectKind::Fireworks => {
                let count = pick(3, 5, 7);
                let interval = LAST_BURST / (count - 1) as f64;
                (0..count)
                    .flat_map(|i| burst_sparks(i, i as f64 * interval, &mut rng))
                    .collect()
            }
            EffectKind::Rays => {
                let count = pick(8, 12, 16);
                let step = 360.0 / count as f64;
                let ray = |i| Motion::Ray {
                    angle: step * i as f64,
                    spread: step * 0.5,
                };
                (0..count).map(|i| (i % 2, ray(i))).collect()
            }
        };
        Self { kind, motions }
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
                    opacity: 0.6,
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

fn burst_sparks(burst: usize, start: f64, rng: &mut Rng) -> Vec<(usize, Motion)> {
    let x = between(rng, 0.15, 0.85);
    let y = between(rng, 0.15, 0.55);
    let reach = between(rng, 0.2, 0.32);
    (0..SPARKS)
        .map(|i| {
            let motion = Motion::Spark {
                x,
                y,
                start,
                angle: 360.0 * (i as f64 + rng.f64()) / SPARKS as f64,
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
    const AMOUNTS: [Amount; 3] = [Amount::Subtle, Amount::Normal, Amount::Lots];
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
                let e = Effect::new(kind, Amount::Normal, seed);
                (0..40).map(|i| frame(&e, i * 100)).collect::<Vec<_>>()
            };
            assert_eq!(run(5), run(5));
            if kind != EffectKind::Rays {
                assert_ne!(run(5), run(6));
            }
        }
    }

    #[test]
    fn counts_are_capped_and_grow_with_the_amount() {
        for kind in KINDS {
            let mut previous = 0;
            for amount in AMOUNTS {
                let e = Effect::new(kind, amount, 1);
                assert!(e.motions.len() > previous && e.motions.len() <= 320);
                previous = e.motions.len();
                assert!(e.layers().len() <= 8);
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
            for amount in AMOUNTS {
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
            let e = Effect::new(kind, Amount::Lots, 3);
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
        let e = Effect::new(EffectKind::Fireworks, Amount::Lots, 1);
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
}
