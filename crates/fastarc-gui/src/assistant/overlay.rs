//! Secondary transparent always-on-top Metapy overlay viewport (`"metapy_overlay"`)
//! featuring a 76×76 Metapy mascot, Top-3 + paging radial vector icons, and a 1-line summary pill.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Stroke, Vec2};
use fastarc_core::FormatId;

use crate::components::metapy_jelly::{
    MetapyGlRenderer, MetapyPhysics, MetapyVisualState, show_metapy_overlay_widget,
};
use crate::i18n::{UiLanguage, tr};
use crate::settings::{JellyMood, MetaPouchSettings};
use crate::theme::{CleanroomPalette, ThemeVariant, mood_accent};

use super::{configure_overlay_noactivate, paginate_actions, summarize_selection_in};

const OVERLAY_SIZE: [f32; 2] = [320.0, 260.0];
const METAPY_OVERLAY_PX: f32 = 96.0;
const RADIAL_RADIUS: f32 = 74.0;
const ACTION_CIRCLE_RADIUS: f32 = 21.0;

/// Actions triggered from the floating Explorer Metapy overlay.
#[derive(Debug, Clone)]
pub enum OverlayAction {
    OpenInMain(PathBuf),
    ExtractFolder(PathBuf),
    ExtractHere(PathBuf),
    VerifyArchive(PathBuf),
    CompressMpch(Vec<PathBuf>),
    CompressZip(Vec<PathBuf>),
    EncryptInMain(Vec<PathBuf>),
    DeletePaths(Vec<PathBuf>),
    PocketAdd(Vec<PathBuf>),
    PocketCompress,
    SendToMcpInbox(Vec<PathBuf>),
    Dismiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RadialKind {
    ExtractFolder,
    ExtractHere,
    Preview,
    Verify,
    CompressMpch,
    CompressZip,
    Encrypt,
    Pocket,
    SendAi,
    Delete,
    PrevPage,
    NextPage,
}

impl RadialKind {
    const fn label(self, lang: UiLanguage) -> &'static str {
        let s = tr(lang);
        match self {
            Self::ExtractFolder => s.ov_extract_folder,
            Self::ExtractHere => s.ov_extract_here,
            Self::Preview => s.ov_preview,
            Self::Verify => s.ov_verify,
            Self::CompressMpch => s.ov_compress_mpch,
            Self::CompressZip => s.ov_compress_zip,
            Self::Encrypt => s.ov_encrypt,
            Self::Pocket => s.ov_pocket,
            Self::SendAi => s.ov_send_ai,
            Self::Delete => s.ov_delete,
            Self::PrevPage => s.ov_prev,
            Self::NextPage => s.ov_more,
        }
    }
}

/// Shared state rendered by the deferred `"metapy_overlay"` secondary viewport.
pub struct OverlayShared {
    pub paths: Vec<PathBuf>,
    pub radial_page: usize,
    pub pocket_count: usize,
    pub dup_identical: Option<bool>,
    pub phys: MetapyPhysics,
    pub gl_renderer: Option<Arc<Mutex<MetapyGlRenderer>>>,
    pub hover_tip: Option<String>,
    pub mood: JellyMood,
    pub dark_mode: bool,
    pub language: UiLanguage,
    pub metapy_pocket_enabled: bool,
    pub mcp_ai_enabled: bool,
    pub last_frame: Instant,
    pub style_applied: bool,
}

/// Controller state stored on `FastArcApp` driving the floating Explorer overlay.
///
/// Note: `OverlayShared::radial_page` is the single source of truth for pagination so
/// per-frame `sync_shared` calls never overwrite clicks/scrolls made in the overlay viewport.
pub struct OverlayState {
    pub visible: bool,
    pub paths: Vec<PathBuf>,
    pub anchor_phys: (f32, f32),
    pub work_area_phys: Option<(f32, f32, f32, f32)>,
    pub anchor_dirty: bool,
    pub pocket: Vec<PathBuf>,
    pub dup_identical: Option<bool>,
    pub shared: Arc<Mutex<OverlayShared>>,
}

/// Decide whether the Explorer overlay should appear for the given selection.
///
/// By default (`normal_file_popup == false`), the overlay appears only for:
/// - a single supported archive file, OR
/// - 2 or more selected items (multi-select).
#[must_use]
pub fn should_show_overlay_for_paths(paths: &[PathBuf], normal_file_popup: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    if normal_file_popup || paths.len() >= 2 {
        return true;
    }
    paths.len() == 1 && !paths[0].is_dir() && FormatId::from_path(&paths[0]).is_some()
}

impl OverlayState {
    #[must_use]
    pub fn new(
        mood: JellyMood,
        dark_mode: bool,
        language: UiLanguage,
        gl_renderer: Option<Arc<Mutex<MetapyGlRenderer>>>,
    ) -> Self {
        let shared = OverlayShared {
            paths: Vec::new(),
            radial_page: 0,
            pocket_count: 0,
            dup_identical: None,
            phys: MetapyPhysics::new(mood),
            gl_renderer,
            hover_tip: None,
            mood,
            dark_mode,
            language,
            metapy_pocket_enabled: true,
            mcp_ai_enabled: false,
            last_frame: Instant::now(),
            style_applied: false,
        };
        Self {
            visible: false,
            paths: Vec::new(),
            anchor_phys: (600.0, 400.0),
            work_area_phys: None,
            anchor_dirty: false,
            pocket: Vec::new(),
            dup_identical: None,
            shared: Arc::new(Mutex::new(shared)),
        }
    }

    pub fn update_selection(
        &mut self,
        paths: Vec<PathBuf>,
        anchor_phys: (f32, f32),
        work_area_phys: (f32, f32, f32, f32),
        is_fullscreen: bool,
        settings: &MetaPouchSettings,
    ) {
        if is_fullscreen || !settings.assistant_enabled || paths.is_empty() {
            self.hide();
            return;
        }
        if !should_show_overlay_for_paths(&paths, settings.normal_file_popup) {
            self.hide();
            return;
        }

        let selection_changed = !self.visible || self.paths != paths;
        self.paths = paths;
        if selection_changed {
            self.anchor_phys = anchor_phys;
            self.work_area_phys = Some(work_area_phys);
            self.anchor_dirty = true;
            self.dup_identical = None;
            let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
            s.radial_page = 0;
        }
        self.visible = true;
        self.sync_shared(settings);
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.anchor_dirty = false;
        self.dup_identical = None;
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.hover_tip = None;
        s.style_applied = false;
    }

    pub fn set_language(&self, language: UiLanguage) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.language = language;
    }

    pub fn sync_shared(&self, settings: &MetaPouchSettings) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.paths.clone_from(&self.paths);
        s.pocket_count = self.pocket.len();
        s.dup_identical = self.dup_identical;
        s.mood = settings.mood;
        s.dark_mode = settings.dark_mode;
        s.metapy_pocket_enabled = settings.metapy_pocket;
        s.mcp_ai_enabled = settings.mcp_ai_enabled;
    }

    /// Spawn/update the deferred borderless transparent always-on-top overlay viewport.
    pub fn show_viewport(
        &mut self,
        ctx: &egui::Context,
        settings: &MetaPouchSettings,
        action_tx: &Sender<OverlayAction>,
    ) {
        if !self.visible || !settings.assistant_enabled {
            return;
        }
        self.sync_shared(settings);

        // Convert physical screen coordinates into egui logical points and clamp inside work area.
        let ppp = ctx.pixels_per_point().max(1.0);
        let mut lx = self.anchor_phys.0 / ppp - OVERLAY_SIZE[0] * 0.5;
        let mut ly = self.anchor_phys.1 / ppp - 148.0;
        if let Some((wl, wt, wr, wb)) = self.work_area_phys {
            let min_x = wl / ppp;
            let min_y = wt / ppp;
            let max_x = (wr / ppp - OVERLAY_SIZE[0]).max(min_x);
            let max_y = (wb / ppp - OVERLAY_SIZE[1]).max(min_y);
            lx = lx.clamp(min_x, max_x);
            ly = ly.clamp(min_y, max_y);
        }

        let vp_id = egui::ViewportId::from_hash_of("metapy_overlay");
        let builder = egui::ViewportBuilder::default()
            .with_title("Meta-Pouch Overlay")
            .with_decorations(false)
            .with_transparent(true)
            .with_active(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_inner_size(OVERLAY_SIZE)
            .with_position([lx, ly]);

        let shared = Arc::clone(&self.shared);
        let tx = action_tx.clone();
        ctx.show_viewport_deferred(vp_id, builder, move |ctx, _class| {
            render_overlay_viewport(ctx, &shared, &tx);
        });

        if self.anchor_dirty {
            ctx.send_viewport_cmd_to(
                vp_id,
                egui::ViewportCommand::OuterPosition(Pos2::new(lx, ly)),
            );
            ctx.request_repaint_of(vp_id);
            self.anchor_dirty = false;
        }
    }
}

fn build_actions(
    paths: &[PathBuf],
    metapy_pocket_enabled: bool,
    mcp_ai_enabled: bool,
) -> Vec<RadialKind> {
    let all_archives = !paths.is_empty()
        && paths
            .iter()
            .all(|p| p.is_file() && FormatId::from_path(p).is_some());

    let mut actions = if all_archives {
        vec![
            RadialKind::ExtractFolder,
            RadialKind::ExtractHere,
            RadialKind::Preview,
            RadialKind::Verify,
        ]
    } else {
        // Keep the 3 primary compress actions on page 0 and place Delete on page 1
        // to avoid accidental clicks when selecting multiple items.
        vec![
            RadialKind::CompressMpch,
            RadialKind::CompressZip,
            RadialKind::Encrypt,
        ]
    };

    if metapy_pocket_enabled {
        actions.push(RadialKind::Pocket);
    }
    if mcp_ai_enabled {
        actions.push(RadialKind::SendAi);
    }
    actions.push(RadialKind::Delete);
    actions
}

fn render_overlay_viewport(
    ctx: &egui::Context,
    shared: &Arc<Mutex<OverlayShared>>,
    tx: &Sender<OverlayAction>,
) {
    let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
    if !state.style_applied {
        state.style_applied = configure_overlay_noactivate();
    }

    let now = Instant::now();
    let dt = now
        .saturating_duration_since(state.last_frame)
        .as_secs_f32()
        .clamp(0.0, 0.05);
    state.last_frame = now;
    let mood = state.mood;
    let dark_mode = state.dark_mode;
    let lang = state.language;
    let s = tr(lang);
    let palette = CleanroomPalette::for_variant(if dark_mode {
        ThemeVariant::Dark
    } else {
        ThemeVariant::Light
    });
    let (accent_a, _accent_b, _ring) = mood_accent(mood);

    // Handle mouse-wheel page cycling and Esc dismissal.
    let actions_all = build_actions(
        &state.paths,
        state.metapy_pocket_enabled,
        state.mcp_ai_enabled,
    );
    let pages = paginate_actions(&actions_all);
    let page_count = pages.len().max(1);
    if state.radial_page >= page_count {
        state.radial_page = 0;
    }

    let scroll_y = ctx.input(|i| i.raw_scroll_delta.y);
    if page_count > 1 && scroll_y.abs() > 1.0 {
        if scroll_y < 0.0 {
            state.radial_page = (state.radial_page + 1) % page_count;
        } else {
            state.radial_page = (state.radial_page + page_count - 1) % page_count;
        }
        state.phys.poke();
    }
    if ctx.input(|i| {
        i.key_pressed(egui::Key::Escape)
            || i.pointer.secondary_pressed()
            || i.pointer.secondary_clicked()
    }) {
        emit_action(tx, OverlayAction::Dismiss);
    }

    state
        .phys
        .step(dt, MetapyVisualState::Idle, mood, (0.0, 0.0));

    let panel_fill = if cfg!(target_os = "windows") {
        // Matches `LWA_COLORKEY` (`COLORREF(0)`) so empty overlay pixels are transparent & click-through.
        Color32::BLACK
    } else {
        Color32::TRANSPARENT
    };

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(panel_fill))
        .show(ctx, |ui| {
            let rect = ui.max_rect();
            let bg_resp = ui.interact(rect, ui.id().with("overlay_bg_dismiss"), Sense::click());
            if bg_resp.secondary_clicked() {
                emit_action(tx, OverlayAction::Dismiss);
            }
            let center = Pos2::new(rect.center().x, rect.top() + 114.0);
            let metapy_rect = Rect::from_center_size(center, Vec2::splat(METAPY_OVERLAY_PX));

            let gl_ref = state.gl_renderer.clone();
            let resp = show_metapy_overlay_widget(
                ui,
                metapy_rect,
                mood,
                MetapyVisualState::Idle,
                &mut state.phys,
                gl_ref.as_ref(),
                dark_mode,
            );
            if resp.clicked()
                && let Some(first) = state.paths.first()
                && FormatId::from_path(first).is_some()
            {
                emit_action(tx, OverlayAction::OpenInMain(first.clone()));
            }
            if resp.secondary_clicked() {
                emit_action(tx, OverlayAction::Dismiss);
            }

            // Count badge when >= 2 files selected
            if state.paths.len() >= 2 {
                let badge_pos = Pos2::new(metapy_rect.right() - 10.0, metapy_rect.top() + 12.0);
                ui.painter().circle_filled(badge_pos, 11.0, accent_a);
                ui.painter().text(
                    badge_pos,
                    Align2::CENTER_CENTER,
                    format!("{}", state.paths.len()),
                    FontId::proportional(10.5),
                    Color32::WHITE,
                );
            }

            // Pocket indicator badge if holding items
            if state.pocket_count > 0 {
                let p_pos = Pos2::new(metapy_rect.left() + 10.0, metapy_rect.top() + 12.0);
                let p_rect = Rect::from_center_size(p_pos, Vec2::new(26.0, 18.0));
                let clicked = ui
                    .allocate_rect(p_rect, Sense::click())
                    .on_hover_text(s.ov_pocket_compress)
                    .clicked();
                ui.painter()
                    .rect_filled(p_rect, CornerRadius::same(9), palette.success);
                ui.painter().text(
                    p_pos,
                    Align2::CENTER_CENTER,
                    format!("P{}", state.pocket_count),
                    FontId::proportional(9.5),
                    Color32::WHITE,
                );
                if clicked {
                    emit_action(tx, OverlayAction::PocketCompress);
                }
            }

            // Radial icon fan (strictly <= 4 visible circles including paging arrows)
            let mut visible_nodes: Vec<RadialKind> = Vec::new();
            let cur_page = state.radial_page;
            if cur_page > 0 {
                visible_nodes.push(RadialKind::PrevPage);
            }
            if let Some(items) = pages.get(cur_page) {
                visible_nodes.extend_from_slice(items);
            }
            if cur_page + 1 < page_count {
                visible_nodes.push(RadialKind::NextPage);
            }

            let count = visible_nodes.len();
            let start_deg = -152.0_f32;
            let end_deg = -28.0_f32;
            let mut next_hover: Option<String> = None;
            let mut next_page = state.radial_page;

            for (i, kind) in visible_nodes.into_iter().enumerate() {
                let t = if count <= 1 {
                    0.5
                } else {
                    i as f32 / (count - 1) as f32
                };
                let angle = (start_deg + (end_deg - start_deg) * t).to_radians();
                let pos = Pos2::new(
                    center.x + angle.cos() * RADIAL_RADIUS,
                    center.y + angle.sin() * RADIAL_RADIUS,
                );
                let hit = Rect::from_center_size(pos, Vec2::splat(ACTION_CIRCLE_RADIUS * 2.0));
                let r = ui.allocate_rect(hit, Sense::click());
                let hovered = r.hovered();
                if hovered {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    next_hover = Some(match kind {
                        RadialKind::NextPage => {
                            format!("{} ({}/{page_count})", s.ov_more, cur_page + 1)
                        }
                        RadialKind::PrevPage => {
                            format!("{} ({}/{page_count})", s.ov_prev, cur_page + 1)
                        }
                        _ => kind.label(lang).to_owned(),
                    });
                }

                let is_danger = kind == RadialKind::Delete;
                let bg = if dark_mode {
                    if hovered {
                        Color32::from_rgb(0x22, 0x26, 0x4A)
                    } else {
                        Color32::from_rgb(0x16, 0x19, 0x33)
                    }
                } else if hovered {
                    Color32::from_rgb(0xEE, 0xF1, 0xFF)
                } else {
                    Color32::from_rgb(0xFA, 0xFB, 0xFF)
                };
                let stroke_col = if hovered {
                    if is_danger { palette.danger } else { accent_a }
                } else {
                    palette.border
                };
                let fg = if is_danger {
                    palette.danger
                } else if hovered {
                    accent_a
                } else {
                    palette.text_primary
                };

                let draw_r = if hovered {
                    ACTION_CIRCLE_RADIUS + 2.0
                } else {
                    ACTION_CIRCLE_RADIUS
                };
                let stroke_w = if hovered { 1.9_f32 } else { 1.4_f32 };
                ui.painter().circle_filled(pos, draw_r, bg);
                ui.painter()
                    .circle_stroke(pos, draw_r, Stroke::new(stroke_w, stroke_col));
                paint_radial_vector_icon(ui.painter(), pos, kind, fg);

                if r.clicked() {
                    match kind {
                        RadialKind::PrevPage => {
                            next_page = cur_page.saturating_sub(1);
                            state.phys.poke();
                        }
                        RadialKind::NextPage => {
                            next_page = (cur_page + 1).min(page_count.saturating_sub(1));
                            state.phys.poke();
                        }
                        RadialKind::ExtractFolder => {
                            if let Some(p) = state.paths.first() {
                                emit_action(tx, OverlayAction::ExtractFolder(p.clone()));
                            }
                        }
                        RadialKind::ExtractHere => {
                            if let Some(p) = state.paths.first() {
                                emit_action(tx, OverlayAction::ExtractHere(p.clone()));
                            }
                        }
                        RadialKind::Preview => {
                            if let Some(p) = state.paths.first() {
                                emit_action(tx, OverlayAction::OpenInMain(p.clone()));
                            }
                        }
                        RadialKind::Verify => {
                            if let Some(p) = state.paths.first() {
                                emit_action(tx, OverlayAction::VerifyArchive(p.clone()));
                            }
                        }
                        RadialKind::CompressMpch => {
                            emit_action(tx, OverlayAction::CompressMpch(state.paths.clone()));
                        }
                        RadialKind::CompressZip => {
                            emit_action(tx, OverlayAction::CompressZip(state.paths.clone()));
                        }
                        RadialKind::Encrypt => {
                            emit_action(tx, OverlayAction::EncryptInMain(state.paths.clone()));
                        }
                        RadialKind::Pocket => {
                            emit_action(tx, OverlayAction::PocketAdd(state.paths.clone()));
                        }
                        RadialKind::SendAi => {
                            emit_action(tx, OverlayAction::SendToMcpInbox(state.paths.clone()));
                        }
                        RadialKind::Delete => {
                            emit_action(tx, OverlayAction::DeletePaths(state.paths.clone()));
                        }
                    }
                }
            }
            state.radial_page = next_page;
            state.hover_tip = next_hover;

            // Subtle page indicator dots when multiple pages exist
            if page_count > 1 {
                let dots_y = metapy_rect.bottom() + 6.0;
                let spacing = 10.0_f32;
                let total_w = (page_count.saturating_sub(1)) as f32 * spacing;
                let start_x = center.x - total_w * 0.5;
                for p_idx in 0..page_count {
                    let dot_c = Pos2::new(start_x + p_idx as f32 * spacing, dots_y);
                    let active = p_idx == state.radial_page;
                    let col = if active {
                        accent_a
                    } else if dark_mode {
                        Color32::from_rgb(0x47, 0x4D, 0x6E)
                    } else {
                        Color32::from_rgb(0xB8, 0xBE, 0xD6)
                    };
                    ui.painter()
                        .circle_filled(dot_c, if active { 3.2 } else { 2.4 }, col);
                }
            }

            // 1-line summary pill directly beneath Metapy
            let summary = summarize_selection_in(&state.paths, state.dup_identical, lang);
            let pill_bg = if dark_mode {
                Color32::from_rgb(0x16, 0x19, 0x33)
            } else {
                Color32::from_rgb(0xFA, 0xFB, 0xFF)
            };
            let pill_text = state.hover_tip.as_deref().unwrap_or(summary.as_str());
            let pill_rect = Rect::from_center_size(
                Pos2::new(center.x, metapy_rect.bottom() + 26.0),
                Vec2::new(268.0, 26.0),
            );
            ui.painter()
                .rect_filled(pill_rect, CornerRadius::same(13), pill_bg);
            ui.painter().rect_stroke(
                pill_rect,
                CornerRadius::same(13),
                Stroke::new(1.4_f32, palette.border),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                pill_rect.center(),
                Align2::CENTER_CENTER,
                pill_text,
                FontId::proportional(11.0),
                if state.hover_tip.is_some() {
                    accent_a
                } else {
                    palette.text_primary
                },
            );
        });

    ctx.request_repaint_after(Duration::from_millis(32));
}

fn emit_action(tx: &Sender<OverlayAction>, action: OverlayAction) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "main UI receiver may close during exit"
    )]
    let _ = tx.send(action);
}

fn paint_radial_vector_icon(painter: &Painter, c: Pos2, kind: RadialKind, col: Color32) {
    let s = Stroke::new(1.6_f32, col);
    match kind {
        RadialKind::ExtractFolder => {
            let folder = Rect::from_center_size(c + Vec2::new(0.0, 2.0), Vec2::new(14.0, 10.0));
            painter.rect_stroke(folder, CornerRadius::same(2), s, egui::StrokeKind::Inside);
            painter.line_segment([c + Vec2::new(-5.0, -3.0), c + Vec2::new(-1.0, -6.0)], s);
            painter.line_segment([c + Vec2::new(0.0, -2.0), c + Vec2::new(0.0, 4.0)], s);
            painter.line_segment([c + Vec2::new(-2.5, -0.5), c + Vec2::new(0.0, -3.0)], s);
            painter.line_segment([c + Vec2::new(2.5, -0.5), c + Vec2::new(0.0, -3.0)], s);
        }
        RadialKind::ExtractHere => {
            painter.line_segment([c + Vec2::new(0.0, -7.0), c + Vec2::new(0.0, 4.0)], s);
            painter.line_segment([c + Vec2::new(-4.0, 0.5), c + Vec2::new(0.0, 4.5)], s);
            painter.line_segment([c + Vec2::new(4.0, 0.5), c + Vec2::new(0.0, 4.5)], s);
            painter.line_segment([c + Vec2::new(-6.0, 7.0), c + Vec2::new(6.0, 7.0)], s);
        }
        RadialKind::Preview => {
            painter.circle_stroke(c, 3.0, s);
            let left = c + Vec2::new(-7.5, 0.0);
            let right = c + Vec2::new(7.5, 0.0);
            let top = c + Vec2::new(0.0, -5.0);
            let bot = c + Vec2::new(0.0, 5.0);
            painter.line_segment([left, top], s);
            painter.line_segment([top, right], s);
            painter.line_segment([right, bot], s);
            painter.line_segment([bot, left], s);
        }
        RadialKind::Verify => {
            let pts = vec![
                c + Vec2::new(0.0, -7.0),
                c + Vec2::new(6.0, -4.0),
                c + Vec2::new(5.0, 3.0),
                c + Vec2::new(0.0, 7.0),
                c + Vec2::new(-5.0, 3.0),
                c + Vec2::new(-6.0, -4.0),
                c + Vec2::new(0.0, -7.0),
            ];
            painter.add(egui::Shape::line(pts, s));
            painter.line_segment([c + Vec2::new(-2.5, 0.5), c + Vec2::new(-0.5, 2.5)], s);
            painter.line_segment([c + Vec2::new(-0.5, 2.5), c + Vec2::new(3.0, -2.0)], s);
        }
        RadialKind::CompressMpch => {
            let box_r = Rect::from_center_size(c, Vec2::new(13.0, 12.0));
            painter.rect_stroke(box_r, CornerRadius::same(2), s, egui::StrokeKind::Inside);
            painter.line_segment([c + Vec2::new(-6.5, -2.0), c + Vec2::new(6.5, -2.0)], s);
            painter.line_segment([c + Vec2::new(0.0, -2.0), c + Vec2::new(0.0, 4.0)], s);
        }
        RadialKind::CompressZip => {
            painter.text(c, Align2::CENTER_CENTER, "ZIP", FontId::monospace(9.5), col);
        }
        RadialKind::Encrypt => {
            let body = Rect::from_center_size(c + Vec2::new(0.0, 2.5), Vec2::new(11.0, 8.0));
            painter.rect_stroke(body, CornerRadius::same(2), s, egui::StrokeKind::Inside);
            painter.circle_stroke(c + Vec2::new(0.0, -3.5), 3.4, s);
        }
        RadialKind::Pocket => {
            let bag = Rect::from_center_size(c + Vec2::new(0.0, 2.0), Vec2::new(12.0, 10.0));
            painter.rect_stroke(bag, CornerRadius::same(4), s, egui::StrokeKind::Inside);
            painter.line_segment([c + Vec2::new(-3.0, -3.0), c + Vec2::new(-3.0, -6.0)], s);
            painter.line_segment([c + Vec2::new(3.0, -3.0), c + Vec2::new(3.0, -6.0)], s);
            painter.line_segment([c + Vec2::new(-3.0, -6.0), c + Vec2::new(3.0, -6.0)], s);
        }
        RadialKind::SendAi => {
            painter.line_segment([c + Vec2::new(0.0, -7.0), c + Vec2::new(0.0, 7.0)], s);
            painter.line_segment([c + Vec2::new(-7.0, 0.0), c + Vec2::new(7.0, 0.0)], s);
            painter.line_segment([c + Vec2::new(-4.0, -4.0), c + Vec2::new(4.0, 4.0)], s);
            painter.line_segment([c + Vec2::new(-4.0, 4.0), c + Vec2::new(4.0, -4.0)], s);
        }
        RadialKind::Delete => {
            let bin = Rect::from_center_size(c + Vec2::new(0.0, 2.0), Vec2::new(10.0, 10.0));
            painter.rect_stroke(bin, CornerRadius::same(1), s, egui::StrokeKind::Inside);
            painter.line_segment([c + Vec2::new(-6.5, -3.5), c + Vec2::new(6.5, -3.5)], s);
            painter.line_segment([c + Vec2::new(-2.5, -6.0), c + Vec2::new(2.5, -6.0)], s);
        }
        RadialKind::PrevPage => {
            painter.line_segment([c + Vec2::new(3.0, -5.0), c + Vec2::new(-3.0, 0.0)], s);
            painter.line_segment([c + Vec2::new(-3.0, 0.0), c + Vec2::new(3.0, 5.0)], s);
        }
        RadialKind::NextPage => {
            for dx in [-5.0_f32, 0.0, 5.0] {
                painter.circle_filled(c + Vec2::new(dx, 0.0), 1.8, col);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_filter_only_shows_archives_or_multi_select_by_default() {
        assert!(!should_show_overlay_for_paths(&[], false));
        assert!(!should_show_overlay_for_paths(
            &[PathBuf::from("notes.txt")],
            false
        ));
        assert!(!should_show_overlay_for_paths(
            &[std::env::temp_dir()],
            false
        ));
        assert!(should_show_overlay_for_paths(
            &[PathBuf::from("bundle.zip")],
            false
        ));
        assert!(should_show_overlay_for_paths(
            &[PathBuf::from("bundle.mpch")],
            false
        ));
        assert!(should_show_overlay_for_paths(
            &[PathBuf::from("a.txt"), PathBuf::from("b.txt")],
            false
        ));
        assert!(should_show_overlay_for_paths(
            &[PathBuf::from("notes.txt")],
            true
        ));
    }

    #[test]
    fn sync_shared_preserves_radial_page_until_selection_changes() {
        let settings = MetaPouchSettings::default();
        let mut ov = OverlayState::new(settings.mood, settings.dark_mode, UiLanguage::En, None);
        let arc_a = vec![PathBuf::from("a.zip")];
        let arc_b = vec![PathBuf::from("b.zip")];

        ov.update_selection(
            arc_a.clone(),
            (100.0, 100.0),
            (0.0, 0.0, 1920.0, 1080.0),
            false,
            &settings,
        );
        assert_eq!(ov.shared.lock().map(|s| s.radial_page).unwrap_or(99), 0);

        // User clicks `더보기` inside the overlay viewport.
        if let Ok(mut s) = ov.shared.lock() {
            s.radial_page = 1;
        }
        // Per-frame sync and identical-selection poll must keep page 1.
        ov.sync_shared(&settings);
        assert_eq!(ov.shared.lock().map(|s| s.radial_page).unwrap_or(99), 1);
        ov.update_selection(
            arc_a,
            (100.0, 100.0),
            (0.0, 0.0, 1920.0, 1080.0),
            false,
            &settings,
        );
        assert_eq!(ov.shared.lock().map(|s| s.radial_page).unwrap_or(99), 1);

        // Selecting a different file resets pagination to page 0.
        ov.update_selection(
            arc_b,
            (100.0, 100.0),
            (0.0, 0.0, 1920.0, 1080.0),
            false,
            &settings,
        );
        assert_eq!(ov.shared.lock().map(|s| s.radial_page).unwrap_or(99), 0);
    }

    #[test]
    fn multi_select_puts_delete_off_page_zero() {
        let actions = build_actions(
            &[PathBuf::from("a.txt"), PathBuf::from("b.txt")],
            true,
            false,
        );
        let pages = paginate_actions(&actions);
        assert!(pages.len() >= 2);
        assert!(!pages[0].contains(&RadialKind::Delete));
        assert!(pages[1].contains(&RadialKind::Delete));
    }
}
