//! `savebridge-gui`: the app without a console window, for double-clicking.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    std::process::exit(savebridge_app::gui_main());
}
