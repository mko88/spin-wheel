//! Lightning drawn as light: bolts strike the winning slice at the pointer,
//! then arcs crackle around the rim.

use std::time::Duration;

use fastrand::Rng;

use crate::effect::{Amount, Stage, between, spread};
use crate::fireworks::{Canvas, DIM, Rgb, Spark, draw_sparks};

type Point = (f64, f64);

/// Bolts, branches and sparks of each, and arcs, by amount.
const COUNTS: [(usize, usize, usize, usize); 10] = [
    (2, 1, 6, 3),
    (2, 4, 16, 16),
    (3, 4, 16, 18),
    (3, 7, 22, 38),
    (4, 7, 22, 41),
    (4, 10, 28, 66),
    (5, 10, 28, 69),
    (5, 13, 34, 98),
    (6, 13, 34, 101),
    (7, 14, 36, 112),
];
/// First and last strike, in seconds. Seven are over a third of a second
/// apart, so at most three start in any second.
const STRIKES: (f64, f64) = (0.25, 2.6);
/// First and last start of an arc.
const ARCS: (f64, f64) = (0.4, 3.3);
const ARC_LENGTH: f64 = 0.5;
/// Seconds that a bolt takes down, and then to fade.
const DOWN: f64 = 0.08;
const FADE: f64 = 0.6;
/// Time that the shade takes to come, and to go.
pub(crate) const SHADE_FADE: Duration = Duration::from_millis(300);
/// Place of the strikes, in disc radii from its centre.
const IMPACT: f64 = 0.9;
const BLUE: Rgb = [110.0, 150.0, 255.0];
const VIOLET: Rgb = [170.0, 120.0, 255.0];

/// A jagged line from (0, 0) to (1, 0), sideways in shares of its length.
#[derive(Clone, Debug)]
struct Jagged(Vec<f64>);

#[derive(Clone, Debug)]
struct Branch {
    /// Place on the bolt, 0 to 1.
    from: f64,
    /// Seen from the direction of the bolt.
    angle: f64,
    /// Share of the length of the bolt.
    length: f64,
    line: Jagged,
}

#[derive(Clone, Debug)]
struct Bolt {
    /// Seconds.
    at: f64,
    /// Its start, sideways from the impact.
    from: f64,
    color: Rgb,
    line: Jagged,
    branches: Vec<Branch>,
    sparks: Vec<Spark>,
}

#[derive(Clone, Debug)]
struct Arc {
    at: f64,
    /// Radians.
    start: f64,
    sweep: f64,
    line: Jagged,
}

#[derive(Clone, Debug)]
pub(crate) struct Lightning {
    bolts: Vec<Bolt>,
    arcs: Vec<Arc>,
}

impl Jagged {
    /// `rough` is the largest detour of the first halving.
    fn new(halvings: u32, rough: f64, rng: &mut Rng) -> Self {
        let mut line = vec![0.0, 0.0];
        let mut rough = rough;
        for _ in 0..halvings {
            let mut finer = Vec::with_capacity(line.len() * 2);
            for pair in line.windows(2) {
                finer.push(pair[0]);
                finer.push((pair[0] + pair[1]) / 2.0 + between(rng, -rough, rough));
            }
            finer.push(0.0);
            line = finer;
            rough *= 0.55;
        }
        Self(line)
    }

    /// Sideways at a share of the way.
    fn at(&self, share: f64) -> f64 {
        let last = self.0.len() - 1;
        let place = share.clamp(0.0, 1.0) * last as f64;
        let before = (place as usize).min(last - 1);
        let part = place - before as f64;
        self.0[before] * (1.0 - part) + self.0[before + 1] * part
    }

    fn between(&self, a: Point, b: Point, share: f64) -> Point {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let side = self.at(share);
        (a.0 + dx * share - dy * side, a.1 + dy * share + dx * side)
    }
}

impl Lightning {
    pub fn new(amount: Amount, rng: &mut Rng) -> Self {
        let (bolts, branches, sparks, arcs) = COUNTS[amount.index()];
        let side = if rng.bool() { 1.0 } else { -1.0 };
        let bolts = (0..bolts)
            .map(|i| {
                let side = if i % 2 == 0 { side } else { -side };
                Bolt {
                    at: spread(STRIKES, i, bolts),
                    from: side * between(rng, 0.05, 0.4),
                    color: if i % 2 == 0 { BLUE } else { VIOLET },
                    line: Jagged::new(6, 0.09, rng),
                    branches: (0..branches).map(|_| Branch::new(rng)).collect(),
                    sparks: (0..sparks)
                        .map(|s| {
                            let turn = (s as f64 + rng.f64()) / sparks as f64;
                            Spark::new(turn, 0.6, BLUE, rng)
                        })
                        .collect(),
                }
            })
            .collect();
        // Every next arc is far from the one before.
        let first = rng.f64();
        let arcs = (0..arcs)
            .map(|i| Arc {
                at: spread(ARCS, i, arcs),
                start: (first + 0.618 * i as f64).fract() * std::f64::consts::TAU,
                sweep: between(rng, 0.15, 0.4),
                line: Jagged::new(4, 0.16, rng),
            })
            .collect();
        Self { bolts, arcs }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        let parts = |b: &Bolt| 1 + b.branches.len() + b.sparks.len();
        self.arcs.len() + self.bolts.iter().map(parts).sum::<usize>()
    }

    /// Leaves no light.
    pub fn stop(&mut self) {
        self.bolts.clear();
        self.arcs.clear();
    }

    /// How dark it is behind the light that ends at `end`, 0 to 1.
    pub fn shade(t: f64, end: f64) -> f64 {
        let fade = SHADE_FADE.as_secs_f64();
        DIM * (t / fade).min((end - t) / fade).clamp(0.0, 1.0)
    }

    /// Like [`Fireworks::draw`](crate::fireworks::Fireworks::draw), without the
    /// dimming.
    pub fn draw(&self, t: f64, stage: Stage, width: usize, pixels: &mut [u8]) {
        pixels.fill(0);
        let mut canvas = Canvas::new(width, pixels);
        for arc in &self.arcs {
            arc.draw(t - arc.at, stage, &mut canvas);
        }
        for bolt in &self.bolts {
            bolt.draw(t - bolt.at, stage, &mut canvas);
        }
    }
}

impl Branch {
    fn new(rng: &mut Rng) -> Self {
        let side = if rng.bool() { 1.0 } else { -1.0 };
        Self {
            from: between(rng, 0.15, 0.8),
            angle: side * between(rng, 0.4, 0.9),
            length: between(rng, 0.12, 0.3),
            line: Jagged::new(4, 0.12, rng),
        }
    }
}

impl Bolt {
    fn ends(&self, stage: Stage) -> (Point, Point) {
        let impact = (stage.center.0 + stage.radius * IMPACT, stage.center.1);
        let from = (impact.0 + self.from).clamp(0.02, (stage.aspect - 0.02).max(0.02));
        ((from, -0.03), impact)
    }

    /// Full brightness on the way down, then an even fade.
    fn light(since: f64) -> f64 {
        let left = 1.0 - ((since - DOWN) / FADE).max(0.0);
        if since < 0.0 {
            0.0
        } else {
            left.max(0.0).powi(2)
        }
    }

    fn draw(&self, since: f64, stage: Stage, canvas: &mut Canvas) {
        if since < 0.0 {
            return;
        }
        let light = Self::light(since);
        let (top, impact) = self.ends(stage);
        let down = (since / DOWN).min(1.0);
        if light > 0.0 {
            canvas.line(0.026, 0.0065, self.color, light, down, |share| {
                self.line.between(top, impact, share)
            });
            let (dx, dy) = (impact.0 - top.0, impact.1 - top.1);
            for branch in self.branches.iter().filter(|b| b.from <= down) {
                let from = self.line.between(top, impact, branch.from);
                let (sin, cos) = branch.angle.sin_cos();
                let to = (
                    from.0 + (dx * cos - dy * sin) * branch.length,
                    from.1 + (dx * sin + dy * cos) * branch.length,
                );
                canvas.line(0.016, 0.004, self.color, light * 0.6, 1.0, |share| {
                    branch.line.between(from, to, share)
                });
            }
        }
        if since >= DOWN {
            canvas.glow(
                impact.0,
                impact.1,
                0.13,
                self.color,
                0.6 * light,
                0.7 * light,
            );
            draw_sparks(&self.sparks, impact, since - DOWN, stage, canvas);
        }
    }
}

impl Arc {
    fn draw(&self, since: f64, stage: Stage, canvas: &mut Canvas) {
        if !(0.0..ARC_LENGTH).contains(&since) {
            return;
        }
        let light = (since / ARC_LENGTH * std::f64::consts::PI).sin().powi(2);
        canvas.line(0.014, 0.0035, BLUE, light * 0.8, 1.0, |share| {
            let (sin, cos) = (self.start + self.sweep * share).sin_cos();
            let radius = stage.radius * (1.0 + self.line.at(share) * self.sweep);
            (stage.center.0 + cos * radius, stage.center.1 + sin * radius)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::tests::amounts;
    use crate::effect::{EFFECT_DURATION, Effect};

    const STAGE: Stage = Stage {
        aspect: 1.5,
        center: (0.75, 0.5),
        radius: 0.45,
    };
    const SIZE: (usize, usize) = (300, 200);

    fn lightning(level: u8, seed: u64) -> Lightning {
        Lightning::new(Amount::new(level).unwrap(), &mut Rng::with_seed(seed))
    }

    fn frame_on(l: &Lightning, t: f64, stage: Stage) -> Vec<[u8; 4]> {
        let mut pixels = vec![7; SIZE.0 * SIZE.1 * 4];
        l.draw(t, stage, SIZE.0, &mut pixels);
        pixels.as_chunks().0.to_vec()
    }

    fn frame(l: &Lightning, t: f64) -> Vec<[u8; 4]> {
        frame_on(l, t, STAGE)
    }

    fn light(p: &[u8; 4]) -> u32 {
        p[..3].iter().map(|c| u32::from(*c)).sum()
    }

    fn total(frame: &[[u8; 4]]) -> u64 {
        frame.iter().map(|p| u64::from(light(p))).sum()
    }

    fn pixel(frame: &[[u8; 4]], (x, y): Point) -> [u8; 4] {
        let at = |v: f64| (v * SIZE.1 as f64) as usize;
        frame[at(y) * SIZE.0 + at(x)]
    }

    #[test]
    fn bolts_come_from_the_top_and_strike_at_the_pointer() {
        for seed in 0..20 {
            for (aspect, center, radius) in [(1.5, (0.75, 0.5), 0.45), (1.5, (0.6, 0.4), 0.3)] {
                let stage = Stage {
                    aspect,
                    center,
                    radius,
                };
                let mut l = lightning(10, seed);
                l.arcs.clear();
                let impact = (center.0 + radius * 0.9, center.1);
                let first = l.bolts[0].at;
                assert!(
                    frame_on(&l, first - 0.01, stage)
                        .iter()
                        .all(|p| light(p) == 0)
                );
                // Half way down.
                let picture = frame_on(&l, first + DOWN / 2.0, stage);
                assert_eq!(light(&pixel(&picture, impact)), 0);
                assert!(picture[..SIZE.0].iter().any(|p| light(p) > 400));
                for bolt in &l.bolts {
                    let picture = frame_on(&l, bolt.at + DOWN + 0.01, stage);
                    assert!(light(&pixel(&picture, impact)) > 700, "{seed}");
                    // Every row down to the impact is lit.
                    let rows = (center.1 * SIZE.1 as f64) as usize;
                    for row in picture.chunks(SIZE.0).take(rows) {
                        assert!(row.iter().any(|p| light(p) > 350), "{seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_bolt_fades_without_flicker() {
        for seed in 0..10 {
            let mut l = lightning(10, seed);
            l.arcs.clear();
            l.bolts.truncate(1);
            l.bolts[0].sparks.clear();
            let at = l.bolts[0].at + DOWN;
            let lights: Vec<u64> = (0..45)
                .map(|i| total(&frame(&l, at + f64::from(i) / 60.0)))
                .collect();
            assert!(lights.is_sorted_by(|a, b| a >= b), "{lights:?}");
            assert!(
                lights[0] > 0 && lights[20] > 0 && lights[44] == 0,
                "{lights:?}"
            );
        }
    }

    #[test]
    fn an_impact_glows_and_throws_sparks() {
        let mut l = lightning(5, 1);
        l.arcs.clear();
        l.bolts.truncate(1);
        let impact = l.bolts[0].ends(STAGE).1;
        // Below the impact, where neither the bolt nor a branch is.
        let below = |f: &[[u8; 4]]| {
            let rows = ((impact.1 + 0.05) * SIZE.1 as f64) as usize;
            total(&f[rows * SIZE.0..])
        };
        let t = l.bolts[0].at + DOWN + 0.3;
        let with = below(&frame(&l, t));
        l.bolts[0].sparks.clear();
        let without = below(&frame(&l, t));
        assert!(without > 0 && with > without + 2000, "{with} {without}");
    }

    #[test]
    fn branches_leave_the_bolt() {
        for level in [1, 5, 10] {
            for seed in 0..10 {
                let mut l = lightning(level, seed);
                l.arcs.clear();
                l.bolts.truncate(1);
                l.bolts[0].sparks.clear();
                let t = l.bolts[0].at + DOWN + 0.01;
                let with = frame(&l, t);
                let count = l.bolts[0].branches.len();
                l.bolts[0].branches.clear();
                let without = frame(&l, t);
                let pairs = with.iter().zip(&without);
                let added = pairs.filter(|(a, b)| light(a) > light(b) + 150).count();
                assert!(added > 15 * count, "{level} {seed} {added}");
            }
        }
    }

    #[test]
    fn arcs_run_along_the_rim() {
        let mut l = lightning(10, 2);
        l.bolts.clear();
        let mut quarters = [false; 4];
        for i in 0..40 {
            let picture = frame(&l, f64::from(i) * 0.1);
            for (at, _) in picture.iter().enumerate().filter(|(_, p)| light(p) > 60) {
                let at_height = |v: usize| (v as f64 + 0.5) / SIZE.1 as f64;
                let x = at_height(at % SIZE.0) - STAGE.center.0;
                let y = at_height(at / SIZE.0) - STAGE.center.1;
                assert!((x.hypot(y) - STAGE.radius).abs() < 0.07, "{x} {y}");
                quarters[usize::from(x > 0.0) * 2 + usize::from(y > 0.0)] = true;
            }
        }
        assert_eq!(quarters, [true; 4]);
        // Each fades in and out once.
        l.arcs.truncate(1);
        let lights: Vec<u64> = (0..=30)
            .map(|i| total(&frame(&l, l.arcs[0].at + f64::from(i) / 60.0)))
            .collect();
        let peak = (0..31).max_by_key(|i| lights[*i]).unwrap();
        assert!((12..=18).contains(&peak), "{lights:?}");
        // Rounding of single pixels aside.
        let steady = |a: u64, b: u64| b + b / 50 + 20 >= a;
        assert!(lights[..=peak].windows(2).all(|w| steady(w[0], w[1])));
        assert!(lights[peak..].windows(2).all(|w| steady(w[1], w[0])));
    }

    #[test]
    fn at_most_three_strikes_start_in_any_second_and_stay_local() {
        for amount in amounts() {
            let l = Lightning::new(amount, &mut Rng::with_seed(1));
            for four in l.bolts.windows(4) {
                assert!(four[3].at - four[0].at > 1.0);
            }
            for i in 0..240 {
                let picture = frame(&l, f64::from(i) / 60.0);
                let bright = picture.iter().filter(|p| light(p) > 250).count();
                assert!(bright * 8 < picture.len(), "{amount:?} {i} {bright}");
            }
        }
    }

    #[test]
    fn something_crackles_until_it_ends() {
        for level in [1, 5, 10] {
            for seed in 0..10 {
                let l = lightning(level, seed);
                let dark = (6..36)
                    .filter(|i| total(&frame(&l, f64::from(*i) * 0.1)) == 0)
                    .count();
                assert!(
                    dark <= if level == 1 { 14 } else { 0 },
                    "{level} {seed} {dark}"
                );
                assert!(frame(&l, 3.999).iter().all(|p| *p == [0; 4]));
            }
        }
    }

    #[test]
    fn dims_gently_and_softly() {
        let mut l = lightning(10, 1);
        l.bolts.clear();
        l.arcs.clear();
        let mut shade = vec![7; SIZE.0 * SIZE.1 * 4];
        Effect::draw_shade(SIZE.0, &mut shade);
        let shaded = |t| {
            // The light itself does not darken anything.
            assert!(frame(&l, t).iter().all(|p| *p == [0; 4]));
            let strength = Lightning::shade(t, EFFECT_DURATION.as_secs_f64());
            let pixels = shade.as_chunks().0.iter();
            let faded = |p: &[u8; 4]| p.map(|v| (f64::from(v) * strength) as u8);
            pixels.map(faded).collect::<Vec<[u8; 4]>>()
        };
        for i in 0..240 {
            let t = f64::from(i) / 60.0;
            let picture = shaded(t);
            assert!(picture.iter().all(|p| p[3] < 150 && light(p) == 0));
            assert!(picture[0][3] < 10 && picture[SIZE.0 / 2][3] < 10);
            let middle = pixel(&picture, STAGE.center)[3];
            if (0.3..=3.7).contains(&t) {
                assert!((100..150).contains(&middle), "{t} {middle}");
            }
            // Comes and goes slowly.
            let next = pixel(&shaded(t + 1.0 / 60.0), STAGE.center)[3];
            assert!(middle.abs_diff(next) < 12, "{t} {middle} {next}");
        }
        assert_eq!(pixel(&shaded(0.0), STAGE.center)[3], 0);
    }

    #[test]
    fn each_amount_gives_more_light() {
        let mut before = 0;
        for amount in amounts() {
            let sum: u64 = (0..8)
                .map(|seed| {
                    let l = Lightning::new(amount, &mut Rng::with_seed(seed));
                    (0..80)
                        .map(|i| total(&frame(&l, f64::from(i) * 0.05)))
                        .sum::<u64>()
                })
                .sum();
            assert!(sum > before + before / 10, "{amount:?} {sum} {before}");
            before = sum;
        }
    }

    #[test]
    fn any_size_is_safe() {
        let l = lightning(10, 1);
        for (width, bytes) in [(0, 0), (0, 40), (1, 4), (3, 7), (7, 143), (400, 1600)] {
            for (aspect, radius) in [(0.0, 0.0), (0.3, 0.1), (5.0, 3.0)] {
                let stage = Stage {
                    aspect,
                    center: (aspect / 2.0, 0.5),
                    radius,
                };
                for i in 0..40 {
                    l.draw(f64::from(i) * 0.1, stage, width, &mut vec![0; bytes]);
                }
            }
        }
    }
}
