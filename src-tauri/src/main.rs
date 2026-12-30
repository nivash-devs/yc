// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Claude, ChatGPT and the like start it this way to use the browser
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == "--tools") {
        return entopia_lib::serve_tools(args.next());
    }
    entopia_lib::run()
}
