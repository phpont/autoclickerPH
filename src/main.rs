#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![deny(warnings)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(all(windows, target_arch = "x86_64", target_env = "msvc")))]
compile_error!("autoclicker supports x86_64-pc-windows-msvc only");

mod config;
mod engine;
mod hook;
mod injector;
mod input;
mod instance;
mod queue;
mod runtime;
mod settings;
mod shared;
mod timing;
mod ui;

use std::sync::Arc;

use windows_sys::Win32::System::Threading::GetCurrentThreadId;

use crate::shared::Shared;

fn main() {
    if let Err(message) = run() {
        ui::fatal_message(&message);
    }
}

fn run() -> Result<(), String> {
    let _instance = match instance::acquire(instance::MUTEX_NAME) {
        Ok(instance::Acquired::First(instance)) => instance,
        Ok(instance::Acquired::AlreadyRunning) => {
            ui::info_message("AutoClicker is already running.");
            return Ok(());
        }
        Err(error) => {
            return Err(format!(
                "Failed to create the single-instance lock. Win32 {error}"
            ));
        }
    };

    let path = settings::settings_path();
    let loaded = settings::load(path.as_deref());

    let shared = Arc::new(
        Shared::new()
            .map_err(|error| format!("Failed to create synchronization events. Win32 {error}"))?,
    );
    shared.set_ui_thread(unsafe { GetCurrentThreadId() });

    let hook_thread = hook::spawn(Arc::clone(&shared))?;
    let engine_thread = match engine::spawn(Arc::clone(&shared), loaded.config.clone()) {
        Ok(handle) => handle,
        Err(error) => {
            if hook::request_quit(&shared) {
                let _ = hook_thread.join();
            }
            return Err(error);
        }
    };

    let ui_result = ui::run(Arc::clone(&shared), loaded, path);

    shared.request_stop();
    let engine_signalled = shared.signal_shutdown();
    let hook_signalled = hook::request_quit(&shared);

    let engine_ok = if engine_signalled || engine_thread.is_finished() {
        engine_thread.join().is_ok()
    } else {
        false
    };
    let hook_ok = if hook_signalled || hook_thread.is_finished() {
        hook_thread.join().is_ok()
    } else {
        false
    };

    if let Err(error) = ui_result {
        return Err(format!("Failed to run the window. Win32 {error}"));
    }
    if !engine_ok {
        return Err("The engine thread did not shut down cleanly.".to_owned());
    }
    if !hook_ok {
        return Err("The input thread did not shut down cleanly.".to_owned());
    }
    Ok(())
}
