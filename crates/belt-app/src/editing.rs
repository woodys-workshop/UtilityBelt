//! Memory editing: lists the frozen values of the connection and unfreezes them.

use belt_protocol::Request;
use eframe::egui;

use crate::cli::hex;
use crate::memory::Memory;
use crate::shell;

pub fn ui(ui: &mut egui::Ui, memory: &Memory) {
    ui.label(format!("Frozen values: {}", memory.frozen.len()));
    shell::scroll().hscroll(true).show(ui, |ui| {
        // A long value scrolls sideways in a narrow panel.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        for (&address, bytes) in &memory.frozen {
            ui.horizontal(|ui| {
                if ui.button("Unfreeze").clicked() {
                    memory.send(Request::Unfreeze { address });
                }
                ui.monospace(format!("{address:#010X}  {}", hex(bytes)));
            });
        }
    });
}
