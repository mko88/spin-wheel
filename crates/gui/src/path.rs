use std::fmt::Write;

use spin_wheel_core::Slice;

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

#[cfg(test)]
mod tests {
    use super::*;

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
