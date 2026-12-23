# Spin Wheel

A small native Windows app that picks a random item by spinning a wheel.

## Requirements

Windows with a graphics driver that supports OpenGL 2.0 or newer. Without one
the app shows an error message and closes.

## Using it

- **Spin**: click the wheel or press Space. The slice at the pointer on the
  right wins, and its name is shown under the wheel.
- **Add an item**: type a name in the box on the right, then press Enter or
  **Add**.
- **Remove an item**: press **×** next to it.
- An item may change colour after a removal so that touching slices differ.
- Items cannot be changed while the wheel is spinning.
- Names too long for a slice are shortened with "…". With very many items the
  wheel shows colours only; the winner's name still appears under it.
- **Help → About** shows the version and the Slint licence notice.

The app starts with sample items. Changes are not saved when it closes.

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
