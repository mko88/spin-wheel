//! Native Windows dialogs. Each runs on its own thread, owned by the app
//! window, so that the window keeps drawing. `done` runs on the event loop,
//! with `None` when cancelled.

#[cfg(windows)]
pub use native::{choose_color, choose_font};

#[cfg(not(windows))]
pub fn choose_color<T>(
    _: T,
    _: spin_wheel_core::Color,
    done: impl FnOnce(Option<spin_wheel_core::Color>),
) {
    done(None);
}

#[cfg(not(windows))]
pub fn choose_font<T>(
    _: T,
    _: spin_wheel_core::Font,
    done: impl FnOnce(Option<spin_wheel_core::Font>),
) {
    done(None);
}

#[cfg(windows)]
mod native {
    use std::ffi::c_void;
    use std::sync::Mutex;

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use spin_wheel_core::{Color, Font};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, WPARAM};
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STYLE_NORMAL, DWriteCreateFactory, IDWriteFactory,
    };
    use windows::Win32::Graphics::Gdi::{DEFAULT_CHARSET, LOGFONTW};
    use windows::Win32::UI::Controls::Dialogs::{
        CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CF_ENABLEHOOK, CF_FORCEFONTEXIST,
        CF_INITTOLOGFONTSTRUCT, CF_NOSCRIPTSEL, CF_NOVERTFONTS, CF_SCALABLEONLY, CF_SCREENFONTS,
        CHOOSECOLORW, CHOOSEFONTW, ChooseColorW, ChooseFontW,
    };
    use windows::Win32::UI::Controls::{cmb3, stc3};
    use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    use windows::Win32::UI::WindowsAndMessaging::{GetDlgItem, SW_HIDE, ShowWindow, WM_INITDIALOG};

    /// "Custom colours" of the colour dialog, kept while the app runs.
    static CUSTOM_COLORS: Mutex<[COLORREF; 16]> = Mutex::new([COLORREF(0xffffff); 16]);

    pub fn choose_color(
        window: &slint::Window,
        initial: Color,
        done: impl FnOnce(Option<Color>) + Send + 'static,
    ) {
        run(window, done, move |owner| pick_color(owner, initial));
    }

    pub fn choose_font(
        window: &slint::Window,
        initial: Font,
        done: impl FnOnce(Option<Font>) + Send + 'static,
    ) {
        run(window, done, move |owner| pick_font(owner, &initial));
    }

    fn run<T: Send + 'static>(
        window: &slint::Window,
        done: impl FnOnce(Option<T>) + Send + 'static,
        pick: impl FnOnce(HWND) -> Option<T> + Send + 'static,
    ) {
        let handle = window.window_handle();
        let owner = match handle.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        std::thread::spawn(move || {
            let picked = pick(HWND(owner as *mut c_void));
            // Fails only when the app is closing.
            let _ = slint::invoke_from_event_loop(move || done(picked));
        });
    }

    fn pick_color(owner: HWND, initial: Color) -> Option<Color> {
        let mut custom = CUSTOM_COLORS.lock().unwrap_or_else(|e| e.into_inner());
        let mut dialog = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: owner,
            rgbResult: COLORREF(u32::from_le_bytes([initial.r, initial.g, initial.b, 0])),
            lpCustColors: custom.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR,
            ..Default::default()
        };
        // SAFETY: the struct and the 16 custom colours outlive the call.
        if !unsafe { ChooseColorW(&mut dialog) }.as_bool() {
            return None;
        }
        let [r, g, b, _] = dialog.rgbResult.0.to_le_bytes();
        Some(Color { r, g, b })
    }

    fn pick_font(owner: HWND, initial: &Font) -> Option<Font> {
        let mut log_font = LOGFONTW {
            // The hidden size box needs a valid size.
            lfHeight: -16,
            lfWeight: initial.weight.into(),
            lfItalic: initial.italic.into(),
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        let room = log_font.lfFaceName.len() - 1;
        for (to, from) in log_font.lfFaceName[..room]
            .iter_mut()
            .zip(initial.family.encode_utf16())
        {
            *to = from;
        }
        let mut dialog = CHOOSEFONTW {
            lStructSize: size_of::<CHOOSEFONTW>() as u32,
            hwndOwner: owner,
            lpLogFont: &mut log_font,
            Flags: CF_SCREENFONTS
                | CF_INITTOLOGFONTSTRUCT
                | CF_FORCEFONTEXIST
                | CF_SCALABLEONLY
                | CF_NOVERTFONTS
                | CF_NOSCRIPTSEL
                | CF_ENABLEHOOK,
            lpfnHook: Some(hide_size),
            ..Default::default()
        };
        // SAFETY: both structs outlive the call; the hook matches its signature.
        if !unsafe { ChooseFontW(&mut dialog) }.as_bool() {
            return None;
        }
        Some(typographic_font(&log_font).unwrap_or_else(|| {
            let name = &log_font.lfFaceName;
            let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            Font {
                family: String::from_utf16_lossy(&name[..end]),
                weight: weight(log_font.lfWeight),
                italic: log_font.lfItalic != 0,
            }
        }))
    }

    /// Hides the size list and its label.
    unsafe extern "system" fn hide_size(dialog: HWND, message: u32, _: WPARAM, _: LPARAM) -> usize {
        if message == WM_INITDIALOG {
            for id in [cmb3, stc3] {
                // SAFETY: `dialog` is the live dialog that called the hook.
                unsafe {
                    if let Ok(control) = GetDlgItem(Some(dialog), id as i32) {
                        let _ = EnableWindow(control, false);
                        let _ = ShowWindow(control, SW_HIDE);
                    }
                }
            }
        }
        0
    }

    /// The DirectWrite family Slint looks fonts up by. GDI names such as
    /// "Arial Black" are a family and a weight there.
    fn typographic_font(log_font: &LOGFONTW) -> Option<Font> {
        // SAFETY: plain COM calls; `log_font` and the buffer outlive them.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let font = factory
                .GetGdiInterop()
                .ok()?
                .CreateFontFromLOGFONT(log_font)
                .ok()?;
            let names = font.GetFontFamily().ok()?.GetFamilyNames().ok()?;
            let mut name = vec![0; names.GetStringLength(0).ok()? as usize + 1];
            names.GetString(0, &mut name).ok()?;
            name.pop();
            Some(Font {
                family: String::from_utf16_lossy(&name),
                weight: weight(font.GetWeight().0),
                italic: log_font.lfItalic != 0 || font.GetStyle() != DWRITE_FONT_STYLE_NORMAL,
            })
        }
    }

    fn weight(value: i32) -> u16 {
        match value {
            1..=1000 => value as u16,
            _ => Font::REGULAR,
        }
    }
}
