// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(
    not(any(debug_assertions, feature = "diagnostics")),
    windows_subsystem = "windows"
)]

fn main() {
    vitality_keeper_lib::run()
}
