//! Fireworks drawn as light. The motion and look follow fireworks-js, see
//! `LICENSES/fireworks-js.txt`.

use fastrand::Rng;

use crate::effect::{Amount, EFFECT_DURATION, Stage, between};

/// Bursts, and sparks in each, by amount. Three bursts leave no gap.
const COUNTS: [(usize, usize); 10] = [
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
/// First and last burst, in seconds. Seven bursts are just over a third of a
/// second apart, so at most three start in any second.
const BURSTS: (f64, f64) = (0.6, 2.66);
/// Speeds are per frame of the original.
const FPS: f64 = 60.0;
/// One pixel of the original, in stage heights.
const PIXEL: f64 = 1.0 / 600.0;
const FRICTION: f64 = 0.95;
const GRAVITY: f64 = 1.5;
/// Frames that a streak reaches back.
const STREAK: f64 = 9.0;
/// Seconds that the trail of a rocket reaches back.
const TRAIL: f64 = 0.2;
const FLASH: f64 = 0.16;
/// Darkens what is behind the light, 0 to 1.
const DIM: f64 = 0.5;

type Rgb = [f32; 3];

const WARM: Rgb = [255.0, 190.0, 110.0];
const COLORS: [Rgb; 8] = [
    [255.0, 72.0, 86.0],
    [255.0, 176.0, 56.0],
    [84.0, 255.0, 140.0],
    [72.0, 160.0, 255.0],
    [192.0, 104.0, 255.0],
    [255.0, 100.0, 210.0],
    [72.0, 250.0, 240.0],
    [255.0, 238.0, 120.0],
];

#[derive(Clone, Debug)]
struct Spark {
    direction: (f64, f64),
    speed: f64,
    /// Loss of brightness per frame.
    decay: f64,
    color: Rgb,
    flicker: u32,
}

#[derive(Clone, Debug)]
struct Burst {
    /// Seconds.
    at: f64,
    rise: f64,
    /// Share of the stage width.
    x: f64,
    from: f64,
    y: f64,
    color: Rgb,
    sparks: Vec<Spark>,
}

#[derive(Clone, Debug)]
pub(crate) struct Fireworks {
    bursts: Vec<Burst>,
}

impl Fireworks {
    pub fn new(amount: Amount, rng: &mut Rng) -> Self {
        let (count, sparks) = COUNTS[amount.index()];
        let interval = (BURSTS.1 - BURSTS.0) / (count - 1) as f64;
        let first = rng.usize(..COLORS.len());
        let bursts = (0..count)
            .map(|i| {
                let color = COLORS[(first + 3 * i) % COLORS.len()];
                // Every other burst has two colours.
                let second = COLORS[(first + 3 * i + 5) % COLORS.len()];
                let size = between(rng, 0.7, 1.25);
                let x = between(rng, 0.15, 0.85);
                Burst {
                    at: BURSTS.0 + interval * i as f64,
                    rise: between(rng, 0.5, 0.6),
                    x,
                    from: x + between(rng, -0.08, 0.08),
                    y: between(rng, 0.16, 0.5),
                    color,
                    sparks: (0..sparks)
                        .map(|s| {
                            let turn = (s as f64 + rng.f64()) / sparks as f64;
                            Spark {
                                direction: (turn * std::f64::consts::TAU).sin_cos(),
                                speed: size * between(rng, 2.0, 10.0),
                                decay: between(rng, 0.015, 0.03),
                                color: if i % 2 == 1 && s % 3 == 0 {
                                    second
                                } else {
                                    color
                                },
                                flicker: rng.u32(..),
                            }
                        })
                        .collect(),
                }
            })
            .collect();
        Self { bursts }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.bursts.iter().map(|b| b.sparks.len()).sum()
    }

    /// Fills `pixels`, premultiplied RGBA. Light has no alpha of its own: it
    /// adds to what is behind.
    pub fn draw(&self, t: f64, stage: Stage, width: usize, pixels: &mut [u8]) {
        let mut canvas = Canvas::new(width, pixels);
        let end = EFFECT_DURATION.as_secs_f64();
        canvas.dim(DIM * (t / 0.3).min((end - t) / 0.3).clamp(0.0, 1.0));
        for burst in &self.bursts {
            burst.draw(t, stage, &mut canvas);
        }
    }
}

impl Burst {
    /// Place of the rocket at a share of its way up.
    fn rocket(&self, share: f64, stage: Stage) -> (f64, f64) {
        let way = 1.0 - (1.0 - share) * (1.0 - share);
        let x = self.from + (self.x - self.from) * way;
        (x * stage.aspect, 1.02 + (self.y - 1.02) * way)
    }

    fn draw(&self, t: f64, stage: Stage, canvas: &mut Canvas) {
        let since = t - self.at;
        if since < 0.0 {
            let risen = since + self.rise;
            if risen >= 0.0 {
                canvas.streak(0.0055, WARM, 0.8, |back| {
                    let share = (risen - back * TRAIL).max(0.0) / self.rise;
                    self.rocket(share, stage)
                });
                let (x, y) = self.rocket(risen / self.rise, stage);
                canvas.glow(x, y, 0.022, WARM, 0.7, 1.0);
            }
            return;
        }
        let (x, y) = (self.x * stage.aspect, self.y);
        let flash = 1.0 - since / FLASH;
        if flash > 0.0 {
            canvas.glow(x, y, 0.13, self.color, 0.7 * flash, 0.8 * flash);
        }
        let frame = since * FPS;
        let reach = PIXEL * stage.aspect.min(1.0);
        for spark in &self.sparks {
            let light = 1.0 - spark.decay * frame;
            if light <= spark.decay {
                continue;
            }
            let at = |frame: f64| {
                let (sin, cos) = spark.direction;
                let way = spark.speed * FRICTION * (1.0 - FRICTION.powf(frame)) / (1.0 - FRICTION);
                (
                    x + cos * way * reach,
                    y + sin * way * reach + GRAVITY * PIXEL * frame,
                )
            };
            let light = light * spark.flickering(frame);
            canvas.streak(0.0065, spark.color, light, |back| {
                at((frame - back * STREAK).max(0.0))
            });
            let (x, y) = at(frame);
            canvas.glow(x, y, 0.02, spark.color, 0.45 * light, light);
        }
    }
}

impl Spark {
    /// 0.75 to 1, a new value every fourth frame.
    fn flickering(&self, frame: f64) -> f64 {
        let step = (frame / 4.0) as u32;
        let mixed = (self.flicker ^ step.wrapping_mul(0x9e37_79b9)).wrapping_mul(0x85eb_ca6b);
        0.75 + 0.25 * f64::from(mixed >> 24) / 255.0
    }
}

/// Lengths are in units of its height.
struct Canvas<'a> {
    width: usize,
    height: usize,
    pixels: &'a mut [[u8; 4]],
}

impl<'a> Canvas<'a> {
    fn new(width: usize, pixels: &'a mut [u8]) -> Self {
        let pixels = pixels.as_chunks_mut().0;
        let height = pixels.len().checked_div(width).unwrap_or(0);
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Clears everything to a shade that fades out at the edges.
    fn dim(&mut self, strength: f64) {
        let soft = (self.height as f32 * 0.08).max(1.0);
        let edge = |at: usize, size: usize| {
            let near = at.min(size - 1 - at) as f32 + 0.5;
            let share = (near / soft).min(1.0);
            share * share * (3.0 - 2.0 * share)
        };
        let columns: Vec<f32> = (0..self.width).map(|x| edge(x, self.width)).collect();
        for (y, row) in self.pixels.chunks_exact_mut(self.width.max(1)).enumerate() {
            if y >= self.height {
                break;
            }
            let shade = edge(y, self.height) * strength as f32 * 255.0;
            for (pixel, column) in row.iter_mut().zip(&columns) {
                *pixel = [0, 0, 0, (shade * column) as u8];
            }
        }
    }

    /// A soft spot. `core` is the strength of its white centre.
    fn glow(&mut self, x: f64, y: f64, radius: f64, color: Rgb, strength: f64, core: f64) {
        let scale = self.height as f64;
        let (x, y) = ((x * scale) as f32, (y * scale) as f32);
        let radius = ((radius * scale) as f32).max(1.0);
        let range = |at: f32, size: usize| {
            let low = (at - radius).max(0.0) as usize;
            let high = (at + radius + 1.0).max(0.0) as usize;
            low.min(size)..high.min(size)
        };
        let columns = range(x, self.width);
        let color = color.map(|c| c * strength as f32);
        let white = core as f32 * 255.0;
        let shrink = 1.0 / (radius * radius);
        for row in range(y, self.height) {
            let dy = row as f32 + 0.5 - y;
            let start = row * self.width;
            let row = &mut self.pixels[start + columns.start..start + columns.end];
            for (pixel, column) in row.iter_mut().zip(columns.clone()) {
                let dx = column as f32 + 0.5 - x;
                let near = 1.0 - (dx * dx + dy * dy) * shrink;
                if near <= 0.0 {
                    continue;
                }
                let halo = near * near;
                // Narrower than the halo.
                let center = halo * halo;
                let center = center * center * center * white;
                for (channel, color) in pixel.iter_mut().zip(color) {
                    *channel = channel.saturating_add((color * halo + center + 0.5) as u8);
                }
            }
        }
    }

    /// A line of spots that thins out and fades from `at(0)` to `at(1)`.
    fn streak(&mut self, radius: f64, color: Rgb, strength: f64, at: impl Fn(f64) -> (f64, f64)) {
        let (head, tail) = (at(0.0), at(1.0));
        let length = (head.0 - tail.0).hypot(head.1 - tail.1);
        let count = (length / (radius * 0.6)).ceil().clamp(1.0, 40.0);
        for i in 0..count as u32 {
            let back = f64::from(i) / count;
            let (x, y) = at(back);
            let left = 1.0 - back;
            self.glow(
                x,
                y,
                radius * (0.35 + 0.65 * left),
                color,
                strength * left * 0.7,
                strength * left * left * 0.5,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::tests::amounts;

    const STAGE: Stage = Stage {
        aspect: 1.5,
        center: (0.75, 0.5),
    };
    const SIZE: (usize, usize) = (300, 200);

    fn fireworks(level: u8, seed: u64) -> Fireworks {
        Fireworks::new(Amount::new(level).unwrap(), &mut Rng::with_seed(seed))
    }

    fn frame(f: &Fireworks, t: f64) -> Vec<[u8; 4]> {
        let mut pixels = vec![7; SIZE.0 * SIZE.1 * 4];
        f.draw(t, STAGE, SIZE.0, &mut pixels);
        pixels.as_chunks().0.to_vec()
    }

    fn light(p: &[u8; 4]) -> u32 {
        p[..3].iter().map(|c| u32::from(*c)).sum()
    }

    fn pixel(frame: &[[u8; 4]], (x, y): (f64, f64)) -> [u8; 4] {
        let at = |v: f64| (v * SIZE.1 as f64) as usize;
        frame[at(y) * SIZE.0 + at(x)]
    }

    #[test]
    fn a_rocket_rises_with_a_trail() {
        let f = fireworks(1, 3);
        let burst = &f.bursts[0];
        let risen = |share: f64| burst.at - burst.rise * (1.0 - share);
        let mut before = 1.1;
        for share in [0.3, 0.5, 0.8] {
            let picture = frame(&f, risen(share));
            let head = burst.rocket(share, STAGE);
            assert!(head.1 < before);
            before = head.1;
            // White-hot, and the trail behind it lit but weaker.
            let hot = pixel(&picture, head);
            assert!(hot[..3].iter().all(|c| *c > 150), "{hot:?}");
            let trail = pixel(&picture, burst.rocket(share - 0.15, STAGE));
            assert!((60..light(&hot)).contains(&light(&trail)), "{trail:?}");
            // Nothing ahead of it.
            let ahead = pixel(&picture, (head.0, head.1 - 0.06));
            assert_eq!(light(&ahead), 0);
        }
    }

    /// One spark that starts to the right after a second.
    fn one_spark(flicker: u32) -> Fireworks {
        Fireworks {
            bursts: vec![Burst {
                at: 1.0,
                rise: 0.5,
                x: 0.5,
                from: 0.5,
                y: 0.4,
                color: COLORS[3],
                sparks: vec![Spark {
                    direction: (0.0, 1.0),
                    speed: 10.0,
                    decay: 0.015,
                    color: COLORS[3],
                    flicker,
                }],
            }],
        }
    }

    #[test]
    fn sparks_glow_slow_down_and_leave_streaks() {
        let f = one_spark(1);
        let right_end = |t: f64| {
            let picture = frame(&f, t);
            let lit = |p: &[u8; 4]| p[2] > 100;
            let ends = picture.iter().enumerate().filter(|(_, p)| lit(p));
            ends.map(|(i, _)| i % SIZE.0).max().unwrap() as f64
        };
        let (a, b, c) = (right_end(1.2), right_end(1.4), right_end(1.6));
        assert!(a - 150.0 > 20.0 && b > a && b - a > c - b, "{a} {b} {c}");
        let picture = frame(&f, 1.25);
        let brightest = picture.iter().enumerate().max_by_key(|(_, p)| light(p));
        let (at, hot) = brightest.unwrap();
        assert!(hot[..3].iter().all(|c| *c > 150), "{hot:?}");
        // The halo has the colour of the spark: blue.
        let halo = picture[at + 2 * SIZE.0];
        assert!(halo[2] > halo[0] && halo[2] > 20, "{halo:?}");
        // The streak comes from a little higher up.
        let brightest = |column: usize| {
            let rows = (0..8).map(|up| light(&picture[column - up * SIZE.0]));
            rows.max().unwrap()
        };
        assert!(brightest(at - 8) > 30 && brightest(at + 8) == 0);
    }

    #[test]
    fn sparks_fall_steadily() {
        let f = one_spark(1);
        for t in [1.25, 1.6, 1.9] {
            let picture = frame(&f, t);
            let brightest = picture.iter().enumerate().max_by_key(|(_, p)| light(p));
            let row = (brightest.unwrap().0 / SIZE.0) as f64;
            // 1.5 of 600 pixels in each of 60 frames per second.
            let expected = (0.4 + (t - 1.0) * 60.0 * 1.5 / 600.0) * SIZE.1 as f64;
            assert!((row - expected).abs() < 3.0, "{t} {row} {expected}");
        }
    }

    #[test]
    fn sparks_flicker_mildly() {
        let (one, other) = (one_spark(1), one_spark(2));
        let total = |f: &Fireworks, t: f64| -> f64 {
            frame(f, t).iter().map(|p| f64::from(light(p))).sum()
        };
        // Differences between two sparks that are otherwise the same.
        let ratios: Vec<f64> = (0..20)
            .map(|i| 1.2 + f64::from(i) * 0.03)
            .map(|t| total(&one, t) / total(&other, t))
            .collect();
        assert!(ratios.iter().all(|r| (0.7..1.43).contains(r)), "{ratios:?}");
        let apart = ratios.iter().filter(|r| (*r - 1.0).abs() > 0.03).count();
        assert!(apart >= 8, "{ratios:?}");
    }

    #[test]
    fn a_burst_flashes_only_nearby() {
        let mut dark = fireworks(1, 1);
        dark.bursts.truncate(1);
        let burst = &mut dark.bursts[0];
        burst.sparks.clear();
        let (at, beside) = (burst.at, (burst.x * STAGE.aspect + 0.05, burst.y));
        let lit = |after: f64| light(&pixel(&frame(&dark, at + after), beside));
        assert!(lit(0.01) > 100 && lit(0.01) > lit(0.1) && lit(0.1) > 0);
        assert_eq!(lit(0.2), 0);
        let f = fireworks(10, 1);
        for burst in &f.bursts {
            let picture = frame(&f, burst.at + 0.01);
            let bright = picture.iter().filter(|p| light(p) > 250).count();
            assert!(bright > 50);
            assert!(bright * 4 < picture.len(), "{bright}");
        }
    }

    #[test]
    fn at_most_three_bursts_start_in_any_second() {
        for amount in amounts() {
            let f = Fireworks::new(amount, &mut Rng::with_seed(1));
            assert!(f.bursts.len() >= 3);
            for four in f.bursts.windows(4) {
                assert!(four[3].at - four[0].at > 1.0);
            }
        }
    }

    #[test]
    fn light_is_seen_all_the_time_and_ends() {
        for level in [1, 5, 10] {
            for seed in 0..10 {
                let f = fireworks(level, seed);
                for i in 2..32 {
                    let picture = frame(&f, f64::from(i) * 0.1);
                    assert!(picture.iter().any(|p| light(p) > 100), "{level} {seed} {i}");
                }
                assert!(frame(&f, 3.999).iter().all(|p| *p == [0; 4]));
            }
        }
    }

    #[test]
    fn dims_gently_and_softly() {
        let picture = frame(&fireworks(1, 1), 1.0);
        let middle = pixel(&picture, (0.75, 0.9));
        assert!((100..150).contains(&middle[3]), "{middle:?}");
        assert!(picture.iter().all(|p| p[3] < 150));
        assert!(picture[0][3] < 10 && picture[SIZE.0 / 2][3] < 10);
    }

    #[test]
    fn each_amount_gives_more_light() {
        let mut before = 0;
        for amount in amounts() {
            let total: u64 = (0..6)
                .map(|seed| {
                    let f = Fireworks::new(amount, &mut Rng::with_seed(seed));
                    let frames = (0..38).map(|i| frame(&f, f64::from(i) * 0.1));
                    frames.flatten().map(|p| u64::from(light(&p))).sum::<u64>()
                })
                .sum();
            assert!(total > before + before / 20, "{amount:?} {total} {before}");
            before = total;
        }
    }

    #[test]
    fn colours_vary() {
        let f = fireworks(10, 1);
        for pair in f.bursts.windows(2) {
            assert_ne!(pair[0].color, pair[1].color);
        }
        let own = |s: &Spark| s.color == f.bursts[1].color;
        assert!(f.bursts[1].sparks.iter().any(own));
        assert!(!f.bursts[1].sparks.iter().all(own));
    }

    #[test]
    fn any_size_is_safe() {
        let f = fireworks(10, 1);
        for (width, bytes) in [
            (0, 0),
            (0, 40),
            (1, 4),
            (3, 7),
            (7, 28 * 5 + 3),
            (400, 1600),
        ] {
            for i in 0..40 {
                f.draw(f64::from(i) * 0.1, STAGE, width, &mut vec![0; bytes]);
            }
        }
    }
}
