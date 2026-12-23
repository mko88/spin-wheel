use std::time::Duration;

use fastrand::Rng;

use crate::color::{Color, PALETTE};
use crate::fireworks::{Canvas, Fireworks};
use crate::level::level;
use crate::lightning::{Lightning, SHADE_FADE};

/// Length of every effect but fireworks.
pub const EFFECT_DURATION: Duration = Duration::from_secs(4);
/// Length of fireworks.
pub(crate) const FIREWORKS_DURATION: Duration = Duration::from_secs(6);
/// Most particles any effect draws in one frame.
pub const MAX_PARTICLES: usize = 640;
/// Most layers any effect uses.
pub const MAX_LAYERS: usize = 16;

/// By amount, from 1 to 10.
const CONFETTI: [usize; 10] = [16, 32, 60, 100, 160, 220, 300, 400, 510, MAX_PARTICLES];
/// Even, as two colours alternate.
const RAYS: [usize; 10] = [4, 6, 8, 10, 12, 14, 16, 18, 20, 22];

/// The motion of confetti follows canvas-confetti, see
/// `LICENSES/canvas-confetti.txt`. Its values are per frame.
const FPS: f64 = 60.0;
/// One pixel of the original, in stage heights.
const PIXEL: f64 = 1.0 / 480.0;
const GRAVITY: f64 = 3.0;
const TILT_SPEED: f64 = 0.1;
const CONFETTI_COLORS: usize = MAX_LAYERS / 2;
/// Share of the confetti that stays at the bottom.
const SETTLING: f64 = 0.55;
/// Length of the final fade, in seconds.
const FADE: f64 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Confetti,
    Fireworks,
    /// Rotating sunburst.
    Rays,
    /// Bolts that strike at the pointer.
    Lightning,
}

level! {
    /// How much of an effect to show, from 1 to 10.
    Amount, 1..=10, 5
}

impl Amount {
    pub(crate) fn index(self) -> usize {
        usize::from(self.level() - 1)
    }
}

/// The area effects are drawn on. Lengths are in units of its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    /// Width divided by height.
    pub aspect: f64,
    /// Centre of the wheel.
    pub center: (f64, f64),
    /// Radius of the wheel.
    pub radius: f64,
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
    /// Parallelogram with a corner on the particle, and its two sides.
    Flake { a: (f64, f64), b: (f64, f64) },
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
    Confetti(Confetti),
    Ray { angle: f64, spread: f64 },
}

#[derive(Clone, Debug)]
struct Confetti {
    /// Seconds.
    delay: f64,
    /// Share of the stage width.
    from: f64,
    /// Per frame, in pixels.
    velocity: (f64, f64),
    decay: f64,
    drift: f64,
    size: f64,
    wobble: f64,
    wobble_speed: f64,
    tilt: f64,
    /// Length of the tilting side.
    side: f64,
    /// Frame in which it comes to rest.
    lands: Option<f64>,
}

/// One run of an effect. The same seed gives the same run.
#[derive(Clone, Debug)]
pub struct Effect {
    kind: EffectKind,
    amount: Amount,
    /// With the colour each has.
    motions: Vec<(usize, Motion)>,
    light: Option<Light>,
    duration: Duration,
}

#[derive(Clone, Debug)]
enum Light {
    Fireworks(Fireworks),
    Lightning(Lightning),
}

impl Effect {
    pub fn new(kind: EffectKind, amount: Amount, seed: u64) -> Self {
        let mut rng = Rng::with_seed(seed);
        let motions = match kind {
            EffectKind::Confetti => (0..CONFETTI[amount.index()])
                .map(|i| {
                    let piece = Confetti::new(i, &mut rng);
                    (i % CONFETTI_COLORS, Motion::Confetti(piece))
                })
                .collect(),
            EffectKind::Fireworks | EffectKind::Lightning => Vec::new(),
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
            light: match kind {
                EffectKind::Fireworks => Some(Light::Fireworks(Fireworks::new(amount, &mut rng))),
                EffectKind::Lightning => Some(Light::Lightning(Lightning::new(amount, &mut rng))),
                EffectKind::Confetti | EffectKind::Rays => None,
            },
            duration: match kind {
                EffectKind::Fireworks => FIREWORKS_DURATION,
                _ => EFFECT_DURATION,
            },
        }
    }

    pub fn kind(&self) -> EffectKind {
        self.kind
    }

    /// After this, nothing is left of it.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Lightning strikes no more, and its shade fades out. Others play on.
    pub(crate) fn stop_lightning(&mut self, elapsed: Duration) {
        if let Some(Light::Lightning(lightning)) = &mut self.light {
            lightning.stop();
            self.duration = self.duration.min(elapsed + SHADE_FADE);
        }
    }

    /// At most [`MAX_LAYERS`]. None for light, see [`draw_light`](Self::draw_light).
    pub fn layers(&self) -> Vec<Layer> {
        let solid = |color| Layer {
            color,
            opacity: 1.0,
        };
        match self.kind {
            EffectKind::Confetti => {
                let fronts = PALETTE.into_iter().take(CONFETTI_COLORS);
                let backs = fronts.clone().map(Color::shade);
                backs.chain(fronts).map(solid).collect()
            }
            EffectKind::Fireworks | EffectKind::Lightning => Vec::new(),
            EffectKind::Rays => [0xffd54a, 0xffa726]
                .map(|rgb| Layer {
                    color: Color::rgb(rgb),
                    opacity: 0.35 + 0.05 * f64::from(self.amount.level()),
                })
                .to_vec(),
        }
    }

    /// Particles of one layer to draw `elapsed` after the start. Empty from
    /// [`duration`](Self::duration) on.
    pub fn particles(&self, layer: usize, elapsed: Duration, stage: Stage) -> Vec<Particle> {
        if elapsed >= self.duration() {
            return Vec::new();
        }
        let t = elapsed.as_secs_f64();
        let color = |layer: usize| match self.kind {
            EffectKind::Confetti => layer % CONFETTI_COLORS,
            _ => layer,
        };
        self.motions
            .iter()
            .filter(|(c, _)| *c == color(layer))
            .filter_map(|(_, motion)| motion.at(t, stage))
            .filter(|p| match p.shape {
                Shape::Flake { a, b } => {
                    let front = a.0 * b.1 - a.1 * b.0 >= 0.0;
                    front == (layer >= CONFETTI_COLORS)
                }
                Shape::Ray { .. } => true,
            })
            .collect()
    }

    /// Fades all layers out together, 1 to 0.
    pub fn opacity(&self, elapsed: Duration) -> f64 {
        match self.kind {
            EffectKind::Confetti => {
                let left = EFFECT_DURATION.saturating_sub(elapsed).as_secs_f64();
                (left / FADE).min(1.0)
            }
            _ => 1.0,
        }
    }

    /// Whether to draw it with [`draw_light`](Self::draw_light), not in layers.
    pub fn is_light(&self) -> bool {
        self.light.is_some()
    }

    /// Whether its light goes above the big result, with only
    /// [`draw_shade`](Self::draw_shade) behind it.
    pub fn is_in_front(&self) -> bool {
        self.kind == EffectKind::Lightning
    }

    /// Opacity of the shade behind the big result, 0 to 1.
    pub fn shade(&self, elapsed: Duration) -> f64 {
        if self.is_in_front() {
            Lightning::shade(elapsed.as_secs_f64(), self.duration.as_secs_f64())
        } else {
            0.0
        }
    }

    /// Fills `pixels` like [`draw_light`](Self::draw_light) with black that fades
    /// out at the edges. The same for every frame.
    pub fn draw_shade(width: usize, pixels: &mut [u8]) {
        Canvas::new(width, pixels).dim(1.0);
    }

    /// Fills `pixels`, rows of `width` premultiplied RGBA pixels, to be drawn
    /// over the whole stage. Colour with little or no alpha adds to what is
    /// behind; black with alpha dims it. Transparent from
    /// [`duration`](Self::duration) on.
    pub fn draw_light(&self, elapsed: Duration, stage: Stage, width: usize, pixels: &mut [u8]) {
        let t = elapsed.as_secs_f64();
        match &self.light {
            Some(light) if elapsed < self.duration() => match light {
                Light::Fireworks(fireworks) => fireworks.draw(t, stage, width, pixels),
                Light::Lightning(lightning) => lightning.draw(t, stage, width, pixels),
            },
            _ => pixels.fill(0),
        }
    }
}

pub(crate) fn between(rng: &mut Rng, low: f64, high: f64) -> f64 {
    low + (high - low) * rng.f64()
}

/// `count` places from `first` to `last`, evenly apart. One alone is first.
pub(crate) fn spread((first, last): (f64, f64), index: usize, count: usize) -> f64 {
    first + (last - first) * index as f64 / count.saturating_sub(1).max(1) as f64
}

impl Confetti {
    /// Bursts from both bottom corners, and between them a little later.
    fn new(index: usize, rng: &mut Rng) -> Self {
        // Place, angle, spread, start velocity, decay, size.
        let (from, angle, spread, start, decay, size) = match index % 10 {
            0 | 2 | 4 => (0.02, 60.0, 75.0, 48.0, 0.9, 1.0),
            1 | 3 | 5 => (0.98, 120.0, 75.0, 48.0, 0.9, 1.0),
            6 => (0.5, 90.0, 26.0, 55.0, 0.9, 1.0),
            7 => (0.5, 90.0, 60.0, 45.0, 0.9, 1.0),
            8 => (0.5, 90.0, 100.0, 45.0, 0.91, 0.8),
            _ => (0.5, 90.0, 120.0, 40.0, 0.92, 1.2),
        };
        let speed = start * between(rng, 0.5, 1.5);
        let angle: f64 = angle + spread * (rng.f64() - 0.5);
        let (sin, cos) = angle.to_radians().sin_cos();
        let mut piece = Self {
            delay: if from == 0.5 { 0.2 } else { 0.0 } + between(rng, 0.0, 0.08),
            from,
            velocity: (cos * speed, -sin * speed),
            decay,
            drift: between(rng, -0.5, 0.5),
            size: 10.0 * size,
            wobble: between(rng, 0.0, 10.0),
            wobble_speed: between(rng, 0.05, 0.15).min(0.11),
            tilt: between(rng, 0.25, 0.75) * std::f64::consts::PI,
            side: between(rng, 2.0, 3.0) * size,
            lands: None,
        };
        if rng.f64() < SETTLING {
            piece.lands = Some(piece.landing(between(rng, 0.965, 0.99)));
        }
        piece
    }

    /// Frames until it falls to the height `floor`.
    fn landing(&self, floor: f64) -> f64 {
        // At the top, the upward speed has dropped to that of the fall.
        let top = (GRAVITY / -self.velocity.1).ln() / self.decay.ln();
        let (mut low, mut high) = (top.max(0.0), 1000.0);
        for _ in 0..40 {
            let middle = (low + high) / 2.0;
            if self.way(middle).1 < floor {
                low = middle;
            } else {
                high = middle;
            }
        }
        high
    }

    /// Way to the side from the start, and height.
    fn way(&self, frame: f64) -> (f64, f64) {
        let thrown = (1.0 - self.decay.powf(frame)) / (1.0 - self.decay);
        (
            (self.velocity.0 * thrown + self.drift * frame) * PIXEL,
            1.02 + (self.velocity.1 * thrown + GRAVITY * frame) * PIXEL,
        )
    }

    fn at(&self, t: f64, stage: Stage) -> Option<Particle> {
        let frame = (t - self.delay) * FPS;
        if frame < 0.0 {
            return None;
        }
        let frame = self.lands.map_or(frame, |lands| frame.min(lands));
        let (x, y) = self.way(frame);
        let (turn_sin, turn_cos) = (self.wobble + self.wobble_speed * frame).sin_cos();
        let (tilt_sin, tilt_cos) = (self.tilt + TILT_SPEED * frame).sin_cos();
        let (size, side) = (self.size * PIXEL, self.side * PIXEL);
        (y < 1.05).then_some(Particle {
            x: self.from * stage.aspect + x,
            y,
            shape: Shape::Flake {
                a: (size * turn_cos, side * tilt_sin),
                b: (side * tilt_cos, size * turn_sin),
            },
        })
    }
}

impl Motion {
    fn at(&self, t: f64, stage: Stage) -> Option<Particle> {
        match *self {
            Self::Confetti(ref piece) => piece.at(t, stage),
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
pub(crate) mod tests {
    use super::*;

    const KINDS: [EffectKind; 4] = [
        EffectKind::Confetti,
        EffectKind::Fireworks,
        EffectKind::Rays,
        EffectKind::Lightning,
    ];

    pub fn amounts() -> impl Iterator<Item = Amount> {
        (1..=10).map(|level| Amount::new(level).unwrap())
    }

    const STAGE: Stage = Stage {
        aspect: 1.6,
        center: (0.8, 0.45),
        radius: 0.4,
    };

    fn count(effect: &Effect) -> usize {
        match &effect.light {
            Some(Light::Fireworks(fireworks)) => fireworks.count(),
            Some(Light::Lightning(lightning)) => lightning.count(),
            None => effect.motions.len(),
        }
    }

    fn light(effect: &Effect, ms: u64) -> Vec<u8> {
        let mut pixels = vec![9; 64 * 40 * 4];
        effect.draw_light(Duration::from_millis(ms), STAGE, 64, &mut pixels);
        pixels
    }

    fn frame(effect: &Effect, ms: u64) -> Vec<Particle> {
        (0..MAX_LAYERS)
            .flat_map(|l| effect.particles(l, Duration::from_millis(ms), STAGE))
            .collect()
    }

    #[test]
    fn spread_covers_the_range() {
        let places = |count| {
            (0..count)
                .map(|i| spread((1.0, 3.0), i, count))
                .collect::<Vec<_>>()
        };
        assert!(places(0).is_empty());
        assert_eq!(places(1), [1.0]);
        assert_eq!(places(2), [1.0, 3.0]);
        assert_eq!(places(5), [1.0, 1.5, 2.0, 2.5, 3.0]);
    }

    #[test]
    fn same_seed_same_frames() {
        for kind in KINDS {
            let run = |seed| {
                let e = Effect::new(kind, Amount::default(), seed);
                (0..40)
                    .map(|i| (frame(&e, i * 100), light(&e, i * 100)))
                    .collect::<Vec<_>>()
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
        for kind in KINDS {
            let runs: Vec<Effect> = amounts().map(|a| Effect::new(kind, a, 1)).collect();
            for pair in runs.windows(2) {
                let [less, more] = [&pair[0], &pair[1]];
                // A tenth more, and at least two broad rays.
                let before = count(less);
                assert!(count(more) >= before + (before / 10).max(2), "{kind:?}");
                // Also on screen, not only in total.
                let drawn = |e: &Effect| -> usize {
                    (0..4000).step_by(50).map(|ms| frame(e, ms).len()).sum()
                };
                assert!(more.is_light() || drawn(more) > drawn(less), "{kind:?}");
                if kind == EffectKind::Rays {
                    assert!(more.layers()[0].opacity > less.layers()[0].opacity);
                }
            }
            assert!(count(&runs[9]) >= count(&runs[0]) * 5);
        }
    }

    #[test]
    fn particles_and_layers_are_capped() {
        for kind in KINDS {
            for amount in amounts() {
                let e = Effect::new(kind, amount, 1);
                let layers = e.layers();
                let most = match &e.light {
                    Some(Light::Fireworks(f)) => f.most_at_once(),
                    _ => count(&e),
                };
                assert!(most <= 640 && layers.len() <= 16, "{kind:?} {most}");
                assert!(layers.iter().all(|l| (0.0..=1.0).contains(&l.opacity)));
                assert_eq!(e.is_light(), layers.is_empty());
                for ms in (0..5000).step_by(50) {
                    let drawn: usize = (0..layers.len())
                        .map(|l| e.particles(l, Duration::from_millis(ms), STAGE).len())
                        .sum();
                    assert!(drawn <= e.motions.len());
                    assert_eq!(drawn, frame(&e, ms).len());
                }
            }
        }
    }

    #[test]
    fn effects_play_for_seconds_and_fade_out_before_the_end() {
        assert!((2..=6).contains(&EFFECT_DURATION.as_secs()));
        for kind in KINDS {
            for amount in amounts() {
                for seed in 0..20 {
                    let e = Effect::new(kind, amount, seed);
                    assert!((2..=6).contains(&e.duration().as_secs()));
                    let end = e.duration().as_millis() as u64;
                    if e.is_light() {
                        assert!(light(&e, 1000).iter().any(|c| *c > 0));
                        assert!(light(&e, end).iter().all(|c| *c == 0));
                        continue;
                    }
                    for ms in (100..3400).step_by(100) {
                        assert!(!frame(&e, ms).is_empty(), "{kind:?} {ms}");
                        assert_eq!(e.opacity(Duration::from_millis(ms)), 1.0);
                    }
                    let last = Duration::from_millis(end - 1);
                    for p in frame(&e, end - 1) {
                        let gone = match p.shape {
                            Shape::Ray { length, .. } => length < 0.01,
                            Shape::Flake { .. } => e.opacity(last) < 0.01,
                        };
                        assert!(gone, "{kind:?} {p:?}");
                    }
                    assert!(frame(&e, end).is_empty());
                    assert!(e.opacity(Duration::from_millis(end + 500)) >= 0.0);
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
                    radius: aspect / 3.0,
                };
                for ms in (0..4000).step_by(40) {
                    for layer in 0..MAX_LAYERS {
                        for p in e.particles(layer, Duration::from_millis(ms), stage) {
                            let sizes = match p.shape {
                                Shape::Flake { a, b } => [a.0.hypot(a.1), b.0.hypot(b.1), 0.0],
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

    fn pieces(aspect: f64, seed: u64) -> (Vec<Confetti>, Stage) {
        let e = Effect::new(EffectKind::Confetti, Amount::MAX, seed);
        let pieces = e.motions.into_iter().map(|(_, m)| match m {
            Motion::Confetti(piece) => piece,
            Motion::Ray { .. } => unreachable!(),
        });
        (pieces.collect(), Stage { aspect, ..STAGE })
    }

    #[test]
    fn confetti_pops_up_from_the_bottom() {
        let (pieces, stage) = pieces(1.6, 1);
        for piece in &pieces {
            assert!(piece.delay < 0.3);
            assert!(piece.way(0.0).1 > 1.0);
        }
        // From the left, the right and the middle.
        let near = |x: f64| {
            let at = |p: &&Confetti| (p.from - x).abs() < 0.05;
            pieces.iter().filter(at).count()
        };
        assert!([0.0, 0.5, 1.0].iter().all(|x| near(*x) > 100));
        // Most of the way up within half a second.
        let height = |t: f64| {
            let shown = pieces.iter().filter_map(|p| p.at(t, stage));
            shown.map(|p| 1.0 - p.y).sum::<f64>() / pieces.len() as f64
        };
        assert!(height(0.4) > 0.4, "{}", height(0.4));
        assert!(height(0.4) > height(0.1) && height(0.6) > height(2.0));
    }

    #[test]
    fn some_confetti_leaves_some_returns_and_some_stays() {
        for aspect in [0.7, 1.6, 2.4] {
            for seed in 0..5 {
                let (pieces, stage) = pieces(aspect, seed);
                let (mut back, mut aside, mut fell, mut stayed) = (0, 0, 0, 0);
                for piece in &pieces {
                    let path: Vec<Option<Particle>> = (0..80)
                        .map(|i| piece.at(f64::from(i) * 0.05, stage))
                        .collect();
                    let above = path.iter().rposition(|p| p.is_some_and(|p| p.y < -0.03));
                    let seen =
                        |p: &Particle| (0.0..1.0).contains(&p.y) && (0.0..aspect).contains(&p.x);
                    let returns = above.is_some_and(|i| path[i..].iter().flatten().any(seen));
                    back += u32::from(returns);
                    let outside = |p: &Particle| p.x < -0.03 || p.x > aspect + 0.03;
                    aside += u32::from(path.iter().flatten().any(outside));
                    match path[79] {
                        None => fell += 1,
                        Some(p) if path[70] == Some(p) && seen(&p) => {
                            assert!(p.y > 0.95);
                            stayed += 1;
                        }
                        Some(_) => {}
                    }
                }
                let all = [back, aside, fell, stayed];
                assert!(all.iter().all(|n| *n >= 10), "{aspect} {seed} {all:?}");
                // A good part of all 640.
                assert!(stayed > 150, "{aspect} {seed} {all:?}");
            }
        }
    }

    #[test]
    fn confetti_moves_like_the_original() {
        let (pieces, _) = pieces(1.6, 3);
        for piece in &pieces[..20] {
            let (mut x, mut y) = (0.0, 0.0);
            let mut velocity = piece.velocity;
            for frame in 0..100 {
                let way = piece.way(f64::from(frame));
                assert!((way.0 - x * PIXEL).abs() < 1e-9);
                assert!((way.1 - 1.02 - y * PIXEL).abs() < 1e-9);
                x += velocity.0 + piece.drift;
                y += velocity.1 + GRAVITY;
                velocity = (velocity.0 * piece.decay, velocity.1 * piece.decay);
            }
        }
    }

    #[test]
    fn flakes_flip_to_a_darker_side() {
        let e = Effect::new(EffectKind::Confetti, Amount::MAX, 2);
        let layers = e.layers();
        assert_eq!(layers.len(), 16);
        for (back, front) in layers.iter().zip(&layers[CONFETTI_COLORS..]) {
            assert!(back.color.contrast(Color::rgb(0)) < front.color.contrast(Color::rgb(0)));
        }
        let at = Duration::from_millis(900);
        for layer in 0..CONFETTI_COLORS {
            assert!(!e.particles(layer, at, STAGE).is_empty());
            assert!(!e.particles(layer + CONFETTI_COLORS, at, STAGE).is_empty());
        }
        for layer in 0..16 {
            for p in e.particles(layer, at, STAGE) {
                let Shape::Flake { a, b } = p.shape else {
                    unreachable!()
                };
                // The bright side is the one that turns clockwise from a to b.
                assert_eq!(a.0 * b.1 - a.1 * b.0 >= 0.0, layer >= 8);
            }
        }
        let (pieces, stage) = pieces(1.6, 2);
        let side = |t: f64| match pieces[0].at(t, stage).unwrap().shape {
            Shape::Flake { a, b } => a.0 * b.1 - a.1 * b.0 > 0.0,
            Shape::Ray { .. } => unreachable!(),
        };
        let sides: Vec<bool> = (10..60).map(|i| side(f64::from(i) * 0.03)).collect();
        assert!(sides.contains(&true) && sides.contains(&false));
    }
}
