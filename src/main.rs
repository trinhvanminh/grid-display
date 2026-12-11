// Release builds are a GUI app: do not open a console window on Windows.
// Debug builds keep the console so logs and panics stay visible.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(all(target_os = "windows", not(debug_assertions)))]
    install_panic_dialog();

    if let Err(error) = grid_display::platform::run() {
        report_fatal(&format!("{error:#}"));
        std::process::exit(1);
    }
}

/// Report a fatal startup error. Windows release builds have no console, so
/// they show a native message box; every other build prints to stderr.
fn report_fatal(message: &str) {
    #[cfg(all(target_os = "windows", not(debug_assertions)))]
    {
        show_windows_message_box("Grid Display", message);
    }
    #[cfg(not(all(target_os = "windows", not(debug_assertions))))]
    {
        eprintln!("Grid Display failed: {message}");
    }
}

/// Show a native message box. Used when a release build has no console.
#[cfg(all(target_os = "windows", not(debug_assertions)))]
fn show_windows_message_box(title: &str, message: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let title = HSTRING::from(title);
    let message = HSTRING::from(message);
    // SAFETY: both strings outlive the call and a null owner window is valid.
    let _ = unsafe { MessageBoxW(None, &message, &title, MB_OK | MB_ICONERROR) };
}

/// Without a console, a panic in a release build would otherwise be invisible.
#[cfg(all(target_os = "windows", not(debug_assertions)))]
fn install_panic_dialog() {
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|location| format!("\n\nat {}:{}", location.file(), location.line()))
            .unwrap_or_default();
        show_windows_message_box("Grid Display crashed", &format!("{info}{location}"));
    }));
}
