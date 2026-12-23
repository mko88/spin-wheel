use std::fmt::Write;

use spin_wheel_core::{Particle, Shape};

const MAX_ARC: f64 = 90.0;

/// SVG path of a slice, centred on the origin. A full circle has no spoke.
pub fn slice_path(start: f64, sweep: f64, radius: f64) -> String {
    let point = |angle: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        (radius * cos, radius * sin)
    };
    let (x, y) = point(start);
    let mut path = if sweep >= 360.0 {
        format!("M {x:.4} {y:.4}")
    } else {
        format!("M 0 0 L {x:.4} {y:.4}")
    };
    let steps = (sweep / MAX_ARC).ceil().max(1.0) as u32;
    for i in 1..=steps {
        let (x, y) = point(start + sweep * f64::from(i) / f64::from(steps));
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
            Shape::Flake { a, b } => {
                let area = (a.0 * b.1 - a.1 * b.0) * height * height;
                // Seen from its edge.
                if area.abs() < 1.0 {
                    continue;
                }
                let (a, b) = if area < 0.0 { (a, b) } else { (b, a) };
                contour(&[
                    (p.x, p.y),
                    (p.x + a.0, p.y + a.1),
                    (p.x + a.0 + b.0, p.y + a.1 + b.1),
                    (p.x + b.0, p.y + b.1),
                ]);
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
            let (sin, cos) = angle.to_radians().sin_cos();
            let side = |length: f64| (cos * length, sin * length);
            let across = |length: f64| (-sin * length, cos * length);
            let particles = [
                Shape::Flake {
                    a: side(0.02),
                    b: across(0.012),
                },
                // The other side up, and nearly from its edge.
                Shape::Flake {
                    a: across(0.012),
                    b: side(0.003),
                },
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
        for kind in [EffectKind::Confetti, EffectKind::Rays] {
            let effect = Effect::new(kind, Amount::MAX, 7);
            let stage = Stage {
                aspect: 1.7,
                radius: 0.4,
                center: (0.85, 0.45),
            };
            for ms in (0..4000).step_by(20) {
                for layer in 0..effect.layers().len() {
                    let particles = effect.particles(layer, Duration::from_millis(ms), stage);
                    for height in [350.0, 1440.0] {
                        let edge_on = |p: &Particle| match p.shape {
                            Shape::Flake { a, b } => {
                                (a.0 * b.1 - a.1 * b.0).abs() * height * height < 1.0
                            }
                            Shape::Ray { .. } => false,
                        };
                        let mut visible = particles.clone();
                        visible.retain(|p| !edge_on(p));
                        assert_filled(&visible, height);
                        assert_eq!(
                            particle_path(&particles, height),
                            particle_path(&visible, height)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn quarter() {
        assert_eq!(
            slice_path(0.0, 90.0, 100.0),
            "M 0 0 L 100.0000 0.0000 A 100 100 0 0 1 0.0000 100.0000 Z"
        );
    }

    #[test]
    fn full_circle_is_four_arcs_without_a_spoke() {
        let path = slice_path(0.0, 360.0, 100.0);
        assert!(!path.contains('L'));
        assert_eq!(path.matches('A').count(), 4);
    }

    #[test]
    fn large_slices_are_split() {
        let path = slice_path(10.0, 359.999, 100.0);
        assert_eq!(path.matches('A').count(), 4);
    }
}
