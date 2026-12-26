//! Spin-the-wheel behaviour and state, independent of any UI.
//!
//! [`SpinWheel`] is the entry point, [`WheelView`] tells what to draw. The caller supplies time as a monotonic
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

mod celebration;
mod color;
mod effect;
mod fireworks;
mod geometry;
mod item;
mod level;
mod lightning;
mod spin;
mod view;
mod wheel;

pub use celebration::{BigResult, CloseDelay, POP_DURATION, WinEffect, WinLook};
pub use color::{Color, PALETTE};
pub use effect::{
    Amount, EFFECT_DURATION, Effect, EffectKind, Layer, MAX_LAYERS, MAX_PARTICLES, Particle, Shape,
    Stage,
};
pub use geometry::Slice;
pub use item::{Font, Item, MAX_WEIGHT, MIN_WEIGHT, TextSize, is_valid_name};
pub use spin::{Slowdown, SpinLook, SpinSeconds, SpinSpeed};
pub use view::{RESIZE_DURATION, ShownSlice, WheelView};
pub use wheel::{
    AddError, AfterWin, Change, Direction, LoadError, Loaded, LoadedWheels, SavedWheel,
    SavedWheels, SpinState, SpinWheel, WinnerStatus,
};
