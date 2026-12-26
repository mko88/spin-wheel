# Claude Notes — spin-wheel

A small native Windows "spin the wheel" app in Rust + Slint.

## Project structure

```
crates/core/   ← `spin-wheel-core`: all behaviour and state. Unit-tested.
crates/gui/    ← binary `spin-wheel`: thin Slint adapter (ui/app.slint)
crates/gui/icon/ ← app icon; build.sh there regenerates the .ico and .png
build.sh               ← build/test/lint inside the dev container
build-container.ps1    ← host wrapper: finds the dev container, runs build.sh
.devcontainer/         ← toolchain image (Rust, mingw-w64 for windows-gnu)
```

Angles are degrees, clockwise, from the pointer at 3 o'clock. The winner is
picked first; the final angle puts the pointer on the centre of its slice, and
the length varies by up to a second whoever wins. At rest the pointer is on the
centre of a slice after every change too (`SpinWheel::settle`). A spin speeds up, holds and
slows down. The top speed is exactly as chosen; the slowdown takes up the part
turn, by its shape first and then by its length. The speed is limited so that
less than half a slice passes per frame at 60 Hz (not above 24 items).

## Core/UI boundary

The UI must be replaceable without rewriting logic.

- Core owns items and validation, add/remove, whether a spin or edit is
  allowed, winner selection, spin plan, angle at a given time, spin state,
  result, what happens after a win, undo, redo and reset, item styles, win
  look, big result and effect particles. `SpinWheel` is its entry point.
- Core has no Slint, windowing, Windows-only or filesystem dependency, and its
  API uses plain Rust types only.
- The caller passes in time (`now`) and randomness (`seed`). Core never reads
  a clock, sleeps, spawns threads or uses OS randomness.
- Timed steps (end of a spin, closing winner, automatic removal) happen in `update(now)`; the
  UI calls it when `next_update(now)` has passed.
- Celebration timing is separate: `next_celebration_change(now)` says when the UI
  must redraw, `is_animating(now)` whether it needs continuous frames. Nothing
  redraws when idle.
- `WheelView` gives the slices and angle to draw while slices move to new places.
  The UI calls `sync` after every change. `SpinWheel` itself changes at once.
- Effects have hard caps (`MAX_PARTICLES`, `MAX_LAYERS`). The UI draws confetti
  and rays as one path per layer. Fireworks and lightning are light: core fills
  a premultiplied RGBA image (`draw_light`) whose colours add to what is behind.
  Lightning goes above the winner box (`is_in_front`). Its image has no
  dimming: a still image (`draw_shade`) with a changing opacity (`shade`) dims
  behind the box.
- At most three bright flashes (large bursts, bolts) start in any second. Each
  stays local and fades out without flickering.
- Effect motion is a closed-form function of seed and elapsed time.
- `SavedWheels` is the list of named wheels for reuse. An entry has the items and
  settings as before the first win, no history. `SpinWheel::load` gives its items
  new ids. The list has its own file, saved at once, not by the timers. A wheel
  only counts as saved when its change is on disk (`mark_stored`); loading or
  starting another one waits for the outcome of a save that is under way.
- `SpinWheel::saved_as` is the name of the saved wheel it is a copy of. It is in
  the wheel's own file, not in the list.
- `to_json` and `from_json` turn the saved state into text and back; the text has
  a format version. Core never touches files. `crates/gui/src/store.rs` owns the
  files, writes each on its own thread and never overwrites one it could not read, or
  one that appeared after none was found.
  Tests pass in a temp folder.
- Core must compile for `wasm32-unknown-unknown`; `-Full` checks it.
- The list model is changed row by row (`show_rows`), never replaced: the open
  row keeps its focus, cursor and slider drag. The open row follows the item id.
- Undo and redo share one history of removals, changed names and moves (`Step`,
  `Undone`). Only removals are saved.
- Ids say nothing about places. `SpinWheel::order` has the ids of all items in
  list order, removed ones included. A move exchanges two items on the wheel in
  it; all others keep their places, so a removed item returns to its old one.
- `crates/gui/src/text.rs` fits texts into boxes and slices with widths measured
  by a hidden Slint text. Measure only from `refresh`, never in a binding: it
  sets properties. Labels are fitted for the slice at rest and only scaled while
  slices move. No text is elided.
- `crates/gui` maps input to core calls and core state to drawing. Path
  building and fonts live there; slice angles come from core.
- The menu takes its shortcuts before any widget. Keys that mean something in a
  text box (Ctrl+Z, Ctrl+Y, Space) stay in the window's `FocusScope`; the menu
  only names them after a tab. While a dialog is open, all entries are disabled
  but Quit, and Save in the question about unsaved changes.
- Choosing a checked menu entry unchecks it before its handler runs. The check is
  set again after `MENU_DELAY`, when the native menu has seen the change.
- In a `PopupWindow`, no button that calls `close` may be in an `if` or `for`:
  what follows `close` would not run.
- `ui/spin-button.slint` draws the button in the middle. Its press is UI only and
  never delays the spin. Only the arrows turn; light and shadow stay.
- Native dialogs live in `crates/gui/src/dialogs.rs`, on their own thread with
  the app window as owner; on the UI thread winit would hold back redraws. The
  result goes to the item by id, which may be gone by then.
- No trait/plugin layer, FFI or wasm bindings for hypothetical UIs.

## Renderer

FemtoVG (OpenGL) only. Do not enable `renderer-software`: it does not implement
rotation, so the wheel would stand still and show the wrong winner.

Fireworks and lightning rely on femtovg adding premultiplied colour with low
alpha. After an upgrade of Slint or femtovg, recheck the blending and have the
user look at them.

`i-slint-core` is pinned to the exact version of `slint` in
`crates/gui/Cargo.toml`. Update both together.

## Dev container only

The Windows host has no Rust toolchain and must not get one. Every cargo,
clippy, rustfmt and test command runs in the dev container (labelled
`devcontainer.local_folder=C:\Git\rust\spin-wheel`, workspace at
`/workspaces/spin-wheel`). From Git Bash prefix `docker exec` with
`MSYS_NO_PATHCONV=1`. Find the container by its label, not by name.

Interim checks: `docker exec <container> bash -c 'cd /workspaces/spin-wheel && cargo …'`.
The real build always goes through the wrapper:

```
.\build-container.ps1            # Windows exe → bin\spin-wheel.exe
.\build-container.ps1 -Test      # + cargo test
.\build-container.ps1 -Clippy    # + clippy (Linux and Windows targets)
.\build-container.ps1 -Wasm      # + cargo check of core for wasm32
.\build-container.ps1 -Full      # fmt check + clippy + wasm check + test + Windows exe
```

## Never run the app

Never launch the GUI — no `.exe` run, no `cargo run`, no Xvfb, no
screenshots. Build and hand over; the user runs it and verifies. Static
checks (fmt, clippy, tests) are fine and should scale to what the diff
touched. Never loosen a failing check to make it pass.

## Git

- Work directly on `main`. Use a separate branch only when the user asks for one.
- Push only after the user has tested the version and confirmed. No tags without
  their OK.
- `git diff --stat` before each commit.

## Versions

The version is only ever `git describe --tags --always --dirty`, stamped at
build time (`build.sh` exports `SPIN_WHEEL_VERSION`; `crates/gui/build.rs`
falls back to running git itself). Never hand-write a version string.

## Code style

- Minimal, terse technical comments. No change-history or reasoning comments.
- LF line endings everywhere (`.gitattributes`).
- File writes the app performs are atomic: temp file in the same directory,
  then rename.
- Standard Slint widgets for everything except the wheel with its button, big
  result, effects, and the borderless controls in the lists (`FlatArea`).
- Latest stable Rust, crates and base images — check crates.io / Docker Hub,
  not memory.

## README

The README is a user guide: what the app does and how to use it. No
implementation rationale, no change history.
