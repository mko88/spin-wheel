/// A whole number with limits and a default.
macro_rules! level {
    ($(#[$doc:meta])* $name:ident, $min:literal..=$max:literal, $default:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name(u8);

        impl $name {
            pub const MIN: Self = Self($min);
            pub const MAX: Self = Self($max);

            /// `None` out of range.
            pub fn new(level: u8) -> Option<Self> {
                (Self::MIN.0..=Self::MAX.0)
                    .contains(&level)
                    .then_some(Self(level))
            }

            pub fn level(self) -> u8 {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self($default)
            }
        }
    };
}

pub(crate) use level;
