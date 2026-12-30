//! The hex view: shows the bytes of an address range that the user types and pages through.

use std::error::Error;

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::cli::hex;
use crate::memory::Memory;
use crate::model::number;
use crate::shell;

const BYTES_PER_ROW: usize = 16;
const FIELD_WIDTH: f32 = 90.0;
/// The most bytes that the view shows of a value that another panel names. The range is
/// read on every frame.
const MOST: u32 = 1 << 16;

/// What the hex view keeps between runs: the range as typed, in the number format of the
/// command line. A panel has it as `shared.kept.hex`.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    address: String,
    length: String,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            address: String::new(),
            length: "512".into(),
        }
    }
}

impl Kept {
    /// Points the view at `address`, unless the user has typed one.
    pub fn start_at(&mut self, address: u32) {
        if self.address.is_empty() {
            self.address = format!("{address:#010X}");
        }
    }

    /// Points the view at a value that another panel names: at its bytes, in whole rows.
    pub fn show(&mut self, address: u32, size: u32) {
        let rows = size.clamp(1, MOST).div_ceil(BYTES_PER_ROW as u32);
        self.address = format!("{address:#010X}");
        self.length = (rows * BYTES_PER_ROW as u32).to_string();
    }

    /// Moves the view by its length, back or forward. A step that would leave the address
    /// space stops at its end: at address 0, or where the range ends with the last address.
    fn page(&mut self, forward: bool) {
        let range = (number(self.address.trim()), number(self.length.trim()));
        let (Ok(address), Ok(length)) = range else {
            return;
        };
        let next = if forward {
            // The last page ends with the last address, and a view beyond it stays.
            let last = length.wrapping_neg();
            address.saturating_add(length).min(last).max(address)
        } else {
            address.saturating_sub(length)
        };
        self.address = format!("{next:#010X}");
    }

    /// The address and the bytes of the typed range, or why there are none.
    fn range<'a>(&self, memory: &'a Memory) -> Result<(u32, &'a [u8]), Box<dyn Error>> {
        let address = number(self.address.trim())?;
        let length = number(self.length.trim())?;
        Ok((address, memory.get(address, length)?))
    }
}

pub fn ui(ui: &mut egui::Ui, kept: &mut Kept, memory: &Memory) {
    ui.horizontal(|ui| {
        ui.label("Address");
        ui.add(egui::TextEdit::singleline(&mut kept.address).desired_width(FIELD_WIDTH));
        ui.label("Length");
        ui.add(egui::TextEdit::singleline(&mut kept.length).desired_width(FIELD_WIDTH));
    });
    // A row of their own: beside the fields the two do not fit the values area.
    ui.horizontal(|ui| {
        if ui.button("Previous page").clicked() {
            kept.page(false);
        }
        if ui.button("Next page").clicked() {
            kept.page(true);
        }
    });
    let (start, bytes) = match kept.range(memory) {
        Ok(range) => range,
        Err(error) => {
            ui.label(error.to_string());
            return;
        }
    };
    let lines = bytes.chunks(BYTES_PER_ROW);
    let height = ui.text_style_height(&egui::TextStyle::Monospace);
    // Only the visible rows are laid out.
    let list = shell::scroll().hscroll(true);
    list.show_rows(ui, height, lines.len(), |ui, rows| {
        // A row scrolls sideways in a narrow panel.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        for (row, line) in lines.enumerate().skip(rows.start).take(rows.len()) {
            let address = start as usize + row * BYTES_PER_ROW;
            // With one space the row fits the values area of the first layouts.
            ui.monospace(format!("{address:08X} {}", hex(line)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_in_whole_rows() {
        let mut kept = Kept::default();
        let mut shown = |address, size| {
            kept.show(address, size);
            (kept.address.clone(), kept.length.clone())
        };
        // A struct of 160 bytes, a number, a value without bytes and one that is too large.
        assert_eq!(shown(0x0052_F300, 160), ("0x0052F300".into(), "160".into()));
        assert_eq!(shown(0x0052_F396, 2), ("0x0052F396".into(), "16".into()));
        assert_eq!(shown(0x10, 0), ("0x00000010".into(), "16".into()));
        assert_eq!(shown(0x10, 161), ("0x00000010".into(), "176".into()));
        assert_eq!(shown(0x10, u32::MAX), ("0x00000010".into(), "65536".into()));
    }

    #[test]
    fn a_page_back_and_forward() {
        let mut kept = Kept::default();
        let mut paged = |address: &str, forward| {
            kept.address = address.into();
            kept.page(forward);
            kept.address.clone()
        };
        // A step of the first length, 512, then the two ends of the address space.
        assert_eq!(paged("0x0052F300", true), "0x0052F500");
        assert_eq!(paged("5436160", false), "0x0052F100");
        assert_eq!(paged("0x00000100", false), "0x00000000");
        assert_eq!(paged("0xFFFFFD00", true), "0xFFFFFE00");
        assert_eq!(paged("0xFFFFFE00", true), "0xFFFFFE00");
        // A range that is no number stays as it was typed.
        assert_eq!(paged("Toy2", true), "Toy2");
    }
}
