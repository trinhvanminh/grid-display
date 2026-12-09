// Release builds are a GUI app: do not open a console window on Windows.
// Debug builds keep the console so logs and panics stay visible.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = grid_display::platform::run() {
        eprintln!("Grid Display failed: {error:#}");
        std::process::exit(1);
    }
}
