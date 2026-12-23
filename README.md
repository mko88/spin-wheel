# Spin Wheel

A small native Windows app that picks a random item by spinning a wheel.

## Requirements

Windows with a graphics driver that supports OpenGL 2.0 or newer. Without one
the app shows an error message and closes.

## Using it

- **Spin**: click the wheel or press Space. The slice at the pointer on the
  right wins. Its name pops up over the wheel.
- **Close the big result**: click it, click the wheel or press Esc. This also
  ends the effect. If you were asked to keep or remove the item, closing keeps
  it. You do not have to close it: Space spins again at once.
- **Settings**: opens the settings in place of the item list; **Items** goes
  back.
- **After a win** (in Settings): choose what happens to the winning item.
  - **Ask**: **Keep** and **Remove** appear with the winner. Spinning again
    without answering keeps the item.
  - **Keep item**: the item stays.
  - **Remove item**: the item is removed when the big result closes: when you
    close it, when you spin again, or by itself after 4 seconds. With **Big
    result** off it is removed after 1.5 seconds.
- **Effect** (in Settings): **Confetti**, **Fireworks**, **Light rays**,
  **Random** (one of the three each time) or **None**. **Amount** sets how
  much of it you see, from 1 to 10. Effects last 4 seconds.
- **Big result** (in Settings): turn the pop-up off to see the winner's name,
  with **Keep** and **Remove**, in a small bar over the bottom of the wheel.
- **Preview** (in Settings): plays the current effect and pop-up without
  spinning. The result does not change, and the pop-up closes by itself. An
  automatic removal waits until it has closed.
- **Undo**: brings back the last removed item, or cancels a removal that is
  about to happen. Colour and font come back too. The text next to the button
  names the item. Press it again for earlier removals.
- **Redo**: removes again what undo brought back. The text next to the button
  names the item. Removing or adding an item, or a reset, clears it. If the
  winner is about to be removed, it is removed at once.
- **Reset**: brings back all items removed after a win. Items removed with
  **×** stay removed, and added items stay.
- **Fullscreen**: shows only the wheel and the result, with **Undo** and
  **Redo** in the top left corner.
- **Add an item**: type a name in the box on the right, then press Enter or
  **Add**.
- **Remove an item**: press **×** next to it.
- **Style an item**: press **Style** next to it. Changes show on the wheel at
  once.
  - Pick one of the colours, or **More colours…** for any other.
  - **Font** opens the Windows font dialog. The font is used on the wheel, in
    the list and for the result. The size is always chosen for you. If a font
    is missing, the normal one is used.
  - **Use defaults** goes back to an automatic colour and the normal font.
  - Narrow and wide versions of a font, such as Arial Narrow, are shown at
    normal width.
- An item with an automatic colour may change colour when others change, so
  that touching slices differ. A colour you picked never changes; two of them
  may match side by side.
- When items come or go, the slices slide to their new places. You can spin
  without waiting for that.
- Items cannot be changed, styled, restored or reset while the wheel is spinning.
- Adding an item, or removing one with **×**, clears the shown result. If the
  winner is about to be removed, it is removed at once.
- Changing **After a win** also applies to the winner shown, unless you have
  already answered, closed the big result, undone, redone or reset.
- Names too long for a slice are shortened with "…". With very many items the
  wheel shows colours only; the winner's name still appears in the result.
- **Help → About** shows the version and the Slint licence notice.

| Key | Action |
|---|---|
| Space | Spin |
| Ctrl+Z | Undo the last removal (in the text box: undo typing) |
| Ctrl+Y, Ctrl+Shift+Z | Redo (in the text box: redo typing) |
| F11 | Enter or leave fullscreen |
| Esc | Close the big result and effect; otherwise leave fullscreen |

## What is saved

Changes are saved by themselves within two seconds, and when the app closes:

- the items with their order, colours and fonts
- **After a win**, **Effect**, **Amount** and **Big result**
- removed items, so **Undo** and **Reset** still work the next time

Not saved: what **Redo** would remove, the shown result and the position of the
wheel. Closing the app while an item is about to be removed removes it. Closing
it with an open question keeps the item, and closing it during a spin changes
nothing.

The file is `%APPDATA%\spin-wheel\wheel.json`. To start over with the sample
items, close the app and delete the file. A list that you empty yourself stays
empty.

- If the file is damaged, the app keeps it as `wheel-damaged-1.json` (or the
  next free number) in the same folder and tells you. It uses the parts that it
  can read, or else the sample items.
- If another program holds the file so that it cannot be opened, the app leaves
  it as it is, starts with the sample items and does not save. Close the other
  program, then start the app again.
- A file from a newer version of the app is left as it is. The app then starts
  with the sample items and does not save.
- If saving fails, a message over the wheel says so. The next change, or closing
  the app, tries again.
- If no file was found at the start, for example because a network folder was
  offline, and there is one by the first save, the app keeps it, tells you and
  stops saving. Start the app again to use it.
- If the app runs twice, the copy that saves last wins.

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

## Licence

Slint is used under the Slint Royalty-free Desktop, Mobile, and Web
Applications License 2.0; the About dialog shows the Slint attribution.

The confetti is based on
[canvas-confetti](https://github.com/catdad/canvas-confetti) (ISC License) and
the fireworks on [fireworks-js](https://github.com/crashmax-dev/fireworks-js)
(MIT License). Their notices are in `LICENSES/` and in the app under **Help →
About → Licences**.
