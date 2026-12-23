/// Shows a fatal window error to the user.
pub fn report(error: &slint::PlatformError) {
    show(&format!(
        "Spin Wheel could not open its window.\n\n\
         It needs a graphics driver with OpenGL 2.0 or newer.\n\n\
         Details: {error}"
    ));
}

#[cfg(windows)]
pub fn show(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{PCWSTR, w};

    let text: Vec<u16> = message
        .replace('\0', " ")
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            w!("Spin Wheel"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
pub fn show(message: &str) {
    eprintln!("{message}");
}
