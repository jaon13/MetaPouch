//! `Ctrl+K` fuzzy command/entry palette (`QuickJumpPalette`) and timed `ToastHost`.

use std::time::{Duration, Instant};

use egui::{Align2, Color32, CornerRadius, RichText, ScrollArea, Stroke};
use fastarc_core::EntryMeta;

use crate::theme::CleanroomPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteAction {
    OpenArchive,
    CreateArchive,
    ExtractAll,
    ExtractSelected,
    TestArchive,
    TrainDict,
    ToggleTheme,
    JumpToEntry(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone)]
pub struct ToastItem {
    pub kind: ToastKind,
    pub message: String,
    pub expires_at: Instant,
}

#[derive(Default)]
pub struct ToastHost {
    items: Vec<ToastItem>,
}

impl ToastHost {
    pub fn push(&mut self, kind: ToastKind, message: impl Into<String>) {
        self.items.push(ToastItem {
            kind,
            message: message.into(),
            expires_at: Instant::now() + Duration::from_secs(4),
        });
        if self.items.len() > 5 {
            self.items.remove(0);
        }
    }

    pub fn show_inline(&mut self, ui: &mut egui::Ui, palette: &CleanroomPalette, max_width: f32) {
        let now = Instant::now();
        self.items.retain(|t| t.expires_at > now);
        if self.items.is_empty() {
            return;
        }
        let width = max_width.clamp(160.0, 340.0);
        let start = self.items.len().saturating_sub(3);
        ui.vertical_centered(|ui| {
            for item in &self.items[start..] {
                let (fg, bg) = match item.kind {
                    ToastKind::Info => (palette.info, palette.info_bg),
                    ToastKind::Success => (palette.success, palette.success_bg),
                    ToastKind::Warning => (palette.warning, palette.warning_bg),
                    ToastKind::Danger => (palette.danger, palette.danger_bg),
                };
                let pill_bg = Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 218);
                egui::Frame::new()
                    .fill(pill_bg)
                    .stroke(Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 155),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.set_max_width(width);
                        ui.add(
                            egui::Label::new(RichText::new(&item.message).size(11.5).color(fg))
                                .wrap(),
                        );
                    });
                ui.add_space(4.0);
            }
        });
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
}

/// Show the `Ctrl+K` quick jump modal and return the chosen action, if any.
pub fn show_quick_jump(
    ctx: &egui::Context,
    palette: &CleanroomPalette,
    open: &mut bool,
    query: &mut String,
    entries: &[EntryMeta],
) -> Option<PaletteAction> {
    if !*open {
        return None;
    }
    let mut chosen = None;
    let q = query.trim().to_ascii_lowercase();

    egui::Window::new("Quick Jump (Ctrl+K)")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, egui::vec2(0.0, 90.0))
        .fixed_size(egui::vec2(520.0, 360.0))
        .frame(
            egui::Frame::new()
                .fill(palette.card_bg)
                .stroke(Stroke::new(1.5_f32, palette.accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(12)),
        )
        .show(ctx, |ui| {
            let input_resp = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("명령 또는 파일 경로 검색... (Esc 닫기)")
                    .desired_width(f32::INFINITY),
            );
            input_resp.request_focus();
            ui.add_space(8.0);
            ui.separator();

            let commands = [
                ("Open Archive (압축 파일 열기)", PaletteAction::OpenArchive),
                (
                    "Create Archive (새 압축 만들기)",
                    PaletteAction::CreateArchive,
                ),
                ("Extract All (전체 압축 해제)", PaletteAction::ExtractAll),
                (
                    "Extract Selected (선택 항목 해제)",
                    PaletteAction::ExtractSelected,
                ),
                ("Test Integrity (무결성 검증)", PaletteAction::TestArchive),
                (
                    "Train Zstd Dictionary (사전 학습)",
                    PaletteAction::TrainDict,
                ),
                (
                    "Toggle Theme (다크/라이트 전환)",
                    PaletteAction::ToggleTheme,
                ),
            ];

            ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                ui.label(
                    RichText::new("COMMANDS")
                        .size(10.0)
                        .color(palette.text_muted),
                );
                for (label, act) in commands {
                    if !q.is_empty() && !label.to_ascii_lowercase().contains(&q) {
                        continue;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(label).color(palette.text_primary).size(12.0),
                            )
                            .fill(Color32::TRANSPARENT)
                            .min_size(egui::vec2(ui.available_width(), 24.0)),
                        )
                        .clicked()
                    {
                        chosen = Some(act);
                    }
                }

                if !entries.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("ENTRIES")
                            .size(10.0)
                            .color(palette.text_muted),
                    );
                    let mut shown = 0usize;
                    for (idx, e) in entries.iter().enumerate() {
                        if !q.is_empty() && !e.path.to_ascii_lowercase().contains(&q) {
                            continue;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(&e.path).color(palette.info).size(11.5),
                                )
                                .fill(Color32::TRANSPARENT)
                                .min_size(egui::vec2(ui.available_width(), 22.0)),
                            )
                            .clicked()
                        {
                            chosen = Some(PaletteAction::JumpToEntry(idx));
                        }
                        shown += 1;
                        if shown >= 40 {
                            break;
                        }
                    }
                }
            });
        });

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || chosen.is_some() {
        *open = false;
        query.clear();
    }
    chosen
}
