//! Virtualized high-volume archive entry table (O(visible rows) via `egui_extras::TableBuilder`)
//! with category filter chips, inline mini ratio bars, unified codec energy badges,
//! and right-click context menus.

use std::collections::HashSet;

use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Ui, Vec2};
use egui_extras::{Column, TableBuilder};
use fastarc_core::EntryMeta;

use crate::i18n::{UiLanguage, tr};
use crate::theme::{CleanroomPalette, codec_energy_color};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortColumn {
    #[default]
    Path,
    RawSize,
    CompSize,
    Ratio,
    Codec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CategoryFilter {
    #[default]
    All,
    Files,
    Dirs,
    Large,
}

impl CategoryFilter {
    #[must_use]
    pub const fn label_in(self, lang: UiLanguage) -> &'static str {
        let s = tr(lang);
        match self {
            Self::All => s.cat_all,
            Self::Files => s.cat_files,
            Self::Dirs => s.cat_dirs,
            Self::Large => s.cat_large,
        }
    }

    pub const ALL: &[Self] = &[Self::All, Self::Files, Self::Dirs, Self::Large];

    #[must_use]
    pub fn matches(self, e: &EntryMeta) -> bool {
        match self {
            Self::All => true,
            Self::Files => !e.is_dir,
            Self::Dirs => e.is_dir,
            Self::Large => !e.is_dir && e.uncompressed_size >= 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortState {
    pub column: SortColumn,
    pub ascending: bool,
}

impl Default for SortState {
    fn default() -> Self {
        Self {
            column: SortColumn::Path,
            ascending: true,
        }
    }
}

impl SortState {
    pub fn toggle(&mut self, col: SortColumn) {
        if self.column == col {
            self.ascending = !self.ascending;
        } else {
            self.column = col;
            self.ascending = col == SortColumn::Path;
        }
    }
}

/// Output actions triggered by user interaction inside the grid.
#[derive(Default)]
pub struct GridActions {
    pub preview_entry: Option<usize>,
    pub extract_single: Option<String>,
    pub copy_path: Option<String>,
    pub sort_changed: bool,
}

/// Recompute filtered + sorted index view over `entries` without cloning `EntryMeta`.
pub fn rebuild_view_indices(
    entries: &[EntryMeta],
    filter: &str,
    category: CategoryFilter,
    sort: SortState,
) -> Vec<usize> {
    let q = filter.trim().to_ascii_lowercase();
    let mut indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            category.matches(e) && (q.is_empty() || e.path.to_ascii_lowercase().contains(&q))
        })
        .map(|(i, _)| i)
        .collect();

    indices.sort_by(|&a, &b| {
        let ea = &entries[a];
        let eb = &entries[b];
        let ord = match sort.column {
            SortColumn::Path => ea.path.cmp(&eb.path),
            SortColumn::RawSize => ea.uncompressed_size.cmp(&eb.uncompressed_size),
            SortColumn::CompSize => ea.compressed_size.cmp(&eb.compressed_size),
            SortColumn::Ratio => ratio_pct(ea).total_cmp(&ratio_pct(eb)),
            SortColumn::Codec => format!("{:?}", ea.codec).cmp(&format!("{:?}", eb.codec)),
        };
        if sort.ascending { ord } else { ord.reverse() }
    });
    indices
}

/// Render the virtualized archive grid with inline mini ratio bars & context menus.
pub fn show_virtual_grid(
    ui: &mut Ui,
    palette: &CleanroomPalette,
    entries: &[EntryMeta],
    view_indices: &[usize],
    selected_row: &mut Option<usize>,
    checked_paths: &mut HashSet<String>,
    sort: &mut SortState,
    lang: UiLanguage,
) -> GridActions {
    let s = tr(lang);
    let mut actions = GridActions::default();
    let row_height = 25.0;
    let avail_h = ui.available_height().max(110.0);

    TableBuilder::new(ui)
        .striped(false)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .min_scrolled_height(0.0)
        .max_scroll_height(avail_h)
        .column(Column::exact(26.0))
        .column(Column::remainder().at_least(160.0).clip(true))
        .column(Column::exact(76.0))
        .column(Column::exact(72.0))
        .column(Column::exact(84.0))
        .column(Column::exact(68.0))
        .column(Column::exact(74.0))
        .sense(Sense::click())
        .header(26.0, |mut header| {
            header.col(|ui| {
                let all_checked = !view_indices.is_empty()
                    && view_indices
                        .iter()
                        .all(|&i| checked_paths.contains(&entries[i].path));
                let mut check = all_checked;
                if ui.checkbox(&mut check, "").changed() {
                    if check {
                        for &i in view_indices {
                            checked_paths.insert(entries[i].path.clone());
                        }
                    } else {
                        for &i in view_indices {
                            checked_paths.remove(&entries[i].path);
                        }
                    }
                }
            });
            header_cell(
                &mut header,
                s.grid_col_path,
                SortColumn::Path,
                sort,
                palette,
                &mut actions,
            );
            header_cell(
                &mut header,
                s.grid_col_raw,
                SortColumn::RawSize,
                sort,
                palette,
                &mut actions,
            );
            header_cell(
                &mut header,
                s.grid_col_comp,
                SortColumn::CompSize,
                sort,
                palette,
                &mut actions,
            );
            header_cell(
                &mut header,
                s.grid_col_ratio,
                SortColumn::Ratio,
                sort,
                palette,
                &mut actions,
            );
            header_cell(
                &mut header,
                s.grid_col_codec,
                SortColumn::Codec,
                sort,
                palette,
                &mut actions,
            );
            header.col(|ui| {
                ui.label(
                    RichText::new(s.grid_col_hash)
                        .strong()
                        .size(10.5)
                        .color(palette.header_text),
                );
            });
        })
        .body(|body| {
            body.rows(row_height, view_indices.len(), |mut row| {
                let r_idx = row.index();
                let entry_idx = view_indices[r_idx];
                let entry = &entries[entry_idx];
                let is_selected = *selected_row == Some(entry_idx);
                row.set_selected(is_selected);

                let bg = if is_selected {
                    palette.row_selected
                } else if r_idx.is_multiple_of(2) {
                    palette.row_bg
                } else {
                    palette.row_stripe
                };

                row.col(|ui| {
                    paint_cell_bg(ui, bg);
                    let mut checked = checked_paths.contains(&entry.path);
                    if ui.checkbox(&mut checked, "").changed() {
                        if checked {
                            checked_paths.insert(entry.path.clone());
                        } else {
                            checked_paths.remove(&entry.path);
                        }
                    }
                });

                row.col(|ui| {
                    paint_cell_bg(ui, bg);
                    let (tag, tag_col) = if entry.is_dir {
                        ("DIR", palette.info)
                    } else {
                        ("FILE", palette.text_muted)
                    };
                    ui.label(
                        RichText::new(tag)
                            .monospace()
                            .size(9.0)
                            .strong()
                            .color(tag_col),
                    );
                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(&entry.path)
                                .color(if entry.is_dir {
                                    palette.info
                                } else {
                                    palette.text_primary
                                })
                                .size(12.0),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    );
                    if resp.clicked() {
                        *selected_row = Some(entry_idx);
                        actions.preview_entry = Some(entry_idx);
                    }
                    resp.context_menu(|ui| {
                        if ui.button(s.ctx_preview).clicked() {
                            *selected_row = Some(entry_idx);
                            actions.preview_entry = Some(entry_idx);
                            ui.close_menu();
                        }
                        if !entry.is_dir && ui.button(s.ctx_extract_single).clicked() {
                            actions.extract_single = Some(entry.path.clone());
                            ui.close_menu();
                        }
                        if ui.button(s.ctx_copy_path).clicked() {
                            actions.copy_path = Some(entry.path.clone());
                            ui.close_menu();
                        }
                    });
                });

                row.col(|ui| {
                    paint_cell_bg(ui, bg);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let txt = if entry.is_dir {
                            "-".to_owned()
                        } else {
                            format_bytes(entry.uncompressed_size)
                        };
                        ui.label(
                            RichText::new(txt)
                                .monospace()
                                .size(11.0)
                                .color(palette.text_primary),
                        );
                    });
                });

                row.col(|ui| {
                    paint_cell_bg(ui, bg);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let txt = if entry.is_dir || entry.compressed_size == 0 {
                            "-".to_owned()
                        } else {
                            format_bytes(entry.compressed_size)
                        };
                        ui.label(
                            RichText::new(txt)
                                .monospace()
                                .size(11.0)
                                .color(palette.text_muted),
                        );
                    });
                });

                row.col(|ui| {
                    paint_cell_bg(ui, bg);
                    if entry.is_dir || entry.uncompressed_size == 0 || entry.compressed_size == 0 {
                        ui.label(
                            RichText::new("-")
                                .monospace()
                                .size(11.0)
                                .color(palette.text_muted),
                        );
                    } else {
                        let pct = ratio_pct(entry);
                        let frac = (pct / 100.0).clamp(0.0, 1.0) as f32;
                        let bar_col = codec_energy_color(entry.codec);
                        let (bar_rect, _) =
                            ui.allocate_exact_size(Vec2::new(46.0, 8.0), Sense::hover());
                        let painter = ui.painter_at(bar_rect);
                        painter.rect_filled(
                            bar_rect,
                            CornerRadius::same(3),
                            palette.neutral_badge_bg,
                        );
                        let fill = Rect::from_min_max(
                            bar_rect.min,
                            Pos2::new(bar_rect.left() + bar_rect.width() * frac, bar_rect.bottom()),
                        );
                        painter.rect_filled(fill, CornerRadius::same(3), bar_col);
                        ui.label(
                            RichText::new(format!("{pct:.0}%"))
                                .monospace()
                                .size(10.5)
                                .color(palette.text_muted),
                        );
                    }
                });

                row.col(|ui| {
                    paint_cell_bg(ui, bg);
                    let fg = codec_energy_color(entry.codec);
                    let badge_bg = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 36);
                    egui::Frame::new()
                        .fill(badge_bg)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("{:?}", entry.codec))
                                    .size(10.0)
                                    .strong()
                                    .color(fg),
                            );
                        });
                });

                row.col(|ui| {
                    paint_cell_bg(ui, bg);
                    let hash = match entry.checksum_hex.as_deref() {
                        Some(h) if !h.is_empty() && h.chars().all(|c| c == '0') => "BLAKE3·BLK",
                        Some(h) => h,
                        None => "-",
                    };
                    ui.label(
                        RichText::new(hash)
                            .monospace()
                            .size(10.5)
                            .color(palette.text_muted),
                    );
                });

                if row.response().clicked() {
                    *selected_row = Some(entry_idx);
                    actions.preview_entry = Some(entry_idx);
                }
            });
        });

    actions
}

fn header_cell(
    header: &mut egui_extras::TableRow<'_, '_>,
    title: &str,
    col: SortColumn,
    sort: &mut SortState,
    palette: &CleanroomPalette,
    actions: &mut GridActions,
) {
    header.col(|ui| {
        let arrow = if sort.column == col {
            if sort.ascending { " ^" } else { " v" }
        } else {
            ""
        };
        let label = format!("{title}{arrow}");
        if ui
            .add(
                egui::Label::new(RichText::new(label).strong().size(10.5).color(
                    if sort.column == col {
                        palette.accent
                    } else {
                        palette.header_text
                    },
                ))
                .sense(Sense::click()),
            )
            .clicked()
        {
            sort.toggle(col);
            actions.sort_changed = true;
        }
    });
}

fn paint_cell_bg(ui: &Ui, color: Color32) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, color);
}

fn ratio_pct(e: &EntryMeta) -> f64 {
    if e.uncompressed_size == 0 || e.compressed_size == 0 {
        100.0
    } else {
        (e.compressed_size as f64 / e.uncompressed_size as f64) * 100.0
    }
}

/// Format byte sizes compactly for grid display.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.2} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}
