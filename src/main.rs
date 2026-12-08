fn main() {
    if let Err(error) = grid_display::platform::run() {
        eprintln!("Grid Display failed: {error:#}");
        std::process::exit(1);
    }
}
