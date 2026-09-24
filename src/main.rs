#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![deny(warnings)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(all(windows, target_arch = "x86_64", target_env = "msvc")))]
compile_error!("autoclicker supports x86_64-pc-windows-msvc only");

mod bind;
mod engine;
mod hook;
mod injector;
mod settings;
mod shared;
mod timing;
mod ui;

use std::sync::Arc;

use crate::shared::Shared;

fn main() {
    if let Err(message) = run() {
        ui::fatal_message(&message);
    }
}

fn run() -> Result<(), String> {
    let shared = Arc::new(
        Shared::new(settings::load_bind())
            .map_err(|error| format!("Failed to create synchronization events. Win32 {error}"))?,
    );

    let hook_thread = hook::spawn(Arc::clone(&shared))?;
    let engine_thread = match engine::spawn(Arc::clone(&shared)) {
        Ok(handle) => handle,
        Err(error) => {
            let _ = hook::request_quit(&shared);
            let _ = hook_thread.join();
            return Err(error);
        }
    };

    let ui_result = ui::run(Arc::clone(&shared));

    shared.set_enabled_requested(false);
    shared.signal_shutdown();
    let _ = hook::request_quit(&shared);

    let engine_result = engine_thread.join();
    let hook_result = hook_thread.join();

    if let Err(error) = ui_result {
        return Err(format!("Failed to run the window. Win32 {error}"));
    }
    if engine_result.is_err() {
        return Err("Engine thread terminated unexpectedly".to_owned());
    }
    if hook_result.is_err() {
        return Err("Hook thread terminated unexpectedly".to_owned());
    }

    Ok(())
}
