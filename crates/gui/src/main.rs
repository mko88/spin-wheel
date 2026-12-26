#![cfg_attr(windows, windows_subsystem = "windows")]

mod dialogs;
mod path;
mod startup_error;
mod store;
mod text;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use i_slint_core::window::WindowInner;
use raw_window_handle::HasWindowHandle;
use slint::{
    ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
    VecModel,
};
use spin_wheel_core::{
    AfterWin, Amount, Change, CloseDelay, Color, Direction, Effect, Font, Item, PALETTE,
    SavedWheel, SavedWheels, ShownSlice, Slowdown, SpinLook, SpinSeconds, SpinSpeed, SpinState,
    SpinWheel, Stage, TextSize, WheelView, WinEffect, WinLook, WinnerStatus, is_valid_name,
};

use unicode_segmentation::UnicodeSegmentation;

use text::{Face, Fit, Fitter, SliceFit};

use store::{SaveError, Saver, Settled, Stored};

slint::include_modules!();

const VERSION: &str = env!("SPIN_WHEEL_VERSION");
const LICENCES: &str = concat!(
    include_str!("../../../LICENSES/canvas-confetti.txt"),
    "\n\n",
    include_str!("../../../LICENSES/fireworks-js.txt"),
);
/// Limit for the image of an effect made of light, a quarter of 1920 x 1080.
const MAX_LIGHT_PIXELS: f32 = 960.0 * 540.0;
/// Half the viewbox size of the slice paths in wheel.slint.
const PATH_RADIUS: f64 = 100.0;
/// Entries of the "Effect" list.
const EFFECTS: [(WinEffect, &str); 6] = [
    (WinEffect::None, "None"),
    (WinEffect::Confetti, "Confetti"),
    (WinEffect::Fireworks, "Fireworks"),
    (WinEffect::Rays, "Light rays"),
    (WinEffect::Lightning, "Lightning"),
    (WinEffect::Random, "Random"),
];
/// Entries of the "After a win" list.
const AFTER_WIN: [(AfterWin, &str); 3] = [
    (AfterWin::Ask, "Ask"),
    (AfterWin::Keep, "Keep item"),
    (AfterWin::Remove, "Remove item"),
];
/// Entries of the "Winner stays" list.
const CLOSING: [(bool, &str); 2] = [(false, "Until dismissed"), (true, "For a set time")];
/// Default weights of names on the wheel and of the winner.
const LABEL_WEIGHT: u16 = 600;
const WINNER_WEIGHT: u16 = 700;
/// Names of the `PALETTE` colours.
const COLOR_NAMES: [&str; PALETTE.len()] = [
    "Red",
    "Amber",
    "Green",
    "Blue",
    "Purple",
    "Orange",
    "Turquoise",
    "Pink",
    "Lime",
    "Indigo",
    "Yellow",
    "Teal",
];
/// Changes closer together than this are saved once.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// Longest time a change waits for the next one.
const SAVE_LIMIT: Duration = Duration::from_secs(2);
const SAMPLES: [&str; 8] = [
    "Pizza", "Sushi", "Tacos", "Ramen", "Burgers", "Curry", "Salad", "Pasta",
];

struct App {
    wheel: RefCell<SpinWheel>,
    view: RefCell<WheelView>,
    clock: Instant,
    timer: Timer,
    /// Slices currently in the window.
    slices: RefCell<Vec<SliceView>>,
    /// Id of the item whose row is open.
    opened: Cell<Option<u64>>,
    /// Its name when the text box got it.
    opened_name: RefCell<String>,
    rows: Rc<VecModel<ItemView>>,
    /// Item ids of `rows`.
    row_ids: RefCell<Vec<u64>>,
    fitter: Fitter,
    /// Texts on the wheel by item id.
    labels: RefCell<HashMap<u64, Label>>,
    /// Id of the item a native dialog is open for.
    dialog: Cell<Option<u64>>,
    /// `None` when changes are not saved.
    saver: RefCell<Option<Saver>>,
    save_timer: Timer,
    /// Runs from the first change not saved yet.
    limit_timer: Timer,
    /// The file, until its state is settled.
    stored: Cell<Option<Stored>>,
    /// Text for the file as of the last change.
    text: RefCell<String>,
    /// Why the last save failed, empty if it did not.
    save_error: RefCell<String>,
    wheels: RefCell<SavedWheels>,
    wheel_rows: Rc<VecModel<SavedWheelView>>,
    /// The entries of `AFTER_WIN` and `EFFECTS` in the menu.
    after_win_menu: Rc<VecModel<MenuChoice>>,
    effect_menu: Rc<VecModel<MenuChoice>>,
    /// As for the current wheel.
    wheels_saver: RefCell<Option<Saver>>,
    wheels_stored: Cell<Option<Stored>>,
    wheels_error: RefCell<String>,
    /// Why the list cannot be saved any more.
    wheels_stopped: RefCell<Option<SaveError>>,
    window: slint::Weak<AppWindow>,
}

/// A name fitted into its slice at rest.
struct Label {
    name: String,
    face: Face,
    text_size: TextSize,
    sweep: f32,
    disc: f32,
    fit: SliceFit,
}

thread_local! {
    /// For results that arrive through the event loop.
    static APP: RefCell<Weak<App>> = const { RefCell::new(Weak::new()) };
}

impl App {
    fn now(&self) -> Duration {
        self.clock.elapsed()
    }

    /// Passes input to the wheel, then shows the outcome.
    fn act<T>(self: &Rc<Self>, input: impl FnOnce(&mut SpinWheel, Duration) -> T) -> T {
        let result = input(&mut self.wheel.borrow_mut(), self.now());
        self.refresh();
        self.note_change();
        result
    }

    /// Saves soon if there is something new.
    fn note_change(self: &Rc<Self>) {
        if self.saver.borrow().is_none() {
            return;
        }
        let text = self.wheel.borrow().to_json();
        if *self.text.borrow() != text {
            self.text.replace(text);
            self.save_soon();
        }
    }

    fn save_soon(self: &Rc<Self>) {
        let save = || {
            let app = Rc::downgrade(self);
            move || {
                if let Some(app) = app.upgrade() {
                    app.save();
                }
            }
        };
        let once = TimerMode::SingleShot;
        self.save_timer.start(once, SAVE_DELAY, save());
        if !self.limit_timer.running() {
            self.limit_timer.start(once, SAVE_LIMIT, save());
        }
    }

    fn save(&self) {
        self.save_timer.stop();
        self.limit_timer.stop();
        if let Some(saver) = &*self.saver.borrow() {
            saver.save(0, self.text.borrow().clone());
        }
    }

    /// Deals with the files once the user can see the outcome, then starts
    /// saving.
    fn settle_files(self: &Rc<Self>) {
        let stored = (self.stored.take(), self.wheels_stored.take());
        let ((Some(stored), Some(wheels)), Some(window)) = (stored, self.window.upgrade()) else {
            return;
        };
        let mut notices = Vec::new();
        let text = self.text.borrow().clone();
        let (saver, changed) = start_saver(stored, text, &mut notices);
        self.saver.replace(saver);
        let text = self.wheels.borrow().to_json();
        let (saver, wheels_changed) = start_saver(wheels, text, &mut notices);
        window.set_can_save_wheels(saver.is_some());
        self.wheels_saver.replace(saver);
        window.set_notice(join_notices(&notices).into());
        self.note_change();
        if changed {
            self.save_soon();
        }
        if wheels_changed {
            self.save_wheels();
        }
    }

    fn save_wheels(&self) {
        if let Some(saver) = &*self.wheels_saver.borrow() {
            let wheels = self.wheels.borrow();
            saver.save(wheels.change(), wheels.to_json());
        }
    }

    fn is_saving_wheels(&self) -> bool {
        self.wheels_saver
            .borrow()
            .as_ref()
            .is_some_and(Saver::is_busy)
    }

    /// Shows whether the last saves worked.
    fn show_save_result(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let result = self.saver.borrow().as_ref().and_then(Saver::result);
        if let Some(result) = result {
            if let Err(e @ SaveError::Appeared(_)) = &result {
                self.saver.take();
                add_notice(&window, e.to_string());
            }
            let error = failure(&result).map(|e| {
                format!("Your changes could not be saved ({e}). The next change tries again.")
            });
            self.show_save_error(&window, &self.save_error, error);
        }
        let outcome = self.wheels_saver.borrow().as_ref().map(|saver| {
            let result = saver.result();
            (result, saver.stored())
        });
        if let Some((Some(result), stored)) = outcome {
            self.wheels.borrow_mut().mark_stored(stored);
            window.set_list_save_failed(result.is_err());
            let error = failure(&result).map(|e| {
                format!(
                    "Your list of wheels could not be saved ({e}). Saving or deleting a wheel, or \
                     closing the app, tries again."
                )
            });
            self.show_save_error(&window, &self.wheels_error, error);
            if let Err(e @ SaveError::Appeared(_)) = result {
                self.wheels_saver.take();
                window.set_can_save_wheels(false);
                add_notice(&window, wheels_error(&e));
                self.wheels_stopped.replace(Some(e));
            }
            let wheel = self.wheel.borrow().clone();
            self.show_wheels(&window, &wheel);
            if !self.is_saving_wheels() {
                window.invoke_list_save_ended();
            }
        }
    }

    /// `current` holds the error of the file that was saved.
    fn show_save_error(
        &self,
        window: &AppWindow,
        current: &RefCell<String>,
        error: Option<String>,
    ) {
        let before = current.replace(error.unwrap_or_default());
        if !before.is_empty() || !current.borrow().is_empty() {
            let errors = [&self.save_error, &self.wheels_error].map(|e| e.borrow().clone());
            window.invoke_show_save_error(join_notices(&errors).into());
        }
    }

    /// Saves what is not saved yet and stops saving. The error is about each file
    /// that could not be saved.
    fn close(&self) -> Result<(), String> {
        if let Some(window) = self.window.upgrade() {
            window.invoke_commit_text();
        }
        self.save();
        self.save_wheels();
        let (saver, wheels) = (self.saver.take(), self.wheels_saver.take());
        let wheel = saver.and_then(Saver::finish).and_then(Result::err);
        let wheels = wheels.and_then(Saver::finish).and_then(Result::err);
        let wheels = wheels.or(self.wheels_stopped.take());
        let errors = [
            wheel.map(|e| e.to_string()),
            wheels.map(|e| wheels_error(&e)),
        ];
        let errors: Vec<String> = errors.into_iter().flatten().collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(join_notices(&errors))
        }
    }

    fn refresh(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let wheel = self.wheel.borrow().clone();
        let now = self.now();
        self.view.borrow_mut().sync(&wheel, now);
        let view = self.view.borrow().clone();
        self.fit_labels(&window, &view, now);
        let slices = self.slice_views(&view, now);
        if *self.slices.borrow() != slices {
            self.slices.replace(slices.clone());
            window.set_slices(ModelRc::new(VecModel::from(slices)));
        }
        self.show_open_row(&window, &wheel);
        self.show_rows(&window, &wheel);
        window.set_moving(view.is_moving(now));
        window.set_rest_angle(view.angle(&wheel, now) as f32);
        window.set_winner_path(winner_path(&view, &wheel, now));
        show_state(&window, &wheel, now);
        self.show_wheels(&window, &wheel);
        self.show_big_text(&window, &wheel, now);
        self.schedule(&wheel, now);
    }

    /// Fits the names into the slices as they will be at rest.
    fn fit_labels(&self, window: &AppWindow, view: &WheelView, now: Duration) {
        let (disc, hub) = (window.get_wheel_disc(), window.get_wheel_hub());
        let mut labels = self.labels.borrow_mut();
        let slices = view.slices(now);
        labels.retain(|id, _| slices.iter().any(|s| s.id == *id));
        for slice in slices.iter().filter(|s| s.rest > 0.0) {
            let (face, sweep) = (face(slice.item, LABEL_WEIGHT), slice.rest as f32);
            let name = &slice.item.name;
            let text_size = slice.item.text_size;
            let same = |l: &Label| {
                l.name == *name
                    && l.face == face
                    && l.text_size == text_size
                    && (l.sweep, l.disc) == (sweep, disc)
            };
            if labels.get(&slice.id).is_some_and(same) {
                continue;
            }
            let (size, radius) = (factor(text_size), disc / 2.0);
            let fit = self
                .fitter
                .fit_slice(name, &face, size, sweep, radius, hub / 2.0);
            let label = Label {
                name: name.clone(),
                face,
                text_size,
                sweep,
                disc,
                fit,
            };
            labels.insert(slice.id, label);
        }
    }

    fn slice_views(&self, view: &WheelView, now: Duration) -> Vec<SliceView> {
        let slices = view.slices(now);
        slices.iter().map(|s| self.slice_view(s)).collect()
    }

    fn slice_view(&self, slice: &ShownSlice) -> SliceView {
        let labels = self.labels.borrow();
        let label = labels.get(&slice.id).map(|label| {
            let scale = text::scale_for(slice.sweep as f32, label.sweep);
            LabelView {
                text: label.fit.fit.text.as_str().into(),
                size: label.fit.fit.size * scale,
                right: label.fit.right,
            }
        });
        SliceView {
            path: path::slice_path(slice.start, slice.sweep, PATH_RADIUS).into(),
            mid: slice.label as f32,
            sweep: slice.sweep as f32,
            item: item_view(slice.item),
            label: label.unwrap_or_default(),
        }
    }

    /// Fits the name of the winner into the wheel.
    fn show_big_text(&self, window: &AppWindow, wheel: &SpinWheel, now: Duration) {
        if let Some(big) = wheel.big_result(now) {
            let asking = !big.preview && wheel.winner_status() == Some(WinnerStatus::Asking);
            let (width, height) = (window.get_wheel_width(), window.get_wheel_height());
            // Without margins, paddings and buttons.
            let room = (
                (width - 32.0).min(960.0) - 64.0,
                height - 64.0 - if asking { 48.0 } else { 0.0 },
            );
            let room = (room.0.max(1.0), room.1.max(1.0));
            let most = (height * 0.2).clamp(36.0, 110.0) * factor(big.item.text_size);
            let face = face(big.item, WINNER_WEIGHT);
            let fit = self.fitter.fit_box(&big.item.name, &face, room, most, 24.0);
            window.set_big_text(fitted(&fit));
        }
    }

    /// Closes the open row when its item is gone.
    fn show_open_row(&self, window: &AppWindow, wheel: &SpinWheel) {
        let index = self.opened.get().and_then(|id| wheel.item_index(id));
        if let Some(index) = index {
            let item = &wheel.items()[index];
            if *self.opened_name.borrow() != item.name {
                self.opened_name.replace(item.name.clone());
                window.set_edit_text(item.name.as_str().into());
            }
            window.set_open_styled(
                item.color_chosen || item.font.is_some() || item.text_size != TextSize::default(),
            );
            window.set_open_font(font_label(item.font.as_ref()).into());
            window.set_text_size(item.text_size.percent().into());
        } else {
            self.open_row(None);
        }
        let can_move = |direction| {
            let id = self.opened.get();
            id.is_some_and(|id| wheel.can_move(id, direction))
        };
        window.set_can_move_up(can_move(Direction::Up));
        window.set_can_move_down(can_move(Direction::Down));
        window.set_open_row(index.map_or(-1, |i| i as i32));
    }

    fn open_row(&self, id: Option<u64>) {
        self.opened.set(id);
        self.opened_name.take();
    }

    /// Changes only the rows that differ, so the others keep their focus. When
    /// items change places, the row in use stays and the others go around it.
    fn show_rows(&self, window: &AppWindow, wheel: &SpinWheel) {
        let mut ids = self.row_ids.borrow_mut();
        let focused = usize::try_from(window.get_focused_row()).ok();
        let focused = focused.and_then(|row| ids.get(row).copied());
        for row in (0..ids.len()).rev() {
            if wheel.item_index(ids[row]).is_none() {
                ids.remove(row);
                self.rows.remove(row);
            }
        }
        let used = focused.or(self.opened.get());
        for (row, item) in wheel.items().iter().enumerate() {
            let (id, view) = (wheel.item_id(row).unwrap_or_default(), item_view(item));
            while let Some(from) = ids.iter().skip(row + 1).position(|i| *i == id) {
                let from = row + 1 + from;
                let (from, to) = if used == Some(id) {
                    (row, from)
                } else {
                    (from, row)
                };
                let id = ids.remove(from);
                ids.insert(to, id);
                let view = self.rows.remove(from);
                self.rows.insert(to, view);
            }
            if ids.get(row) != Some(&id) {
                ids.insert(row, id);
                self.rows.insert(row, view);
            } else if self.rows.row_data(row).as_ref() != Some(&view) {
                self.rows.set_row_data(row, view);
            }
        }
        drop(ids);
        if let Some(id) = focused {
            match wheel.item_index(id) {
                Some(row) => window.set_focused_row(row as i32),
                None => window.invoke_focus_main(),
            }
        }
    }

    /// Changes only the rows that differ.
    fn show_wheels(&self, window: &AppWindow, wheel: &SpinWheel) {
        let wheels = self.wheels.borrow();
        let changed = wheels.is_changed(wheel);
        let open = wheel.saved_as().and_then(|name| wheels.find(name));
        let open = open.map(SavedWheel::name);
        let views = wheels
            .wheels()
            .iter()
            .map(|saved| saved_wheel_view(saved, open == Some(saved.name()), changed));
        show_in(&self.wheel_rows, views);
        window.set_wheel_name(wheel.saved_as().unwrap_or_default().into());
        window.set_wheel_is_saved(wheels.is_up_to_date(wheel));
        window.set_can_discard(wheels.can_discard(wheel));
        let saving = self.is_saving_wheels() && wheels.can_discard_once_stored(wheel);
        window.set_wheel_is_being_saved(saving);
        window.set_can_restore(wheels.can_restore(wheel));
        show_choice(&self.after_win_menu, &AFTER_WIN, wheel.after_win());
        show_choice(&self.effect_menu, &EFFECTS, wheel.win_look().effect);
    }

    /// Choosing the checked entry of a menu again unchecks it.
    fn check_menu_again(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        Timer::single_shot(MENU_DELAY, move || {
            if let Some(app) = app.upgrade() {
                app.refresh();
            }
        });
    }

    fn act_and_show_settings(self: &Rc<Self>, act: impl FnOnce(&mut SpinWheel, Duration)) {
        self.act(act);
        if let Some(window) = self.window.upgrade() {
            show_settings(&window, &self.wheel.borrow());
        }
    }

    fn change_wheels(self: &Rc<Self>, change: impl FnOnce(&mut SavedWheels, &mut SpinWheel)) {
        let mut wheels = self.wheels.borrow().clone();
        change(&mut wheels, &mut self.wheel.borrow_mut());
        self.wheels.replace(wheels);
        self.save_wheels();
        self.refresh();
        self.note_change();
    }

    fn style(self: &Rc<Self>, id: Option<u64>, style: Style) {
        let Some(id) = id else {
            return;
        };
        self.act(|wheel, _| match style {
            Style::Color(color) => wheel.set_item_color(id, color),
            Style::Font(font) => wheel.set_item_font(id, Some(font)),
            Style::TextSize(size) => wheel.set_item_text_size(id, size),
            Style::Default => wheel.clear_item_style(id),
        });
    }

    /// The item of the open row, unless a native dialog is already open or the wheel
    /// spins.
    fn open_dialog(&self) -> Option<(AppWindow, Item)> {
        let wheel = self.wheel.borrow();
        let id = self.opened.get()?;
        let index = wheel.item_index(id)?;
        if self.dialog.get().is_some() || !wheel.can_edit() {
            return None;
        }
        let window = self.window.upgrade()?;
        self.dialog.set(Some(id));
        Some((window, wheel.items()[index].clone()))
    }

    fn schedule(self: &Rc<Self>, wheel: &SpinWheel, now: Duration) {
        let next = [
            wheel.next_update(now),
            wheel.next_celebration_change(now),
            self.view.borrow().next_change(now),
        ];
        let Some(delay) = next.into_iter().flatten().min() else {
            self.timer.stop();
            return;
        };
        let app = Rc::downgrade(self);
        let delay = delay.max(Duration::from_millis(1));
        self.timer.start(TimerMode::SingleShot, delay, move || {
            if let Some(app) = app.upgrade() {
                app.tick();
            }
        });
    }

    fn tick(self: &Rc<Self>) {
        // A text being typed goes with its item and comes back with it.
        let removed = {
            let wheel = self.wheel.borrow();
            let winner = wheel.winner_index().and_then(|i| wheel.item_id(i));
            let due = wheel.next_update(self.now()) == Some(Duration::ZERO);
            winner.filter(|_| due && wheel.winner_status() == Some(WinnerStatus::Removing))
        };
        if removed.is_some()
            && removed == self.opened.get()
            && let Some(window) = self.window.upgrade()
        {
            window.invoke_commit_text();
        }
        self.act(SpinWheel::update);
    }
}

enum Style {
    Color(Color),
    Font(Font),
    TextSize(TextSize),
    Default,
}

/// Applies the outcome of a native dialog, if the item is still there.
fn close_dialog(style: Option<Style>) {
    if let Some(app) = APP.with_borrow(Weak::upgrade) {
        let id = app.dialog.take();
        if let Some(style) = style {
            app.style(id, style);
        }
    }
}

/// Deals with a file as it was found. No saver if the file has to stay as it is;
/// true if it does not match `text`, what was read from it.
fn start_saver(stored: Stored, text: String, notices: &mut Vec<String>) -> (Option<Saver>, bool) {
    let Settled {
        notice,
        path,
        new,
        changed,
    } = stored.settle();
    notices.push(notice);
    let Some(path) = path else {
        return (None, false);
    };
    let current = (!changed).then_some(text);
    let started = Saver::start(path, new, current, || {
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(app) = APP.with_borrow(Weak::upgrade) {
                app.show_save_result();
            }
        });
    });
    match started {
        Ok(saver) => (Some(saver), changed),
        Err(e) => {
            notices.push(format!("Changes will not be saved ({e})."));
            (None, false)
        }
    }
}

/// The error of a save that can be tried again.
fn failure(result: &Result<(), SaveError>) -> Option<&std::io::Error> {
    match result {
        Err(SaveError::Failed(e)) => Some(e),
        _ => None,
    }
}

fn wheels_error(error: &SaveError) -> String {
    match error {
        SaveError::Appeared(path) => format!(
            "A list of saved wheels that could not be found at the start is there now. It stays as \
             it is, so the wheels you have saved since the start are not in it. Start the app again \
             to use it: {}",
            path.display()
        ),
        SaveError::Failed(e) => format!("Your list of wheels could not be saved: {e}"),
    }
}

fn add_notice(window: &AppWindow, notice: String) {
    let notices = [window.get_notice().into(), notice];
    window.set_notice(join_notices(&notices).into());
}

/// Changes only the rows that differ.
fn show_in<T: Clone + PartialEq + 'static>(rows: &VecModel<T>, views: impl Iterator<Item = T>) {
    let mut count = 0;
    for view in views {
        match rows.row_data(count) {
            Some(shown) if shown == view => {}
            Some(_) => rows.set_row_data(count, view),
            None => rows.push(view),
        }
        count += 1;
    }
    while rows.row_count() > count {
        rows.remove(rows.row_count() - 1);
    }
}

fn show_choice<T: Copy + PartialEq>(rows: &VecModel<MenuChoice>, entries: &[(T, &str)], chosen: T) {
    let views = entries.iter().map(|(value, text)| MenuChoice {
        text: (*text).into(),
        checked: *value == chosen,
    });
    show_in(rows, views);
}

/// Until the native menu has taken over a change of its checks. It does so after
/// the event and compares them with those before.
const MENU_DELAY: Duration = Duration::from_millis(50);

/// A name for the native menu, where `&` marks a key and texts do not wrap.
fn menu_text(text: &str) -> String {
    const MOST: usize = 40;
    let mut start: String = text.graphemes(true).take(MOST).collect();
    if start.len() < text.len() {
        start.push('…');
    }
    start.replace('&', "&&")
}

fn menu_title(action: &str, change: Option<Change>) -> SharedString {
    match change {
        Some(change) => slint::format!("{action}: {}", menu_text(&describe(change))),
        None => action.into(),
    }
}

fn saved_wheel_view(saved: &SavedWheel, open: bool, changed: bool) -> SavedWheelView {
    let count = saved.items().len();
    let items = if count == 1 { "item" } else { "items" };
    let state = match open {
        true if changed => ", on the wheel with changes",
        true => ", on the wheel",
        false => "",
    };
    SavedWheelView {
        name: saved.name().into(),
        details: slint::format!("{count} {items}{state}"),
        title: menu_text(saved.name()).into(),
        checked: open,
        on_wheel: open,
    }
}

fn show_settings(window: &AppWindow, wheel: &SpinWheel) {
    let look = wheel.win_look();
    window.set_after_win(index_of(&AFTER_WIN, wheel.after_win()));
    window.set_win_effect(index_of(&EFFECTS, look.effect));
    window.set_win_amount(look.amount.level().into());
    window.set_closing(index_of(&CLOSING, look.closes_by_itself));
    window.set_closing_seconds(look.closes_after.level().into());
    let look = wheel.spin_look();
    window.set_spin_seconds(look.seconds.level().into());
    window.set_spin_speed(look.speed.level().into());
    window.set_spin_slowdown(look.slowdown.level().into());
}

fn font_label(font: Option<&Font>) -> String {
    let Some(font) = font else {
        return "default".into();
    };
    let mut label = font.family.clone();
    if font.weight >= 600 {
        label.push_str(", bold");
    }
    if font.italic {
        label.push_str(", italic");
    }
    label
}

/// What undo or redo would do.
fn describe(change: Change) -> String {
    match change {
        Change::Restore(item) => format!("restore {}", item.name),
        Change::Remove(item) => format!("remove {}", item.name),
        Change::Rename { to, .. } => format!("change text to {to}"),
        Change::Move(item) => format!("move {}", item.name),
    }
}

fn fitted(fit: &Fit) -> FittedText {
    FittedText {
        text: fit.text.as_str().into(),
        size: fit.size,
    }
}

fn factor(size: TextSize) -> f32 {
    f32::from(size.percent()) / 100.0
}

/// Font of an item, `weight` being the default of the place it is shown.
fn face(item: &Item, weight: u16) -> Face {
    let font = item.font.as_ref();
    Face {
        family: font.map(|f| f.family.clone()).unwrap_or_default(),
        weight: font.map_or(weight, |f| f.weight),
        italic: font.is_some_and(|f| f.italic),
    }
}

fn item_view(item: &Item) -> ItemView {
    let font = item.font.as_ref();
    ItemView {
        name: item.name.as_str().into(),
        fill: to_slint(item.color),
        ink: to_slint(item.color.ink()),
        family: font.map(|f| f.family.as_str().into()).unwrap_or_default(),
        weight: font.map_or(0, |f| f.weight.into()),
        italic: font.is_some_and(|f| f.italic),
    }
}

/// Outline of the winning slice, empty when there is none.
fn winner_path(view: &WheelView, wheel: &SpinWheel, now: Duration) -> SharedString {
    let id = wheel.winner_index().and_then(|i| wheel.item_id(i));
    id.and_then(|id| view.slice_of(id, now))
        .map(|s| path::slice_path(s.start, s.sweep, PATH_RADIUS))
        .unwrap_or_default()
        .into()
}

fn show_state(window: &AppWindow, wheel: &SpinWheel, now: Duration) {
    window.set_can_spin(wheel.can_spin());
    window.set_can_edit(wheel.can_edit());
    window.set_spinning(wheel.state() == SpinState::Spinning);
    window.set_can_undo(wheel.can_undo());
    window.set_can_reset(wheel.can_reset());
    window.set_undo_label(wheel.undo_change().map(describe).unwrap_or_default().into());
    window.set_undo_title(menu_title("Undo", wheel.undo_change()));
    window.set_redo_title(menu_title("Redo", wheel.redo_change()));
    window.set_won_count(wheel.won_count() as i32);
    window.set_can_redo(wheel.can_redo());
    window.set_redo_label(wheel.redo_change().map(describe).unwrap_or_default().into());
    let big = wheel.big_result(now);
    if let Some(big) = big {
        window.set_big_item(item_view(big.item));
        window.set_big_preview(big.preview);
    }
    window.set_big_result(big.is_some());
    window.set_celebrating(wheel.is_celebrating(now));
    window.set_effect_colors(ModelRc::new(VecModel::from(effect_colors(wheel, now))));
    window.set_effect_is_light(wheel.effect(now).is_some_and(|(e, _)| e.is_light()));
    window.set_effect_in_front(wheel.effect(now).is_some_and(|(e, _)| e.is_in_front()));
    window.set_animating(wheel.is_animating(now));
    window.set_result(match wheel.winner_status() {
        None => ResultKind::None,
        Some(WinnerStatus::Kept) => ResultKind::Kept,
        Some(WinnerStatus::Asking) => ResultKind::Asking,
        Some(WinnerStatus::Removing) => ResultKind::Removing,
        Some(WinnerStatus::Removed) => ResultKind::Removed,
    });
}

fn effect_colors(wheel: &SpinWheel, now: Duration) -> Vec<slint::Color> {
    let layers = wheel.effect(now).map(|(effect, _)| effect.layers());
    layers
        .unwrap_or_default()
        .iter()
        .map(|l| to_slint(l.color).with_alpha(l.opacity as f32))
        .collect()
}

/// The current frame of an effect made of light, at half the resolution of the
/// screen or less.
fn light_image(
    wheel: &SpinWheel,
    now: Duration,
    (width, height, center_y, radius): (f32, f32, f32, f32),
    scale: f32,
) -> slint::Image {
    let Some((effect, elapsed)) = wheel.effect(now).filter(|(e, _)| e.is_light()) else {
        return slint::Image::default();
    };
    if width < 1.0 || height < 1.0 {
        return slint::Image::default();
    }
    let most = (MAX_LIGHT_PIXELS / (width * height)).sqrt();
    let scale = most.min(scale / 2.0);
    let (columns, rows) = ((width * scale).ceil(), (height * scale).ceil());
    let aspect = f64::from(width / height);
    let stage = Stage {
        aspect,
        center: (aspect / 2.0, f64::from(center_y / height)),
        radius: f64::from(radius / height),
    };
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(columns as u32, rows as u32);
    effect.draw_light(elapsed, stage, columns as usize, pixels.make_mut_bytes());
    // femtovg blends premultiplied colour as `source + (1 - alpha) * behind`, so
    // light with low alpha adds.
    slint::Image::from_rgba8_premultiplied(pixels)
}

/// The shade behind light, small because it has no details.
fn shade_image(width: f32, height: f32) -> slint::Image {
    if width < 1.0 || height < 1.0 {
        return slint::Image::default();
    }
    let scale = 256.0 / width.max(height);
    let (columns, rows) = ((width * scale).ceil(), (height * scale).ceil());
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(columns as u32, rows as u32);
    Effect::draw_shade(columns as usize, pixels.make_mut_bytes());
    slint::Image::from_rgba8_premultiplied(pixels)
}

fn labels<T>(entries: &[(T, &str)]) -> ModelRc<SharedString> {
    let labels: Vec<SharedString> = entries.iter().map(|(_, l)| (*l).into()).collect();
    ModelRc::new(VecModel::from(labels))
}

fn index_of<T: PartialEq>(entries: &[(T, &str)], value: T) -> i32 {
    entries.iter().position(|(v, _)| *v == value).unwrap_or(0) as i32
}

fn entry<T: Copy>(entries: &[(T, &str)], index: i32) -> Option<T> {
    let index = usize::try_from(index).ok()?;
    entries.get(index).map(|(v, _)| *v)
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
    let (window, app) = create(Instant::now(), store::folder())?;
    // The native window opens, or fails to, after the event loop has started.
    let opened = Rc::new(Timer::default());
    let (a, timer) = (app.clone(), opened.clone());
    opened.start(TimerMode::Repeated, Duration::from_millis(20), move || {
        let window = a.window.upgrade();
        if window.is_some_and(|w| w.window().window_handle().window_handle().is_ok()) {
            timer.stop();
            a.settle_files();
        }
    });
    let result = window.run();
    if let Err(e) = app.close() {
        startup_error::show(&format!("Your last changes could not be saved.\n\n{e}"));
    }
    result
}

fn join_notices(notices: &[String]) -> String {
    let shown: Vec<&str> = notices.iter().map(String::as_str).collect();
    shown.join("\n\n").trim().into()
}

/// Measures with a hidden text of the window. Not for use in bindings.
fn measure(window: slint::Weak<AppWindow>) -> text::Measure {
    Box::new(move |text, face| {
        let Some(window) = window.upgrade() else {
            return (1.0, 1.0);
        };
        window.set_measured(ItemView {
            name: text.into(),
            family: face.family.as_str().into(),
            weight: face.weight.into(),
            italic: face.italic,
            ..ItemView::default()
        });
        (window.get_measured_width(), window.get_measured_height())
    })
}

/// `folder` holds the saved files.
fn create(
    clock: Instant,
    folder: Option<PathBuf>,
) -> Result<(AppWindow, Rc<App>), slint::PlatformError> {
    let window = AppWindow::new()?;
    window.set_version(VERSION.into());
    window.set_licences(LICENCES.into());

    let (wheel, stored) = store::read(folder.clone());
    let (wheels, wheels_stored) = store::read_wheels(folder);
    let mut wheel = wheel.unwrap_or_else(|| SpinWheel::with_names(SAMPLES));
    let wheels = wheels.unwrap_or_default();
    wheels.recognize(&mut wheel);
    let text = wheel.to_json();
    let app = Rc::new(App {
        view: RefCell::new(WheelView::new(&wheel, Duration::ZERO)),
        wheel: RefCell::new(wheel),
        clock,
        timer: Timer::default(),
        slices: RefCell::default(),
        opened: Cell::new(None),
        opened_name: RefCell::default(),
        rows: Rc::new(VecModel::default()),
        row_ids: RefCell::default(),
        fitter: Fitter::new(measure(window.as_weak())),
        labels: RefCell::default(),
        dialog: Cell::new(None),
        saver: RefCell::new(None),
        save_timer: Timer::default(),
        limit_timer: Timer::default(),
        stored: Cell::new(Some(stored)),
        text: RefCell::new(text),
        save_error: RefCell::default(),
        wheels: RefCell::new(wheels),
        wheel_rows: Rc::new(VecModel::default()),
        after_win_menu: Rc::new(VecModel::default()),
        effect_menu: Rc::new(VecModel::default()),
        wheels_saver: RefCell::new(None),
        wheels_stored: Cell::new(Some(wheels_stored)),
        wheels_error: RefCell::default(),
        wheels_stopped: RefCell::default(),
        window: window.as_weak(),
    });
    APP.set(Rc::downgrade(&app));

    let a = app.clone();
    window.on_frame_angle(move |_| a.view.borrow().angle(&a.wheel.borrow(), a.now()) as f32);
    let a = app.clone();
    window.on_frame_slice(move |index, _| {
        let view = a.view.borrow();
        let slice = usize::try_from(index)
            .ok()
            .and_then(|i| view.slice(i, a.now()));
        slice.as_ref().map(|s| a.slice_view(s)).unwrap_or_default()
    });
    let a = app.clone();
    window.on_frame_winner_path(move |_| winner_path(&a.view.borrow(), &a.wheel.borrow(), a.now()));
    let a = app.clone();
    window.on_big_scale(move |_| {
        let wheel = a.wheel.borrow();
        wheel.big_result(a.now()).map_or(1.0, |b| b.scale as f32)
    });
    let a = app.clone();
    window.on_effect_path(move |layer, _, width, height, center_y| {
        let wheel = a.wheel.borrow();
        let (Some((effect, elapsed)), Ok(layer)) = (wheel.effect(a.now()), usize::try_from(layer))
        else {
            return SharedString::new();
        };
        if height <= 0.0 {
            return SharedString::new();
        }
        let aspect = f64::from(width / height);
        let stage = Stage {
            aspect,
            center: (aspect / 2.0, f64::from(center_y / height)),
            radius: 0.0,
        };
        let particles = effect.particles(layer, elapsed, stage);
        path::particle_path(&particles, height.into()).into()
    });
    let a = app.clone();
    window.on_effect_opacity(move |_| {
        let wheel = a.wheel.borrow();
        let effect = wheel.effect(a.now());
        effect.map_or(0.0, |(effect, elapsed)| effect.opacity(elapsed) as f32)
    });
    window.on_effect_shade_image(shade_image);
    let a = app.clone();
    window.on_effect_shade(move |_| {
        let wheel = a.wheel.borrow();
        let effect = wheel.effect(a.now());
        effect.map_or(0.0, |(effect, elapsed)| effect.shade(elapsed) as f32)
    });
    let a = app.clone();
    window.on_effect_light(move |_, width, height, center_y, radius| {
        let scale = a
            .window
            .upgrade()
            .map_or(1.0, |w| w.window().scale_factor());
        let place = (width, height, center_y, radius);
        light_image(&a.wheel.borrow(), a.now(), place, scale)
    });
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
    window.on_open_item(move |index| {
        let id = usize::try_from(index)
            .ok()
            .and_then(|i| a.wheel.borrow().item_id(i));
        a.open_row(id);
        a.refresh();
    });
    let a = app.clone();
    window.on_save_text(move |name| {
        let Some(id) = a.opened.get() else {
            return true;
        };
        if *a.opened_name.borrow() == name.as_str() {
            return true;
        }
        if !is_valid_name(&name) || !a.wheel.borrow().can_edit() {
            return false;
        }
        a.opened_name.take();
        a.act(|wheel, _| wheel.rename_item(id, &name))
    });
    let a = app.clone();
    window.on_is_active(move || {
        let window = a.window.upgrade();
        window.is_some_and(|w| WindowInner::from_pub(w.window()).active())
    });
    let a = app.clone();
    window.on_restore_text(move || {
        a.opened_name.take();
        a.refresh();
    });
    let a = app.clone();
    window.on_move_item(move |up| {
        if let Some(id) = a.opened.get() {
            let direction = if up { Direction::Up } else { Direction::Down };
            a.act(|wheel, _| wheel.move_item(id, direction));
        }
    });
    let weak = window.as_weak();
    window.on_buttons_hidden(move || {
        let weak = weak.clone();
        // Closes an open tooltip. Not while the key is still being handled.
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(window) = weak.upgrade() {
                let left = slint::platform::WindowEvent::PointerExited;
                window.window().dispatch_event(left);
            }
        });
    });
    let a = app.clone();
    window.on_resized(move || a.refresh());
    let a = app.clone();
    window.on_swatch_clicked(move |index| {
        let color = usize::try_from(index).ok().and_then(|i| PALETTE.get(i));
        if let Some(color) = color {
            a.style(a.opened.get(), Style::Color(*color));
        }
    });
    let a = app.clone();
    window.on_text_size_changed(move |percent| {
        let size = u8::try_from(percent).ok().and_then(TextSize::new);
        if let Some(size) = size {
            a.style(a.opened.get(), Style::TextSize(size));
        }
    });
    let a = app.clone();
    window.on_clear_style(move || a.style(a.opened.get(), Style::Default));
    let a = app.clone();
    window.on_choose_color(move || {
        if let Some((window, item)) = a.open_dialog() {
            dialogs::choose_color(window.window(), item.color, |color| {
                close_dialog(color.map(Style::Color));
            });
        }
    });
    let a = app.clone();
    window.on_choose_font(move || {
        if let Some((window, item)) = a.open_dialog() {
            let font = item.font.unwrap_or_else(|| Font {
                family: "Segoe UI".into(),
                weight: Font::REGULAR,
                italic: false,
            });
            dialogs::choose_font(window.window(), font, |font| {
                close_dialog(font.map(Style::Font));
            });
        }
    });
    let a = app.clone();
    window.on_after_win_selected(move |index| {
        if let Some(mode) = entry(&AFTER_WIN, index) {
            a.act(|wheel, now| wheel.set_after_win(mode, now));
        }
    });
    let a = app.clone();
    window.on_win_look_changed(move |effect, amount, closing, after| {
        let amount = u8::try_from(amount).ok().and_then(Amount::new);
        let after = u8::try_from(after).ok().and_then(CloseDelay::new);
        if let (Some(effect), Some(amount), Some(closes_by_itself), Some(closes_after)) = (
            entry(&EFFECTS, effect),
            amount,
            entry(&CLOSING, closing),
            after,
        ) {
            let look = WinLook {
                effect,
                amount,
                closes_by_itself,
                closes_after,
            };
            a.act(|wheel, now| wheel.set_win_look(look, now));
        }
    });
    let a = app.clone();
    window.on_spin_look_changed(move |seconds, speed, slowdown| {
        let level = |value: i32| u8::try_from(value).ok();
        if let (Some(seconds), Some(speed), Some(slowdown)) = (
            level(seconds).and_then(SpinSeconds::new),
            level(speed).and_then(SpinSpeed::new),
            level(slowdown).and_then(Slowdown::new),
        ) {
            let look = SpinLook {
                seconds,
                speed,
                slowdown,
            };
            a.act(|wheel, _| wheel.set_spin_look(look));
        }
    });
    let a = app.clone();
    window.on_preview(move || {
        a.act(|wheel, now| wheel.preview_win(now, fastrand::u64(..)));
    });
    let a = app.clone();
    window.on_dismiss(move || {
        a.act(|wheel, now| wheel.dismiss(now));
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
    window.on_redo(move || {
        a.act(|wheel, _| wheel.redo());
    });
    let a = app.clone();
    window.on_reset(move || {
        a.act(|wheel, _| wheel.reset());
    });
    let a = app.clone();
    window.on_is_wheel_name_taken(move |name| a.wheels.borrow().find(&name).is_some());
    let a = app.clone();
    window.on_save_wheel(move |name| {
        a.change_wheels(|wheels, wheel| {
            wheel.save_as(wheels, &name);
        });
    });
    let a = app.clone();
    window.on_load_wheel(move |name| {
        let saved = a.wheels.borrow().find(&name).cloned();
        if let Some(saved) = saved {
            a.act_and_show_settings(|wheel, _| {
                wheel.load(&saved);
            });
        }
    });
    let a = app.clone();
    window.on_delete_wheel(move |name| {
        a.change_wheels(|wheels, _| {
            wheels.delete(&name);
        });
    });
    let a = app.clone();
    window.on_new_wheel(move || {
        a.act(|wheel, _| wheel.start_new());
    });
    let a = app.clone();
    window.on_choose_after_win(move |index| {
        let chosen = a.wheel.borrow().after_win();
        match entry(&AFTER_WIN, index) {
            Some(mode) if mode != chosen => {
                a.act_and_show_settings(|wheel, now| wheel.set_after_win(mode, now));
            }
            _ => a.check_menu_again(),
        }
    });
    let a = app.clone();
    window.on_choose_effect(move |index| {
        let look = a.wheel.borrow().win_look();
        match entry(&EFFECTS, index) {
            Some(effect) if effect != look.effect => {
                let look = WinLook { effect, ..look };
                a.act_and_show_settings(|wheel, now| wheel.set_win_look(look, now));
            }
            _ => a.check_menu_again(),
        }
    });
    let a = app.clone();
    window.on_open_from_menu(move |name| {
        let app = Rc::downgrade(&a);
        Timer::single_shot(MENU_DELAY, move || {
            if let Some(app) = app.upgrade() {
                app.refresh();
                if let Some(window) = app.window.upgrade() {
                    window.invoke_start_load(name);
                }
            }
        });
    });

    let swatches: Vec<SwatchView> = PALETTE
        .iter()
        .zip(COLOR_NAMES)
        .map(|(color, name)| SwatchView {
            fill: to_slint(*color),
            ink: to_slint(color.ink()),
            name: name.into(),
        })
        .collect();
    window.set_swatches(ModelRc::new(VecModel::from(swatches)));
    window.set_after_win_labels(labels(&AFTER_WIN));
    window.set_effect_labels(labels(&EFFECTS));
    window.set_least_amount(Amount::MIN.level().into());
    window.set_most_amount(Amount::MAX.level().into());
    window.set_closing_labels(labels(&CLOSING));
    window.set_items(app.rows.clone().into());
    window.set_least_spin_seconds(SpinSeconds::MIN.level().into());
    window.set_most_spin_seconds(SpinSeconds::MAX.level().into());
    window.set_least_spin_speed(SpinSpeed::MIN.level().into());
    window.set_most_spin_speed(SpinSpeed::MAX.level().into());
    window.set_least_slowdown(Slowdown::MIN.level().into());
    window.set_most_slowdown(Slowdown::MAX.level().into());
    window.set_least_text_size(TextSize::MIN.percent().into());
    window.set_most_text_size(TextSize::MAX.percent().into());
    window.set_text_size_step(TextSize::STEP.into());
    window.set_least_seconds(CloseDelay::MIN.level().into());
    window.set_most_seconds(CloseDelay::MAX.level().into());
    window.set_saved_wheels(app.wheel_rows.clone().into());
    window.set_after_win_menu(app.after_win_menu.clone().into());
    window.set_effect_menu(app.effect_menu.clone().into());
    show_settings(&window, &app.wheel.borrow());
    app.refresh();
    Ok((window, app))
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;
    use std::path::Path;

    use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty};
    use i_slint_core::animations::CURRENT_ANIMATION_DRIVER;
    use i_slint_core::item_tree::{ItemRc, ItemTreeVTable, ParentItemTraversalMode};
    use i_slint_core::items::{
        AccessibleRole, BoxShadow, Clip, ComplexText, ImageItem, ItemVTable, Opacity,
        Path as PathItem, SimpleText, TextInput,
    };
    use i_slint_core::window::PopupWindowLocation;
    use slint::platform::{Key, WindowEvent};
    use tempfile::tempdir;
    use vtable::{HasStaticVTable, VRcMapped};

    use super::*;

    fn open() -> (AppWindow, Rc<App>) {
        open_file(None)
    }

    fn open_with(folder: &Path) -> (AppWindow, Rc<App>) {
        let (window, app) = open_file(Some(folder.into()));
        app.settle_files();
        settle();
        (window, app)
    }

    fn open_file(folder: Option<PathBuf>) -> (AppWindow, Rc<App>) {
        thread_local! {
            static INIT: () = i_slint_backend_testing::init_no_event_loop();
        }
        INIT.with(|()| ());
        let started = Instant::now() - Duration::from_secs(60);
        let (window, app) = create(started, folder).unwrap();
        window.show().unwrap();
        window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        (window, app)
    }

    fn press(window: &AppWindow, key: impl Into<SharedString>) {
        let text = key.into();
        let window = window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        settle();
    }

    /// Until a row just opened is in view.
    fn show_open_row() {
        for _ in 0..8 {
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
        }
    }

    /// Runs `changed` handlers.
    fn settle() {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    }

    fn win(app: &Rc<App>, after_win: AfterWin) {
        win_ago(app, after_win, Duration::ZERO);
    }

    fn win_ago(app: &Rc<App>, after_win: AfterWin, ago: Duration) {
        app.act(|wheel, now| {
            let now = now - ago;
            wheel.set_after_win(after_win, now);
            let mut trial = wheel.clone();
            let length = trial.start_spin(now, 1).unwrap();
            wheel.start_spin(now - length, 1).unwrap();
            assert!(wheel.update(now));
        });
        settle();
    }

    fn remove_now(app: &Rc<App>) {
        assert!(app.act(|wheel, now| wheel.update(now + Duration::from_secs(60))));
        settle();
    }

    fn assert_space_spins(window: &AppWindow, app: &App) {
        assert_ne!(app.wheel.borrow().state(), SpinState::Spinning);
        press(window, " ");
        assert_eq!(app.wheel.borrow().state(), SpinState::Spinning);
    }

    /// Presses Tab until `focused` holds.
    fn tab_to(window: &AppWindow, focused: impl Fn() -> bool) {
        for _ in 0..60 {
            if focused() {
                return;
            }
            press(window, Key::Tab);
        }
        panic!("not reached");
    }

    /// Every item of one kind in the window.
    fn all<T: HasStaticVTable<ItemVTable>>(
        window: &AppWindow,
    ) -> Vec<(ItemRc, VRcMapped<ItemTreeVTable, T>)> {
        let found = RefCell::new(Vec::new());
        let root = WindowInner::from_pub(window.window()).component();
        ItemRc::new_root(root).visit_descendants(|item| {
            if let Some(typed) = item.downcast::<T>() {
                found.borrow_mut().push((item.clone(), typed));
            }
            ControlFlow::<()>::Continue(())
        });
        found.into_inner()
    }

    #[derive(Debug)]
    struct Bounds {
        left: f32,
        right: f32,
        top: f32,
        bottom: f32,
    }

    /// Place of an item in the window.
    fn bounds(item: &ItemRc) -> Bounds {
        let place = item.geometry();
        let (at, size) = (item.map_to_window(place.origin), place.size);
        Bounds {
            left: at.x,
            right: at.x + size.width,
            top: at.y,
            bottom: at.y + size.height,
        }
    }

    fn visible_texts(window: &AppWindow) -> Vec<ItemRc> {
        let simple = all::<SimpleText>(window).into_iter().map(|(item, _)| item);
        let complex = all::<ComplexText>(window).into_iter().map(|(item, _)| item);
        simple
            .chain(complex)
            .filter(|i| i.is_visible() && !text_of(i).is_empty())
            .collect()
    }

    fn text_of(item: &ItemRc) -> SharedString {
        if let Some(text) = item.downcast::<SimpleText>() {
            return text.as_pin_ref().text();
        }
        let text = item.downcast::<ComplexText>();
        text.map(|t| t.as_pin_ref().text()).unwrap_or_default()
    }

    /// How often a visible text starts with `start`.
    fn count_text(window: &AppWindow, start: &str) -> usize {
        let texts = visible_texts(window);
        texts
            .iter()
            .filter(|i| text_of(i).starts_with(start))
            .count()
    }

    fn assert_covers_the_wheel(window: &AppWindow, item: &ItemRc) {
        let size = item.geometry().size;
        assert!(size.width >= window.get_wheel_width() && size.width > 300.0);
        assert!(size.height >= window.get_wheel_height() && size.height > 300.0);
        let parent = item
            .parent_item(ParentItemTraversalMode::StopAtPopups)
            .unwrap();
        assert!(parent.downcast::<Clip>().is_some());
        assert_eq!(parent.geometry().size, size);
        assert!(item.is_visible());
    }

    /// Paths of the effect: not slices, the pointer or the arrows of the button.
    fn effect_paths(window: &AppWindow) -> Vec<(ItemRc, VRcMapped<ItemTreeVTable, PathItem>)> {
        let mut paths = all::<PathItem>(window);
        paths.retain(|(_, p)| ![200.0, 100.0, 38.0].contains(&p.as_pin_ref().viewbox_width()));
        paths
    }

    /// Images of the effect: not the icons of the widgets.
    fn effect_images(window: &AppWindow) -> Vec<(ItemRc, VRcMapped<ItemTreeVTable, ImageItem>)> {
        let mut images = all::<ImageItem>(window);
        images.retain(|(item, _)| item.geometry().size.width > 100.0);
        images
    }

    /// Size, offset and length of every picture in an icon file.
    fn icon_entries(file: &[u8]) -> Vec<(u32, usize, usize)> {
        assert_eq!(file[..4], [0, 0, 1, 0]);
        let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        (0..usize::from(file[4]))
            .map(|i| 6 + 16 * i)
            .map(|at| {
                assert_eq!(file[at], file[at + 1]);
                let size = if file[at] == 0 { 256 } else { file[at].into() };
                (size, number(at + 12) as usize, number(at + 8) as usize)
            })
            .collect()
    }

    #[test]
    fn the_icon_file_has_every_size() {
        let file = include_bytes!("../icon/spin-wheel.ico");
        let entries = icon_entries(file);
        let sizes: Vec<u32> = entries.iter().map(|(size, ..)| *size).collect();
        assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 256]);
        for (size, start, length) in entries {
            let picture = &file[start..start + length];
            if size == 256 {
                assert!(picture.starts_with(b"\x89PNG"));
            } else {
                // Uncompressed, 32 bits per pixel.
                assert_eq!(picture[..4], 40u32.to_le_bytes());
                assert_eq!(picture[14], 32);
                assert!(length > (size * size * 4) as usize);
            }
        }
    }

    #[test]
    fn the_window_shows_the_wheel_as_its_icon() {
        let (window, _app) = open();
        let item = WindowInner::from_pub(window.window())
            .window_item()
            .unwrap();
        let icon = item.as_pin_ref().icon();
        assert_eq!((icon.size().width, icon.size().height), (64, 64));
        let pixels = icon.to_rgba8().unwrap();
        let at = |x: u32, y: u32| pixels.as_slice()[(y * pixels.width() + x) as usize];
        let color = |x, y| Color::rgb(u32::from_be_bytes([0, at(x, y).r, at(x, y).g, at(x, y).b]));
        assert_eq!(at(63, 2).a, 0);
        assert_eq!(color(28, 32), Color::rgb(0xffffff));
        // Slices in the colours of the first items.
        assert_eq!(color(40, 52), PALETTE[1]);
        assert_eq!(color(16, 52), PALETTE[2]);
        assert_eq!(color(5, 32), PALETTE[3]);
        assert_eq!(color(16, 12), PALETTE[4]);
        assert_eq!(color(40, 12), PALETTE[5]);
    }

    #[test]
    fn effects_are_drawn_over_the_whole_wheel() {
        for (effect, layers) in [(1, 16), (2, 0), (3, 2), (4, 0)] {
            for preview in [false, true] {
                let (window, app) = open();
                window.invoke_win_look_changed(effect, 5, 0, 4);
                if preview {
                    window.invoke_preview();
                } else {
                    win(&app, AfterWin::Ask);
                }
                std::thread::sleep(Duration::from_millis(800));
                settle();
                let paths = effect_paths(&window);
                assert_eq!(paths.len(), layers);
                for (item, path) in &paths {
                    assert_covers_the_wheel(&window, item);
                    let events = path.as_pin_ref().fitted_path_events(item);
                    assert!(events.is_some_and(|(_, e)| e.iter().count() > 0));
                    assert!(path.as_pin_ref().fill().color().alpha() > 100);
                }
                let images = effect_images(&window);
                // The shade and the light of lightning are apart.
                assert_eq!(images.len(), [0, 0, 1, 0, 2][effect as usize]);
                for (item, image) in images.iter().skip(usize::from(effect == 4)) {
                    assert_covers_the_wheel(&window, item);
                    let picture = image.as_pin_ref().source();
                    let pixels = picture.to_rgba8_premultiplied().unwrap();
                    // Half the size, light and all.
                    let half = item.geometry().size.width / 2.0;
                    assert!((pixels.width() as f32 - half).abs() < 2.0);
                    let lit = |p: &&Rgba8Pixel| p.r.max(p.g).max(p.b) > 100;
                    assert!(pixels.as_slice().iter().filter(lit).count() > 30);
                    let adds = |p: &&Rgba8Pixel| p.r.max(p.g).max(p.b) > p.a;
                    assert!(pixels.as_slice().iter().filter(adds).count() > 30);
                }
                app.act(|wheel, now| wheel.dismiss(now));
                settle();
                assert!(!window.get_animating());
                assert!(effect_paths(&window).is_empty());
                assert!(effect_images(&window).is_empty());
            }
        }
    }

    #[test]
    fn effects_follow_the_clock_and_fade_out() {
        for effect in [1, 2] {
            let (window, app) = open();
            window.invoke_win_look_changed(effect, 5, 0, 4);
            let started_ago = |ms| {
                let ago = Duration::from_millis(ms);
                assert!(app.act(|wheel, now| wheel.preview_win(now - ago, 1)));
                settle();
            };
            if effect == 1 {
                started_ago(3800);
                for (_, path) in effect_paths(&window) {
                    assert!(path.as_pin_ref().fill().color().alpha() < 120);
                }
            } else {
                let picture = || {
                    let (_, image) = effect_images(&window).remove(0);
                    let source = image.as_pin_ref().source();
                    source.to_rgba8_premultiplied().unwrap()
                };
                started_ago(900);
                let before = picture();
                std::thread::sleep(Duration::from_millis(50));
                settle();
                assert!(before.as_slice() != picture().as_slice());
            }
        }
    }

    /// Places in drawing order: under the winner box, its name, above the box.
    fn drawn_around_the_box(window: &AppWindow, name: &str) -> (Vec<ItemRc>, ItemRc, Vec<ItemRc>) {
        let found = RefCell::new((Vec::new(), None, Vec::new()));
        let root = WindowInner::from_pub(window.window()).component();
        ItemRc::new_root(root).visit_descendants(|item| {
            let mut found = found.borrow_mut();
            let (under, text, above) = &mut *found;
            let place = item.geometry().size;
            let drawn = item.downcast::<ImageItem>().is_some()
                || item.downcast::<PathItem>().is_some_and(|p| {
                    ![200.0, 100.0, 38.0].contains(&p.as_pin_ref().viewbox_width())
                });
            if drawn && place.width > 100.0 {
                if text.is_some() { above } else { under }.push(item.clone());
            } else if label_of(item).ends_with(&format!(": {name}")) {
                *text = Some(item.clone());
            }
            ControlFlow::<()>::Continue(())
        });
        let (under, text, above) = found.into_inner();
        (under, text.unwrap(), above)
    }

    fn pixels_of(item: &ItemRc) -> SharedPixelBuffer<Rgba8Pixel> {
        let image = item.downcast::<ImageItem>().unwrap();
        let source = image.as_pin_ref().source();
        source.to_rgba8_premultiplied().unwrap()
    }

    #[test]
    fn lightning_strikes_above_the_winner_box() {
        let long = "a long name ".repeat(20);
        let mut covered = 0;
        for size in [(680.0, 520.0), (960.0, 680.0), (1920.0, 1080.0)] {
            for name in ["x", long.trim()] {
                for preview in [false, true] {
                    let (window, app) = open_with_names(&[name, name], ("Noto Sans", 0));
                    resize(&window, size);
                    if size.0 > 1000.0 {
                        press(&window, Key::F11);
                        settle();
                        assert!(window.window().is_fullscreen());
                    }
                    window.invoke_win_look_changed(4, 5, 0, 4);
                    // Just after the first strike.
                    let ago = Duration::from_millis(370);
                    if preview {
                        assert!(app.act(|wheel, now| wheel.preview_win(now - ago, 1)));
                    } else {
                        win_ago(&app, AfterWin::Ask, ago);
                    }
                    settle();
                    let (under, text, above) = drawn_around_the_box(&window, name);
                    assert_eq!((under.len(), above.len()), (1, 1));
                    for image in [&under[0], &above[0]] {
                        let (image, wheel) = (image.geometry().size, window.get_wheel_width());
                        assert!(image.width >= wheel && image.height >= window.get_wheel_height());
                    }

                    let place = bounds(&above[0]);
                    let x = place.left + window.get_wheel_width() / 2.0;
                    let x = x + window.get_wheel_disc() / 2.0 * 0.9;
                    let y = place.top + window.get_wheel_height() / 2.0;
                    let lit = pixels_of(&above[0]);
                    let scale = lit.width() as f32 / (place.right - place.left);
                    let at = |x: f32, y: f32| {
                        let row = ((y - place.top) * scale) as u32;
                        lit.as_slice()
                            [(row * lit.width() + ((x - place.left) * scale) as u32) as usize]
                    };
                    let hit = at(x, y);
                    assert!(hit.r > 100 && hit.g > 100 && hit.b > 150, "{hit:?}");
                    let text = bounds(&text);
                    covered += u32::from(text.right + 32.0 > x);
                    // Nothing above the box darkens it, only what is under it does.
                    assert!(lit.as_slice().iter().all(|p| p.a == 0));
                    let shade = pixels_of(&under[0]);
                    let middle = shade.height() / 2 * shade.width() + shade.width() / 2;
                    assert_eq!(
                        shade.as_slice()[middle as usize],
                        Rgba8Pixel::new(0, 0, 0, 255)
                    );
                    let opacity = window.invoke_effect_shade(0);
                    assert!((opacity - 0.5).abs() < 0.01, "{opacity}");
                }
            }
        }
        // There the box used to hide the strike.
        assert!(covered >= 4, "{covered}");
    }

    #[test]
    fn other_effects_stay_behind_the_winner_box() {
        for effect in [1, 2, 3] {
            for preview in [false, true] {
                let (window, app) = open_with_names(&["x", "x"], ("Noto Sans", 0));
                window.invoke_win_look_changed(effect, 5, 0, 4);
                let ago = Duration::from_millis(800);
                if preview {
                    assert!(app.act(|wheel, now| wheel.preview_win(now - ago, 1)));
                } else {
                    win_ago(&app, AfterWin::Ask, ago);
                }
                settle();
                let (under, _, above) = drawn_around_the_box(&window, "x");
                assert!(!under.is_empty() && above.is_empty());
                assert_eq!(window.invoke_effect_shade(0), 0.0);
            }
        }
    }

    #[test]
    fn the_winner_can_be_answered_during_lightning() {
        for answer in ["Keep", "Remove"] {
            let (window, app) = open();
            window.invoke_win_look_changed(4, 10, 0, 4);
            let count = app.wheel.borrow().items().len();
            win_ago(&app, AfterWin::Ask, Duration::from_millis(370));
            assert_eq!(effect_images(&window).len(), 2);
            let texts = visible_texts(&window);
            let text = texts.iter().find(|t| text_of(t) == answer).unwrap();
            let place = bounds(text);
            let middle = (
                (place.left + place.right) / 2.0,
                (place.top + place.bottom) / 2.0,
            );
            for kind in ["move", "down", "up"] {
                mouse(&window, kind, middle);
            }
            settle();
            assert!(!window.get_big_result());
            let left = app.wheel.borrow().items().len();
            assert_eq!(left, count - usize::from(answer == "Remove"));
        }
    }

    #[test]
    fn the_light_image_has_a_limit() {
        let mut wheel = SpinWheel::with_names(["a"]);
        wheel.set_win_look(
            WinLook {
                effect: WinEffect::Fireworks,
                ..WinLook::default()
            },
            Duration::ZERO,
        );
        let now = Duration::from_secs(1);
        let size = |width, height, scale| {
            light_image(
                &wheel,
                now,
                (width, height, height / 2.0, height / 3.0),
                scale,
            )
            .size()
        };
        assert_eq!(size(600.0, 400.0, 1.0), slint::Image::default().size());
        assert!(wheel.preview_win(Duration::ZERO, 1));
        let size = |width, height, scale| {
            let size = light_image(
                &wheel,
                now,
                (width, height, height / 2.0, height / 3.0),
                scale,
            )
            .size();
            (size.width, size.height)
        };
        assert_eq!(size(600.0, 400.0, 1.0), (300, 200));
        assert_eq!(size(600.0, 400.0, 1.5), (450, 300));
        for (width, height, scale) in [
            (1920.0, 1080.0, 1.0),
            (1920.0, 1080.0, 2.0),
            (5000.0, 900.0, 3.0),
        ] {
            let (columns, rows) = size(width, height, scale);
            assert!((columns * rows) as f32 <= 518_400.0 * 1.01);
            assert!((columns as f32 / rows as f32 - width / height).abs() < 0.03);
        }
        assert_eq!(size(0.0, 0.0, 1.0), (0, 0));
    }

    /// Screen reader labels of the visible texts that start with `start`,
    /// with their place in the window.
    fn labelled(window: &AppWindow, start: &str) -> Vec<(String, Bounds)> {
        let mut found = Vec::new();
        for item in visible_texts(window) {
            let label = item.accessible_string_property(AccessibleStringProperty::Label);
            if let Some(label) = label.filter(|l| l.starts_with(start)) {
                found.push((label.into(), bounds(&item)));
            }
        }
        found
    }

    #[test]
    fn the_result_is_only_the_name() {
        for (mode, buttons) in [
            (AfterWin::Ask, 1),
            (AfterWin::Keep, 0),
            (AfterWin::Remove, 0),
        ] {
            let (window, app) = open();
            window.invoke_win_look_changed(0, 1, 0, 4);
            let size = (window.get_wheel_width(), window.get_wheel_height());
            win(&app, mode);
            assert!(window.get_big_result());
            let name = app.wheel.borrow().winner().unwrap().name.clone();
            let all = labelled(&window, "Winner");
            assert_eq!(all.len(), 1, "{mode:?}");
            assert!(all[0].0.ends_with(&format!(": {name}")));
            for text in ["Winner", "Preview:", "Click the wheel", "Spinning"] {
                assert_eq!(count_text(&window, text), 0, "{text}");
            }
            for text in ["Keep", "Remove"] {
                assert_eq!(count_text(&window, text), buttons, "{text}");
            }
            assert_eq!((window.get_wheel_width(), window.get_wheel_height()), size);
            press(&window, Key::Escape);
            assert!(labelled(&window, "Winner").is_empty());
        }
        let (window, app) = open();
        window.invoke_preview();
        settle();
        assert_eq!(labelled(&window, "Preview: ").len(), 1);
        assert!(app.wheel.borrow().winner().is_none());
    }

    #[test]
    fn a_pending_removal_is_announced() {
        let (window, app) = open();
        win(&app, AfterWin::Remove);
        assert_eq!(labelled(&window, "Winner, about to be removed: ").len(), 1);
        remove_now(&app);
        assert!(labelled(&window, "Winner").is_empty());
    }

    #[test]
    fn the_winner_closes_after_the_set_time() {
        let (window, app) = open();
        window.invoke_win_look_changed(0, 1, 1, 7);
        let look = app.wheel.borrow().win_look();
        assert!(look.closes_by_itself);
        assert_eq!(look.closes_after.level(), 7);
        win(&app, AfterWin::Keep);
        let wait = app.wheel.borrow().next_update(app.now()).unwrap();
        assert!((6.0..=7.0).contains(&wait.as_secs_f64()), "{wait:?}");
        assert!(app.timer.running());
        app.act(|wheel, now| wheel.update(now + wait));
        assert!(!window.get_big_result());
        assert_eq!(app.wheel.borrow().items().len(), 8);
    }

    /// Fonts of the test container, wide to narrow.
    const FONTS: [(&str, u16); 3] = [
        ("DejaVu Sans Mono", 700),
        ("DejaVu Serif", 700),
        ("DejaVu Sans", 400),
    ];

    /// 256 characters each.
    fn long_names() -> [String; 4] {
        [
            "W".repeat(256),
            "i".repeat(256),
            format!("{}end", "Words that need more lines. ".repeat(10))
                .split_at(256)
                .0
                .trim()
                .into(),
            "Ünïcödé 名前 "
                .repeat(26)
                .split_at(0)
                .1
                .chars()
                .take(256)
                .collect::<String>()
                .trim()
                .into(),
        ]
    }

    fn resize(window: &AppWindow, (width, height): (f32, f32)) {
        let size = slint::LogicalSize::new(width, height);
        window.window().set_size(size);
        settle();
        settle();
    }

    /// Items with these names in one font.
    fn open_with_names(names: &[&str], font: (&str, u16)) -> (AppWindow, Rc<App>) {
        open_with_size(names, font, TextSize::default())
    }

    fn open_with_size(
        names: &[&str],
        (family, weight): (&str, u16),
        size: TextSize,
    ) -> (AppWindow, Rc<App>) {
        let (window, app) = open();
        app.act(|wheel, _| {
            *wheel = SpinWheel::with_names(names.iter().copied());
            for id in 0..names.len() as u64 {
                let font = Font {
                    family: family.into(),
                    weight,
                    italic: false,
                };
                assert!(wheel.set_item_font(id, Some(font)));
                assert!(wheel.set_item_text_size(id, size));
            }
        });
        settle();
        (window, app)
    }

    fn letters(text: &str) -> String {
        text.split_whitespace().collect()
    }

    const SIZES: [(f32, f32, bool); 3] = [
        (680.0, 520.0, false),
        (960.0, 680.0, false),
        (1920.0, 1080.0, true),
    ];

    #[test]
    fn the_winner_shows_long_names_in_full() {
        for font in FONTS {
            for name in &long_names() {
                for ((width, height, full), size) in SIZES
                    .into_iter()
                    .flat_map(|s| [(s, TextSize::default()), (s, TextSize::MAX)])
                {
                    let (window, app) = open_with_size(&[name], font, size);
                    if full {
                        press(&window, Key::F11);
                    }
                    resize(&window, (width, height));
                    win(&app, AfterWin::Ask);
                    // After the scale-in.
                    std::thread::sleep(Duration::from_millis(300));
                    app.refresh();
                    settle();
                    let texts = visible_texts(&window);
                    let is_winner = |i: &&ItemRc| {
                        let label = i.accessible_string_property(AccessibleStringProperty::Label);
                        label.is_some_and(|l| l.starts_with("Winner: "))
                    };
                    let winner = texts.iter().find(is_winner).unwrap();
                    assert_eq!(letters(&text_of(winner)), letters(name));
                    let keep = texts.iter().find(|i| text_of(i) == "Keep").unwrap();
                    let (label, keep) = (bounds(winner), bounds(keep));
                    let (top, left) = (window.get_wheel_y(), 20.0);
                    let bottom = top + window.get_wheel_height();
                    let right = left + window.get_wheel_width();
                    let at = format!("{font:?} {width} {label:?} {keep:?}");
                    assert!(label.top > top && label.bottom <= keep.top, "{at}");
                    assert!(label.left >= left && label.right <= right, "{at}");
                    assert!(keep.bottom < bottom, "{at}");
                    // As large as the room allows, not tiny.
                    let least = if full { 30.0 } else { 11.0 };
                    assert!(window.get_big_text().size > least, "{at}");
                }
            }
        }
    }

    /// Labels of the slices, with their size before the turn.
    fn slice_labels(window: &AppWindow) -> Vec<(ItemRc, String)> {
        let mut found = Vec::new();
        for item in visible_texts(window) {
            let parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
            let size = parent.map(|p| p.geometry().size).unwrap_or_default();
            if size.width == window.get_wheel_disc() && size.height == size.width {
                found.push((item.clone(), text_of(&item).into()));
            }
        }
        found
    }

    /// Checks each label against its slice and the disc.
    fn assert_labels_fit(window: &AppWindow, slices: &[SliceView]) {
        let radius = window.get_wheel_disc() / 2.0;
        for (item, text) in slice_labels(window) {
            let slice = slices
                .iter()
                .find(|s| letters(&s.item.name) == letters(&text));
            let slice = slice.unwrap_or_else(|| panic!("{text}"));
            let place = item.geometry();
            let inner = place.origin.x - radius;
            let outer = inner + place.size.width;
            let half = place.size.height / 2.0;
            let at = format!("{place:?} {radius} {}", slice.sweep);
            assert!((place.origin.y + half - radius).abs() < 1.0, "{at}");
            assert!(inner > window.get_wheel_hub() / 2.0, "{at}");
            assert!(outer.hypot(half) < radius, "{at}");
            if slice.sweep < 180.0 {
                let room = inner * (slice.sweep / 2.0).to_radians().tan();
                assert!(half <= room, "{room} {at}");
            }
        }
    }

    #[test]
    fn the_wheel_shows_long_names_in_full() {
        for font in FONTS {
            for (width, height, full) in SIZES {
                for (count, size) in [1, 2, 3, 8, 30]
                    .into_iter()
                    .flat_map(|n| [(n, TextSize::default()), (n, TextSize::MAX)])
                {
                    let long = long_names();
                    let names: Vec<String> = (0..count)
                        .map(|i| match i % 5 {
                            4 => format!("Short {i}"),
                            n => format!("{i}{}", long[n]),
                        })
                        .collect();
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    let (window, app) = open_with_size(&names, font, size);
                    if full {
                        press(&window, Key::F11);
                    }
                    resize(&window, (width, height));
                    std::thread::sleep(Duration::from_millis(420));
                    app.refresh();
                    settle();
                    assert!(!window.get_moving());
                    assert_eq!(slice_labels(&window).len(), count);
                    let slices: Vec<SliceView> = window.get_slices().iter().collect();
                    assert_labels_fit(&window, &slices);
                }
            }
        }
    }

    #[test]
    fn long_names_stay_inside_while_slices_move() {
        let names = long_names();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (window, app) = open_with_names(&names, FONTS[0]);
        std::thread::sleep(Duration::from_millis(420));
        app.refresh();
        window.invoke_remove_item(1);
        let mut frames = 0;
        while window.get_moving() {
            settle();
            let view = app.view.borrow().clone();
            let now = app.now();
            if !view.is_moving(now) {
                break;
            }
            for slice in view.slices(now) {
                let shown = app.slice_view(&slice);
                let label = &shown.label;
                let lines = label.text.lines().count() as f32;
                let (face, inner) = (face(slice.item, LABEL_WEIGHT), window.get_wheel_hub() / 2.0);
                let widths = label
                    .text
                    .lines()
                    .map(|l| (measure(window.as_weak()))(l, &face));
                let (width, line) =
                    widths.fold((0.0_f32, 0.0_f32), |a, b| (a.0.max(b.0), a.1.max(b.1)));
                let scale = label.size / text::MEASURED;
                let start = label.right - width * scale;
                assert!(start >= inner, "{start}");
                if shown.sweep < 180.0 {
                    let room = 2.0 * start * (shown.sweep / 2.0).to_radians().tan();
                    assert!(
                        lines * line * scale <= room,
                        "{} {room}",
                        lines * line * scale
                    );
                }
            }
            frames += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(frames > 5);
    }

    #[test]
    fn the_list_shows_long_names_in_full() {
        for font in FONTS {
            for name in &long_names() {
                let (window, _app) = open_with_names(&["Short", name, "Last"], font);
                resize(&window, (680.0, 2400.0));
                let texts = visible_texts(&window);
                let on_wheel = slice_labels(&window);
                let row = |name: &str| {
                    let found = texts
                        .iter()
                        .find(|i| text_of(i) == name && !on_wheel.iter().any(|(w, _)| w == *i));
                    bounds(found.unwrap_or_else(|| panic!("{name}")))
                };
                let (short, long, last) = (row("Short"), row(name), row("Last"));
                assert!(long.right <= 660.0 && long.left > 300.0, "{long:?}");
                assert!(long.bottom - long.top > 40.0, "{long:?}");
                assert!(short.bottom < long.top && long.bottom < last.top);
                // Its own buttons are beside it.
                for (label, before) in [("▸", true), ("×", false)] {
                    let buttons = texts.iter().filter(|i| text_of(i) == label);
                    let buttons: Vec<Bounds> = buttons.map(bounds).collect();
                    assert_eq!(buttons.len(), 3);
                    let button = &buttons[1];
                    assert!(short.bottom < button.top && button.bottom < last.top);
                    let clear = if before {
                        button.right < long.left
                    } else {
                        button.left > long.right
                    };
                    assert!(clear, "{label} {button:?} {long:?}");
                }
            }
        }
    }

    fn list_names(app: &App) -> String {
        item_names(app).join(" ")
    }

    fn label_of(item: &ItemRc) -> SharedString {
        let label = item.accessible_string_property(AccessibleStringProperty::Label);
        label.unwrap_or_default()
    }

    fn is_enabled(item: &ItemRc) -> bool {
        let enabled = item.accessible_string_property(AccessibleStringProperty::Enabled);
        enabled.unwrap() == "true"
    }

    /// The button whose screen reader label is or starts with `start`. Those of
    /// an open dialog hide the others.
    fn button(window: &AppWindow, start: &str) -> ItemRc {
        let inner = WindowInner::from_pub(window.window());
        let popups = inner.active_popups();
        let mut roots: Vec<_> = popups.iter().map(|p| p.component.clone()).collect();
        roots.reverse();
        roots.push(inner.component());
        for root in roots {
            let found = RefCell::new(Vec::new());
            ItemRc::new_root(root).visit_descendants(|item| {
                if item.accessible_role() == AccessibleRole::Button
                    && label_of(item).starts_with(start)
                {
                    found.borrow_mut().push(item.clone());
                }
                ControlFlow::<()>::Continue(())
            });
            let mut found = found.into_inner();
            if found.iter().any(|b| label_of(b) == start) {
                found.retain(|b| label_of(b) == start);
            }
            if !found.is_empty() {
                assert_eq!(found.len(), 1, "{start}");
                return found.remove(0);
            }
        }
        panic!("no {start}");
    }

    /// All texts of the open dialog, empty for none.
    fn dialog(window: &AppWindow) -> String {
        let mut text = String::new();
        let inner = WindowInner::from_pub(window.window());
        if let Some(popup) = inner.active_popups().last() {
            ItemRc::new_root(popup.component.clone()).visit_descendants(|item| {
                text.push_str(&text_of(item));
                text.push('\n');
                ControlFlow::<()>::Continue(())
            });
        }
        text
    }

    /// Text and place of the open tooltip.
    fn tooltip(window: &AppWindow) -> Option<(String, Bounds)> {
        let inner = WindowInner::from_pub(window.window());
        let popups = inner.active_popups();
        let popup = popups.first()?;
        let PopupWindowLocation::ChildWindow(at) = popup.location else {
            panic!("own window");
        };
        let mut text = String::new();
        let root = ItemRc::new_root(popup.component.clone());
        let size = root.geometry().size;
        root.visit_descendants(|item| {
            text.push_str(&text_of(item));
            ControlFlow::<()>::Continue(())
        });
        let place = Bounds {
            left: at.x,
            right: at.x + size.width,
            top: at.y,
            bottom: at.y + size.height,
        };
        Some((text, place))
    }

    /// Rests the pointer on a button until its tooltip is open.
    fn point_at(window: &AppWindow, button: &ItemRc) {
        let place = bounds(button);
        let position = slint::LogicalPosition::new(
            (place.left + place.right) / 2.0,
            (place.top + place.bottom) / 2.0,
        );
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
        settle();
    }

    #[test]
    fn undo_redo_and_bringing_back_are_one_row() {
        let (window, app) = open();
        resize(&window, (680.0, 520.0));
        let row = || ["Undo", "Redo", "Bring back"].map(|b| bounds(&button(&window, b)));
        for pair in row().windows(2) {
            assert!(pair[0].right < pair[1].left);
        }
        for button in &row()[..2] {
            assert_eq!(
                (button.right - button.left, button.top),
                (48.0, row()[0].top)
            );
        }
        assert!(row()[2].right <= 680.0 - 20.0 && row()[0].bottom <= window.get_page_bottom());
        assert!(window.get_list_bottom() < row()[0].top);
        for text in ["Undo", "Redo"] {
            assert_eq!(count_text(&window, text), 0);
        }
        assert_eq!(count_text(&window, "Bring back won"), 1);
        assert_eq!(count_text(&window, "Bring back won ("), 0);
        win(&app, AfterWin::Remove);
        remove_now(&app);
        assert_eq!(count_text(&window, "Bring back won (1)"), 1);
        push(&window, "Bring back");
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(count_text(&window, "Bring back won ("), 0);
    }

    fn alt(window: &AppWindow, key: Key) {
        press_with(window, &[Key::Alt], &SharedString::from(key));
        show_open_row();
    }

    fn assert_rows_match(window: &AppWindow, app: &App) {
        let rows = app.rows.iter().map(|r| r.name.to_string());
        assert_eq!(rows.collect::<Vec<_>>(), item_names(app));
        let wheel = app.wheel.borrow();
        let ids = (0..wheel.items().len()).filter_map(|i| wheel.item_id(i));
        assert_eq!(*app.row_ids.borrow(), ids.collect::<Vec<_>>());
        let open = app.opened.get().and_then(|id| wheel.item_index(id));
        assert_eq!(window.get_open_row(), open.map_or(-1, |i| i as i32));
    }

    #[test]
    fn move_buttons_are_disabled_at_the_ends_and_during_a_spin() {
        let (window, app) = open();
        let enabled = || ["Move up", "Move down"].map(|name| is_enabled(&button(&window, name)));
        for (row, expected) in [(0, [false, true]), (3, [true, true]), (7, [true, false])] {
            window.invoke_toggle_item(row);
            show_open_row();
            assert_eq!(enabled(), expected, "{row}");
        }
        assert_eq!(label_of(&button(&window, "Move up")), "Move up (Alt+Up)");
        assert_eq!(
            label_of(&button(&window, "Move down")),
            "Move down (Alt+Down)"
        );
        push(&window, "Move up");
        assert_eq!(enabled(), [true, true]);
        push(&window, "Move down");
        assert_eq!(item_names(&app), SAMPLES);
        push(&window, "Move up");
        assert_rows_match(&window, &app);

        let names = item_names(&app);
        app.act(|wheel, now| wheel.start_spin(now, 1));
        settle();
        assert_eq!(enabled(), [false, false]);
        for key in [Key::UpArrow, Key::DownArrow] {
            alt(&window, key);
        }
        assert_eq!(item_names(&app), names);
    }

    #[test]
    fn move_keys_keep_the_text_being_typed_and_the_focus() {
        for size in [(680.0, 520.0), (960.0, 680.0)] {
            let (window, app) = open();
            resize(&window, size);
            window.invoke_start_edit(1);
            show_open_row();
            press(&window, "x");
            press(&window, "z");
            press(&window, Key::LeftArrow);
            let mut order = SAMPLES.to_vec();
            let steps = [Key::DownArrow; 7].into_iter().chain([Key::UpArrow; 8]);
            let mut at = 1;
            for key in steps {
                let to = match key {
                    Key::UpArrow => at.max(1) - 1,
                    _ => (at + 1).min(7),
                };
                order.swap(at, to);
                at = to;
                alt(&window, key);
                assert_eq!(item_names(&app), order);
                assert_rows_match(&window, &app);
                assert_eq!(window.get_open_row(), at as i32);
                assert_eq!(window.get_focused_row(), at as i32);
                assert!(window.get_edit_focused());
                assert_eq!(window.get_edit_text(), "xz");
                let boxes = all::<slint::private_unstable_api::re_exports::TextInput>(&window);
                let place = boxes.iter().find(|(_, t)| t.as_pin_ref().text() == "xz");
                let place = bounds(&place.unwrap().0);
                assert!(
                    place.top >= window.get_list_top() - 1.0
                        && place.bottom <= window.get_list_bottom() + 1.0,
                    "{size:?} {at} {place:?}"
                );
            }
            // The cursor stays too.
            press(&window, "y");
            press(&window, Key::Return);
            order[0] = "xyz";
            assert_eq!(item_names(&app), order);
        }
    }

    #[test]
    fn move_buttons_work_with_the_keyboard_up_to_the_end() {
        let (window, app) = open();
        window.invoke_toggle_item(2);
        show_open_row();
        tab_to(&window, || window.get_panel_focused());
        // Behind the text size.
        for _ in 0..16 {
            press(&window, Key::Tab);
        }
        press(&window, Key::Space);
        assert_eq!(item_names(&app)[1], SAMPLES[2]);
        assert!(window.get_panel_focused() && app.wheel.borrow().can_edit());
        // Its button is disabled at the end. The keys go on.
        press(&window, Key::Space);
        assert_eq!(item_names(&app)[0], SAMPLES[2]);
        alt(&window, Key::UpArrow);
        assert_eq!(item_names(&app)[0], SAMPLES[2]);
        alt(&window, Key::DownArrow);
        assert_eq!(item_names(&app)[1], SAMPLES[2]);
        assert_rows_match(&window, &app);
    }

    #[test]
    fn move_keys_need_an_open_row_in_view() {
        let (window, app) = open();
        let both = || {
            for key in [Key::UpArrow, Key::DownArrow, Key::DownArrow] {
                alt(&window, key);
            }
        };
        both();
        window.invoke_toggle_item(2);
        show_open_row();
        for modifiers in [&[Key::Control, Key::Alt][..], &[Key::Shift, Key::Alt], &[]] {
            press_with(&window, modifiers, &SharedString::from(Key::DownArrow));
        }
        window.set_page(2);
        settle();
        both();
        window.set_page(0);
        settle();
        for show in [
            AppWindow::invoke_start_save_as,
            AppWindow::invoke_show_about,
        ] {
            show(&window);
            settle();
            both();
            press(&window, Key::Escape);
            assert!(dialog(&window).is_empty());
        }
        assert_eq!(item_names(&app), SAMPLES);
        assert!(!app.wheel.borrow().can_undo());
        alt(&window, Key::DownArrow);
        assert_eq!(item_names(&app)[3], SAMPLES[2]);
    }

    #[test]
    fn moves_are_undone_and_saved() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        window.invoke_start_edit(0);
        settle();
        for _ in 0..3 {
            alt(&window, Key::DownArrow);
        }
        assert!(!window.get_wheel_is_saved());
        window.invoke_start_new();
        settle();
        assert!(dialog(&window).contains("Save the changes to Lunch"));
        push(&window, "Cancel");
        assert_eq!(window.get_undo_label(), format!("move {}", SAMPLES[0]));
        push(&window, "Undo");
        assert_eq!(item_names(&app), SAMPLES);
        assert_rows_match(&window, &app);
        assert!(window.get_wheel_is_saved() && !window.get_can_undo());
        push(&window, "Redo");
        assert_eq!(item_names(&app)[3], SAMPLES[0]);
        assert_rows_match(&window, &app);
        let names = item_names(&app);
        app.close().unwrap();
        let (window, app) = open_with(dir.path());
        assert_eq!(item_names(&app), names);
        assert!(!window.get_can_undo() && !window.get_wheel_is_saved());
    }

    #[test]
    fn rows_follow_any_order() {
        let (window, app) = open();
        let mut random = fastrand::Rng::with_seed(7);
        for step in 0..300 {
            let count = item_names(&app).len();
            match random.u8(..8) {
                0 if count > 0 => window.invoke_toggle_item(random.usize(..count) as i32),
                1 if count > 0 => window.invoke_remove_item(random.usize(..count) as i32),
                2 => drop(app.act(|wheel, _| wheel.undo())),
                3 => drop(app.act(|wheel, _| wheel.redo())),
                4 if step % 4 == 0 => assert!(window.invoke_add_item("New".into())),
                key => alt(
                    &window,
                    [Key::UpArrow, Key::DownArrow][usize::from(key % 2)],
                ),
            }
            settle();
            assert_rows_match(&window, &app);
        }
    }

    #[test]
    fn button_icons_differ_and_look_disabled() {
        let (window, _app) = open();
        let icon = |name: &str| {
            let place = bounds(&button(&window, name));
            let mut images = all::<ImageItem>(&window);
            images.retain(|(item, _)| {
                let icon = bounds(item);
                item.is_visible()
                    && icon.left >= place.left
                    && icon.right <= place.right
                    && icon.top >= place.top
                    && icon.bottom <= place.bottom
            });
            assert_eq!(images.len(), 1, "{name}");
            let image = images[0].1.as_pin_ref();
            assert!(image.width().0 >= 20.0 && image.height().0 >= 20.0);
            let pixels = image.source().to_rgba8().unwrap();
            (pixels.as_bytes().to_vec(), image.colorize().color())
        };
        window.invoke_toggle_item(0);
        show_open_row();
        let (up, down) = (icon("Move up"), icon("Move down"));
        assert!(up.0 != down.0 && up.1 != down.1);
        window.invoke_toggle_item(0);
        settle();
        let icons = ["Undo", "Redo", "Fullscreen"].map(icon);
        assert!(icons[0].0 != icons[1].0 && icons[1].0 != icons[2].0 && icons[0].0 != icons[2].0);
        assert_ne!(icons[0].1.alpha(), 0);
        window.invoke_remove_item(0);
        settle();
        assert_ne!(icon("Undo").1, icons[0].1);
        assert_eq!(icon("Redo").1, icons[1].1);
    }

    #[test]
    fn button_labels_say_what_happens() {
        let (window, app) = open();
        let label = |name: &str| label_of(&button(&window, name));
        let enabled = |name: &str| is_enabled(&button(&window, name));
        assert_eq!(label("Undo"), "Undo (Ctrl+Z)");
        assert_eq!(label("Redo"), "Redo (Ctrl+Y)");
        assert!(!enabled("Undo") && !enabled("Redo") && !enabled("Bring back"));
        win(&app, AfterWin::Remove);
        remove_now(&app);
        let name = window.get_undo_label();
        assert!(name.starts_with("restore "));
        assert_eq!(label("Undo"), format!("Undo: {name} (Ctrl+Z)"));
        assert!(enabled("Undo") && !enabled("Redo") && enabled("Bring back"));
        assert!(label("Bring back").contains("all items removed after a win"));
        button(&window, "Undo").accessible_action(&AccessibilityAction::Default);
        settle();
        let name = name.replace("restore", "remove");
        assert_eq!(label("Redo"), format!("Redo: {name} (Ctrl+Y)"));
        assert!(enabled("Redo") && !enabled("Undo") && !enabled("Bring back"));
    }

    #[test]
    fn icon_buttons_work_with_the_keyboard() {
        let (window, app) = open();
        win(&app, AfterWin::Remove);
        remove_now(&app);
        window.invoke_remove_item(0);
        window.invoke_undo();
        settle();
        let focused = |name: &str| {
            let inner = WindowInner::from_pub(window.window());
            let item = inner.focus_item.borrow().upgrade();
            item.is_some_and(|i| {
                let (button, focus) = (bounds(&button(&window, name)), bounds(&i));
                focus.left == button.left && focus.top == button.top
            })
        };
        tab_to(&window, || focused("Undo"));
        press(&window, Key::Tab);
        assert!(focused("Redo"));
        press(&window, Key::Tab);
        assert!(focused("Bring back"));
        let count = item_names(&app).len();
        press(&window, " ");
        assert_eq!(item_names(&app).len(), count + 1);
        assert_ne!(app.wheel.borrow().state(), SpinState::Spinning);
        // Back on the wheel, not on a disabled button.
        assert_space_spins(&window, &app);
    }

    #[test]
    fn tooltips_say_what_happens_and_stay_in_the_window() {
        for name in &long_names() {
            let (window, app) = open_with_names(&[name, "b"], FONTS[0]);
            resize(&window, (680.0, 520.0));
            assert!(tooltip(&window).is_none());
            point_at(&window, &button(&window, "Undo"));
            assert_eq!(tooltip(&window).unwrap().0, "Undo (Ctrl+Z)");
            window.invoke_remove_item(0);
            settle();
            let undo = button(&window, "Undo");
            for (button, text) in [
                (&undo, format!("Undo: restore {name} (Ctrl+Z)")),
                (&button(&window, "Redo"), "Redo (Ctrl+Y)".into()),
                (&button(&window, "Fullscreen"), "Fullscreen (F11)".into()),
                (&undo, format!("Undo: restore {name} (Ctrl+Z)")),
            ] {
                point_at(&window, button);
                let (shown, place) = tooltip(&window).unwrap();
                assert_eq!(shown, text);
                assert!(place.left >= 0.0 && place.right <= 680.0, "{place:?}");
                assert!(place.top >= 0.0 && place.bottom <= 520.0, "{place:?}");
                assert!(place.right - place.left > 80.0);
                // 256 characters need several lines.
                let least = if shown.contains(name) { 60.0 } else { 25.0 };
                assert!(place.bottom - place.top > least, "{place:?}");
            }
            // It does not take the click.
            let place = bounds(&undo);
            click(&window, place.left + 24.0, place.top + 10.0);
            assert_eq!(item_names(&app).len(), 2);
            click(&window, 5.0, 515.0);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
            assert!(tooltip(&window).is_none());
        }
    }

    #[test]
    fn a_text_is_changed_in_the_list() {
        let (window, app) = open();
        let id = app.wheel.borrow().item_id(1);
        app.style(id, Style::Color(PALETTE[7]));
        let styled = app.wheel.borrow().items()[1].clone();
        for key in [Key::Space, Key::Return] {
            tab_to(&window, || window.get_focused_row() == 1);
            // The first button of the row.
            press(&window, key);
            assert_eq!(window.get_open_row(), 1);
            press(&window, key);
            assert_eq!(window.get_open_row(), -1);
        }
        press(&window, " ");
        assert_eq!(window.get_open_row(), 1);
        assert_eq!(window.get_edit_text(), "Sushi");
        tab_to(&window, || window.get_edit_focused());
        assert_eq!(window.get_focused_row(), 1);
        press_with(&window, &[Key::Control], "a");
        // Keys do not act.
        for key in ["k", "r", "z", "y", " ", "x"] {
            press(&window, key);
        }
        assert_eq!(window.get_edit_text(), "krzy x");
        assert_eq!(app.wheel.borrow().state(), SpinState::Idle);
        press(&window, Key::Return);
        assert_eq!(window.get_open_row(), 1);
        assert!(!window.get_edit_focused());
        let expected = Item {
            name: "krzy x".into(),
            ..styled
        };
        assert_eq!(app.wheel.borrow().items()[1], expected);
        assert_eq!(window.get_undo_label(), "change text to Sushi");
        press_with(&window, &[Key::Control], "z");
        assert_eq!(item_names(&app)[1], "Sushi");
        assert_eq!(window.get_edit_text(), "Sushi");
        assert_eq!(window.get_redo_label(), "change text to krzy x");
        assert_space_spins(&window, &app);
        // Open, but nothing can be changed.
        assert_eq!(window.get_open_row(), 1);
        window.invoke_swatch_clicked(0);
        assert!(!window.invoke_save_text("x".into()));
        window.invoke_restore_text();
        assert_eq!(app.wheel.borrow().items()[1].color, PALETTE[7]);
        assert_eq!(window.get_edit_text(), "Sushi");
    }

    #[test]
    fn a_change_can_be_cancelled_and_never_becomes_blank() {
        let (window, app) = open();
        let before = list_names(&app);
        win(&app, AfterWin::Ask);
        press(&window, Key::F11);
        press(&window, Key::F11);
        window.invoke_start_edit(2);
        settle();
        press(&window, "x");
        press(&window, Key::Escape);
        // Neither the row nor the winner closes.
        assert_eq!(
            (window.get_open_row(), list_names(&app)),
            (2, before.clone())
        );
        assert_eq!(window.get_edit_text(), SAMPLES[2]);
        assert!(window.get_big_result() && !app.wheel.borrow().can_undo());
        press(&window, Key::Escape);
        assert!(!window.get_big_result());
        assert_eq!(window.get_open_row(), 2);

        window.invoke_start_edit(2);
        settle();
        for key in [Key::Backspace, Key::Return] {
            press(&window, key);
        }
        // Refused.
        assert_eq!(window.get_edit_text(), "");
        assert!(window.get_edit_focused());
        assert_eq!(list_names(&app), before);
        // Leaving it blank keeps the old text.
        press(&window, Key::Tab);
        assert_eq!(window.get_edit_text(), SAMPLES[2]);
        assert_eq!(list_names(&app), before);
    }

    #[test]
    fn leaving_the_text_box_saves() {
        type Leave = fn(&AppWindow);
        let leave: [(i32, Leave); 7] = [
            (1, |w| {
                let middle = w.get_wheel_y() + w.get_wheel_height() / 2.0;
                click(w, 20.0 + w.get_wheel_width() / 2.0, middle);
            }),
            (5, |w| w.invoke_toggle_item(5)),
            (-1, |w| w.invoke_toggle_item(1)),
            (5, |w| w.invoke_start_edit(5)),
            (1, |w| press(w, Key::F11)),
            (1, |w| press(w, Key::Tab)),
            (1, |w| {
                tab_to(w, || w.get_name_focused());
                press(w, "n");
                press(w, Key::Return);
            }),
        ];
        for (i, (row, leave)) in leave.iter().enumerate() {
            let (window, app) = open();
            window.invoke_start_edit(1);
            settle();
            press(&window, "x");
            leave(&window);
            settle();
            assert_eq!(item_names(&app)[1], "x", "{i}");
            assert_eq!(window.get_open_row(), *row, "{i}");
            let spinning = app.wheel.borrow().state() == SpinState::Spinning;
            assert_eq!(spinning, i == 0);
        }
    }

    #[test]
    fn a_text_being_typed_is_saved_when_closing() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        window.invoke_start_edit(1);
        settle();
        press(&window, "x");
        app.close().unwrap();
        let (_window, app) = open_with(dir.path());
        assert_eq!(item_names(&app)[1], "x");
    }

    #[test]
    fn another_window_leaves_the_text_being_typed_alone() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        let active = |active| {
            let event = WindowEvent::WindowActiveChanged(active);
            window.window().dispatch_event(event);
            settle();
        };
        window.invoke_start_edit(1);
        settle();
        press(&window, "x");
        for _ in 0..2 {
            active(false);
            assert_eq!(item_names(&app), SAMPLES);
            assert_eq!(window.get_edit_text(), "x");
            active(true);
            assert!(window.get_edit_focused());
        }
        press(&window, "y");
        assert_eq!(window.get_edit_text(), "xy");
        press(&window, Key::Escape);
        assert_eq!(item_names(&app), SAMPLES);
        assert!(!app.wheel.borrow().can_undo());

        window.invoke_start_edit(1);
        settle();
        press(&window, "z");
        active(false);
        app.close().unwrap();
        let (_window, app) = open_with(dir.path());
        assert_eq!(item_names(&app)[1], "z");
    }

    #[test]
    fn a_timed_removal_keeps_the_text_being_typed() {
        for own in [true, false] {
            let (window, app) = open();
            window.invoke_win_look_changed(0, 5, 1, 1);
            win(&app, AfterWin::Remove);
            let winner = app.wheel.borrow().winner_index().unwrap();
            let row = if own { winner } else { (winner + 1) % 8 };
            window.invoke_start_edit(row as i32);
            settle();
            press(&window, "x");
            // Not before it is due.
            app.tick();
            assert_eq!(item_names(&app), SAMPLES);
            assert_eq!(window.get_edit_text(), "x");
            std::thread::sleep(Duration::from_millis(1000));
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1000));
            settle();
            let mut names = SAMPLES.map(String::from).to_vec();
            if own {
                names[winner] = "x".into();
            }
            assert_eq!(app.wheel.borrow().items().len(), 7);
            // Still being typed in another row.
            assert_eq!(window.get_edit_focused(), !own);
            assert!(!item_names(&app).contains(&"x".into()));
            app.act(|wheel, _| wheel.undo());
            assert_eq!(item_names(&app), names);
            if own {
                app.act(|wheel, _| wheel.undo());
                assert_eq!(item_names(&app), SAMPLES);
            }
            assert!(!app.wheel.borrow().can_undo());
        }
    }

    #[test]
    fn a_removal_elsewhere_leaves_the_row_alone() {
        let (window, app) = open();
        win(&app, AfterWin::Remove);
        let winner = app.wheel.borrow().winner_index().unwrap();
        let row = if winner == 7 { 6 } else { 7 };
        window.invoke_start_edit(row);
        settle();
        press(&window, "x");
        press(&window, "z");
        press(&window, Key::LeftArrow);
        remove_now(&app);
        settle();
        let row = row - i32::from(winner < 7);
        assert_eq!(
            (window.get_open_row(), window.get_focused_row()),
            (row, row)
        );
        // The cursor stays.
        press(&window, "y");
        press(&window, Key::Return);
        assert!(item_names(&app).contains(&"xyz".into()));

        // An item that comes back above it.
        window.invoke_start_edit(row);
        settle();
        app.act(|wheel, _| wheel.undo());
        app.act(|wheel, _| wheel.undo());
        settle();
        assert_eq!(item_names(&app), SAMPLES);
        assert!(window.get_edit_focused());
        assert_eq!(window.get_open_row(), row + i32::from(winner < 7));
    }

    #[test]
    fn keys_work_after_the_open_row_goes() {
        // Row, ×, text, swatches, colours, font, size and defaults.
        for target in 0..19 {
            let (window, app) = open();
            win(&app, AfterWin::Remove);
            let winner = app.wheel.borrow().winner_index().unwrap();
            let id = app.wheel.borrow().item_id(winner);
            app.style(id, Style::Color(PALETTE[0]));
            window.invoke_toggle_item(winner as i32);
            settle();
            tab_to(&window, || window.get_focused_row() == winner as i32);
            for _ in 0..target {
                press(&window, Key::Tab);
            }
            assert_eq!(window.get_focused_row(), winner as i32, "{target}");
            assert_eq!(window.get_panel_focused(), target >= 2);
            assert_eq!(window.get_edit_focused(), target == 2);
            remove_now(&app);
            settle();
            assert_eq!(window.get_open_row(), -1);
            assert_space_spins(&window, &app);
        }
    }

    #[test]
    fn keys_work_after_another_row_opens() {
        for target in [0, 2, 3, 15, 17] {
            let (window, app) = open();
            window.invoke_toggle_item(1);
            settle();
            tab_to(&window, || window.get_focused_row() == 1);
            for _ in 0..target {
                press(&window, Key::Tab);
            }
            window.invoke_toggle_item(3);
            settle();
            assert_eq!(window.get_open_row(), 3);
            // The chevron keeps the focus.
            if target > 0 {
                assert_space_spins(&window, &app);
            }
        }
    }

    #[test]
    fn a_click_on_the_name_opens_the_row() {
        let (window, _app) = open();
        resize(&window, (960.0, 1000.0));
        let name = |name: &str| {
            let on_wheel = slice_labels(&window);
            let texts = visible_texts(&window);
            let found = texts
                .iter()
                .find(|i| text_of(i) == name && !on_wheel.iter().any(|(w, _)| w == *i));
            bounds(found.unwrap())
        };
        for (item, row) in [("Sushi", 1), ("Tacos", 2), ("Pizza", 0), ("Pizza", -1)] {
            let at = name(item);
            click(&window, at.left + 5.0, (at.top + at.bottom) / 2.0);
            settle();
            assert_eq!(window.get_open_row(), row);
            settle();
            let open = usize::from(row >= 0);
            let all: Vec<_> = visible_texts(&window).iter().map(text_of).collect();
            assert_eq!(count_text(&window, "Text size"), open, "{row} {all:?}");
            assert_eq!(count_text(&window, "▾"), open, "{row} {all:?}");
        }
    }

    #[test]
    fn switching_rows_keeps_the_open_one_in_view() {
        for size in [(680.0, 520.0), (960.0, 680.0)] {
            let (window, _app) = open();
            resize(&window, size);
            let (top, bottom) = (window.get_list_top(), window.get_list_bottom());
            for row in [1, 2, 0, 3, 4, 5, 6, 5, 3, 1] {
                let before = window.get_reveals();
                window.invoke_toggle_item(row);
                show_open_row();
                let reveals = window.get_reveals() - before;
                assert!(reveals <= 4, "{size:?} {row} {reveals}");
                let texts = visible_texts(&window);
                let find = |text: &str| texts.iter().find(|i| text_of(i) == text).map(bounds);
                let first = find("▾").unwrap_or_else(|| panic!("{size:?} {row}"));
                assert!(first.top >= top && first.bottom <= bottom, "{size:?} {row}");
                // All of it, where there is room.
                if bottom - top > 330.0 {
                    let last = find("Text size").unwrap();
                    assert!(last.bottom <= bottom, "{size:?} {row} {last:?} {bottom}");
                }
            }
            assert!(size.1 < 600.0 || bottom - top > 330.0, "{top} {bottom}");
        }
    }

    #[test]
    fn opening_the_last_row_scrolls_once_exactly_to_the_end() {
        // Where the open row fits.
        for height in (600..=860).step_by(20) {
            for other in [None, Some(0), Some(6)] {
                let (window, _app) = open();
                resize(&window, (800.0, height as f32));
                if let Some(row) = other {
                    window.invoke_toggle_item(row);
                    show_open_row();
                }
                let before = window.get_reveals();
                window.invoke_toggle_item(7);
                show_open_row();
                let rest = window.get_list_rest();
                assert!(rest.abs() < 1.0, "{height} {other:?} {rest}");
                // Past the end, the list would have to scroll back.
                let reveals = window.get_reveals() - before;
                assert!(reveals <= 1, "{height} {other:?} {reveals}");
            }
        }
    }

    #[test]
    fn an_open_row_and_its_controls_scroll_into_view() {
        let names = long_names();
        for size in [(680.0, 520.0), (960.0, 680.0)] {
            for row in [0, 3, 7, 10] {
                let (window, app) = open();
                app.act(|wheel, _| {
                    for name in &names[2..] {
                        let _ = wheel.add_item(name);
                    }
                    let _ = wheel.add_item("Last");
                });
                resize(&window, size);
                window.invoke_start_edit(row);
                show_open_row();
                assert!(window.get_edit_focused(), "{size:?} {row}");
                let place = || {
                    let boxes = all::<slint::private_unstable_api::re_exports::TextInput>(&window);
                    let text = window.get_edit_text();
                    let found = boxes.iter().find(|(_, t)| t.as_pin_ref().text() == text);
                    bounds(&found.unwrap().0)
                };
                let (top, bottom) = (window.get_list_top(), window.get_list_bottom());
                assert!(bottom - top > 100.0);
                let inside = |b: &Bounds| b.top >= top - 1.0 && b.bottom <= bottom + 1.0;
                assert!(
                    inside(&place()),
                    "{size:?} {row} {:?} {top} {bottom}",
                    place()
                );
                show_open_row();
                // To the slider, the last control.
                for _ in 0..15 {
                    press(&window, Key::Tab);
                }
                settle();
                assert_eq!(window.get_focused_row(), row);
                let texts = visible_texts(&window);
                let slider = texts.iter().find(|i| text_of(i) == "Text size").unwrap();
                assert!(
                    inside(&bounds(slider)),
                    "{size:?} {row} {:?}",
                    bounds(slider)
                );
                // Changing something does not scroll away.
                press(&window, Key::RightArrow);
                assert!(inside(&bounds(slider)));
                assert_eq!(
                    app.wheel.borrow().items()[row as usize].text_size.percent(),
                    110
                );
            }
        }
    }

    #[test]
    fn a_text_size_drag_goes_on_and_is_saved_once() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        window.invoke_toggle_item(1);
        settle();
        settle();
        let texts = visible_texts(&window);
        let find = |text: &str| bounds(texts.iter().find(|i| text_of(i) == text).unwrap());
        let (label, value) = (find("Text size"), find("100%"));
        let (left, right) = (label.right + 20.0, value.left - 20.0);
        let position = |x: f32| slint::LogicalPosition::new(x, (label.top + label.bottom) / 2.0);
        let button = slint::platform::PointerEventButton::Left;
        let send = |event| {
            window.window().dispatch_event(event);
            settle();
        };
        let at = position(left);
        send(WindowEvent::PointerMoved { position: at });
        send(WindowEvent::PointerPressed {
            position: at,
            button,
        });
        let mut sizes = Vec::new();
        for step in 0..=10 {
            let position = position(left + (right - left) * step as f32 / 10.0);
            send(WindowEvent::PointerMoved { position });
            sizes.push(app.wheel.borrow().items()[1].text_size.percent());
        }
        let at = position(right);
        send(WindowEvent::PointerReleased {
            position: at,
            button,
        });
        assert!(
            sizes.is_sorted() && sizes[0] < 80 && sizes[10] > 170,
            "{sizes:?}"
        );
        sizes.dedup();
        assert!(sizes.len() > 6);
        assert_eq!(requests(&app), 0);
        wait_for_save(&app, || saved(dir.path()).is_some());
        assert_eq!(requests(&app), 1);
        assert_eq!(saved(dir.path()).unwrap(), app.wheel.borrow().to_json());
    }

    #[test]
    fn labels_follow_the_window_size() {
        let (window, app) = open();
        // Each direction alone changes the disc.
        for size in [(700.0, 900.0), (900.0, 900.0), (900.0, 600.0)] {
            resize(&window, size);
            let labels = app.labels.borrow();
            assert!(labels.values().all(|l| l.disc == window.get_wheel_disc()));
        }
    }

    #[test]
    fn the_text_size_changes_the_wheel_and_the_winner() {
        let (window, app) = open();
        resize(&window, (1400.0, 900.0));
        let size = |index: usize| window.get_slices().row_data(index).unwrap().label.size;
        let normal = size(1);
        win(&app, AfterWin::Keep);
        let winner = app.wheel.borrow().winner_index().unwrap();
        let big = window.get_big_text().size;
        window.invoke_toggle_item(winner as i32);
        settle();
        tab_to(&window, || window.get_panel_focused());
        for _ in 0..15 {
            press(&window, Key::Tab);
        }
        press(&window, Key::Home);
        assert_eq!(window.get_text_size(), 50.0);
        assert_eq!(count_text(&window, "50%"), 1);
        assert_eq!(
            (size(winner), window.get_big_text().size),
            (normal / 2.0, big / 2.0)
        );
        for _ in 0..7 {
            press(&window, Key::RightArrow);
        }
        assert_eq!(window.get_text_size(), 120.0);
        assert!((size(winner) / normal - 1.2).abs() < 0.001);
        assert!((window.get_big_text().size / big - 1.2).abs() < 0.001);
        assert_eq!(size((winner + 1) % 8), normal);
        window.invoke_text_size_changed(125);
        window.invoke_text_size_changed(300);
        assert_eq!(app.wheel.borrow().items()[winner].text_size.percent(), 120);
        assert!(!app.wheel.borrow().can_undo());
        assert!(window.get_open_styled());
        window.invoke_clear_style();
        assert_eq!((window.get_text_size(), size(winner)), (100.0, normal));
        assert!(!window.get_open_styled());
    }

    #[test]
    fn a_new_name_reaches_the_shown_winner() {
        let (window, app) = open();
        win(&app, AfterWin::Ask);
        let winner = app.wheel.borrow().winner_index().unwrap();
        window.invoke_start_edit(winner as i32);
        settle();
        press(&window, "x");
        press(&window, Key::Return);
        assert_eq!(labelled(&window, "Winner")[0].0, "Winner: x");
        assert_eq!(window.get_big_text().text, "x");
    }

    #[test]
    fn a_new_item_is_scrolled_into_view() {
        let (window, app) = open();
        for i in 0..40 {
            window.invoke_add_item(slint::format!("{} {i}", "long ".repeat(i % 3 * 20)));
        }
        resize(&window, (680.0, 520.0));
        tab_to(&window, || window.get_name_focused());
        press(&window, "q");
        press(&window, Key::Return);
        settle();
        assert_eq!(item_names(&app).last().unwrap(), "q");
        let on_wheel = slice_labels(&window)
            .iter()
            .filter(|(_, t)| t == "q")
            .count();
        assert_eq!(count_text(&window, "q"), on_wheel + 1);
    }

    #[test]
    fn the_wheel_fills_the_height() {
        let (window, app) = open();
        window
            .window()
            .set_size(slint::LogicalSize::new(960.0, 680.0));
        settle();
        // Only the paddings and the menu bar.
        let bottom = window.get_wheel_y() + window.get_wheel_height();
        assert!((bottom - 660.0).abs() < 1.0, "{bottom}");
        assert_eq!(count_text(&window, "Add an item"), 0);
        while !app.wheel.borrow().items().is_empty() {
            window.invoke_remove_item(0);
        }
        settle();
        assert_eq!(count_text(&window, "Add an item"), 1);
    }

    #[test]
    fn fullscreen_shows_only_the_wheel() {
        let (window, app) = open();
        window.invoke_remove_item(0);
        std::thread::sleep(Duration::from_millis(420));
        app.refresh();
        press(&window, Key::F11);
        let on_wheel = slice_labels(&window).len();
        assert_eq!(on_wheel, 7);
        assert_eq!(visible_texts(&window).len(), on_wheel);
        let count = || app.wheel.borrow().items().len();
        for (key, left) in [("z", 8), ("y", 7), ("Z", 8), ("Y", 7)] {
            press(&window, key);
            assert_eq!(count(), left, "{key}");
        }
        press_with(&window, &[Key::Control], "z");
        assert_eq!(count(), 8);
        press_with(&window, &[Key::Alt], "y");
        assert_eq!(count(), 8);
        win(&app, AfterWin::Ask);
        assert_eq!(
            count_text(&window, "Keep") + count_text(&window, "Remove"),
            2
        );
        press(&window, Key::Escape);
        press(&window, Key::Escape);
        assert!(!window.window().is_fullscreen());
        // Only there.
        press(&window, "y");
        assert_eq!(count(), 8);
    }

    #[test]
    fn a_question_is_answered_by_key() {
        for (key, left) in [("k", 8), ("K", 8), ("r", 7), ("R", 7)] {
            for full in [false, true] {
                let (window, app) = open();
                if full {
                    press(&window, Key::F11);
                }
                press(&window, key);
                win(&app, AfterWin::Ask);
                press_with(&window, &[Key::Control], key);
                assert_eq!(
                    app.wheel.borrow().winner_status(),
                    Some(WinnerStatus::Asking)
                );
                press(&window, key);
                assert!(!window.get_big_result());
                assert_eq!(app.wheel.borrow().items().len(), left);
                assert_space_spins(&window, &app);
            }
        }
        // Not while typing, and not without a question.
        let (window, app) = open();
        win(&app, AfterWin::Ask);
        tab_to(&window, || window.get_name_focused());
        press(&window, "r");
        assert!(window.get_big_result());
        let (window, app) = open();
        win(&app, AfterWin::Keep);
        press(&window, "r");
        assert!(window.get_big_result());
        assert_eq!(app.wheel.borrow().items().len(), 8);
    }

    #[test]
    fn shortcuts_open_from_help() {
        let (window, app) = open();
        window.invoke_show_shortcuts();
        settle();
        let inner = WindowInner::from_pub(window.window());
        assert_eq!(inner.active_popups().len(), 1);
        press(&window, Key::Escape);
        assert!(inner.active_popups().is_empty());
        assert_space_spins(&window, &app);

        // The smallest window shows all of it.
        let (window, _app) = open();
        resize(&window, (680.0, 520.0));
        window.invoke_show_shortcuts();
        settle();
        let close = bounds(&button(&window, "Close"));
        assert!(close.bottom <= 510.0, "{close:?}");
    }

    /// What is drawn of the spin button, in window coordinates.
    #[derive(Debug, PartialEq)]
    struct SpinButtonLook {
        /// Turn of the arrows, in degrees.
        arrows: f32,
        arrow_alpha: f32,
        /// Centre and width of the face.
        face: (f32, f32, f32),
        /// Offset and blur.
        shadow: (f32, f32, f32),
        /// Centre and opacity.
        highlight: Option<(f32, f32, f32)>,
    }

    /// Middle of the wheel.
    fn middle_of(window: &AppWindow) -> (f32, f32) {
        (
            // After the padding.
            20.0 + window.get_wheel_width() / 2.0,
            window.get_wheel_y() + window.get_wheel_height() / 2.0,
        )
    }

    fn spin_button(window: &AppWindow) -> SpinButtonLook {
        let hub = window.get_wheel_hub();
        let mut shadows = all::<BoxShadow>(window);
        shadows.retain(|(item, _)| (item.geometry().size.width - hub).abs() < 0.5);
        assert_eq!(shadows.len(), 1);
        let shadow = shadows[0].1.as_pin_ref();
        let (x, y) = middle_of(window);
        let place = bounds(&shadows[0].0);
        let off = (
            (place.left + place.right) / 2.0 - x,
            (place.top + place.bottom) / 2.0 - y,
        );
        assert!(off.0.abs() < 0.5 && off.1.abs() < 0.5, "{off:?}");

        let mut arrows = all::<PathItem>(window);
        arrows.retain(|(_, p)| p.as_pin_ref().viewbox_width() == 100.0);
        // The raised edge, if any, and the arrows.
        let turned = arrows.iter().map(|(arrow, _)| {
            let place = arrow.geometry();
            let to_window = |x: f32, y: f32| arrow.map_to_window([x, y].into());
            let middle = to_window(place.center().x, place.center().y);
            let right = to_window(place.max_x(), place.center().y);
            let turn = (right.y - middle.y).atan2(right.x - middle.x).to_degrees();
            (turn, middle, place.width())
        });
        let turned: Vec<_> = turned.collect();
        let (turn, middle, face) = turned[turned.len() - 1];
        for (other, _, width) in &turned {
            assert!((other - turn).abs() < 0.01 && *width == face, "{turned:?}");
        }

        let mut opacity = all::<Opacity>(window);
        opacity.retain(|(item, _)| {
            let at = bounds(item);
            at.left >= x - hub / 2.0
                && at.right <= x + hub / 2.0
                && at.top >= y - hub / 2.0
                && at.bottom <= y + hub / 2.0
        });
        let of = |wanted: f32| {
            let found = opacity
                .iter()
                .find(|(item, _)| (item.geometry().size.width - wanted).abs() < 0.5);
            found.map(|(item, o)| (bounds(item), o.as_pin_ref().opacity()))
        };
        SpinButtonLook {
            arrows: turn,
            arrow_alpha: of(face).map_or(1.0, |o| o.1),
            face: (middle.x - x, middle.y - y, face),
            shadow: (shadow.offset_x().0, shadow.offset_y().0, shadow.blur().0),
            highlight: of(face / 2.0).map(|(at, opacity)| {
                (
                    (at.left + at.right) / 2.0 - x,
                    (at.top + at.bottom) / 2.0 - y,
                    opacity,
                )
            }),
        }
    }

    #[test]
    fn an_open_tooltip_grows_with_its_text() {
        let name = &long_names()[2];
        let (window, app) = open_with_names(&[name, "b"], FONTS[0]);
        resize(&window, (680.0, 520.0));
        window.invoke_remove_item(0);
        window.invoke_undo();
        settle();
        point_at(&window, &button(&window, "Redo"));
        press_with(&window, &[Key::Control], "y");
        assert_eq!(item_names(&app).len(), 1);
        assert_eq!(tooltip(&window).unwrap().0, "Redo (Ctrl+Y)");
        press_with(&window, &[Key::Control], "z");
        let (text, place) = tooltip(&window).unwrap();
        assert!(
            text.contains(name) && place.bottom - place.top > 60.0,
            "{place:?}"
        );
        assert!(place.bottom <= 520.0, "{place:?}");
    }

    #[test]
    fn no_tooltip_over_the_fullscreen_wheel() {
        // Open already, or about to open.
        for open_already in [true, false] {
            let (window, _app) = open();
            let undo = button(&window, "Undo");
            if open_already {
                point_at(&window, &undo);
                assert!(tooltip(&window).is_some());
            } else {
                let at = bounds(&undo);
                mouse(&window, "move", (at.left + 24.0, at.top + 10.0));
                settle();
            }
            press(&window, Key::F11);
            settle();
            assert!(tooltip(&window).is_none(), "{open_already}");
            wait(600);
            settle();
            assert!(tooltip(&window).is_none(), "{open_already}");
            press(&window, Key::F11);
            settle();
            point_at(&window, &button(&window, "Undo"));
            assert!(tooltip(&window).is_some());
        }
    }

    fn wait(ms: u64) {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
    }

    fn mouse(window: &AppWindow, kind: &str, (x, y): (f32, f32)) {
        let position = slint::LogicalPosition::new(x, y);
        let button = slint::platform::PointerEventButton::Left;
        window.window().dispatch_event(match kind {
            "move" => WindowEvent::PointerMoved { position },
            "down" => WindowEvent::PointerPressed { position, button },
            _ => WindowEvent::PointerReleased { position, button },
        });
    }

    fn assert_down(look: &SpinButtonLook, up: &SpinButtonLook) {
        assert!(look.face.1 > up.face.1 + 2.0, "{look:?} {up:?}");
        assert!(look.face.2 < up.face.2 - 2.0, "{look:?} {up:?}");
        assert!(look.shadow.1 < up.shadow.1 * 0.5 && look.shadow.2 < up.shadow.2 * 0.5);
        assert!(look.highlight.unwrap().2 < up.highlight.unwrap().2 * 0.7);
    }

    /// Everything but the arrows' turn.
    fn assert_same_light(look: &SpinButtonLook, other: &SpinButtonLook) {
        let numbers = |l: &SpinButtonLook| {
            let shine = l.highlight.unwrap();
            [
                l.face.0,
                l.face.1,
                l.face.2,
                l.shadow.0,
                l.shadow.1,
                l.shadow.2,
                l.arrow_alpha,
            ]
            .into_iter()
            .chain([shine.0, shine.1, shine.2])
            .collect::<Vec<_>>()
        };
        for (a, b) in numbers(look).iter().zip(numbers(other)) {
            assert!((a - b).abs() < 0.01, "{look:?} {other:?}");
        }
    }

    /// Its arrows are turned as far as the wheel.
    fn spin_button_with_wheel(window: &AppWindow) -> SpinButtonLook {
        let look = spin_button(window);
        let apart = (look.arrows - window.get_wheel_rotation()).rem_euclid(360.0);
        assert!(!(0.05..=359.95).contains(&apart), "{look:?} {apart}");
        look
    }

    fn spinning(app: &App) -> bool {
        app.wheel.borrow().state() == SpinState::Spinning
    }

    #[test]
    fn the_mouse_presses_the_spin_button() {
        for size in [(680.0, 520.0), (2560.0, 1440.0)] {
            let (window, app) = open();
            resize(&window, size);
            let resting = spin_button(&window);
            let (x, y) = middle_of(&window);
            mouse(&window, "move", (x, y));
            settle();
            wait(200);
            let up = spin_button(&window);
            assert!(up.shadow.2 > resting.shadow.2 && up.face.1 < resting.face.1);
            assert!(up.highlight.unwrap().2 > resting.highlight.unwrap().2);
            mouse(&window, "down", (x, y));
            settle();
            wait(45);
            assert_down(&spin_button(&window), &up);
            wait(2000);
            assert_down(&spin_button(&window), &up);
            assert!(!spinning(&app));
            mouse(&window, "up", (x, y));
            assert!(spinning(&app));
            settle();
            wait(150);
            assert_same_light(&spin_button(&window), &resting);
        }
    }

    #[test]
    fn a_quick_click_still_shows_the_press() {
        let (window, app) = open();
        let resting = spin_button(&window);
        let (x, y) = middle_of(&window);
        click(&window, x, y);
        assert!(spinning(&app));
        wait(50);
        assert_down(&spin_button(&window), &resting);
        wait(60);
        settle();
        wait(150);
        assert_same_light(&spin_button(&window), &resting);
    }

    #[test]
    fn every_way_to_spin_presses_the_button() {
        for way in ["space", "fullscreen", "wheel", "screen reader"] {
            let (window, app) = open();
            if way == "fullscreen" {
                press(&window, Key::F11);
            }
            let resting = spin_button(&window);
            let (x, y) = middle_of(&window);
            match way {
                "wheel" => {
                    let at = (x + window.get_wheel_disc() * 0.3, y);
                    mouse(&window, "move", at);
                    settle();
                    wait(200);
                    let hovered = spin_button(&window);
                    mouse(&window, "down", at);
                    settle();
                    wait(50);
                    assert_same_light(&spin_button(&window), &hovered);
                    mouse(&window, "up", at);
                }
                "screen reader" => {
                    let wheel = button(&window, "Spin the wheel");
                    wheel.accessible_action(&AccessibilityAction::Default);
                }
                _ => window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: " ".into() }),
            }
            assert!(spinning(&app), "{way}");
            settle();
            wait(50);
            assert_down(&spin_button(&window), &resting);
            wait(60);
            settle();
            wait(150);
            let after = spin_button(&window);
            assert!(
                (after.face.1 - resting.face.1).abs() < 0.5,
                "{way} {after:?}"
            );
        }
    }

    #[test]
    fn letting_go_beside_the_spin_button() {
        for (outside_the_wheel, spins) in [(false, true), (true, false)] {
            let (window, app) = open();
            let resting = spin_button(&window);
            let (x, y) = middle_of(&window);
            let to = window.get_wheel_disc() / 2.0 * if outside_the_wheel { 1.05 } else { 0.7 };
            mouse(&window, "down", (x, y));
            settle();
            mouse(&window, "move", (x, y + to));
            settle();
            wait(300);
            assert_down(&spin_button(&window), &resting);
            mouse(&window, "up", (x, y + to));
            assert_eq!(spinning(&app), spins);
            settle();
            wait(150);
            wait(150);
            assert!((spin_button(&window).face.1 - resting.face.1).abs() < 1.0);
        }
    }

    /// The spin that runs is over.
    fn finish_spin(app: &Rc<App>) {
        app.act(|wheel, now| assert!(wheel.update(now + Duration::from_secs(60))));
        settle();
        wait(200);
        wait(200);
    }

    #[test]
    fn a_spin_ends_the_press_of_the_mouse() {
        for on_button in [true, false] {
            for let_go_early in [true, false] {
                let (window, app) = open();
                window.invoke_win_look_changed(0, 1, 0, 4);
                let resting = spin_button(&window);
                let (x, y) = middle_of(&window);
                let away = window.get_wheel_disc() * if on_button { 0.0 } else { 0.3 };
                let at = (x, y + away);
                mouse(&window, "down", at);
                settle();
                press(&window, " ");
                assert!(spinning(&app));
                if let_go_early {
                    mouse(&window, "up", at);
                }
                finish_spin(&app);
                assert!(window.get_can_spin() && window.get_big_result());
                let after = spin_button(&window);
                assert!((after.face.2 - resting.face.2).abs() < 0.5, "{after:?}");
                if !let_go_early {
                    mouse(&window, "up", at);
                    settle();
                }
                assert!(!spinning(&app) && window.get_big_result());
                // The next click counts again.
                assert!(app.act(|wheel, now| wheel.dismiss(now)));
                settle();
                click(&window, at.0, at.1);
                assert!(spinning(&app));
            }
        }
    }

    #[test]
    fn an_inactive_window_lets_go_of_the_button() {
        let (window, app) = open();
        let active = |active| {
            let event = WindowEvent::WindowActiveChanged(active);
            window.window().dispatch_event(event);
            settle();
        };
        let resting = spin_button(&window);
        let (x, y) = middle_of(&window);
        mouse(&window, "down", (x, y));
        settle();
        wait(200);
        assert_down(&spin_button(&window), &resting);
        active(false);
        let is_up = || {
            wait(200);
            wait(200);
            let look = spin_button(&window);
            assert!((look.face.2 - resting.face.2).abs() < 0.5, "{look:?}");
        };
        is_up();
        active(true);
        is_up();
        mouse(&window, "up", (x, y));
        assert!(!spinning(&app));
        click(&window, x, y);
        assert!(spinning(&app));
    }

    #[test]
    fn only_the_arrows_turn_with_the_wheel() {
        let (window, _app) = open();
        let resting = spin_button_with_wheel(&window);
        window.invoke_spin();
        let mut seen = Vec::new();
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(60));
            settle();
            let look = spin_button_with_wheel(&window);
            assert_same_light(&look, &resting);
            seen.push(look.arrows);
        }
        seen.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        assert!(seen.len() > 8, "{seen:?}");
        // At rest
        let (window, app) = open();
        win(&app, AfterWin::Keep);
        let look = spin_button_with_wheel(&window);
        let angle = app.wheel.borrow().angle(app.now()) as f32;
        assert!(((look.arrows - angle + 180.0).rem_euclid(360.0) - 180.0).abs() < 0.05);
        // And while slices move.
        window.invoke_remove_item(0);
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(60));
            settle();
            spin_button_with_wheel(&window);
        }
        window.invoke_undo();
        settle();
        spin_button_with_wheel(&window);
    }

    #[test]
    fn the_spin_button_is_flat_without_items() {
        let (window, app) = open();
        let live = spin_button(&window);
        assert_eq!(live.arrow_alpha, 1.0);
        while !app.wheel.borrow().items().is_empty() {
            window.invoke_remove_item(0);
        }
        std::thread::sleep(Duration::from_millis(420));
        app.refresh();
        settle();
        let flat = spin_button(&window);
        assert!(flat.highlight.is_none() && flat.arrow_alpha < 0.5);
        assert!(flat.shadow.2 < live.shadow.2 * 0.5 && flat.face.1 == 0.0);
        let (x, y) = middle_of(&window);
        mouse(&window, "move", (x, y));
        mouse(&window, "down", (x, y));
        settle();
        wait(200);
        assert_eq!(spin_button(&window), flat);
        mouse(&window, "up", (x, y));
        press(&window, " ");
        wait(50);
        assert_eq!(spin_button(&window), flat);
        assert!(!spinning(&app));
        // Not flat during a spin.
        window.invoke_add_item("one".into());
        window.invoke_spin();
        settle();
        assert!(spinning(&app) && !window.get_can_spin());
        assert_same_light(&spin_button(&window), &live);
    }

    #[test]
    fn the_spin_button_rests_after_a_press() {
        let animating = |window: &AppWindow| {
            wait(1);
            spin_button(window);
            CURRENT_ANIMATION_DRIVER.with(|d| d.has_active_animations())
        };
        let (window, app) = open();
        window.invoke_win_look_changed(0, 1, 0, 4);
        assert!(!animating(&window));
        let (x, y) = middle_of(&window);
        let outside = (x, y + window.get_wheel_disc() * 0.55);
        mouse(&window, "down", (x, y));
        assert!(animating(&window));
        wait(200);
        assert!(!animating(&window));
        mouse(&window, "up", outside);
        assert!(animating(&window));
        wait(150);
        wait(150);
        assert!(!animating(&window));
        press(&window, " ");
        assert!(animating(&window) && spinning(&app));
        assert!(app.act(|wheel, now| {
            wheel.set_after_win(AfterWin::Keep, now);
            wheel.update(now + Duration::from_secs(60))
        }));
        assert!(!spinning(&app));
        wait(150);
        wait(150);
        assert!(!animating(&window));
    }

    #[test]
    fn the_wheel_turns_while_slices_move() {
        let (window, app) = open();
        win(&app, AfterWin::Ask);
        let before = window.get_wheel_rotation();
        // The winner's slice closes at the pointer.
        assert!(app.act(|wheel, _| wheel.remove_winner()));
        let far = |a: f32, b: f32| {
            let apart = (a - b).rem_euclid(360.0);
            apart.min(360.0 - apart) > 1.0
        };
        std::thread::sleep(Duration::from_millis(200));
        settle();
        let shown = window.get_wheel_rotation();
        assert!(window.get_moving());
        assert!(far(shown, before), "{shown} {before}");
        // Not like a win.
        assert!(!window.get_big_result() && !window.get_animating());
        assert!(window.get_winner_path().is_empty());
        std::thread::sleep(Duration::from_millis(250));
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(500));
        let end_angle = app.wheel.borrow().angle(app.now()) as f32;
        assert!(far(shown, end_angle), "{shown} {end_angle}");
        assert!(!far(window.get_wheel_rotation(), end_angle));
    }

    #[test]
    fn keys_work_after_escape_from_a_big_result_button() {
        for tabs in 0..3 {
            let (window, app) = open();
            win(&app, AfterWin::Ask);
            for _ in 0..tabs {
                press(&window, Key::Tab);
            }
            assert!(window.get_big_result());
            press(&window, Key::Escape);
            assert!(!window.get_big_result());
            assert_space_spins(&window, &app);
        }
    }

    #[test]
    fn a_removal_only_moves_the_focus_of_its_own_row() {
        for own in [true, false] {
            let (window, app) = open();
            win(&app, AfterWin::Remove);
            let winner = app.wheel.borrow().winner_index().unwrap() as i32;
            let row = if own { winner } else { (winner + 1) % 8 };
            tab_to(&window, || window.get_focused_row() == row);
            remove_now(&app);
            settle();
            if own {
                assert_space_spins(&window, &app);
            } else {
                let row = row - i32::from(row > winner);
                assert_eq!(window.get_focused_row(), row);
                press(&window, " ");
                assert_eq!(window.get_open_row(), row);
            }
        }
    }

    fn press_with(window: &AppWindow, modifiers: &[Key], key: &str) {
        for m in modifiers {
            let text = SharedString::from(*m);
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text });
        }
        press(window, key);
        for m in modifiers {
            let text = SharedString::from(*m);
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
    }

    #[test]
    fn slices_move_and_come_to_rest() {
        let (window, app) = open();
        assert!(!window.get_moving());
        app.act(|wheel, _| wheel.remove_item(0));
        assert!(window.get_moving());
        assert_eq!(window.get_slices().row_count(), 8);
        std::thread::sleep(Duration::from_millis(150));
        let shown = |index| window.invoke_frame_slice(index, 0).sweep;
        let sweep = shown(0);
        assert!(sweep > 0.0 && sweep < 45.0 && shown(1) > 45.0, "{sweep}");
        std::thread::sleep(Duration::from_millis(300));
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(500));
        assert!(!window.get_moving());
        assert_eq!(window.get_slices().row_count(), 7);
        assert!(!app.timer.running());
    }

    #[test]
    fn undo_and_redo_keys() {
        let (window, app) = open();
        let count = || app.wheel.borrow().items().len();
        app.act(|wheel, _| wheel.remove_item(0));
        // Alone they only work in fullscreen.
        for key in ["z", "Z"] {
            press(&window, key);
            assert_eq!(count(), 7);
        }
        app.act(|wheel, _| wheel.undo());
        for key in ["y", "Y"] {
            press(&window, key);
            assert_eq!(count(), 8);
        }
        app.act(|wheel, _| wheel.redo());
        let redo: [(&[Key], &str); 2] =
            [(&[Key::Control], "y"), (&[Key::Control, Key::Shift], "Z")];
        for (modifiers, key) in redo {
            press_with(&window, &[Key::Control], "z");
            assert_eq!(count(), 8);
            press_with(&window, modifiers, key);
            assert_eq!(count(), 7);
        }
        tab_to(&window, || window.get_name_focused());
        press_with(&window, &[Key::Control], "z");
        assert_eq!(count(), 7);
        app.act(|wheel, _| wheel.undo());
        for (modifiers, key) in redo {
            press_with(&window, modifiers, key);
            assert_eq!(count(), 8);
        }
    }

    #[test]
    fn automatic_removal_leaves_other_focus_alone() {
        let (window, app) = open();
        win(&app, AfterWin::Remove);
        tab_to(&window, || window.get_name_focused());
        remove_now(&app);
        press(&window, "x");
        press(&window, " ");
        assert_ne!(app.wheel.borrow().state(), SpinState::Spinning);
    }

    #[test]
    fn the_amount_slider_works_by_keyboard_and_mouse() {
        let (window, app) = open();
        let level = || app.wheel.borrow().win_look().amount.level();
        window.invoke_show_settings();
        settle();
        assert_eq!((level(), window.get_win_amount()), (5, 5.0));
        tab_to(&window, || window.get_amount_focused());
        press(&window, Key::RightArrow);
        assert_eq!((level(), window.get_win_amount()), (6, 6.0));
        press(&window, Key::Home);
        press(&window, Key::LeftArrow);
        assert_eq!((level(), window.get_win_amount()), (1, 1.0));
        press(&window, Key::End);
        assert_eq!((level(), window.get_win_amount()), (10, 10.0));
        assert_eq!(count_text(&window, "10"), 1);

        let (x, y, width) = (
            window.get_amount_x(),
            window.get_amount_y(),
            window.get_amount_width(),
        );
        let point = |part: f32| slint::LogicalPosition::new(x + width * part, y);
        let button = slint::platform::PointerEventButton::Left;
        let send = |event| window.window().dispatch_event(event);
        send(WindowEvent::PointerPressed {
            position: point(0.95),
            button,
        });
        for i in 0..=45 {
            let position = point(0.95 - 0.01 * i as f32);
            send(WindowEvent::PointerMoved { position });
            assert_eq!(window.get_win_amount(), f32::from(level()));
        }
        send(WindowEvent::PointerReleased {
            position: point(0.5),
            button,
        });
        assert!((5..=6).contains(&level()), "{}", level());
        assert_space_spins(&window, &app);
    }

    /// Lets the save delay pass, then waits for `done`.
    fn wait_for_save(app: &App, done: impl Fn() -> bool) {
        i_slint_backend_testing::mock_elapsed_time(SAVE_DELAY);
        for _ in 0..500 {
            // No event loop here.
            app.show_save_result();
            if done() {
                settle();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("not saved");
    }

    fn saved(folder: &Path) -> Option<String> {
        std::fs::read_to_string(folder.join("wheel.json")).ok()
    }

    fn requests(app: &App) -> u32 {
        app.saver.borrow().as_ref().unwrap().requests()
    }

    fn item_names(app: &App) -> Vec<String> {
        let wheel = app.wheel.borrow();
        wheel.items().iter().map(|i| i.name.clone()).collect()
    }

    #[test]
    fn nothing_is_written_without_a_change() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        assert_eq!(item_names(&app), SAMPLES);
        window.invoke_preview();
        press(&window, " ");
        assert_eq!(app.wheel.borrow().state(), SpinState::Spinning);
        i_slint_backend_testing::mock_elapsed_time(SAVE_DELAY * 4);
        assert_eq!(requests(&app), 0);
        app.close().unwrap();
        assert_eq!(saved(dir.path()), None);
    }

    #[test]
    fn changes_come_back_after_closing() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        assert!(window.invoke_add_item("New".into()));
        window.invoke_remove_item(0);
        window.invoke_after_win_selected(1);
        window.invoke_win_look_changed(3, 8, 0, 4);
        // The delay has not passed.
        app.close().unwrap();

        let (window, app) = open_with(dir.path());
        assert_eq!(item_names(&app).len(), 8);
        assert_eq!(item_names(&app)[7], "New");
        assert_eq!(window.get_after_win(), 1);
        assert_eq!((window.get_win_effect(), window.get_win_amount()), (3, 8.0));
        assert_eq!(window.get_undo_label(), format!("restore {}", SAMPLES[0]));
        window.invoke_undo();
        assert_eq!(item_names(&app)[0], SAMPLES[0]);
        while !item_names(&app).is_empty() {
            window.invoke_remove_item(0);
        }
        app.close().unwrap();
        let (_window, app) = open_with(dir.path());
        assert!(item_names(&app).is_empty());
    }

    #[test]
    fn a_burst_of_changes_saves_once() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        for i in 0..5 {
            assert!(window.invoke_add_item(slint::format!("n{i}")));
            window.invoke_win_look_changed(1, i + 1, 0, 4);
            i_slint_backend_testing::mock_elapsed_time(SAVE_DELAY / 2);
        }
        assert_eq!(requests(&app), 0);
        wait_for_save(&app, || saved(dir.path()).is_some());
        assert_eq!(requests(&app), 1);
        assert_eq!(saved(dir.path()).unwrap(), app.wheel.borrow().to_json());
        // Spinning and redrawing save nothing.
        press(&window, " ");
        i_slint_backend_testing::mock_elapsed_time(SAVE_DELAY * 4);
        assert_eq!(requests(&app), 1);
    }

    #[test]
    fn constant_changes_are_saved_every_two_seconds() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        for i in 0..50 {
            assert!(window.invoke_add_item(slint::format!("n{i}")));
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
        }
        // 10 seconds.
        assert!((4..=5).contains(&requests(&app)), "{}", requests(&app));
        wait_for_save(&app, || {
            saved(dir.path()) == Some(app.text.borrow().clone())
        });
        let before = requests(&app);
        i_slint_backend_testing::mock_elapsed_time(SAVE_LIMIT * 2);
        assert_eq!(requests(&app), before);
    }

    #[test]
    fn the_file_is_only_touched_once_the_window_is_open() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("wheel.json"), "{").unwrap();
        let (window, app) = open_file(Some(dir.path().into()));
        assert!(window.invoke_add_item("one".into()));
        i_slint_backend_testing::mock_elapsed_time(SAVE_LIMIT * 2);
        assert_eq!(saved(dir.path()).unwrap(), "{");
        assert_eq!(window.get_notice(), "");
        app.settle_files();
        assert!(window.get_notice().contains("wheel-damaged-1.json"));
        // Changes made before are not lost.
        wait_for_save(&app, || saved(dir.path()).is_some());
        assert_eq!(saved(dir.path()).unwrap(), app.wheel.borrow().to_json());
        // A second call changes nothing.
        app.settle_files();
        assert!(window.get_notice().contains("wheel-damaged-1.json"));
        app.close().unwrap();
        // Closing without an open window writes nothing.
        std::fs::write(dir.path().join("wheel.json"), "{").unwrap();
        let (_window, app) = open_file(Some(dir.path().into()));
        app.close().unwrap();
        assert_eq!(saved(dir.path()).unwrap(), "{");
    }

    #[test]
    fn notices_do_not_replace_each_other() {
        let notices = |all: &[&str]| {
            let all: Vec<String> = all.iter().map(|n| (*n).into()).collect();
            join_notices(&all)
        };
        assert_eq!(notices(&["one", "two"]), "one\n\ntwo");
        assert_eq!(notices(&["", "two"]), "two");
        assert_eq!(notices(&[""]), "");

        // A failed save goes first, then the notice comes back.
        let dir = tempdir().unwrap();
        let folder = dir.path().join("data");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("wheel.json"), "{").unwrap();
        let (window, app) = open_with(&folder);
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, "in the way").unwrap();
        assert!(window.invoke_add_item("one".into()));
        wait_for_save(&app, || !window.get_save_error().is_empty());
        assert_eq!(count_text(&window, "Your changes could not"), 1);
        window.invoke_close_message();
        settle();
        assert_eq!(count_text(&window, "Your saved wheel could not"), 1);
    }

    fn click(window: &AppWindow, x: f32, y: f32) {
        let position = slint::LogicalPosition::new(x, y);
        let button = slint::platform::PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            window.window().dispatch_event(event);
        }
        settle();
    }

    #[test]
    fn clicks_on_messages_do_not_spin() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("wheel.json"), "{").unwrap();
        let (window, app) = open_with(dir.path());
        resize(&window, (1400.0, 680.0));
        let texts = visible_texts(&window);
        let message = texts
            .iter()
            .find(|i| text_of(i).starts_with("Your saved wheel"));
        let at = bounds(message.unwrap());
        let x = 20.0 + window.get_wheel_width() / 2.0;
        // On the disc.
        let middle = window.get_wheel_y() + window.get_wheel_height() / 2.0;
        let radius = window.get_wheel_disc() / 2.0;
        let edge = at.bottom - 2.0;
        assert!((edge - middle).abs() < radius, "{at:?} {middle} {radius}");
        for y in [(at.top + at.bottom) / 2.0, edge] {
            click(&window, x, y);
            assert_ne!(app.wheel.borrow().state(), SpinState::Spinning);
        }
        window.invoke_close_message();
        settle();
        click(&window, x, edge);
        assert_eq!(app.wheel.borrow().state(), SpinState::Spinning);
    }

    #[test]
    fn closing_in_each_pending_state() {
        for (after_win, left) in [
            (AfterWin::Ask, 8),
            (AfterWin::Keep, 8),
            (AfterWin::Remove, 7),
        ] {
            let dir = tempdir().unwrap();
            let (_window, app) = open_with(dir.path());
            win(&app, after_win);
            assert_eq!(item_names(&app).len(), 8);
            app.close().unwrap();

            let (window, app) = open_with(dir.path());
            assert_eq!(item_names(&app).len(), left);
            assert_eq!(app.wheel.borrow().after_win(), after_win);
            assert_eq!(window.get_can_reset(), left == 7);
            window.invoke_reset();
            assert_eq!(item_names(&app), SAMPLES);
            window.invoke_remove_item(0);
            press(&window, " ");
            assert_eq!(app.wheel.borrow().state(), SpinState::Spinning);
            app.close().unwrap();
            let (_window, app) = open_with(dir.path());
            assert_eq!(item_names(&app), SAMPLES[1..]);
        }
    }

    #[test]
    fn spin_settings_change_the_next_spin_and_come_back() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        assert_eq!(window.get_spin_seconds(), 5.0);
        window.invoke_show_settings();
        settle();
        tab_to(&window, || window.get_setting_focused());
        for key in [Key::Tab, Key::Tab, Key::Tab, Key::Tab, Key::Tab] {
            press(&window, key);
        }
        let shown = |w: &AppWindow| {
            (
                w.get_spin_seconds(),
                w.get_spin_speed(),
                w.get_spin_slowdown(),
            )
        };
        for (key, values) in [
            (Key::Home, (2.0, 7.0, 8.0)),
            (Key::End, (20.0, 7.0, 8.0)),
            (Key::LeftArrow, (19.0, 7.0, 8.0)),
            (Key::Tab, (19.0, 7.0, 8.0)),
            (Key::End, (19.0, 10.0, 8.0)),
            (Key::Home, (19.0, 1.0, 8.0)),
            (Key::Tab, (19.0, 1.0, 8.0)),
            (Key::End, (19.0, 1.0, 10.0)),
            (Key::Home, (19.0, 1.0, 1.0)),
            (Key::RightArrow, (19.0, 1.0, 2.0)),
        ] {
            press(&window, key);
            assert_eq!(shown(&window), values);
        }
        assert_eq!(count_text(&window, "19 s"), 1);
        window.invoke_spin_look_changed(21, 3, 1);
        window.invoke_spin_look_changed(9, 0, 1);
        press(&window, " ");
        let wait = app.wheel.borrow().next_update(app.now()).unwrap();
        // 19 seconds, up to one more or less.
        assert!((17.5..=20.0).contains(&wait.as_secs_f64()), "{wait:?}");
        app.close().unwrap();
        let (window, _app) = open_with(dir.path());
        assert_eq!(shown(&window), (19.0, 1.0, 2.0));
    }

    #[test]
    fn every_setting_is_reachable_in_the_smallest_window() {
        let (window, _app) = open();
        resize(&window, (680.0, 520.0));
        window.invoke_show_settings();
        settle();
        let (top, bottom) = (window.get_list_top(), window.get_page_bottom());
        tab_to(&window, || window.get_setting_focused());
        let mut seen = Vec::new();
        while window.get_setting_focused() {
            settle();
            let (from, to) = (window.get_setting_top(), window.get_setting_bottom());
            assert!(
                to > from && from >= top - 60.0 && to <= bottom,
                "{from} {to} {bottom}"
            );
            seen.push(from);
            press(&window, Key::Tab);
        }
        // Lists, sliders ("Seconds" is off) and the preview.
        assert_eq!(seen.len(), 8);
    }

    #[test]
    fn a_failed_save_is_shown_and_retried() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("data");
        let (window, app) = open_with(&folder);
        let size = (window.get_wheel_width(), window.get_wheel_height());
        std::fs::write(&folder, "in the way").unwrap();
        assert!(window.invoke_add_item("one".into()));
        wait_for_save(&app, || !window.get_save_error().is_empty());
        assert_eq!(count_text(&window, "Your changes could not be saved"), 1);
        assert_eq!((window.get_wheel_width(), window.get_wheel_height()), size);

        std::fs::remove_file(&folder).unwrap();
        assert!(window.invoke_add_item("two".into()));
        wait_for_save(&app, || window.get_save_error().is_empty());
        assert_eq!(count_text(&window, "Your changes could not be saved"), 0);
        assert_eq!(saved(&folder).unwrap(), app.wheel.borrow().to_json());
        assert_space_spins(&window, &app);
    }

    #[test]
    fn a_failed_save_is_retried_on_closing() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("data");
        for fails in [true, false] {
            let (window, app) = open_with(&folder);
            std::fs::write(&folder, "in the way").unwrap();
            assert!(window.invoke_add_item("one".into()));
            wait_for_save(&app, || !window.get_save_error().is_empty());
            if !fails {
                std::fs::remove_file(&folder).unwrap();
            }
            assert_eq!(app.close().is_err(), fails);
            assert_eq!(saved(&folder).is_some(), !fails);
            if fails {
                std::fs::remove_file(&folder).unwrap();
            }
        }
    }

    #[test]
    fn a_damaged_file_is_reported() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("wheel.json");
        std::fs::write(&path, "{").unwrap();
        let (window, app) = open_with(dir.path());
        window
            .window()
            .set_size(slint::LogicalSize::new(680.0, 520.0));
        settle();
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(count_text(&window, "Your saved wheel could not"), 1);
        assert_eq!(count_text(&window, "Close"), 1);
        window.invoke_close_message();
        settle();
        assert_eq!(count_text(&window, "Your saved wheel could not"), 0);
        assert_space_spins(&window, &app);
        app.close().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_repaired_wheel_is_saved_without_a_change() {
        let dir = tempdir().unwrap();
        let text = SpinWheel::with_names(["a", "b"]).to_json();
        let text = text.replace(r#""a""#, "1");
        std::fs::write(dir.path().join("wheel.json"), &text).unwrap();
        let (window, app) = open_with(dir.path());
        assert_eq!(count_text(&window, "Parts of your saved wheel"), 1);
        wait_for_save(&app, || saved(dir.path()).unwrap() != text);
        assert_eq!(item_names(&app), ["b"]);
        let (_, stored) = store::read(Some(dir.path().into()));
        assert!(stored.settle().notice.is_empty());
    }

    #[test]
    fn a_newer_file_is_never_saved_over() {
        let dir = tempdir().unwrap();
        let newer = r#"{"version": 2}"#;
        std::fs::write(dir.path().join("wheel.json"), newer).unwrap();
        let (window, app) = open_with(dir.path());
        assert_eq!(count_text(&window, "Your wheel was saved by a newer"), 1);
        assert!(window.invoke_add_item("one".into()));
        i_slint_backend_testing::mock_elapsed_time(SAVE_DELAY * 2);
        app.close().unwrap();
        assert_eq!(saved(dir.path()).unwrap(), newer);
    }

    #[test]
    fn a_wheel_that_appears_later_is_kept() {
        let other = SpinWheel::with_names(["other"]).to_json();
        for closing in [false, true] {
            let dir = tempdir().unwrap();
            let (window, app) = open_with(dir.path());
            std::fs::write(dir.path().join("wheel.json"), &other).unwrap();
            assert!(window.invoke_add_item("one".into()));
            if closing {
                let error = app.close().unwrap_err();
                assert!(error.starts_with("A saved wheel that could not be found"));
            } else {
                window.set_notice("before".into());
                wait_for_save(&app, || window.get_notice() != "before");
                assert_eq!(count_text(&window, "before\n\nA saved wheel"), 1);
                assert!(window.get_notice().contains("Start the app again"));
                assert!(window.get_save_error().is_empty());
                assert!(app.saver.borrow().is_none());
                assert!(window.invoke_add_item("two".into()));
                i_slint_backend_testing::mock_elapsed_time(SAVE_LIMIT * 2);
                app.close().unwrap();
            }
            assert_eq!(saved(dir.path()).unwrap(), other);
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
            let (_window, app) = open_with(dir.path());
            assert_eq!(item_names(&app), ["other"]);
        }
    }

    /// Presses the button whose screen reader label starts with `start`.
    fn push(window: &AppWindow, start: &str) {
        let button = button(window, start);
        assert!(button.is_visible() && is_enabled(&button), "{start}");
        button.accessible_action(&AccessibilityAction::Default);
        settle();
    }

    /// Lets the outcome of saving the list of wheels arrive.
    fn wait_for_list(app: &App) {
        for _ in 0..500 {
            // No event loop here.
            app.show_save_result();
            if !app.is_saving_wheels() {
                settle();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("not saved");
    }

    fn save_as(window: &AppWindow, app: &App, name: &str) {
        settle();
        window.invoke_start_save_as();
        // The name in the box is selected.
        settle();
        press(window, name);
        press(window, Key::Return);
        wait_for_list(app);
        assert!(dialog(window).is_empty(), "{name}");
    }

    /// Names and details of the saved wheels.
    fn saved_wheels(window: &AppWindow) -> Vec<(String, String)> {
        let rows = window.get_saved_wheels();
        let each = rows.iter();
        each.map(|w| (w.name.into(), w.details.into())).collect()
    }

    fn wheels_file(folder: &Path) -> Option<String> {
        std::fs::read_to_string(folder.join("saved-wheels.json")).ok()
    }

    #[test]
    fn a_saved_wheel_is_used_again() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        let shown = |window: &AppWindow| {
            let state = ["Saved", "Not saved"].map(|t| count_text(window, t));
            (window.get_wheel_name().to_string(), state)
        };
        window.invoke_show_wheels();
        settle();
        assert_eq!(count_text(&window, "No saved wheels yet"), 1);
        assert_eq!(shown(&window), (String::new(), [0, 1]));
        assert_eq!(count_text(&window, "New wheel"), 1);
        save_as(&window, &app, "Lunch");
        assert_eq!(count_text(&window, "No saved wheels yet"), 0);
        assert_eq!(shown(&window), ("Lunch".into(), [1, 0]));
        let row = |details: &str| [("Lunch".to_string(), details.to_string())];
        assert_eq!(saved_wheels(&window), row("8 items, on the wheel"));
        assert!(!is_enabled(&button(&window, "Reset Lunch")));
        // Above the tabs and in the list.
        assert_eq!(count_text(&window, "Lunch"), 2);

        // Another day.
        app.close().unwrap();
        let (window, app) = open_with(dir.path());
        window.invoke_show_wheels();
        settle();
        assert_eq!(shown(&window), ("Lunch".into(), [1, 0]));
        for _ in 0..3 {
            win(&app, AfterWin::Ask);
            window.invoke_remove_winner();
        }
        settle();
        assert_eq!((item_names(&app).len(), window.get_won_count()), (5, 3));
        assert_eq!(shown(&window), ("Lunch".into(), [1, 0]));
        assert_eq!(saved_wheels(&window), row("8 items, on the wheel"));
        // Nothing is lost, so there is no question.
        push(&window, "Reset Lunch");
        assert!(dialog(&window).is_empty());
        assert_eq!(item_names(&app), SAMPLES);
        assert!(!window.get_can_undo() && !window.get_can_reset());
        assert_space_spins(&window, &app);
        app.close().unwrap();
        let (_window, app) = open_with(dir.path());
        assert_eq!(item_names(&app), SAMPLES);
    }

    #[test]
    fn save_updates_the_open_wheel() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        assert!(button(&window, "Save wheel").is_visible());
        // Without a name, it asks for one.
        push(&window, "Save wheel");
        assert!(dialog(&window).contains("Save wheel as"));
        assert!(!is_enabled(&button(&window, "Save")));
        press(&window, "Lunch");
        push(&window, "Save");
        wait_for_list(&app);
        assert_eq!(
            saved_wheels(&window),
            [("Lunch".into(), "8 items, on the wheel".into())]
        );
        assert!(!button(&window, "Save wheel").is_visible());

        assert!(window.invoke_add_item("New".into()));
        settle();
        let changed = "8 items, on the wheel with changes";
        assert_eq!(saved_wheels(&window), [("Lunch".into(), changed.into())]);
        push(&window, "Save wheel");
        wait_for_list(&app);
        assert!(dialog(&window).is_empty());
        assert_eq!(
            saved_wheels(&window),
            [("Lunch".into(), "9 items, on the wheel".into())]
        );
        assert!(!button(&window, "Save wheel").is_visible());

        // By key, also after a restart and while typing.
        assert!(window.invoke_add_item("Newer".into()));
        app.close().unwrap();
        let (window, app) = open_with(dir.path());
        assert!(!window.get_wheel_is_saved());
        tab_to(&window, || window.get_name_focused());
        press_with(&window, &[Key::Control], "s");
        wait_for_list(&app);
        assert!(dialog(&window).is_empty() && window.get_wheel_is_saved());
        assert_eq!(
            saved_wheels(&window),
            [("Lunch".into(), "10 items, on the wheel".into())]
        );
        press_with(&window, &[Key::Control, Key::Shift], "S");
        assert!(dialog(&window).contains("It will be replaced"));
        press(&window, "Dinner");
        assert!(!dialog(&window).contains("It will be replaced"));
        press(&window, Key::Return);
        assert_eq!(window.get_wheel_name(), "Dinner");
        assert_eq!(saved_wheels(&window).len(), 2);
        assert_space_spins(&window, &app);
    }

    #[test]
    fn a_changed_wheel_goes_back_to_the_saved_one() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        window.invoke_after_win_selected(1);
        window.invoke_show_wheels();
        save_as(&window, &app, "Lunch");
        window.invoke_after_win_selected(2);
        window.invoke_remove_item(0);
        assert!(window.invoke_add_item("New".into()));
        settle();
        for by_key in [false, true] {
            push(&window, "Reset Lunch");
            assert!(dialog(&window).contains("Reset Lunch?"));
            if by_key {
                press(&window, Key::Escape);
            } else {
                push(&window, "Cancel");
            }
            assert!(dialog(&window).is_empty());
            assert_eq!(item_names(&app).last().unwrap(), "New");
        }
        push(&window, "Reset Lunch");
        push(&window, "Reset");
        assert!(dialog(&window).is_empty());
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(window.get_after_win(), 1);
        assert!(window.get_wheel_is_saved() && !window.get_can_undo());
        assert!(!is_enabled(&button(&window, "Reset Lunch")));
        // The menu does the same, also with nothing to do.
        window.invoke_start_restore();
        settle();
        assert!(dialog(&window).is_empty());
        assert_space_spins(&window, &app);
        assert!(!window.get_can_restore());
    }

    #[test]
    fn a_new_wheel_starts_empty() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        window.invoke_show_settings();
        settle();
        press_with(&window, &[Key::Control], "n");
        assert!(dialog(&window).contains("Save this wheel first?"));
        push(&window, "Cancel");
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(window.get_page(), 2);

        // Saving it needs a name, and goes on from there.
        press_with(&window, &[Key::Control], "n");
        push(&window, "Save");
        assert!(dialog(&window).contains("Save wheel as"));
        press(&window, "Lunch");
        press(&window, Key::Return);
        wait_for_list(&app);
        assert!(dialog(&window).is_empty());
        assert!(item_names(&app).is_empty() && window.get_wheel_name().is_empty());
        assert_eq!(window.get_page(), 0);
        assert_eq!(saved_wheels(&window), [("Lunch".into(), "8 items".into())]);

        // Nothing to lose.
        press_with(&window, &[Key::Control], "n");
        assert!(dialog(&window).is_empty());
        assert!(window.invoke_add_item("a".into()));
        settle();
        press_with(&window, &[Key::Control], "n");
        push(&window, "Don't save");
        assert!(dialog(&window).is_empty() && item_names(&app).is_empty());
        assert_eq!(saved_wheels(&window).len(), 1);

        // A cancelled question is over.
        assert!(window.invoke_add_item("a".into()));
        settle();
        press_with(&window, &[Key::Control], "n");
        press(&window, Key::Escape);
        save_as(&window, &app, "One");
        assert_eq!(item_names(&app), ["a"]);
        assert_space_spins(&window, &app);
        // Not during a spin.
        press_with(&window, &[Key::Control], "n");
        assert!(dialog(&window).is_empty());
        assert_eq!(item_names(&app), ["a"]);
    }

    #[test]
    fn loading_asks_before_an_unsaved_wheel_is_lost() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        window.invoke_win_look_changed(3, 8, 1, 6);
        window.invoke_spin_look_changed(9, 2, 4);
        window.invoke_after_win_selected(1);
        window.invoke_show_wheels();
        save_as(&window, &app, "Lunch");
        window.invoke_win_look_changed(1, 5, 0, 4);
        window.invoke_spin_look_changed(5, 7, 8);
        window.invoke_after_win_selected(2);
        assert!(window.invoke_add_item("New".into()));
        settle();

        let question = || dialog(&window).contains("Save the changes to Lunch first?");
        // From the menu, as the list has no such button for the open one.
        let load = || {
            window.invoke_start_load("Lunch".into());
            settle();
        };
        load();
        assert_eq!((question(), item_names(&app).len()), (true, 9));
        push(&window, "Cancel");
        assert_eq!((question(), item_names(&app).len()), (false, 9));
        load();
        press(&window, Key::Escape);
        assert_eq!((question(), item_names(&app).len()), (false, 9));
        load();
        push(&window, "Don't save");
        assert!(!question());
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(saved_wheels(&window)[0].1, "8 items, on the wheel");
        assert!(window.get_wheel_is_saved());
        // The settings page shows what was loaded.
        assert_eq!((window.get_after_win(), window.get_closing()), (1, 1));
        assert_eq!((window.get_win_effect(), window.get_win_amount()), (3, 8.0));
        assert_eq!(window.get_closing_seconds(), 6.0);
        assert_eq!(
            (window.get_spin_seconds(), window.get_spin_speed()),
            (9.0, 2.0)
        );
        assert_eq!(window.get_spin_slowdown(), 4.0);

        // Saved under its name, then the other is loaded.
        save_as(&window, &app, "Dinner");
        assert!(window.invoke_add_item("New".into()));
        settle();
        push(&window, "Load Lunch");
        push(&window, "Save");
        wait_for_list(&app);
        assert_eq!(window.get_wheel_name(), "Lunch");
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(
            saved_wheels(&window)[0],
            ("Dinner".into(), "9 items".into())
        );
        assert_space_spins(&window, &app);
    }

    #[test]
    fn a_text_being_typed_counts_as_a_change() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        window.invoke_start_edit(0);
        settle();
        window.set_edit_text("Typed".into());
        window.invoke_start_load("Lunch".into());
        settle();
        assert!(dialog(&window).contains("Save the changes to Lunch first?"));
        assert_eq!(item_names(&app)[0], "Typed");
        push(&window, "Don't save");
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(window.get_open_row(), -1);
    }

    #[test]
    fn save_by_key_answers_the_question_and_goes_on() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        save_as(&window, &app, "Dinner");
        assert!(window.invoke_add_item("New".into()));
        window.invoke_start_load("Lunch".into());
        settle();
        assert!(dialog(&window).contains("Save the changes to Dinner first?"));
        press_with(&window, &[Key::Control], "s");
        assert!(dialog(&window).is_empty());
        wait_for_list(&app);
        assert_eq!(window.get_wheel_name(), "Lunch");
        assert_eq!(saved_wheels(&window)[0].1, "9 items");

        // Without a name, it asks for one first.
        press_with(&window, &[Key::Control], "n");
        assert!(window.invoke_add_item("a".into()));
        window.invoke_start_load("Lunch".into());
        settle();
        press_with(&window, &[Key::Control], "s");
        assert!(dialog(&window).contains("Save wheel as"));
        press(&window, "One");
        press(&window, Key::Return);
        wait_for_list(&app);
        assert_eq!(window.get_wheel_name(), "Lunch");
        assert_eq!(saved_wheels(&window).len(), 3);
        assert_space_spins(&window, &app);
    }

    #[test]
    fn menu_keys_do_nothing_behind_a_dialog() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        assert!(window.invoke_add_item("New".into()));
        settle();
        let list = wheels_file(dir.path());
        let dialogs: [(&str, &dyn Fn()); 6] = [
            ("Save the changes to Lunch", &|| {
                window.invoke_start_load("Lunch".into());
            }),
            ("Save wheel as", &|| window.invoke_start_save_as()),
            ("Reset Lunch?", &|| window.invoke_start_restore()),
            ("Delete Lunch?", &|| {
                window.invoke_start_delete("Lunch".into());
            }),
            ("Version", &|| window.invoke_show_about()),
            ("Keyboard shortcuts", &|| window.invoke_show_shortcuts()),
        ];
        for (title, show) in dialogs {
            show();
            settle();
            assert!(dialog(&window).contains(title), "{title}");
            let before = dialog(&window);
            let ctrl = &[Key::Control][..];
            let mut keys = vec![(ctrl, "n"), (ctrl, "2"), (ctrl, "3")];
            keys.push((&[Key::Control, Key::Shift], "S"));
            // Answers the first one.
            if !title.starts_with("Save the changes") {
                keys.push((ctrl, "s"));
            }
            for (modifiers, key) in keys {
                press_with(&window, modifiers, key);
                assert_eq!(dialog(&window), before, "{title} {key}");
                let popups = WindowInner::from_pub(window.window()).active_popups().len();
                assert_eq!((popups, window.get_page()), (1, 0), "{title} {key}");
            }
            assert_eq!(item_names(&app).len(), 9);
            press(&window, Key::Escape);
            assert!(dialog(&window).is_empty(), "{title}");
        }
        assert_eq!(wheels_file(dir.path()), list);
        // They work again.
        press_with(&window, &[Key::Control], "2");
        assert_eq!(window.get_page(), 1);
        press_with(&window, &[Key::Control], "s");
        wait_for_list(&app);
        assert!(window.get_wheel_is_saved());
        assert_space_spins(&window, &app);
    }

    #[test]
    fn a_taken_name_replaces_the_saved_wheel() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        save_as(&window, &app, "Dinner");
        assert!(window.invoke_add_item("New".into()));
        window.invoke_start_save_as();
        settle();
        press(&window, " lunch");
        assert!(dialog(&window).contains("It will be replaced"));
        push(&window, "Replace");
        let expected = [("Dinner", "8 items"), ("lunch", "9 items, on the wheel")];
        assert_eq!(
            saved_wheels(&window),
            expected.map(|(n, d)| (n.to_string(), d.to_string()))
        );
        assert_eq!(window.get_wheel_name(), "lunch");
        assert_space_spins(&window, &app);
        app.close().unwrap();
        let (window, _app) = open_with(dir.path());
        assert_eq!(saved_wheels(&window).len(), 2);
    }

    #[test]
    fn deleting_a_saved_wheel_asks_first() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        window.invoke_show_wheels();
        for name in ["a", "b", "c"] {
            save_as(&window, &app, name);
        }
        push(&window, "Delete b");
        assert!(dialog(&window).contains("Delete b?"));
        push(&window, "Cancel");
        assert_eq!(saved_wheels(&window).len(), 3);
        push(&window, "Delete b");
        push(&window, "Delete");
        assert!(dialog(&window).is_empty());
        let names = |window: &AppWindow| {
            let wheels = saved_wheels(window);
            wheels.into_iter().map(|w| w.0).collect::<Vec<_>>()
        };
        assert_eq!(names(&window), ["a", "c"]);
        // The open one leaves its items and its name.
        push(&window, "Delete c");
        push(&window, "Delete");
        assert_eq!(item_names(&app), SAMPLES);
        assert_eq!(window.get_wheel_name(), "c");
        assert!(!window.get_wheel_is_saved());
        assert_space_spins(&window, &app);
        app.close().unwrap();
        let (window, _app) = open_with(dir.path());
        assert_eq!(names(&window), ["a"]);
    }

    #[test]
    fn typing_a_wheel_name_is_not_a_shortcut() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        win(&app, AfterWin::Ask);
        window.invoke_start_save_as();
        settle();
        for key in ["k", "r", " ", "z"] {
            press(&window, key);
        }
        let status = app.wheel.borrow().winner_status();
        assert_eq!(status, Some(WinnerStatus::Asking));
        press(&window, Key::Return);
        assert_eq!(saved_wheels(&window)[0].0, "kr z");
        press(&window, "k");
        let status = app.wheel.borrow().winner_status();
        assert_eq!(status, Some(WinnerStatus::Kept));
    }

    #[test]
    fn the_wheels_page_fits_the_smallest_window() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        resize(&window, (680.0, 520.0));
        window.invoke_show_wheels();
        for name in &long_names() {
            save_as(&window, &app, name);
        }
        for i in 0..12 {
            save_as(&window, &app, &format!("wheel {i}"));
        }
        assert!(window.invoke_add_item("New".into()));
        settle();
        let save = bounds(&button(&window, "Save this wheel as"));
        assert!(save.bottom <= window.get_page_bottom() && save.right <= 680.0 - 20.0);
        for start in ["Load wheel 9", "Delete wheel 9"] {
            let focused = || {
                let inner = WindowInner::from_pub(window.window());
                let item = inner.focus_item.borrow().upgrade();
                let place = bounds(&button(&window, start));
                item.is_some_and(|i| {
                    let focus = bounds(&i);
                    focus.left == place.left && focus.top == place.top
                })
            };
            tab_to(&window, focused);
            let place = bounds(&button(&window, start));
            assert!(place.top > 100.0 && place.bottom <= save.top, "{place:?}");
            press(&window, Key::Return);
            assert!(!dialog(&window).is_empty());
            push(&window, "Cancel");
        }
        for text in visible_texts(&window) {
            assert!(bounds(&text).right <= 680.0 - 20.0, "{}", text_of(&text));
        }
        assert_space_spins(&window, &app);
    }

    #[test]
    fn long_wheel_names_leave_room_for_the_page() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        resize(&window, (680.0, 520.0));
        for name in &long_names() {
            save_as(&window, &app, name);
            assert!(window.invoke_add_item("New".into()));
            settle();
            let room = window.get_list_bottom() - window.get_list_top();
            assert!(room > 100.0, "{name} {room}");
            assert!(window.get_page_bottom() <= 520.0);
            let save = bounds(&button(&window, "Save wheel"));
            assert!(save.right <= 680.0 - 20.0, "{save:?}");
        }
    }

    #[test]
    fn long_wheel_names_leave_the_dialog_buttons_in_the_window() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        resize(&window, (680.0, 520.0));
        let name = "W".repeat(600);
        save_as(&window, &app, &name);
        assert!(window.invoke_add_item("New".into()));
        settle();
        let dialogs: [(&str, &dyn Fn()); 4] = [
            ("Don't save", &|| window.invoke_start_new()),
            ("Save wheel as", &|| window.invoke_start_save_as()),
            ("Reset", &|| window.invoke_start_restore()),
            ("Delete", &|| {
                window.invoke_start_delete(name.as_str().into())
            }),
        ];
        for (title, show) in dialogs {
            show();
            settle();
            assert!(dialog(&window).contains(title));
            let inner = WindowInner::from_pub(window.window());
            let PopupWindowLocation::ChildWindow(at) = inner.active_popups()[0].location else {
                panic!("own window");
            };
            let place = bounds(&button(&window, "Cancel"));
            let bottom = at.y + place.bottom;
            assert!(bottom <= 520.0, "{title} {bottom}");
            // The whole name is there to scroll to. Here it is in the text box.
            if title != "Save wheel as" {
                let shown = dialog(&window).matches('W').count();
                assert!(shown >= 600, "{title} {shown}");
            }
            push(&window, "Cancel");
        }
        assert_space_spins(&window, &app);
    }

    #[test]
    fn deleting_at_the_end_of_the_list_leaves_no_gap() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        resize(&window, (680.0, 520.0));
        window.invoke_show_wheels();
        for i in 10..30 {
            save_as(&window, &app, &format!("w{i}"));
        }
        let last = || {
            let name = saved_wheels(&window).pop().unwrap().0;
            (bounds(&button(&window, &format!("Delete {name}"))), name)
        };
        // Scrolls to the end.
        let focused = || {
            let inner = WindowInner::from_pub(window.window());
            let item = inner.focus_item.borrow().upgrade();
            item.is_some_and(|i| (bounds(&i).top - last().0.top).abs() < 1.0)
        };
        tab_to(&window, focused);
        let bottom = last().0.bottom;
        assert!(bottom <= window.get_page_bottom());
        for _ in 0..5 {
            push(&window, &format!("Delete {}", last().1));
            push(&window, "Delete");
            settle();
            let now = last().0.bottom;
            assert!((now - bottom).abs() < 60.0, "{now} {bottom}");
        }
    }

    #[test]
    fn pages_change_by_key_and_keep_the_shortcuts_working() {
        let (window, app) = open();
        for (key, page, text) in [
            ("2", 1, "No saved wheels"),
            ("3", 2, "Duration"),
            ("3", 2, "Duration"),
            ("1", 0, "Bring back won"),
        ] {
            press_with(&window, &[Key::Control], key);
            assert_eq!((window.get_page(), count_text(&window, text)), (page, 1));
        }
        // The focus does not stay on a hidden page.
        tab_to(&window, || window.get_name_focused());
        press_with(&window, &[Key::Control], "2");
        assert!(!window.get_name_focused());
        assert_space_spins(&window, &app);
    }

    #[test]
    fn menu_checks_show_the_settings() {
        let (window, app) = open();
        let checked = |menu: ModelRc<MenuChoice>| {
            let each = menu.iter().enumerate();
            each.filter(|(_, c)| c.checked)
                .map(|c| c.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(window.get_after_win_menu().row_count(), AFTER_WIN.len());
        assert_eq!(window.get_effect_menu().row_count(), EFFECTS.len());
        for index in [2, 1, 0] {
            window.invoke_choose_after_win(index);
            assert_eq!(checked(window.get_after_win_menu()), [index as usize]);
            assert_eq!(window.get_after_win(), index);
            window.invoke_choose_effect(index);
            assert_eq!(checked(window.get_effect_menu()), [index as usize]);
            assert_eq!(window.get_win_effect(), index);
        }
        window.invoke_after_win_selected(1);
        assert_eq!(checked(window.get_after_win_menu()), [1]);
        // Slint unchecks the entry before its handler runs.
        let menu = app.after_win_menu.clone();
        let entry = menu.row_data(1).unwrap();
        menu.set_row_data(
            1,
            MenuChoice {
                checked: false,
                ..entry
            },
        );
        window.invoke_choose_after_win(1);
        assert!(checked(window.get_after_win_menu()).is_empty());
        wait(60);
        assert_eq!(checked(window.get_after_win_menu()), [1]);
    }

    #[test]
    fn the_menu_opens_saved_wheels() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "R&D");
        save_as(&window, &app, &"x".repeat(60));
        let titles: Vec<String> = window
            .get_saved_wheels()
            .iter()
            .map(|w| w.title.into())
            .collect();
        assert_eq!(titles, ["R&&D".to_string(), "x".repeat(40) + "…"]);
        let checked = || {
            let each = window.get_saved_wheels();
            each.iter().map(|w| w.checked).collect::<Vec<_>>()
        };
        assert_eq!(checked(), [false, true]);
        let choose = |row: usize| {
            let mut wheel = app.wheel_rows.row_data(row).unwrap();
            wheel.checked = !wheel.checked;
            app.wheel_rows.set_row_data(row, wheel.clone());
            window.invoke_open_from_menu(wheel.name);
            wait(60);
            settle();
        };
        choose(1);
        assert_eq!(checked(), [false, true]);
        assert!(window.invoke_add_item("New".into()));
        choose(0);
        assert_eq!(checked(), [false, true]);
        push(&window, "Don't save");
        assert_eq!(checked(), [true, false]);
        assert_eq!(window.get_wheel_name(), "R&D");
        assert_eq!(item_names(&app), SAMPLES);
    }

    #[test]
    fn use_defaults_only_shows_when_it_does_something() {
        let (window, app) = open();
        resize(&window, (960.0, 1000.0));
        window.invoke_toggle_item(1);
        show_open_row();
        let shown = || count_text(&window, "Use defaults");
        assert_eq!(shown(), 0);
        let place = || {
            let texts = visible_texts(&window);
            bounds(texts.iter().find(|i| text_of(i) == "Text size").unwrap()).top
        };
        let before = place();
        let id = app.wheel.borrow().item_id(1);
        app.style(id, Style::Color(PALETTE[7]));
        settle();
        assert_eq!((shown(), place()), (1, before));
        push(&window, "Use defaults");
        assert_eq!(shown(), 0);
        assert_eq!(window.get_open_row(), 1);
        assert_space_spins(&window, &app);
    }

    #[test]
    fn nothing_can_be_saved_without_a_usable_file() {
        let newer = r#"{"version": 2}"#;
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("saved-wheels.json"), newer).unwrap();
        for folder in [None, Some(dir.path())] {
            let (window, app) = open_file(folder.map(Into::into));
            app.settle_files();
            window.invoke_show_wheels();
            settle();
            assert!(!is_enabled(&button(&window, "Save this wheel as")));
            assert!(!button(&window, "Save wheel").is_visible());
            for modifiers in [&[Key::Control][..], &[Key::Control, Key::Shift]] {
                press_with(&window, modifiers, "s");
                assert!(dialog(&window).is_empty());
            }
            // There is still a way to go on.
            press_with(&window, &[Key::Control], "n");
            assert!(!is_enabled(&button(&window, "Save")));
            push(&window, "Cancel");
            window.invoke_close_message();
            app.close().unwrap();
        }
        assert_eq!(wheels_file(dir.path()).unwrap(), newer);
        // The current wheel is saved all the same.
        let (window, app) = open_with(dir.path());
        assert_eq!(count_text(&window, "Your list of wheels was saved by"), 1);
        assert!(window.invoke_add_item("New".into()));
        app.close().unwrap();
        assert!(saved(dir.path()).unwrap().contains("New"));
        assert_eq!(wheels_file(dir.path()).unwrap(), newer);
    }

    #[test]
    fn a_failed_save_of_the_list_is_shown_and_retried() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("data");
        let (window, app) = open_with(&folder);
        std::fs::write(&folder, "in the way").unwrap();
        window.invoke_show_wheels();
        save_as(&window, &app, "a");
        assert!(window.invoke_add_item("New".into()));
        let shown = |text: &str| window.get_save_error().contains(text);
        wait_for_save(&app, || {
            shown("Your list of wheels") && shown("Your changes")
        });
        std::fs::remove_file(&folder).unwrap();
        // One that works again leaves the message of the other.
        assert!(window.invoke_add_item("Newer".into()));
        wait_for_save(&app, || !shown("Your changes"));
        assert!(shown("Your list of wheels"));
        app.close().unwrap();
        assert!(wheels_file(&folder).unwrap().contains(r#""name": "a""#));
    }

    #[test]
    fn both_files_are_reported_on_closing() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("data");
        let (window, app) = open_with(&folder);
        std::fs::write(&folder, "in the way").unwrap();
        save_as(&window, &app, "a");
        let error = app.close().unwrap_err();
        let (wheel, list) = error.split_once("\n\n").unwrap();
        assert!(!wheel.is_empty() && !wheel.contains("list of wheels"));
        assert!(list.starts_with("Your list of wheels could not be saved"));
    }

    #[test]
    fn a_list_that_appears_later_is_kept() {
        let mut other = SavedWheels::default();
        assert!(other.save("other", &SpinWheel::with_names(["x"])));
        let other = other.to_json();
        for closing in [false, true] {
            let dir = tempdir().unwrap();
            let (window, app) = open_with(dir.path());
            std::fs::write(dir.path().join("saved-wheels.json"), &other).unwrap();
            window.invoke_show_wheels();
            if closing {
                window.invoke_save_wheel("mine".into());
                let error = app.close().unwrap_err();
                assert!(error.contains("list of saved wheels"), "{error}");
            } else {
                save_as(&window, &app, "mine");
                assert!(window.get_notice().contains("list of saved wheels"));
                assert!(window.get_notice().contains("Start the app again"));
                assert!(window.get_save_error().is_empty() && !window.get_can_save_wheels());
                // The notice may have been missed.
                window.invoke_close_message();
                let error = app.close().unwrap_err();
                assert!(error.contains("list of saved wheels"), "{error}");
            }
            assert_eq!(wheels_file(dir.path()).unwrap(), other);
            let (window, _app) = open_with(dir.path());
            assert_eq!(saved_wheels(&window), [("other".into(), "1 item".into())]);
        }
    }

    #[test]
    fn a_wheel_is_not_saved_in_a_list_that_appears() {
        let dir = tempdir().unwrap();
        let (a, first) = open_with(dir.path());
        let (b, second) = open_with(dir.path());
        save_as(&a, &first, "from A");
        assert!(a.get_wheel_is_saved());

        save_as(&b, &second, "from B");
        assert!(b.get_notice().contains("list of saved wheels"));
        assert!(!b.get_wheel_is_saved());
        assert_eq!(count_text(&b, "Not saved"), 1);
        press_with(&b, &[Key::Control], "n");
        assert!(dialog(&b).contains("Save the changes to from B first?"));
        assert!(!is_enabled(&button(&b, "Save")));
        push(&b, "Cancel");
        assert_eq!(item_names(&second), SAMPLES);
        assert!(wheels_file(dir.path()).unwrap().contains("from A"));
        // The first one also wrote its wheel.
        first.close().unwrap();
        let error = second.close().unwrap_err();
        assert!(error.contains("wheel.json"), "{error}");
        assert!(error.contains("saved-wheels.json"), "{error}");
    }

    #[test]
    fn a_wheel_that_could_not_be_saved_is_not_lost() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("saved-wheels.json");
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        assert!(window.get_wheel_is_saved());
        // A folder with content cannot be replaced.
        let old = wheels_file(dir.path()).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("x")).unwrap();

        assert!(window.invoke_add_item("New".into()));
        save_as(&window, &app, "Precious");
        assert!(!window.get_save_error().is_empty());
        assert!(!window.get_wheel_is_saved());
        window.invoke_start_load("Lunch".into());
        settle();
        assert!(dialog(&window).contains("Save the changes to Precious first?"));
        push(&window, "Cancel");
        assert_eq!(item_names(&app).len(), 9);

        // Saved once the file can be replaced.
        std::fs::remove_dir_all(&file).unwrap();
        std::fs::write(&file, old).unwrap();
        press_with(&window, &[Key::Control], "s");
        wait_for_list(&app);
        assert!(window.get_save_error().is_empty());
        assert!(window.get_wheel_is_saved());
        assert!(wheels_file(dir.path()).unwrap().contains("Precious"));
        window.invoke_start_load("Lunch".into());
        settle();
        assert!(dialog(&window).is_empty());
        assert_eq!(item_names(&app), SAMPLES);
    }

    #[test]
    fn going_on_after_saving_waits_for_the_disk() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("saved-wheels.json");
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        let load = || {
            window.invoke_start_load("Lunch".into());
            settle();
        };
        let change = |name: &str| {
            assert!(window.invoke_add_item(name.into()));
            settle();
        };
        save_as(&window, &app, "Dinner");
        change("one");
        load();
        push(&window, "Save");
        assert!(dialog(&window).is_empty());
        assert_eq!(item_names(&app).len(), 9);
        wait_for_list(&app);
        assert!(dialog(&window).is_empty());
        assert_eq!(window.get_wheel_name(), "Lunch");

        // Saved by key just before.
        window.invoke_start_load("Dinner".into());
        change("two");
        press_with(&window, &[Key::Control], "s");
        load();
        assert!(dialog(&window).is_empty());
        assert_eq!(window.get_wheel_name(), "Dinner");
        wait_for_list(&app);
        assert_eq!(window.get_wheel_name(), "Lunch");
        assert_eq!(item_names(&app), SAMPLES);

        // A change made meanwhile is not lost, and a spin goes on.
        for spins in [false, true] {
            window.invoke_start_load("Dinner".into());
            change("three");
            press_with(&window, &[Key::Control], "s");
            load();
            if spins {
                press(&window, " ");
            } else {
                change("four");
            }
            wait_for_list(&app);
            assert_eq!(window.get_wheel_name(), "Dinner");
            assert_eq!(dialog(&window).is_empty(), spins);
            if spins {
                finish_spin(&app);
                app.act(|wheel, _| wheel.keep_winner());
                assert!(dialog(&window).is_empty());
            } else {
                push(&window, "Don't save");
                assert_eq!(window.get_wheel_name(), "Lunch");
            }
        }

        // A failure asks again.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("x")).unwrap();
        change("five");
        let items = item_names(&app);
        load();
        push(&window, "Save");
        wait_for_list(&app);
        assert!(dialog(&window).contains("Save the changes to Dinner first?"));
        assert!(dialog(&window).contains("could not be saved"));
        assert_eq!(item_names(&app), items);
        push(&window, "Don't save");
        assert_eq!(item_names(&app), SAMPLES);
        assert!(window.get_wheel_is_saved());
        assert!(app.close().is_err());
    }

    #[test]
    fn licences_open_from_about() {
        let (window, app) = open();
        let popups = || {
            let inner = WindowInner::from_pub(window.window());
            let open = inner.active_popups();
            open.iter().map(|p| p.component.clone()).collect::<Vec<_>>()
        };
        window.invoke_show_about();
        settle();
        assert_eq!(popups().len(), 1);
        press(&window, Key::Tab);
        press(&window, Key::Return);
        let shown = popups();
        assert_eq!(shown.len(), 1);
        let text = RefCell::new(String::new());
        ItemRc::new_root(shown[0].clone()).visit_descendants(|item| {
            if let Some(input) = item.downcast::<TextInput>() {
                assert!(input.as_pin_ref().read_only());
                text.borrow_mut().push_str(&input.as_pin_ref().text());
            }
            ControlFlow::<()>::Continue(())
        });
        for file in ["canvas-confetti", "fireworks-js"] {
            let path = format!("../../LICENSES/{file}.txt");
            let notice = std::fs::read_to_string(path).unwrap();
            assert!(notice.contains("Copyright (c)"));
            assert!(text.borrow().contains(&notice));
        }
        press(&window, Key::Escape);
        assert!(popups().is_empty());
        assert_space_spins(&window, &app);
    }

    #[test]
    fn typing_goes_on_when_a_wheel_loads_after_a_save() {
        let dir = tempdir().unwrap();
        let (window, app) = open_with(dir.path());
        save_as(&window, &app, "Lunch");
        save_as(&window, &app, "Dinner");
        let load_after_save = |name: &str| {
            assert!(window.invoke_add_item("New".into()));
            press_with(&window, &[Key::Control], "s");
            window.invoke_start_load(name.into());
            settle();
        };
        load_after_save("Lunch");
        tab_to(&window, || window.get_name_focused());
        press(&window, "a");
        wait_for_list(&app);
        assert_eq!(window.get_wheel_name(), "Lunch");
        assert!(window.get_name_focused());
        press(&window, "b");
        press(&window, Key::Return);
        assert_eq!(item_names(&app).last().unwrap(), "ab");

        // The text of an item is a change, so it asks first.
        load_after_save("Dinner");
        window.invoke_start_edit(1);
        settle();
        press(&window, "x");
        wait_for_list(&app);
        assert!(dialog(&window).contains("Save the changes to Lunch"));
        assert_eq!(item_names(&app)[1], "x");
        push(&window, "Cancel");
        assert_space_spins(&window, &app);
    }

    #[test]
    fn menu_keys_work_after_a_dialog_opened_from_another() {
        type Step = fn(&AppWindow);
        let dialogs: [(&str, Step); 2] = [
            ("Close", |w| {
                w.invoke_show_about();
                settle();
                push(w, "Licences");
            }),
            ("Save wheel as", |w| {
                w.invoke_start_new();
                settle();
                push(w, "Save");
            }),
        ];
        let routes: [Step; 3] = [
            |w| press(w, Key::Escape),
            |w| {
                let close = dialog(w).lines().any(|t| t == "Close");
                push(w, if close { "Close" } else { "Cancel" });
            },
            |w| click(w, 4.0, 400.0),
        ];
        for (title, show) in dialogs {
            for (i, close) in routes.iter().enumerate() {
                let dir = tempdir().unwrap();
                let (window, app) = open_with(dir.path());
                assert!(window.invoke_add_item("New".into()));
                settle();
                show(&window);
                let shown = dialog(&window);
                assert!(shown.contains(title) && !shown.contains("Version"));
                assert!(window.get_dialog_open());
                close(&window);
                // This one stays open after a click outside.
                if title == "Save wheel as" && !dialog(&window).is_empty() {
                    press(&window, Key::Escape);
                }
                assert!(dialog(&window).is_empty());
                assert!(!window.get_dialog_open(), "{title} {i}");
                press_with(&window, &[Key::Control], "2");
                assert_eq!(window.get_page(), 1, "{title} {i}");
                press_with(&window, &[Key::Control], "1");
                window.invoke_toggle_item(0);
                show_open_row();
                let names = item_names(&app);
                alt(&window, Key::DownArrow);
                assert_eq!(item_names(&app)[1], names[0]);
            }
        }
    }

    #[test]
    fn keys_work_after_the_focused_message_closes() {
        for by_save in [false, true] {
            let dir = tempdir().unwrap();
            let folder = dir.path().join("data");
            let (window, app) = open_with(&folder);
            std::fs::write(&folder, "in the way").unwrap();
            assert!(window.invoke_add_item("one".into()));
            wait_for_save(&app, || !window.get_save_error().is_empty());
            tab_to(&window, || window.get_message_focused());
            if by_save {
                std::fs::remove_file(&folder).unwrap();
                app.act(|wheel, _| wheel.add_item("two").unwrap());
                wait_for_save(&app, || window.get_save_error().is_empty());
            } else {
                press(&window, Key::Return);
            }
            assert_eq!(count_text(&window, "Your changes could not"), 0);
            assert_space_spins(&window, &app);
        }
    }
}
