use eframe::egui;

use crate::clicker::Clicker;
use crate::input;

pub struct AutoclickerApp {
    clicker: Clicker,
    cps: f32,
    enabled: bool,
}

impl AutoclickerApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        input::install_hook().expect("failed to install mouse hook");

        Self {
            clicker: Clicker::new().expect("failed to init clicker"),
            cps: 10.0,
            enabled: false,
        }
    }
}

impl eframe::App for AutoclickerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let is_held = input::is_left_held();

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(8.0);
                ui.heading("Autoclicker");
                ui.add_space(16.0);
            });

            ui.horizontal(|ui| {
                ui.label("CPS:");
                let slider = egui::Slider::new(&mut self.cps, 1.0..=100.0)
                    .step_by(1.0)
                    .show_value(true);
                if ui.add(slider).changed() {
                    self.clicker.set_cps(self.cps as u32);
                }
            });

            ui.add_space(12.0);

            let btn_text = if self.enabled { "Disable" } else { "Enable" };
            let btn_color = if self.enabled {
                egui::Color32::from_rgb(180, 60, 60)
            } else {
                egui::Color32::from_rgb(60, 140, 60)
            };

            ui.vertical_centered(|ui| {
                let btn = egui::Button::new(btn_text)
                    .fill(btn_color)
                    .min_size(egui::vec2(100.0, 32.0));

                if ui.add(btn).clicked() {
                    self.enabled = !self.enabled;
                    if self.enabled {
                        self.clicker.start();
                    } else {
                        self.clicker.stop();
                    }
                }
            });

            ui.add_space(16.0);

            ui.vertical_centered(|ui| {
                let status = if !self.enabled {
                    ("Disabled", egui::Color32::GRAY)
                } else if is_held {
                    ("Clicking...", egui::Color32::from_rgb(100, 200, 100))
                } else {
                    ("Hold left mouse to click", egui::Color32::from_rgb(200, 200, 100))
                };

                ui.colored_label(status.1, status.0);
            });
        });

        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.clicker.stop();
        input::uninstall_hook();
    }
}
