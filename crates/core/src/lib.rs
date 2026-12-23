//! Spin-the-wheel behaviour and state, independent of any UI.
//!
//! [`SpinWheel`] is the entry point. The caller supplies time as a monotonic
//! `now` (any origin) and randomness as a `seed`.
//!
//! Angles are degrees, clockwise; 0 is the pointer.
//!
//! ```
//! use spin_wheel_core::{SpinState, SpinWheel};
//! use std::time::Duration;
//!
//! let mut wheel = SpinWheel::with_names(["Pizza", "Sushi"]);
//! let length = wheel.start_spin(Duration::ZERO, 42).unwrap();
//! let _angle = wheel.angle(length / 2);
//! assert!(wheel.update(length));
//! assert_eq!(wheel.state(), SpinState::Finished);
//! println!("{}", wheel.winner().unwrap().name);
//! ```

mod color;
mod geometry;
mod item;
mod spin;
mod wheel;

pub use color::Color;
pub use geometry::Slice;
pub use item::{Item, MAX_WEIGHT, MIN_WEIGHT, is_valid_name};
pub use spin::SPIN_DURATION;
pub use wheel::{AddError, AfterWin, REMOVAL_DELAY, SpinState, SpinWheel, WinnerStatus};
