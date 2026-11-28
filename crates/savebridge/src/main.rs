//! `savebridge`: the command line (and, with no arguments, the app).

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(savebridge_app::cli::main(args));
}
