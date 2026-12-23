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
/// runs counterclockwise so that overlaps stay filled.
pub fn particle_path(particles: &[Particle], height: f64) -> String {
    let mut path = String::with_capacity(particles.len() * 64);
    let mut contour = |points: &[(f64, f64)]| {
        for (i, (x, y)) in points.iter().enumerate() {
            let command = if i == 0 { 'M' } else { 'L' };
            let _ = write!(path, "{command} {:.1} {:.1} ", x * height, y * height);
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
    use super::*;

    #[test]
    fn particle_contours_run_counterclockwise() {
        for shape in [
            Shape::Rect {
                width: 0.2,
                height: 0.1,
                angle: 200.0,
            },
            Shape::Dot { radius: 0.1 },
            Shape::Ray {
                length: 1.0,
                angle: 70.0,
                spread: 15.0,
            },
        ] {
            let particle = Particle {
                x: 0.5,
                y: 0.5,
                shape,
            };
            let path = particle_path(&[particle], 1000.0);
            let points: Vec<Vec<f64>> = path
                .trim_start_matches('M')
                .trim_end_matches("Z ")
                .split('L')
                .map(|p| p.split_whitespace().map(|n| n.parse().unwrap()).collect())
                .collect();
            let area: f64 = (0..points.len())
                .map(|i| {
                    let (a, b) = (&points[i], &points[(i + 1) % points.len()]);
                    a[0] * b[1] - b[0] * a[1]
                })
                .sum();
            assert!(area < 0.0, "{shape:?}");
            assert_eq!(particle_path(&[particle; 3], 1000.0), path.repeat(3));
        }
        assert_eq!(particle_path(&[], 1000.0), "");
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
