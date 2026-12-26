# Spin Wheel

A small native Windows app that picks a random item by spinning a wheel. Add your
own items, give them colours and fonts, and choose the effect for the winner.

## Download

Get the zip from
[Releases](https://github.com/mko88/spin-wheel/releases/latest), unpack it and
start `spin-wheel.exe`. There is nothing to install.

The exe is not signed, so Windows may warn about an unknown publisher. To start
it anyway, choose **More info**, then **Run anyway**.

## Requirements

Windows with a graphics driver that supports OpenGL 2.0 or newer. Without one
the app shows an error message and closes.

## Using it

- **Spin**: press the button with the arrows, click anywhere on the wheel or
  press Space. The slice at the pointer on the right wins. Its name pops up over
  the wheel. If you press the button and change your mind, let go outside the
  wheel.
- **At rest** the pointer is always on the middle of an item. When that item is
  removed, the wheel turns gently to the one beside it. That is not a win.
- **Close the winner**: click it, click the wheel or press Esc. This also
  ends the effect. If you were asked to keep or remove the item, closing keeps
  it. You do not have to close it: Space spins again at once.
- **The panel on the right** shows the name of the wheel you have now, whether it
  is saved, and three pages: **Items**, **Wheels** and **Settings**.
- **The menu** at the top has the most used actions as well, with their keys.
- **After a win** (in Settings): choose what happens to the winning item.
  - **Ask**: **Keep** and **Remove** appear with the winner. Spinning again
    without answering keeps the item.
  - **Keep item**: the item stays.
  - **Remove item**: the item is removed when the winner closes: when you
    close it, when you spin again, or by itself after 4 seconds.
- **Winner stays** (in Settings): **Until dismissed**, or **For a set time**
  of 1 to 10 **Seconds**, after which it closes by itself. That time also
  replaces the 4 seconds before an automatic removal. A change also applies to
  the winner on screen, for the full time. A **Keep** or **Remove**
  question always waits for your answer.
- **Effect** (in Settings): **Confetti**, **Fireworks**, **Light rays**,
  **Lightning** (bolts strike the winner at the pointer, in front of its name),
  **Random** (one of the four each time) or **None**. **Amount** sets how much of
  it you see, from 1 to 10. Fireworks last 6 seconds, the others 4. Lightning
  ends early if the item is removed before that.
- **Spin** (in Settings): how the wheel turns, from the next spin on.
  - **Duration**: the whole spin, 2 to 20 seconds. Each spin is up to a second
    longer or shorter. With more than 11 items, a spin of 2 seconds is shortened
    by less, or it could not reach every item.
  - **Speed**: the top speed. It is lower with more items, because on a screen
    with 60 frames per second a fast wheel seems to turn backwards. With more
    than 24 items that can still happen at high speeds.
  - **Slowdown**: how much of the time is spent slowing down. A low value stops
    the wheel abruptly. In short or slow spins it has less effect, because the
    wheel has to reach the winner in time.
- **Preview** (in Settings): plays the current effect and pop-up without
  spinning. The result does not change, and the pop-up closes by itself. An
  automatic removal waits until it has closed.
- **Undo**, **Redo** and **Bring back won** are below the list of items and in the
  **Edit** menu.
- **Undo**: takes back the last removal, changed text or move, or cancels a
  removal that is about to happen. A removed item comes back with its colour,
  font and text size, at its old place in the list, even when others have moved.
  Moving the same item several times in a row counts as one step.
  Point at the button to see what it will do. Press it again for earlier steps.
- **Redo**: does again what undo took back. Point at the button to see what it
  will do. Removing, adding, changing, moving or bringing back an item
  clears it.
  If the winner is about to be removed, redoing a removal removes it at once.
- **Bring back won**: brings back all items removed after a win; the button shows
  how many. Items removed with **×** stay removed, and added items stay.
- **Wheels**: keep wheels under a name and use them again.
  - **Save** next to the name saves the changes to the wheel you have now. It
    only shows when there is something to save, and asks for a name the first
    time. The items and all **Settings** are saved. Items removed after a win are
    saved too, items removed with **×** are not.
  - **Save this wheel as…** saves it under another name and goes on with that
    one. A saved wheel that has the name already is replaced. Upper and lower
    case make no difference.
  - **Load** puts a saved wheel in place of the one you have now, with all its
    items. Spinning and changing it leaves the saved one as it is until you save.
    **File → Open saved wheel** does the same.
  - **On the wheel** marks the saved wheel that you have now. Items removed after
    a win do not count as a change.
  - **Reset**, in place of **Load** on that wheel, puts it back exactly as it was
    saved: with all its items and settings. The app asks first if changes would
    be lost. **File → Reset to saved wheel** does the same.
  - **×** deletes a saved wheel, after asking.
  - **File → New wheel** starts an empty wheel with the same **Settings**.
  - Before another wheel takes the place of one that is not saved, the app asks.
    Undo does not bring that one back.
  - Wheels cannot be loaded while the wheel is spinning.
- **Fullscreen** (the button in the corner of the wheel): shows only the wheel
  and the winner, without buttons. Press Z to undo, Y to redo, and Esc or F11 to
  leave.
- **Add an item**: type a name in the box above the list, then press Enter or
  **Add**.
- **Remove an item**: press **×** next to it.
- **Change the order**: click an item to open its row and press the arrow up or
  down next to **Place**, or press Alt+Up or Alt+Down. The wheel follows the
  list. Not while it spins.
- **Change an item**: click its row. It opens and shows everything about the
  item; one row is open at a time. Changes show on the wheel at once.
  - **Text**: Enter saves, Esc cancels, and leaving the box saves too, but
    switching to another window does not. An empty text is not accepted.
  - Pick one of the colours, or **More colours…** for any other.
  - **Font** opens the Windows font dialog. The font is used on the wheel, in
    the list and for the winner. If a font is missing, the normal one is used.
  - **Text size** makes the text on the wheel and of the winner smaller or
    larger than the automatic size, from 50% to 200%. A text that has no more
    room stays as large as fits, so in a thin slice a larger value may change
    nothing. The list keeps one size.
  - **Use defaults** shows when the colour, font or size is changed. It goes
    back to an automatic colour, the normal font and 100% text size.
  - Narrow and wide versions of a font, such as Arial Narrow, are shown at
    normal width.
  - During a spin the row stays open, but nothing in it can be changed.
- An item with an automatic colour may change colour when others change, so
  that touching slices differ. A colour you picked never changes; two of them
  may match side by side.
- When items come or go, the slices slide to their new places. You can spin
  without waiting for that.
- Items cannot be changed, restored or brought back while the wheel is spinning.
- Adding an item, or removing one with **×**, clears the shown result. If the
  winner is about to be removed, it is removed at once.
- Changing **After a win** also applies to the winner shown, unless you have
  already answered, closed the winner, undone, redone or brought items back.
- Texts are always shown in full, whatever the font. Long ones continue on more
  lines and get smaller only when they still do not fit, so a very long text in
  a thin slice can be tiny. A text that would be smaller than one pixel is left
  out of its slice; the list and the winner still show it.
- **Help → Keyboard shortcuts** lists the keys below.
- **Help → About** shows the version and the Slint licence notice.

| Key | Action |
|---|---|
| Space | Spin |
| Ctrl+Z | Undo (in a text box: undo typing) |
| Ctrl+Y, Ctrl+Shift+Z | Redo (in a text box: redo typing) |
| Z, Y | Undo, redo in fullscreen |
| K, R | Keep or remove the winner, when asked |
| F2 | Change the text of the item whose row has the focus |
| Alt+Up, Alt+Down | Move the item whose row is open |
| F11 | Enter or leave fullscreen |
| Ctrl+N | Start a new wheel |
| Ctrl+S | Save the wheel; when asked about unsaved changes, save and go on |
| Ctrl+Shift+S | Save the wheel under another name |
| Ctrl+1, Ctrl+2, Ctrl+3 | Show the items, wheels or settings |
| Esc | Cancel a text change or a question; close the winner and effect; otherwise leave fullscreen |

## What is saved

Changes are saved by themselves within two seconds, and when the app closes:

- the items with their order, colours, fonts and text sizes
- **After a win**, **Winner stays**, **Seconds**, **Effect**,
  **Amount** and the **Spin** settings
- removed items, so **Undo** and **Bring back won** still work the
  next time
- which saved wheel you have now

Saved wheels are written at once when you save, replace or delete one.

Not saved: what **Redo** would do, undoing a changed text or a move (the new
text and order are saved), the shown result and the position of the
wheel. Closing the app while an item is about to be removed removes it. Closing
it with an open question keeps the item, and closing it during a spin changes
nothing.

The file is `%APPDATA%\spin-wheel\wheel.json`. To start over with the sample
items, close the app and delete the file. A list that you empty yourself stays
empty. The saved wheels are in `saved-wheels.json` in the same folder. Copy that
file to use them on another computer. If the copied list has a different wheel
with the name of the one you have now, **Save** replaces it: use **Save this wheel
as…** with another name first.

The following goes for both files. Without a usable `saved-wheels.json` the list
of saved wheels is empty instead of showing sample items.

- If the file is damaged, the app keeps it as `wheel-damaged-1.json` (or the
  next free number) in the same folder and tells you. It uses the parts that it
  can read, or else the sample items.
- If another program holds the file so that it cannot be opened, the app leaves
  it as it is, starts with the sample items and does not save. Close the other
  program, then start the app again.
- A file from a newer version of the app is left as it is. The app then starts
  with the sample items and does not save.
- If saving fails, a message over the wheel says so. The next change, or closing
  the app, tries again. A wheel that could not be put in the list of saved wheels
  stays **Not saved**, and the app asks before another one takes its place.
- If no file was found at the start, for example because a network folder was
  offline, and there is one by the first save, the app keeps it, tells you and
  stops saving. Start the app again to use it.
- If the app runs twice, the copy that saves last wins. This also goes for the
  whole list of saved wheels.

## Building

Needs Docker and PowerShell 7. Open the folder in VS Code and "Reopen in
Container" once, then from the repo root on the host:

```powershell
.\build-container.ps1            # bin\spin-wheel.exe
.\build-container.ps1 -Test      # also run the tests
.\build-container.ps1 -Clippy    # also lint (Linux and Windows targets)
.\build-container.ps1 -Wasm      # also check that the core compiles for WebAssembly
.\build-container.ps1 -Full      # format check, lint, wasm check, tests and the exe
.\build-container.ps1 -Linux     # Linux binary into bin/ instead
```

Close the app before building. The exe needs no installer.

The icon is drawn from `large.svg` and `small.svg` (up to 40 pixels) in
`crates/gui/icon/`. After changing them, run `bash crates/gui/icon/build.sh` in
the dev container and commit the new `spin-wheel.ico` and `spin-wheel.png`.

## Licence

Spin Wheel is under the [MIT License](LICENSE). The licences of everything else
in the exe are in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

Slint is used under the Slint Royalty-free Desktop, Mobile, and Web
Applications License 2.0; the About dialog shows the Slint attribution.

The confetti is based on
[canvas-confetti](https://github.com/catdad/canvas-confetti) (ISC License) and
the fireworks on [fireworks-js](https://github.com/crashmax-dev/fireworks-js)
(MIT License). Their notices are in `LICENSES/` and in the app under **Help →
About → Licences**.
