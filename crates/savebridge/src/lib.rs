//! SaveBridge app: the command line and the local desktop UI over the engine
//! in `savebridge-core`.

pub mod cli;
pub mod launch;
pub mod server;
pub mod settings;
pub mod ui;
#[cfg(windows)]
pub mod win;

/// Entry of the windowless `savebridge-gui` program: open the window, quit
/// when it has been closed.
pub fn gui_main() -> i32 {
    std::env::set_var("SAVEBRIDGE_QUIET", "1");
    match server::run_gui(server::GuiOptions { port: 0, open: true, exit_when_closed: true }) {
        Ok(c) => c,
        Err(e) => {
            server::log(&format!("could not start: {e}"));
            1
        }
    }
}
