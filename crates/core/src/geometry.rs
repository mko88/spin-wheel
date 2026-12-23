use crate::item::Item;

/// Part of the wheel owned by one item, in unrotated wheel degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slice {
    /// Index into the item list.
    pub item: usize,
    pub start: f64,
    pub sweep: f64,
}

impl Slice {
    /// Angle of the centre line, where the name is and the pointer lands. 0 on
    /// a full circle.
    pub fn mid(&self) -> f64 {
        if self.sweep >= 360.0 {
            0.0
        } else {
            self.start + self.sweep / 2.0
        }
    }
}

/// Wraps to `0.0..360.0`.
pub(crate) fn normalize(angle: f64) -> f64 {
    let a = angle.rem_euclid(360.0);
    if a >= 360.0 { 0.0 } else { a }
}

/// One slice per item with a positive effective weight, filling the circle.
pub(crate) fn slices(items: &[Item]) -> Vec<Slice> {
    let total: f64 = items.iter().map(Item::effective_weight).sum();
    let mut before = 0.0;
    let mut out = Vec::new();
    for (item, weight) in items.iter().map(Item::effective_weight).enumerate() {
        if weight > 0.0 {
            let start = 360.0 * (before / total);
            before += weight;
            let sweep = 360.0 * (before / total) - start;
            out.push(Slice { item, start, sweep });
        }
    }
    out
}

/// Item under the pointer when the wheel is turned by `rotation`.
#[cfg(test)]
pub(crate) fn slice_at(slices: &[Slice], rotation: f64) -> Option<usize> {
    let angle = normalize(-rotation);
    slices.iter().rfind(|s| s.start <= angle).map(|s| s.item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::weighted;

    #[test]
    fn no_slices_without_weight() {
        assert!(slices(&[]).is_empty());
        assert!(slices(&weighted(&[0.0, -1.0, f64::NAN, f64::INFINITY])).is_empty());
        assert_eq!(slice_at(&[], 12.0), None);
    }

    #[test]
    fn single_item_fills_the_circle() {
        let s = slices(&weighted(&[0.3]));
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].start, s[0].sweep), (0.0, 360.0));
        for r in [-720.0, -0.1, 0.0, 90.0, 359.9, 4000.0] {
            assert_eq!(slice_at(&s, r), Some(0));
        }
    }

    #[test]
    fn slices_are_proportional_and_contiguous() {
        let s = slices(&weighted(&[1.0, 0.0, 2.0, 1.0]));
        assert_eq!(s.iter().map(|s| s.item).collect::<Vec<_>>(), [0, 2, 3]);
        assert_eq!(
            s.iter().map(|s| s.sweep).collect::<Vec<_>>(),
            [90.0, 180.0, 90.0]
        );

        let many = slices(&weighted(&vec![0.7; 1000]));
        for pair in many.windows(2) {
            assert!((pair[0].start + pair[0].sweep - pair[1].start).abs() < 1e-9);
        }
        let last = many.last().unwrap();
        assert!((last.start + last.sweep - 360.0).abs() < 1e-9);
    }

    #[test]
    fn clockwise_rotation_brings_earlier_angles_to_the_pointer() {
        let s = slices(&weighted(&[1.0; 4]));
        assert_eq!(slice_at(&s, -45.0), Some(0));
        assert_eq!(slice_at(&s, 45.0), Some(3));
        assert_eq!(slice_at(&s, 45.0 + 720.0), Some(3));
        assert_eq!(slice_at(&s, 135.0), Some(2));
    }
}
