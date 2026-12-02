//! The Plinth executable. All of the app lives in the `plinth_lib` crate (`src/lib.rs`).

// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Starts Plinth; everything happens in [`plinth_lib::run`].
fn main() {
    plinth_lib::run()
}
