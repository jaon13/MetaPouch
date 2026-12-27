//! Entry inspector panel with virtualized Hex dump and UTF-8 text preview.

use egui::{RichText, ScrollArea, Ui};

use crate::components::virtual_grid::format_bytes;
use crate::i18n::{UiLanguage, tr};
use crate::theme::CleanroomPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorTab {
    #[default]
    Hex,
    Text,
}

pub struct EntryPreview {
    pub entry_path: String,
    pub bytes: Vec<u8>,
    pub utf8_text: Option<String>,
    pub error: Option<String>,
    pub loading: bool,
}

impl EntryPreview {
    #[must_use]
    pub fn loading(entry_path: String) -> Self {
        Self {
            entry_path,
            bytes: Vec::new(),
            utf8_text: None,
            error: None,
            loading: true,
        }
    }

    #[must_use]
    pub fn from_bytes(entry_path: String, bytes: Vec<u8>) -> Self {
        let utf8_text = if !bytes.contains(&0u8) {
            String::from_utf8(bytes.clone()).ok().or_else(|| {
                let valid_up_to = std::str::from_utf8(&bytes).err().map(|e| e.valid_up_to());
                valid_up_to
                    .filter(|&n| n >= 32)
                    .and_then(|n| std::str::from_utf8(&bytes[..n]).ok().map(str::to_owned))
            })
        } else {
            None
        };
        Self {
            entry_path,
            bytes,
            utf8_text,
            error: None,
            loading: false,
        }
    }

    #[must_use]
    pub fn from_error(entry_path: String, err: String) -> Self {
        Self {
            entry_path,
            bytes: Vec::new(),
            utf8_text: None,
            error: Some(err),
            loading: false,
        }
    }
}

/// Render the right-side Inspector (Hex / Text tabs).
pub fn show_inspector(
    ui: &mut Ui,
    palette: &CleanroomPalette,
    preview: Option<&EntryPreview>,
    active_tab: &mut InspectorTab,
    lang: UiLanguage,
) {
    let s = tr(lang);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("INSPECTOR")
                .strong()
                .size(11.5)
                .color(palette.accent),
        );
        ui.separator();
        for (tab, label) in [(InspectorTab::Hex, "Hex"), (InspectorTab::Text, "Text")] {
            let selected = *active_tab == tab;
            let resp = ui.selectable_label(
                selected,
                RichText::new(label).size(11.5).color(if selected {
                    palette.accent
                } else {
                    palette.text_muted
                }),
            );
            if resp.clicked() {
                *active_tab = tab;
            }
        }
    });
    ui.separator();

    let Some(p) = preview else {
        ui.label(
            RichText::new(s.inspector_hint)
                .size(12.0)
                .color(palette.text_muted),
        );
        return;
    };

    ui.label(
        RichText::new(&p.entry_path)
            .strong()
            .size(11.5)
            .color(palette.text_primary),
    );
    if p.loading {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(s.inspector_loading).color(palette.text_muted));
        });
        return;
    }
    if let Some(err) = &p.error {
        ui.add_space(8.0);
        ui.label(RichText::new(err).color(palette.danger).size(12.0));
        return;
    }
    ui.label(
        RichText::new(format!("{} previewed", format_bytes(p.bytes.len() as u64)))
            .monospace()
            .size(11.0)
            .color(palette.text_muted),
    );
    ui.add_space(6.0);

    match *active_tab {
        InspectorTab::Hex => show_hex_view(ui, palette, &p.bytes, s.inspector_empty),
        InspectorTab::Text => {
            show_text_view(ui, palette, p.utf8_text.as_deref(), s.inspector_binary)
        }
    }
}

/// Virtualized 16-byte-per-row hex dump with offset & ASCII gutter.
fn show_hex_view(ui: &mut Ui, palette: &CleanroomPalette, bytes: &[u8], empty_msg: &str) {
    if bytes.is_empty() {
        ui.label(RichText::new(empty_msg).color(palette.text_muted));
        return;
    }
    let row_count = bytes.len().div_ceil(16);
    let row_h = 17.0;
    ScrollArea::vertical()
        .id_salt("hex_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, row_count, |ui, range| {
            for row in range {
                let start = row * 16;
                let end = (start + 16).min(bytes.len());
                let slice = &bytes[start..end];
                let mut hex_part = String::with_capacity(48);
                let mut ascii_part = String::with_capacity(16);
                for (i, &b) in slice.iter().enumerate() {
                    if i == 8 {
                        hex_part.push(' ');
                    }
                    hex_part.push_str(&format!("{b:02X} "));
                    let ch = if (0x20..=0x7E).contains(&b) {
                        b as char
                    } else {
                        '.'
                    };
                    ascii_part.push(ch);
                }
                let line = format!("{start:06X}  {hex_part:<49} |{ascii_part}|");
                ui.label(
                    RichText::new(line)
                        .monospace()
                        .size(11.0)
                        .color(palette.text_primary),
                );
            }
        });
}

fn show_text_view(ui: &mut Ui, palette: &CleanroomPalette, text: Option<&str>, binary_msg: &str) {
    let Some(t) = text else {
        ui.label(
            RichText::new(binary_msg)
                .color(palette.text_muted)
                .size(12.0),
        );
        return;
    };
    ScrollArea::both()
        .id_salt("text_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(t)
                        .monospace()
                        .size(11.5)
                        .color(palette.text_primary),
                )
                .wrap_mode(egui::TextWrapMode::Extend),
            );
        });
}
