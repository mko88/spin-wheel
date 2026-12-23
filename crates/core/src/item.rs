use crate::color::Color;

/// Smaller positive weights count as this.
pub const MIN_WEIGHT: f64 = 0.001;
/// Larger finite weights count as this.
pub const MAX_WEIGHT: f64 = 1_000_000.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Font {
    pub family: String,
    /// 1 to 1000, see [`Font::REGULAR`] and [`Font::BOLD`].
    pub weight: u16,
    pub italic: bool,
}

impl Font {
    pub const REGULAR: u16 = 400;
    pub const BOLD: u16 = 700;
}

/// Text size in percent of the automatic one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextSize(u8);

impl TextSize {
    pub const MIN: Self = Self(50);
    pub const MAX: Self = Self(200);
    pub const STEP: u8 = 10;

    /// `None` out of range or between steps.
    pub fn new(percent: u8) -> Option<Self> {
        let valid = (Self::MIN.0..=Self::MAX.0).contains(&percent);
        (valid && percent.is_multiple_of(Self::STEP)).then_some(Self(percent))
    }

    pub fn percent(self) -> u8 {
        self.0
    }
}

impl Default for TextSize {
    fn default() -> Self {
        Self(100)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub name: String,
    pub color: Color,
    /// The user chose the colour. It never changes by itself.
    pub color_chosen: bool,
    /// `None` for the UI's own font.
    pub font: Option<Font>,
    pub text_size: TextSize,
    pub weight: f64,
    pub enabled: bool,
}

impl Item {
    /// Enabled, with weight 1.
    pub fn new(name: impl Into<String>, color: Color) -> Self {
        Self {
            name: name.into(),
            color,
            color_chosen: false,
            font: None,
            text_size: TextSize::default(),
            weight: 1.0,
            enabled: true,
        }
    }

    /// 0 for a disabled item or a zero, negative or non-finite weight;
    /// otherwise the weight clamped to [`MIN_WEIGHT`]..=[`MAX_WEIGHT`].
    pub fn effective_weight(&self) -> f64 {
        if self.enabled && self.weight.is_finite() && self.weight > 0.0 {
            self.weight.clamp(MIN_WEIGHT, MAX_WEIGHT)
        } else {
            0.0
        }
    }
}

/// Whether `name` can be used for a new item: it must not be blank.
pub fn is_valid_name(name: &str) -> bool {
    !name.trim().is_empty()
}

/// Whitespace runs collapse to one space. `None` for a blank name.
pub(crate) fn clean_name(name: &str) -> Option<String> {
    is_valid_name(name).then(|| name.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
pub(crate) fn weighted(weights: &[f64]) -> Vec<Item> {
    weights
        .iter()
        .map(|w| Item {
            weight: *w,
            ..Item::new("i", Color::rgb(0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_sizes_have_steps_and_limits() {
        let valid: Vec<u8> = (0..=255)
            .filter_map(TextSize::new)
            .map(TextSize::percent)
            .collect();
        assert_eq!(valid, (5..=20).map(|n| n * 10).collect::<Vec<u8>>());
        assert_eq!(TextSize::default().percent(), 100);
    }

    #[test]
    fn effective_weight_rejects_invalid_values() {
        let mut item = Item::new("a", Color::rgb(0));
        for (weight, expected) in [
            (2.5, 2.5),
            (0.0, 0.0),
            (-1.0, 0.0),
            (f64::NAN, 0.0),
            (f64::INFINITY, 0.0),
            (f64::NEG_INFINITY, 0.0),
            (1e-300, MIN_WEIGHT),
            (f64::MAX, MAX_WEIGHT),
        ] {
            item.weight = weight;
            assert_eq!(item.effective_weight(), expected, "{weight}");
        }
        item.weight = 1.0;
        item.enabled = false;
        assert_eq!(item.effective_weight(), 0.0);
    }
}
