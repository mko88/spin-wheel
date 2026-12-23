#![cfg_attr(windows, windows_subsystem = "windows")]

mod dialogs;
mod path;
mod startup_error;
mod store;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use raw_window_handle::HasWindowHandle;
use slint::{
    ComponentHandle, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
    VecModel,
};
use spin_wheel_core::{
    AfterWin, Amount, Color, Font, Item, PALETTE, ShownSlice, SpinState, SpinWheel, Stage,
    WheelView, WinEffect, WinLook, WinnerStatus, is_valid_name,
};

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
const EFFECTS: [(WinEffect, &str); 5] = [
    (WinEffect::None, "None"),
    (WinEffect::Confetti, "Confetti"),
    (WinEffect::Fireworks, "Fireworks"),
    (WinEffect::Rays, "Light rays"),
    (WinEffect::Random, "Random"),
];
/// Entries of the "After a win" list.
const AFTER_WIN: [(AfterWin, &str); 3] = [
    (AfterWin::Ask, "Ask"),
    (AfterWin::Keep, "Keep item"),
    (AfterWin::Remove, "Remove item"),
];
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
    /// Items currently in the window.
    shown: RefCell<Option<Vec<Item>>>,
    /// Slices currently in the window.
    slices: RefCell<Vec<SliceView>>,
    /// Id of the item open for styling.
    styled: Cell<Option<u64>>,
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
    window: slint::Weak<AppWindow>,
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
            saver.save(self.text.borrow().clone());
        }
    }

    /// Deals with the file once the user can see the outcome, then starts
    /// saving.
    fn settle_file(self: &Rc<Self>) {
        let (Some(stored), Some(window)) = (self.stored.take(), self.window.upgrade()) else {
            return;
        };
        let Settled {
            notice,
            path,
            new,
            changed,
        } = stored.settle();
        let mut notices = vec![notice];
        if let Some(path) = path {
            let current = (!changed).then(|| self.text.borrow().clone());
            let started = Saver::start(path, new, current, || {
                let _ = slint::invoke_from_event_loop(|| {
                    if let Some(app) = APP.with_borrow(Weak::upgrade) {
                        app.show_save_result();
                    }
                });
            });
            match started {
                Ok(saver) => drop(self.saver.replace(Some(saver))),
                Err(e) => notices.push(format!("Changes will not be saved ({e}).")),
            }
        }
        window.set_notice(join_notices(&notices).into());
        self.note_change();
        if changed {
            self.save_soon();
        }
    }

    /// Shows whether the last save worked.
    fn show_save_result(&self) {
        let result = self.saver.borrow().as_ref().and_then(Saver::result);
        let (Some(result), Some(window)) = (result, self.window.upgrade()) else {
            return;
        };
        let error = match result {
            Ok(()) => SharedString::new(),
            Err(e @ SaveError::Appeared(_)) => {
                self.saver.take();
                let notices = [window.get_notice().into(), e.to_string()];
                window.set_notice(join_notices(&notices).into());
                SharedString::new()
            }
            Err(SaveError::Failed(e)) => {
                slint::format!(
                    "Your changes could not be saved ({e}). The next change tries again."
                )
            }
        };
        window.invoke_show_save_error(error);
    }

    /// Saves what is not saved yet and stops saving.
    fn close(&self) -> Result<(), SaveError> {
        self.save();
        let saver = self.saver.take();
        saver.and_then(Saver::finish).unwrap_or(Ok(()))
    }

    fn refresh(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let wheel = self.wheel.borrow().clone();
        let now = self.now();
        self.view.borrow_mut().sync(&wheel, now);
        let view = self.view.borrow().clone();
        let slices = slice_views(&view, now);
        if *self.slices.borrow() != slices {
            self.slices.replace(slices.clone());
            window.set_slices(ModelRc::new(VecModel::from(slices)));
        }
        if self.shown.borrow().as_deref() != Some(wheel.items()) {
            self.shown.replace(Some(wheel.items().to_vec()));
            show_items(&window, &wheel);
            window.invoke_rows_replaced();
        }
        window.set_moving(view.is_moving(now));
        window.set_rest_angle(view.angle(&wheel, now) as f32);
        window.set_winner_path(winner_path(&view, &wheel, now));
        show_state(&window, &wheel, now);
        self.show_style(&window, &wheel);
        self.schedule(&wheel, now);
    }

    /// Closes the style page when its item is gone.
    fn show_style(&self, window: &AppWindow, wheel: &SpinWheel) {
        let index = self.styled.get().and_then(|id| wheel.item_index(id));
        if let Some(index) = index {
            let item = &wheel.items()[index];
            window.set_styled(item_view(item));
            window.set_styled_by_user(item.color_chosen || item.font.is_some());
            window.set_styled_font(font_label(item.font.as_ref()).into());
        } else if self.styled.take().is_some() {
            window.invoke_leave_style();
        }
        window.set_styling(index.is_some());
    }

    fn style(self: &Rc<Self>, id: Option<u64>, style: Style) {
        let Some(id) = id else {
            return;
        };
        self.act(|wheel, _| match style {
            Style::Color(color) => wheel.set_item_color(id, color),
            Style::Font(font) => wheel.set_item_font(id, Some(font)),
            Style::Default => wheel.clear_item_style(id),
        });
    }

    /// The styled item, unless a native dialog is already open or the wheel
    /// spins.
    fn open_dialog(&self) -> Option<(AppWindow, Item)> {
        let wheel = self.wheel.borrow();
        let id = self.styled.get()?;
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
                app.act(SpinWheel::update);
            }
        });
    }
}

enum Style {
    Color(Color),
    Font(Font),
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

fn show_items(window: &AppWindow, wheel: &SpinWheel) {
    let items: Vec<ItemView> = wheel.items().iter().map(item_view).collect();
    window.set_items(ModelRc::new(VecModel::from(items)));
}

fn slice_views(view: &WheelView, now: Duration) -> Vec<SliceView> {
    view.slices(now).iter().map(slice_view).collect()
}

fn slice_view(slice: &ShownSlice) -> SliceView {
    SliceView {
        path: path::slice_path(slice.start, slice.sweep, PATH_RADIUS).into(),
        mid: slice.label as f32,
        sweep: slice.sweep as f32,
        item: item_view(slice.item),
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
    window.set_undo_name(
        wheel
            .undo_item()
            .map(|i| i.name.as_str().into())
            .unwrap_or_default(),
    );
    window.set_can_redo(wheel.can_redo());
    window.set_redo_name(
        wheel
            .redo_item()
            .map(|i| i.name.as_str().into())
            .unwrap_or_default(),
    );
    if let Some(winner) = wheel.winner() {
        window.set_winner(item_view(winner));
    }
    let big = wheel.big_result(now);
    if let Some(big) = big {
        window.set_big_item(item_view(big.item));
        window.set_big_preview(big.preview);
    }
    window.set_big_result(big.is_some());
    window.set_big_win(wheel.is_big_win());
    window.set_celebrating(wheel.is_celebrating(now));
    window.set_effect_colors(ModelRc::new(VecModel::from(effect_colors(wheel, now))));
    window.set_effect_is_light(wheel.effect(now).is_some_and(|(e, _)| e.is_light()));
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
    (width, height, center_y): (f32, f32, f32),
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
    };
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(columns as u32, rows as u32);
    effect.draw_light(elapsed, stage, columns as usize, pixels.make_mut_bytes());
    // femtovg blends premultiplied colour as `source + (1 - alpha) * behind`, so
    // light with low alpha adds.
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
            a.settle_file();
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

/// `folder` holds the saved wheel.
fn create(
    clock: Instant,
    folder: Option<PathBuf>,
) -> Result<(AppWindow, Rc<App>), slint::PlatformError> {
    let window = AppWindow::new()?;
    window.set_version(VERSION.into());
    window.set_licences(LICENCES.into());

    let (wheel, stored) = store::read(folder);
    let wheel = wheel.unwrap_or_else(|| SpinWheel::with_names(SAMPLES));
    let text = wheel.to_json();
    let app = Rc::new(App {
        view: RefCell::new(WheelView::new(&wheel, Duration::ZERO)),
        wheel: RefCell::new(wheel),
        clock,
        timer: Timer::default(),
        shown: RefCell::new(None),
        slices: RefCell::default(),
        styled: Cell::new(None),
        dialog: Cell::new(None),
        saver: RefCell::new(None),
        save_timer: Timer::default(),
        limit_timer: Timer::default(),
        stored: Cell::new(Some(stored)),
        text: RefCell::new(text),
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
        slice.as_ref().map(slice_view).unwrap_or_default()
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
    let a = app.clone();
    window.on_effect_light(move |_, width, height, center_y| {
        let scale = a
            .window
            .upgrade()
            .map_or(1.0, |w| w.window().scale_factor());
        light_image(&a.wheel.borrow(), a.now(), (width, height, center_y), scale)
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
    window.on_style_item(move |index| {
        let id = usize::try_from(index)
            .ok()
            .and_then(|i| a.wheel.borrow().item_id(i));
        a.styled.set(id);
        a.refresh();
    });
    let a = app.clone();
    window.on_close_style(move || {
        a.styled.set(None);
        a.refresh();
    });
    let a = app.clone();
    window.on_swatch_clicked(move |index| {
        let color = usize::try_from(index).ok().and_then(|i| PALETTE.get(i));
        if let Some(color) = color {
            a.style(a.styled.get(), Style::Color(*color));
        }
    });
    let a = app.clone();
    window.on_clear_style(move || a.style(a.styled.get(), Style::Default));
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
    window.on_win_look_changed(move |effect, amount, big_result| {
        let amount = u8::try_from(amount).ok().and_then(Amount::new);
        if let (Some(effect), Some(amount)) = (entry(&EFFECTS, effect), amount) {
            let look = WinLook {
                effect,
                amount,
                big_result,
            };
            a.act(|wheel, _| wheel.set_win_look(look));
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

    let (after_win, look) = {
        let wheel = app.wheel.borrow();
        (wheel.after_win(), wheel.win_look())
    };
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
    window.set_after_win(index_of(&AFTER_WIN, after_win));
    window.set_effect_labels(labels(&EFFECTS));
    window.set_win_effect(index_of(&EFFECTS, look.effect));
    window.set_least_amount(Amount::MIN.level().into());
    window.set_most_amount(Amount::MAX.level().into());
    window.set_win_amount(look.amount.level().into());
    window.set_show_big_result(look.big_result);
    app.refresh();
    Ok((window, app))
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;
    use std::path::Path;

    use i_slint_core::accessibility::AccessibleStringProperty;
    use i_slint_core::item_tree::{ItemRc, ItemTreeVTable, ParentItemTraversalMode};
    use i_slint_core::items::{
        Clip, ComplexText, ImageItem, ItemVTable, Path as PathItem, SimpleText, TextInput,
    };
    use i_slint_core::window::WindowInner;
    use slint::Model;
    use slint::platform::{Key, WindowEvent};
    use tempfile::tempdir;
    use vtable::{HasStaticVTable, VRcMapped};

    use super::*;

    fn open() -> (AppWindow, Rc<App>) {
        open_file(None)
    }

    fn open_with(folder: &Path) -> (AppWindow, Rc<App>) {
        let (window, app) = open_file(Some(folder.into()));
        app.settle_file();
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

    /// Runs `changed` handlers.
    fn settle() {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    }

    fn win(app: &Rc<App>, after_win: AfterWin) {
        app.act(|wheel, now| {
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
        let size = item.geometry().size;
        let at = item.map_to_window(Default::default());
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

    /// Paths of the effect: not slices or the pointer.
    fn effect_paths(window: &AppWindow) -> Vec<(ItemRc, VRcMapped<ItemTreeVTable, PathItem>)> {
        let mut paths = all::<PathItem>(window);
        paths.retain(|(_, p)| ![200.0, 38.0].contains(&p.as_pin_ref().viewbox_width()));
        paths
    }

    /// Images of the effect: not the icons of the widgets.
    fn effect_images(window: &AppWindow) -> Vec<(ItemRc, VRcMapped<ItemTreeVTable, ImageItem>)> {
        let mut images = all::<ImageItem>(window);
        images.retain(|(item, _)| item.geometry().size.width > 100.0);
        images
    }

    #[test]
    fn effects_are_drawn_over_the_whole_wheel() {
        for (effect, layers) in [(1, 16), (2, 0), (3, 2)] {
            for preview in [false, true] {
                let (window, app) = open();
                window.invoke_win_look_changed(effect, 5, true);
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
                assert_eq!(images.len(), usize::from(effect == 2));
                for (item, image) in &images {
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
            window.invoke_win_look_changed(effect, 5, true);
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

    #[test]
    fn the_light_image_has_a_limit() {
        let mut wheel = SpinWheel::with_names(["a"]);
        wheel.set_win_look(WinLook {
            effect: WinEffect::Fireworks,
            ..WinLook::default()
        });
        let now = Duration::from_secs(1);
        let size = |width, height, scale| {
            light_image(&wheel, now, (width, height, height / 2.0), scale).size()
        };
        assert_eq!(size(600.0, 400.0, 1.0), slint::Image::default().size());
        assert!(wheel.preview_win(Duration::ZERO, 1));
        let size = |width, height, scale| {
            let size = light_image(&wheel, now, (width, height, height / 2.0), scale).size();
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
        for big in [true, false] {
            for (mode, buttons) in [
                (AfterWin::Ask, 1),
                (AfterWin::Keep, 0),
                (AfterWin::Remove, 0),
            ] {
                let (window, app) = open();
                window.invoke_win_look_changed(0, 1, big);
                let size = (window.get_wheel_width(), window.get_wheel_height());
                win(&app, mode);
                assert_eq!(window.get_big_result(), big);
                let name = app.wheel.borrow().winner().unwrap().name.clone();
                let all = labelled(&window, "Winner");
                assert_eq!(all.len(), 1, "{big} {mode:?}");
                assert!(all[0].0.ends_with(&format!(": {name}")));
                for text in ["Winner", "Preview:", "Click the wheel", "Spinning"] {
                    assert_eq!(count_text(&window, text), 0, "{text}");
                }
                for text in ["Keep", "Remove"] {
                    assert_eq!(count_text(&window, text), buttons, "{big} {text}");
                }
                assert_eq!((window.get_wheel_width(), window.get_wheel_height()), size);
                press(&window, Key::Escape);
                assert_eq!(labelled(&window, "Winner").len(), usize::from(!big));
            }
        }
        let (window, app) = open();
        window.invoke_preview();
        settle();
        assert_eq!(labelled(&window, "Preview: ").len(), 1);
        assert!(app.wheel.borrow().winner().is_none());
    }

    #[test]
    fn a_removed_winner_is_announced() {
        let (window, app) = open();
        window.invoke_win_look_changed(0, 1, false);
        win(&app, AfterWin::Remove);
        assert_eq!(labelled(&window, "Winner, about to be removed: ").len(), 1);
        remove_now(&app);
        assert_eq!(labelled(&window, "Winner, removed: ").len(), 1);
    }

    #[test]
    fn the_bar_fits_and_leaves_hub_and_pointer_free() {
        for (width, height) in [(680.0, 520.0), (960.0, 680.0), (1920.0, 1080.0)] {
            for name in ["x".to_owned(), "W".repeat(200), "Long words ".repeat(20)] {
                let (window, app) = open();
                window
                    .window()
                    .set_size(slint::LogicalSize::new(width, height));
                window.invoke_win_look_changed(0, 1, false);
                app.act(|wheel, _| {
                    for _ in SAMPLES {
                        wheel.remove_item(0);
                    }
                    wheel.add_item(&name).unwrap();
                });
                settle();
                win(&app, AfterWin::Ask);
                let area = Bounds {
                    left: 20.0,
                    right: 20.0 + window.get_wheel_width(),
                    top: 0.0,
                    bottom: height - 20.0,
                };
                let middle = window.get_wheel_y() + window.get_wheel_height() / 2.0;
                let disc = window.get_wheel_width().min(window.get_wheel_height()) - 48.0;
                let hub = middle + (disc * 0.18).max(56.0) / 2.0;
                let label = labelled(&window, "Winner").remove(0).1;
                let mut parts = vec![label];
                for item in visible_texts(&window) {
                    if ["Keep", "Remove"].contains(&text_of(&item).as_str()) {
                        parts.push(bounds(&item));
                    }
                }
                assert_eq!(parts.len(), 3);
                for part in parts {
                    assert!(part.top - 10.0 > hub, "{part:?} {hub}");
                    assert!(
                        part.bottom <= area.bottom && part.left >= area.left,
                        "{part:?}"
                    );
                    assert!(
                        part.right <= area.right && part.right > part.left,
                        "{part:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_big_result_with_a_long_name_fits() {
        for name in ["W".repeat(300), "Long words ".repeat(40)] {
            let (window, app) = open();
            let size = slint::LogicalSize::new(680.0, 520.0);
            window.window().set_size(size);
            app.act(|wheel, _| {
                for _ in SAMPLES {
                    wheel.remove_item(0);
                }
                wheel.add_item(&name).unwrap();
            });
            win(&app, AfterWin::Ask);
            // After the scale-in.
            std::thread::sleep(Duration::from_millis(350));
            app.refresh();
            settle();
            let texts = visible_texts(&window);
            let keep = texts.iter().find(|i| text_of(i) == "Keep").unwrap();
            let label = labelled(&window, "Winner").remove(0).1;
            let top = window.get_wheel_y();
            let bottom = top + window.get_wheel_height();
            assert!(
                label.top > top && label.bottom < bounds(keep).top,
                "{label:?}"
            );
            assert!(bounds(keep).bottom < bottom - 20.0, "{:?}", bounds(keep));
            // Centred with its buttons, not stretched over the whole area.
            assert!(label.bottom - label.top < 200.0, "{label:?}");
        }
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
    fn undo_and_redo_are_reachable_in_fullscreen() {
        let (window, app) = open();
        window.invoke_remove_item(0);
        press(&window, Key::F11);
        assert_eq!(count_text(&window, "Undo"), 1);
        assert_eq!(count_text(&window, "Redo"), 1);
        assert_eq!(count_text(&window, "Exit fullscreen"), 1);
        assert_eq!(count_text(&window, "restores Pizza"), 1);
        assert_eq!(app.wheel.borrow().items().len(), 7);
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
    fn keys_work_after_the_focused_row_is_replaced() {
        let (window, app) = open();
        win(&app, AfterWin::Remove);
        tab_to(&window, || window.get_focused_row() == 2);
        remove_now(&app);
        assert_space_spins(&window, &app);
    }

    #[test]
    fn keys_work_after_the_style_page_closes_by_itself() {
        // Swatches, two dialogs and "Use defaults".
        for target in 0..15 {
            let (window, app) = open();
            win(&app, AfterWin::Remove);
            let winner = app.wheel.borrow().winner_index().unwrap();
            let id = app.wheel.borrow().item_id(winner);
            app.style(id, Style::Color(PALETTE[0]));
            window.invoke_style_item(winner as i32);
            settle();
            tab_to(&window, || window.get_focused_swatch() == 0);
            for _ in 0..target {
                press(&window, Key::Tab);
            }
            assert!(window.get_style_focused(), "{target}");
            remove_now(&app);
            assert!(!window.get_styling());
            assert_space_spins(&window, &app);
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
        window.invoke_win_look_changed(3, 8, false);
        // The delay has not passed.
        app.close().unwrap();

        let (window, app) = open_with(dir.path());
        assert_eq!(item_names(&app).len(), 8);
        assert_eq!(item_names(&app)[7], "New");
        assert_eq!(window.get_after_win(), 1);
        assert_eq!((window.get_win_effect(), window.get_win_amount()), (3, 8.0));
        assert!(!window.get_show_big_result());
        assert_eq!(window.get_undo_name(), SAMPLES[0]);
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
            window.invoke_win_look_changed(1, i + 1, true);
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
        app.settle_file();
        assert!(window.get_notice().contains("wheel-damaged-1.json"));
        // Changes made before are not lost.
        wait_for_save(&app, || saved(dir.path()).is_some());
        assert_eq!(saved(dir.path()).unwrap(), app.wheel.borrow().to_json());
        // A second call changes nothing.
        app.settle_file();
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
    fn clicks_on_messages_and_the_bar_do_not_spin() {
        for message in [true, false] {
            let dir = tempdir().unwrap();
            if message {
                std::fs::write(dir.path().join("wheel.json"), "{").unwrap();
            }
            let (window, app) = open_with(dir.path());
            window
                .window()
                .set_size(slint::LogicalSize::new(960.0, 680.0));
            settle();
            let start = if message {
                "Your saved wheel"
            } else {
                window.invoke_win_look_changed(0, 1, false);
                win(&app, AfterWin::Ask);
                ""
            };
            let texts = visible_texts(&window);
            let over = |i: &&ItemRc| {
                let label = i.accessible_string_property(AccessibleStringProperty::Label);
                (message && text_of(i).starts_with(start))
                    || label.is_some_and(|l| l.starts_with("Winner"))
            };
            let at = bounds(texts.iter().find(over).unwrap());
            let (x, y) = (
                20.0 + window.get_wheel_width() / 2.0,
                (at.top + at.bottom) / 2.0,
            );
            // On the disc.
            let middle = window.get_wheel_y() + window.get_wheel_height() / 2.0;
            let radius = window.get_wheel_width().min(window.get_wheel_height()) / 2.0 - 24.0;
            let edge = if message {
                at.bottom - 2.0
            } else {
                at.top + 2.0
            };
            assert!((edge - middle).abs() < radius, "{at:?} {middle} {radius}");
            for y in [y, edge] {
                click(&window, x, y);
                assert_ne!(app.wheel.borrow().state(), SpinState::Spinning);
            }
            if message {
                window.invoke_close_message();
            } else {
                app.act(|wheel, _| wheel.keep_winner());
                assert_eq!(labelled(&window, "Winner").len(), 1);
                app.act(|wheel, _| wheel.add_item("x").unwrap());
            }
            settle();
            click(&window, x, edge);
            assert_eq!(app.wheel.borrow().state(), SpinState::Spinning);
        }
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
                assert!(matches!(app.close(), Err(SaveError::Appeared(_))));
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
