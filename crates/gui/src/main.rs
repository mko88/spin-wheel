#![cfg_attr(windows, windows_subsystem = "windows")]

mod path;
mod startup_error;

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, Timer, VecModel};
use spin_wheel_core::{Color, SpinState, SpinWheel, is_valid_name};

slint::include_modules!();

const VERSION: &str = env!("SPIN_WHEEL_VERSION");
/// Half the viewbox size of the slice paths in wheel.slint.
const PATH_RADIUS: f64 = 100.0;
const SAMPLES: [&str; 8] = [
    "Pizza", "Sushi", "Tacos", "Ramen", "Burgers", "Curry", "Salad", "Pasta",
];

struct App {
    wheel: RefCell<SpinWheel>,
    clock: Instant,
    timer: Timer,
    window: slint::Weak<AppWindow>,
}

impl App {
    fn now(&self) -> Duration {
        self.clock.elapsed()
    }

    fn show_items(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let (items, slices) = {
            let wheel = self.wheel.borrow();
            let items: Vec<ItemView> = wheel
                .items()
                .iter()
                .map(|i| ItemView {
                    name: i.name.as_str().into(),
                    fill: to_slint(i.color),
                })
                .collect();
            let slices: Vec<SliceView> = wheel
                .slices()
                .iter()
                .map(|s| {
                    let item = &wheel.items()[s.item];
                    let mid = if s.sweep >= 360.0 { 0.0 } else { s.mid() };
                    SliceView {
                        path: path::slice_path(s, PATH_RADIUS).into(),
                        mid: mid as f32,
                        sweep: s.sweep as f32,
                        label: item.name.as_str().into(),
                        fill: to_slint(item.color),
                        ink: to_slint(item.color.ink()),
                    }
                })
                .collect();
            (items, slices)
        };
        window.set_items(ModelRc::new(VecModel::from(items)));
        window.set_slices(ModelRc::new(VecModel::from(slices)));
        self.show_state();
    }

    fn show_state(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let wheel = self.wheel.borrow().clone();
        window.set_rest_angle(wheel.angle(self.now()) as f32);
        window.set_can_spin(wheel.can_spin());
        window.set_can_edit(wheel.can_edit());
        window.set_spinning(wheel.state() == SpinState::Spinning);
        if let Some(winner) = wheel.winner() {
            window.set_winner_name(winner.name.as_str().into());
            window.set_winner_fill(to_slint(winner.color));
            window.set_winner_ink(to_slint(winner.color.ink()));
            let slice = wheel
                .slices()
                .into_iter()
                .find(|s| Some(s.item) == wheel.winner_index());
            window.set_winner_path(
                slice
                    .map(|s| path::slice_path(&s, PATH_RADIUS))
                    .unwrap_or_default()
                    .into(),
            );
        }
        window.set_has_winner(wheel.state() == SpinState::Finished);
    }

    fn spin(self: &Rc<Self>) {
        let started = self
            .wheel
            .borrow_mut()
            .start_spin(self.now(), fastrand::u64(..));
        if let Some(length) = started {
            self.show_state();
            self.finish_after(length);
        }
    }

    fn finish_after(self: &Rc<Self>, delay: Duration) {
        let app = Rc::downgrade(self);
        self.timer
            .start(slint::TimerMode::SingleShot, delay, move || {
                let Some(app) = app.upgrade() else { return };
                let finished = app.wheel.borrow_mut().update(app.now());
                if finished {
                    app.show_state();
                } else {
                    app.finish_after(Duration::from_millis(5));
                }
            });
    }
}

fn to_slint(c: Color) -> slint::Color {
    slint::Color::from_rgb_u8(c.r, c.g, c.b)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            startup_error::report(&error);
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), slint::PlatformError> {
    let window = AppWindow::new()?;
    window.set_version(VERSION.into());

    let app = Rc::new(App {
        wheel: RefCell::new(SpinWheel::with_names(SAMPLES)),
        clock: Instant::now(),
        timer: Timer::default(),
        window: window.as_weak(),
    });

    let a = app.clone();
    window.on_frame_angle(move |_| a.wheel.borrow().angle(a.now()) as f32);
    let a = app.clone();
    window.on_spin(move || a.spin());
    window.on_is_valid_name(|name| is_valid_name(&name));
    let a = app.clone();
    window.on_add_item(move |name| {
        let added = a.wheel.borrow_mut().add_item(&name).is_ok();
        if added {
            a.show_items();
        }
        added
    });
    let a = app.clone();
    window.on_remove_item(move |index| {
        let removed = usize::try_from(index)
            .ok()
            .and_then(|i| a.wheel.borrow_mut().remove_item(i));
        if removed.is_some() {
            a.show_items();
        }
    });

    app.show_items();
    window.run()
}
