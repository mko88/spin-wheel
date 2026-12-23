#![cfg_attr(windows, windows_subsystem = "windows")]

mod path;
mod startup_error;

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use spin_wheel_core::{AfterWin, Color, Item, SpinState, SpinWheel, WinnerStatus, is_valid_name};

slint::include_modules!();

const VERSION: &str = env!("SPIN_WHEEL_VERSION");
/// Half the viewbox size of the slice paths in wheel.slint.
const PATH_RADIUS: f64 = 100.0;
/// Entries of the "After a win" list.
const AFTER_WIN: [(AfterWin, &str); 3] = [
    (AfterWin::Ask, "Ask"),
    (AfterWin::Keep, "Keep item"),
    (AfterWin::Remove, "Remove item"),
];
const SAMPLES: [&str; 8] = [
    "Pizza", "Sushi", "Tacos", "Ramen", "Burgers", "Curry", "Salad", "Pasta",
];

struct App {
    wheel: RefCell<SpinWheel>,
    clock: Instant,
    timer: Timer,
    /// Items currently in the window.
    shown: RefCell<Option<Vec<Item>>>,
    window: slint::Weak<AppWindow>,
}

impl App {
    fn now(&self) -> Duration {
        self.clock.elapsed()
    }

    /// Passes input to the wheel, then shows the outcome.
    fn act<T>(self: &Rc<Self>, input: impl FnOnce(&mut SpinWheel, Duration) -> T) -> T {
        let result = input(&mut self.wheel.borrow_mut(), self.now());
        self.refresh();
        result
    }

    fn refresh(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let wheel = self.wheel.borrow().clone();
        if self.shown.borrow().as_deref() != Some(wheel.items()) {
            self.shown.replace(Some(wheel.items().to_vec()));
            show_items(&window, &wheel);
        }
        show_state(&window, &wheel, self.now());
        self.schedule(&wheel);
    }

    fn schedule(self: &Rc<Self>, wheel: &SpinWheel) {
        let Some(delay) = wheel.next_update(self.now()) else {
            self.timer.stop();
            return;
        };
        let app = Rc::downgrade(self);
        let delay = delay.max(Duration::from_millis(1));
        self.timer.start(TimerMode::SingleShot, delay, move || {
            if let Some(app) = app.upgrade() {
                app.act(SpinWheel::update);
            }
        });
    }
}

fn show_items(window: &AppWindow, wheel: &SpinWheel) {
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
    window.set_items(ModelRc::new(VecModel::from(items)));
    window.set_slices(ModelRc::new(VecModel::from(slices)));
}

fn show_state(window: &AppWindow, wheel: &SpinWheel, now: Duration) {
    window.set_rest_angle(wheel.angle(now) as f32);
    window.set_can_spin(wheel.can_spin());
    window.set_can_edit(wheel.can_edit());
    window.set_spinning(wheel.state() == SpinState::Spinning);
    window.set_can_undo(wheel.can_undo());
    window.set_can_reset(wheel.can_reset());
    window.set_undo_name(
        wheel
            .undo_item()
            .map(|i| i.name.as_str().into())
            .unwrap_or_default(),
    );
    if let Some(winner) = wheel.winner() {
        window.set_winner_name(winner.name.as_str().into());
        window.set_winner_fill(to_slint(winner.color));
        window.set_winner_ink(to_slint(winner.color.ink()));
    }
    let slice = wheel
        .winner_index()
        .and_then(|winner| wheel.slices().into_iter().find(|s| s.item == winner));
    window.set_winner_path(
        slice
            .map(|s| path::slice_path(&s, PATH_RADIUS))
            .unwrap_or_default()
            .into(),
    );
    window.set_result(match wheel.winner_status() {
        None => ResultKind::None,
        Some(WinnerStatus::Kept) => ResultKind::Kept,
        Some(WinnerStatus::Asking) => ResultKind::Asking,
        Some(WinnerStatus::Removing) => ResultKind::Removing,
        Some(WinnerStatus::Removed) => ResultKind::Removed,
    });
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
        shown: RefCell::new(None),
        window: window.as_weak(),
    });

    let a = app.clone();
    window.on_frame_angle(move |_| a.wheel.borrow().angle(a.now()) as f32);
    window.on_is_valid_name(|name| is_valid_name(&name));
    let a = app.clone();
    window.on_spin(move || {
        a.act(|wheel, now| wheel.start_spin(now, fastrand::u64(..)));
    });
    let a = app.clone();
    window.on_add_item(move |name| a.act(|wheel, _| wheel.add_item(&name).is_ok()));
    let a = app.clone();
    window.on_remove_item(move |index| {
        if let Ok(index) = usize::try_from(index) {
            a.act(|wheel, _| wheel.remove_item(index));
        }
    });
    let a = app.clone();
    window.on_after_win_selected(move |index| {
        let mode = usize::try_from(index).ok().and_then(|i| AFTER_WIN.get(i));
        if let Some((mode, _)) = mode {
            a.act(|wheel, now| wheel.set_after_win(*mode, now));
        }
    });
    let a = app.clone();
    window.on_keep_winner(move || {
        a.act(|wheel, _| wheel.keep_winner());
    });
    let a = app.clone();
    window.on_remove_winner(move || {
        a.act(|wheel, _| wheel.remove_winner());
    });
    let a = app.clone();
    window.on_undo(move || {
        a.act(|wheel, _| wheel.undo());
    });
    let a = app.clone();
    window.on_reset(move || {
        a.act(|wheel, _| wheel.reset());
    });

    let labels: Vec<SharedString> = AFTER_WIN.iter().map(|(_, l)| (*l).into()).collect();
    window.set_after_win_labels(ModelRc::new(VecModel::from(labels)));
    let mode = app.wheel.borrow().after_win();
    let index = AFTER_WIN.iter().position(|(m, _)| *m == mode).unwrap_or(0);
    window.set_after_win(index as i32);
    app.refresh();
    window.run()
}
