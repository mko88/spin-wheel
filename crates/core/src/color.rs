/// Opaque sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

const BLACK: Color = Color::rgb(0x000000);
const WHITE: Color = Color::rgb(0xffffff);

/// Colours given to new items, in this order.
pub const PALETTE: [Color; 12] = [
    Color::rgb(0xe5484d),
    Color::rgb(0xffb224),
    Color::rgb(0x2f9e6e),
    Color::rgb(0x3b82d6),
    Color::rgb(0x8e4ec6),
    Color::rgb(0xf2762e),
    Color::rgb(0x5cc8c2),
    Color::rgb(0xd6409f),
    Color::rgb(0xa5cf4c),
    Color::rgb(0x4656c8),
    Color::rgb(0xf7d64a),
    Color::rgb(0x1f7a8c),
];

impl Color {
    /// From `0xRRGGBB`.
    pub const fn rgb(v: u32) -> Self {
        Self {
            r: (v >> 16) as u8,
            g: (v >> 8) as u8,
            b: v as u8,
        }
    }

    /// For the side away from the light.
    pub(crate) fn shade(self) -> Self {
        let darker = |c: u8| (u16::from(c) * 13 / 20) as u8;
        Self {
            r: darker(self.r),
            g: darker(self.g),
            b: darker(self.b),
        }
    }

    /// WCAG relative luminance.
    fn luminance(self) -> f64 {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// WCAG contrast ratio, 1 to 21.
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Text colour for this background: black or white, whichever contrasts more.
    pub fn ink(self) -> Self {
        if self.contrast(WHITE) >= self.contrast(BLACK) {
            WHITE
        } else {
            BLACK
        }
    }
}

/// Least-used palette colour that is not in `avoid`.
pub(crate) fn next_color(used: &[Color], avoid: &[Color]) -> Color {
    PALETTE
        .iter()
        .filter(|c| !avoid.contains(c))
        .min_by_key(|c| used.iter().filter(|u| u == c).count())
        .copied()
        .unwrap_or(PALETTE[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_is_readable_on_any_colour() {
        let steps = || (0..=255u32).step_by(15);
        for r in steps() {
            for g in steps() {
                for b in steps() {
                    let c = Color::rgb((r << 16) | (g << 8) | b);
                    assert!(c.contrast(c.ink()) >= 4.5, "{c:?}");
                }
            }
        }
        for c in PALETTE {
            assert!(c.contrast(c.ink()) >= 4.5, "{c:?}");
        }
    }

    #[test]
    fn next_colour_cycles_the_palette_and_avoids() {
        let mut used = Vec::new();
        for _ in PALETTE {
            used.push(next_color(&used, &[]));
        }
        assert_eq!(used, PALETTE);
        assert_eq!(next_color(&used, &[PALETTE[0], PALETTE[1]]), PALETTE[2]);
        assert_eq!(next_color(&used[1..], &[PALETTE[0]]), PALETTE[1]);
    }
}
