#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod clicker;
mod error;
mod input;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([320.0, 180.0])
            .with_min_inner_size([320.0, 180.0])
            .with_max_inner_size([320.0, 180.0])
            .with_resizable(false)
            .with_title("Autoclicker"),
        ..Default::default()
    };

    eframe::run_native(
        "Autoclicker",
        options,
        Box::new(|cc| Ok(Box::new(app::AutoclickerApp::new(cc)))),
    )
}
