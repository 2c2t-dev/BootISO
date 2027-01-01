#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Copy of the application started with administrator rights, only to write one key.
    #[cfg(windows)]
    if let Some(pipe) = std::env::args().skip_while(|a| a != "--writer").nth(1) {
        std::process::exit(bootiso_lib::elevate::writer(&pipe));
    }
    bootiso_lib::run()
}
