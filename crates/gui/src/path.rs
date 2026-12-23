use std::fmt::Write;

use spin_wheel_core::{Particle, Shape, Slice};

const MAX_ARC: f64 = 90.0;

/// SVG path of a slice, centred on the origin. A full circle has no spoke.
pub fn slice_path(slice: &Slice, radius: f64) -> String {
    let point = |angle: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        (radius * cos, radius * sin)
    };
    let (x, y) = point(slice.start);
    let mut path = if slice.sweep >= 360.0 {
        format!("M {x:.4} {y:.4}")
    } else {
        format!("M 0 0 L {x:.4} {y:.4}")
    };
    let steps = (slice.sweep / MAX_ARC).ceil().max(1.0) as u32;
    for i in 1..=steps {
        let (x, y) = point(slice.start + slice.sweep * f64::from(i) / f64::from(steps));
        let _ = write!(path, " A {radius} {radius} 0 0 1 {x:.4} {y:.4}");
    }
    path.push_str(" Z");
    path
}

/// SVG path of all particles, `height` being the stage height. Every contour
/// runs counterclockwise so that overlaps stay filled, and has its closing edge
/// spelled out: Slint leaves it out when it works out the direction.
pub fn particle_path(particles: &[Particle], height: f64) -> String {
    let mut path = String::with_capacity(particles.len() * 64);
    let mut contour = |points: &[(f64, f64)]| {
        for (i, (x, y)) in points.iter().chain(&points[..1]).enumerate() {
            let command = if i == 0 { 'M' } else { 'L' };
            let _ = write!(path, "{command} {:.2} {:.2} ", x * height, y * height);
        }
        path.push_str("Z ");
    };
    for p in particles {
        let polar = |angle: f64, distance: f64| {
            let (sin, cos) = angle.to_radians().sin_cos();
            (p.x + cos * distance, p.y + sin * distance)
        };
        match p.shape {
            Shape::Rect {
                width,
                height,
                angle,
            } => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let (w, h) = (width / 2.0, height / 2.0);
                contour(
                    &[(-w, -h), (-w, h), (w, h), (w, -h)]
                        .map(|(x, y)| (p.x + x * cos - y * sin, p.y + x * sin + y * cos)),
                );
            }
            Shape::Dot { radius } => {
                contour(
                    &[0.0, -45.0, -90.0, -135.0, -180.0, -225.0, -270.0, -315.0]
                        .map(|angle| polar(angle, radius)),
                );
            }
            Shape::Ray {
                length,
                angle,
                spread,
            } => contour(&[
                (p.x, p.y),
                polar(angle + spread / 2.0, length),
                polar(angle - spread / 2.0, length),
            ]),
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use spin_wheel_core::{Amount, Effect, EffectKind, Stage};

    use super::*;

    /// Slint's FemtoVG renderer fills a contour when this is not negative.
    fn slint_area(contour: &str) -> f32 {
        let points: Vec<[f32; 2]> = contour
            .split('L')
            .map(|p| {
                let mut numbers = p.split_whitespace().map(|n| n.parse().unwrap());
                [numbers.next().unwrap(), numbers.next().unwrap()]
            })
            .collect();
        let edge = |w: &[[f32; 2]]| (w[1][0] - w[0][0]) * (w[1][1] + w[0][1]);
        points.windows(2).map(edge).sum()
    }

    fn assert_filled(particles: &[Particle], height: f64) {
        let path = particle_path(particles, height);
        let contours: Vec<&str> = path.split_terminator("Z ").collect();
        assert_eq!(contours.len(), particles.len());
        for (contour, particle) in contours.iter().zip(particles) {
            let area = slint_area(contour.trim_start_matches('M'));
            assert!(area >= 0.0, "{area} {particle:?}");
        }
    }

    #[test]
    fn particles_are_filled_at_any_angle_and_place() {
        for i in 0..720 {
            let angle = f64::from(i) - 360.0;
            let (width, height) = (0.02, 0.012);
            let particles = [
                Shape::Rect {
                    width,
                    height,
                    angle,
                },
                Shape::Rect {
                    width: width * 0.15,
                    height,
                    angle,
                },
                Shape::Dot { radius: 0.01 },
                Shape::Ray {
                    length: 1.0,
                    angle,
                    spread: 11.25,
                },
            ]
            .map(|shape| Particle {
                x: f64::from(i % 17) / 10.0,
                y: f64::from(i % 11) / 10.0,
                shape,
            });
            assert_filled(&particles, 1000.0);
            let areas = particle_path(&particles, 1000.0);
            for contour in areas.split_terminator("Z ") {
                assert!(slint_area(contour.trim_start_matches('M')) > 1.0);
            }
        }
        assert_eq!(particle_path(&[], 1000.0), "");
    }

    #[test]
    fn effect_frames_have_no_holes() {
        for kind in [
            EffectKind::Confetti,
            EffectKind::Fireworks,
            EffectKind::Rays,
        ] {
            let effect = Effect::new(kind, Amount::Lots, 7);
            let stage = Stage {
                aspect: 1.7,
                center: (0.85, 0.45),
            };
            for ms in (0..4000).step_by(20) {
                for layer in 0..effect.layers().len() {
                    let particles = effect.particles(layer, Duration::from_millis(ms), stage);
                    let visible: Vec<Particle> = particles
                        .into_iter()
                        .filter(|p| !matches!(p.shape, Shape::Dot { radius } if radius < 1e-4))
                        .collect();
                    for height in [350.0, 1440.0] {
                        assert_filled(&visible, height);
                    }
                }
            }
        }
    }

    fn slice(start: f64, sweep: f64) -> Slice {
        Slice {
            item: 0,
            start,
            sweep,
        }
    }

    #[test]
    fn quarter() {
        assert_eq!(
            slice_path(&slice(0.0, 90.0), 100.0),
            "M 0 0 L 100.0000 0.0000 A 100 100 0 0 1 0.0000 100.0000 Z"
        );
    }

    #[test]
    fn full_circle_is_four_arcs_without_a_spoke() {
        let path = slice_path(&slice(0.0, 360.0), 100.0);
        assert!(!path.contains('L'));
        assert_eq!(path.matches('A').count(), 4);
    }

    #[test]
    fn large_slices_are_split() {
        let path = slice_path(&slice(10.0, 359.999), 100.0);
        assert_eq!(path.matches('A').count(), 4);
    }
}
