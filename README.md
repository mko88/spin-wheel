# Spin Wheel

A small native Windows app that picks a random item by spinning a wheel.

## Requirements

Windows with a graphics driver that supports OpenGL 2.0 or newer. Without one
the app shows an error message and closes.

## Using it

- **Spin**: click the wheel or press Space. The slice at the pointer on the
  right wins, and its name is shown under the wheel.
- **After a win**: choose what happens to the winning item.
  - **Ask**: **Keep** and **Remove** appear next to the winner. Spinning again
    without answering keeps the item.
  - **Keep item**: the item stays.
  - **Remove item**: the item is removed after 1.5 seconds, or as soon as you
    spin again.
- **Undo**: brings back the last removed item, or cancels a removal that is
  about to happen. The text next to the button names the item. Press it again
  for earlier removals.
- **Reset**: brings back all items removed after a win. Items removed with
  **×** stay removed, and added items stay.
- **Fullscreen**: shows only the wheel and the result.
- **Add an item**: type a name in the box on the right, then press Enter or
  **Add**.
- **Remove an item**: press **×** next to it.
- An item may change colour after another is removed or restored, so
  that touching slices differ.
- Items cannot be changed, restored or reset while the wheel is spinning.
- Adding an item, or removing one with **×**, clears the shown result. If the
  winner is about to be removed, it is removed at once.
- Changing **After a win** also applies to the winner shown, unless you have
  already answered, undone or reset.
- Names too long for a slice are shortened with "…". With very many items the
  wheel shows colours only; the winner's name still appears under it.
- **Help → About** shows the version and the Slint licence notice.

| Key | Action |
|---|---|
| Space | Spin |
| Ctrl+Z | Undo the last removal (in the text box: undo typing) |
| F11 | Enter or leave fullscreen |
| Esc | Leave fullscreen |

The app starts with sample items. Items, removals and settings are not saved
when it closes.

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
