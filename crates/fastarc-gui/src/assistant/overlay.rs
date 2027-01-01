//! Secondary transparent always-on-top Metapy overlay viewport (`"metapy_overlay"`)
//! featuring a 76×76 Metapy mascot, Top-3 + paging radial vector icons, and a 1-line summary pill.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2,
    epaint::EllipseShape,
};
use fastarc_core::{CleanExcludePreset, FormatId};

use crate::components::metapy_jelly::{
    MetapyGlRenderer, MetapyPhysics, MetapyVisualState, lerp_rgb, paint_four_point_sparkle,
    rgb_f32_to_color32, rotated_rounded_rect_pts, show_metapy_overlay_widget,
};
use crate::i18n::{UiLanguage, clean_preset_short, tr};
use crate::image_diet::{
    ExifPrivacyAudit, ImageDietFormat, ImageDietOptions, ImageMaxDim, audit_exif_privacy,
    is_supported_image_path,
};
use crate::settings::{
    AD_SHOW_DURATION_SECS, JellyMood, MetaPouchSettings, QuickCompressConfig, QuickCompressFormat,
    QuickCompressLevel,
};
use crate::theme::{CleanroomPalette, ThemeVariant, lerp_color, mood_accent};

use super::{configure_overlay_noactivate, paginate_actions, summarize_selection_in};

const OVERLAY_SIZE: [f32; 2] = [320.0, 260.0];
const OVERLAY_AD_SIZE: [f32; 2] = [420.0, 308.0];
const OVERLAY_SHEET_SIZE: [f32; 2] = [436.0, 232.0];
const METAPY_OVERLAY_PX: f32 = 96.0;
const RADIAL_RADIUS: f32 = 74.0;
const ACTION_CIRCLE_RADIUS: f32 = 21.0;

/// Localized sponsor copy presented on the temporary Explorer overlay Mini Stage.
#[derive(Debug, Clone)]
pub struct OverlayAdContent {
    pub speech: String,
    pub panel_title: String,
    pub panel_sub: String,
    pub url: String,
}

/// Actions triggered from the floating Explorer Metapy overlay.
#[derive(Debug, Clone)]
pub enum OverlayAction {
    OpenInMain(PathBuf),
    ExtractFolder(PathBuf),
    ExtractHere(PathBuf),
    VerifyArchive(PathBuf),
    DiffArchives(PathBuf, PathBuf),
    OptimizeImages {
        paths: Vec<PathBuf>,
        opts: ImageDietOptions,
    },
    SetCleanPreset(CleanExcludePreset),
    CompressWithConfig {
        paths: Vec<PathBuf>,
        config: QuickCompressConfig,
    },
    OpenCompressInMain {
        paths: Vec<PathBuf>,
        config: QuickCompressConfig,
    },
    SaveQuickCompress(QuickCompressConfig),
    EncryptInMain(Vec<PathBuf>),
    DeletePaths(Vec<PathBuf>),
    PocketAdd(Vec<PathBuf>),
    PocketOutCopy(PathBuf),
    PocketOutMove(PathBuf),
    PocketCompress,
    PocketClear,
    OpenPocketInMain,
    SendToMcpInbox(Vec<PathBuf>),
    OpenSponsorUrl(String),
    DismissAd,
    Dismiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PouchSheet {
    None,
    Compress,
    ImageDiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RadialKind {
    ExtractFolder,
    ExtractHere,
    Preview,
    Verify,
    ArchiveDiff,
    ImageDiet,
    QuickCompress,
    CompressOptions,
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
            Self::ArchiveDiff => s.ov_archive_diff,
            Self::ImageDiet => s.ov_image_diet,
            Self::QuickCompress => s.ov_quick_compress,
            Self::CompressOptions => s.ov_compress_options,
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
    pub pocket_menu_open: bool,
    pub quick_compress: QuickCompressConfig,
    pub clean_preset: CleanExcludePreset,
    pub image_diet: ImageDietOptions,
    active_sheet: PouchSheet,
    rendered_sheet: PouchSheet,
    pub sheet_anim: f32,
    pub sheet_cfg: QuickCompressConfig,
    pub image_sheet_cfg: ImageDietOptions,
    pub exif_audit: ExifPrivacyAudit,
    pub dup_identical: Option<bool>,
    pub phys: MetapyPhysics,
    pub gl_renderer: Option<Arc<Mutex<MetapyGlRenderer>>>,
    pub hover_tip: Option<String>,
    pub mood: JellyMood,
    pub dark_mode: bool,
    pub language: UiLanguage,
    pub normal_file_popup: bool,
    pub img_tools_enabled: bool,
    pub metapy_pocket_enabled: bool,
    pub mcp_ai_enabled: bool,
    pub ad_content: Option<OverlayAdContent>,
    pub ad_started_at: Option<Instant>,
    pub ad_duration_secs: f32,
    pub last_size_is_ad: bool,
    pub last_size_pocket_open: bool,
    pub last_size_sheet_open: bool,
    pub last_frame: Instant,
    pub style_applied: bool,
}

/// Controller state stored on `FastArcApp` driving the floating Explorer overlay.
///
/// Note: `OverlayShared::radial_page` is the single source of truth for pagination so
/// per-frame `sync_shared` calls never overwrite clicks/scrolls made in the overlay viewport.
pub struct OverlayState {
    pub visible: bool,
    viewport_open: bool,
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
            pocket_menu_open: false,
            quick_compress: QuickCompressConfig::default(),
            clean_preset: CleanExcludePreset::OsJunk,
            image_diet: ImageDietOptions::default(),
            active_sheet: PouchSheet::None,
            rendered_sheet: PouchSheet::None,
            sheet_anim: 0.0,
            sheet_cfg: QuickCompressConfig::default(),
            image_sheet_cfg: ImageDietOptions::default(),
            exif_audit: ExifPrivacyAudit::default(),
            dup_identical: None,
            phys: MetapyPhysics::new(mood),
            gl_renderer,
            hover_tip: None,
            mood,
            dark_mode,
            language,
            normal_file_popup: false,
            img_tools_enabled: true,
            metapy_pocket_enabled: true,
            mcp_ai_enabled: false,
            ad_content: None,
            ad_started_at: None,
            ad_duration_secs: AD_SHOW_DURATION_SECS,
            last_size_is_ad: false,
            last_size_pocket_open: false,
            last_size_sheet_open: false,
            last_frame: Instant::now(),
            style_applied: false,
        };
        Self {
            visible: false,
            viewport_open: false,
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
            let exif_audit = if settings.img_tools
                && self
                    .paths
                    .iter()
                    .any(|p| !p.is_dir() && is_supported_image_path(p))
            {
                audit_exif_privacy(&self.paths)
            } else {
                ExifPrivacyAudit::default()
            };
            let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
            s.radial_page = 0;
            s.active_sheet = PouchSheet::None;
            s.rendered_sheet = PouchSheet::None;
            s.sheet_anim = 0.0;
            s.exif_audit = exif_audit;
        }
        self.visible = true;
        self.sync_shared(settings);
    }

    /// Launch the temporary Mini Stage (`미니 무대`) sponsor performance inside the overlay.
    pub fn trigger_ad_stage(&mut self, content: OverlayAdContent, duration_secs: f32) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.ad_content = Some(content);
        s.ad_started_at = Some(Instant::now());
        s.ad_duration_secs = duration_secs.clamp(3.0, 15.0);
        let mood = s.mood;
        s.phys.poke();
        s.phys.spawn_droplets(6, true, mood);
        self.anchor_dirty = true;
    }

    /// Immediately fold away any active Mini Stage sponsor performance without closing the overlay.
    pub fn clear_ad_stage(&self) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.ad_content = None;
        s.ad_started_at = None;
        s.phys.set_speaking(false);
    }

    /// Returns `true` while the Mini Stage sponsor performance is still active.
    #[cfg(test)]
    #[must_use]
    pub fn is_ad_stage_active(&self) -> bool {
        let s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.ad_started_at.is_some()
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.anchor_dirty = false;
        self.dup_identical = None;
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.hover_tip = None;
        s.pocket_menu_open = false;
        s.active_sheet = PouchSheet::None;
        s.rendered_sheet = PouchSheet::None;
        s.sheet_anim = 0.0;
        s.ad_content = None;
        s.ad_started_at = None;
        s.phys.set_speaking(false);
        s.style_applied = false;
    }

    pub fn set_language(&self, language: UiLanguage) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.language = language;
    }

    /// Open the inline Mini Compression Options Sheet seeded with the persisted Quick Compress preset.
    pub fn open_compress_sheet(&mut self, settings: &MetaPouchSettings) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.quick_compress = settings.quick_compress;
        s.clean_preset = settings.clean_preset;
        s.sheet_cfg = settings.quick_compress;
        s.active_sheet = PouchSheet::Compress;
        s.rendered_sheet = PouchSheet::Compress;
        s.sheet_anim = 1.0;
        s.pocket_menu_open = false;
        s.ad_content = None;
        s.ad_started_at = None;
        s.phys.set_speaking(false);
        self.anchor_dirty = true;
    }

    /// Open the inline Image Diet Pouch-Pull sheet seeded with persisted Image Diet options.
    pub fn open_image_diet_sheet(&mut self, settings: &MetaPouchSettings) {
        let exif_audit = audit_exif_privacy(&self.paths);
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.image_diet = settings.image_diet;
        s.image_sheet_cfg = settings.image_diet;
        s.exif_audit = exif_audit;
        s.active_sheet = PouchSheet::ImageDiet;
        s.rendered_sheet = PouchSheet::ImageDiet;
        s.sheet_anim = 1.0;
        s.pocket_menu_open = false;
        s.ad_content = None;
        s.ad_started_at = None;
        s.phys.set_speaking(false);
        self.anchor_dirty = true;
    }

    pub fn sync_shared(&self, settings: &MetaPouchSettings) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.paths.clone_from(&self.paths);
        s.pocket_count = self.pocket.len();
        if s.pocket_count == 0 {
            s.pocket_menu_open = false;
        }
        s.dup_identical = self.dup_identical;
        s.mood = settings.mood;
        s.dark_mode = settings.dark_mode;
        s.normal_file_popup = settings.normal_file_popup;
        s.img_tools_enabled = settings.img_tools;
        s.metapy_pocket_enabled = settings.metapy_pocket;
        s.mcp_ai_enabled = settings.mcp_ai_enabled;
        s.quick_compress = settings.quick_compress;
        s.clean_preset = settings.clean_preset;
        s.image_diet = settings.image_diet;
    }

    /// Explicitly close the deferred overlay OS viewport when hidden.
    pub fn close_viewport_if_needed(&mut self, ctx: &egui::Context) {
        if !self.visible && self.viewport_open {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of("metapy_overlay"),
                egui::ViewportCommand::Close,
            );
            self.viewport_open = false;
        }
    }

    /// Spawn/update the deferred borderless transparent always-on-top overlay viewport.
    pub fn show_viewport(
        &mut self,
        ctx: &egui::Context,
        settings: &MetaPouchSettings,
        action_tx: &Sender<OverlayAction>,
    ) {
        if !settings.assistant_enabled {
            self.visible = false;
        }
        if !self.visible {
            self.close_viewport_if_needed(ctx);
            return;
        }
        self.sync_shared(settings);

        // Choose viewport size cleanly between compact normal overlay, Mini Stage, Pocket bar, and Compress sheet.
        let (ad_mode, pocket_bar_open, sheet_open) = {
            let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(started) = s.ad_started_at
                && started.elapsed().as_secs_f32() >= s.ad_duration_secs
            {
                s.ad_started_at = None;
                s.ad_content = None;
                s.phys.set_speaking(false);
            }
            let active = s.ad_started_at.is_some();
            let p_open = s.pocket_menu_open && s.pocket_count > 0;
            let c_open = s.active_sheet != PouchSheet::None || s.sheet_anim > 0.01;
            if active != s.last_size_is_ad
                || p_open != s.last_size_pocket_open
                || c_open != s.last_size_sheet_open
            {
                s.last_size_is_ad = active;
                s.last_size_pocket_open = p_open;
                s.last_size_sheet_open = c_open;
                self.anchor_dirty = true;
            }
            (active, p_open, c_open)
        };
        let mut vp_size = if sheet_open {
            OVERLAY_SHEET_SIZE
        } else if ad_mode {
            OVERLAY_AD_SIZE
        } else {
            OVERLAY_SIZE
        };
        if pocket_bar_open && !sheet_open {
            vp_size[1] += 36.0;
        }

        // Convert physical screen coordinates into egui logical points and clamp inside work area.
        let ppp = ctx.pixels_per_point().max(1.0);
        let mut lx = self.anchor_phys.0 / ppp - vp_size[0] * 0.5;
        let mut ly = self.anchor_phys.1 / ppp
            - if sheet_open {
                116.0
            } else if ad_mode {
                182.0
            } else {
                148.0
            };
        if let Some((wl, wt, wr, wb)) = self.work_area_phys {
            let min_x = wl / ppp;
            let min_y = wt / ppp;
            let max_x = (wr / ppp - vp_size[0]).max(min_x);
            let max_y = (wb / ppp - vp_size[1]).max(min_y);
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
            .with_inner_size(vp_size)
            .with_position([lx, ly]);

        let shared = Arc::clone(&self.shared);
        let tx = action_tx.clone();
        self.viewport_open = true;
        ctx.show_viewport_deferred(vp_id, builder, move |ctx, _class| {
            render_overlay_viewport(ctx, &shared, &tx);
        });

        if self.anchor_dirty {
            ctx.send_viewport_cmd_to(vp_id, egui::ViewportCommand::InnerSize(vp_size.into()));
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
    img_tools_enabled: bool,
    normal_file_popup: bool,
) -> Vec<RadialKind> {
    let all_archives = !paths.is_empty()
        && paths
            .iter()
            .all(|p| p.is_file() && FormatId::from_path(p).is_some());
    let all_images = !paths.is_empty()
        && paths
            .iter()
            .all(|p| !p.is_dir() && is_supported_image_path(p));
    let show_image_diet = img_tools_enabled
        && all_images
        && (paths.len() >= 2 || (normal_file_popup && paths.len() == 1));

    let mut actions = if all_archives {
        if paths.len() == 2 {
            vec![
                RadialKind::ArchiveDiff,
                RadialKind::ExtractFolder,
                RadialKind::ExtractHere,
                RadialKind::Preview,
                RadialKind::Verify,
            ]
        } else {
            vec![
                RadialKind::ExtractFolder,
                RadialKind::ExtractHere,
                RadialKind::Preview,
                RadialKind::Verify,
            ]
        }
    } else if show_image_diet {
        vec![
            RadialKind::ImageDiet,
            RadialKind::QuickCompress,
            RadialKind::CompressOptions,
            RadialKind::Encrypt,
        ]
    } else {
        // Keep the 3 primary compress actions on page 0 and place Delete on page 1
        // to avoid accidental clicks when selecting multiple items.
        vec![
            RadialKind::QuickCompress,
            RadialKind::CompressOptions,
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
        state.img_tools_enabled,
        state.normal_file_popup,
    );
    let pages = paginate_actions(&actions_all);
    let page_count = pages.len().max(1);
    if state.radial_page >= page_count {
        state.radial_page = 0;
    }

    let scroll_y = ctx.input(|i| i.raw_scroll_delta.y);
    if page_count > 1
        && scroll_y.abs() > 1.0
        && state.active_sheet == PouchSheet::None
        && state.sheet_anim <= 0.05
    {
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
        emit_action(ctx, tx, OverlayAction::Dismiss);
    }

    // Check Mini Stage sponsor timing and auto-exit cleanly when duration expires.
    let mut ad_frame: Option<(OverlayAdContent, f32, f32, f32)> = None;
    if let Some(started) = state.ad_started_at {
        let elapsed = started.elapsed().as_secs_f32();
        let dur = state.ad_duration_secs.max(1.0);
        if elapsed >= dur {
            state.ad_started_at = None;
            state.ad_content = None;
            state.phys.set_speaking(false);
        } else if let Some(content) = state.ad_content.clone() {
            let enter = (elapsed / 0.45).clamp(0.0, 1.0);
            let exit = ((dur - elapsed) / 0.50).clamp(0.0, 1.0);
            let stage_scale = if elapsed < 0.45 {
                let c1 = 1.70158_f32;
                let c3 = c1 + 1.0;
                1.0 + c3 * (enter - 1.0).powi(3) + c1 * (enter - 1.0).powi(2)
            } else if dur - elapsed < 0.50 {
                exit * exit * (3.0 - 2.0 * exit)
            } else {
                1.0
            };
            let rem_frac = (1.0 - elapsed / dur).clamp(0.0, 1.0);
            state.phys.set_speaking(elapsed < 4.8 && stage_scale > 0.5);
            ad_frame = Some((content, stage_scale.clamp(0.0, 1.08), rem_frac, elapsed));
        }
    } else {
        state.phys.set_speaking(false);
    }

    // Advance 3-stage Pouch-Pull animation (`0.0` radial -> `1.0` Metapy left + card out).
    let target_anim = if state.active_sheet != PouchSheet::None {
        1.0_f32
    } else {
        0.0_f32
    };
    let anim_step = dt / 0.44;
    if state.sheet_anim < target_anim {
        state.sheet_anim = (state.sheet_anim + anim_step).min(target_anim);
    } else if state.sheet_anim > target_anim {
        state.sheet_anim = (state.sheet_anim - anim_step).max(target_anim);
        if state.sheet_anim <= 0.001 && state.active_sheet == PouchSheet::None {
            state.rendered_sheet = PouchSheet::None;
        }
    }
    let p = state.sheet_anim;
    let radial_vis = (1.0 - p / 0.25).clamp(0.0, 1.0);
    let hop_t = ((p - 0.12) / 0.60).clamp(0.0, 1.0);
    let hop_ease = hop_t * hop_t * (3.0 - 2.0 * hop_t);
    let card_t = ((p - 0.55) / 0.45).clamp(0.0, 1.0);
    let card_scale = 1.0 - (1.0 - card_t).powi(3);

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
                emit_action(ctx, tx, OverlayAction::Dismiss);
            }
            let ad_active = ad_frame.is_some();
            let base_center_y = if ad_active {
                rect.top() + 162.0
            } else if p > 0.01 {
                rect.center().y
            } else {
                rect.top() + 114.0
            };
            let center = Pos2::new(rect.center().x, base_center_y);
            let bounce_y = ad_frame.as_ref().map_or(0.0, |(_, sc, _, _)| {
                (state.phys.time_s() * 5.2).sin().abs() * 5.5 * sc
            });
            let start_x = rect.center().x;
            let target_left_x = rect.left() + 78.0;
            let hop_arc_y = -(hop_t * std::f32::consts::PI).sin() * 28.0;
            let metapy_x = start_x + (target_left_x - start_x) * hop_ease;
            let metapy_center = Pos2::new(metapy_x, base_center_y - bounce_y + hop_arc_y);
            let metapy_rect = Rect::from_center_size(metapy_center, Vec2::splat(METAPY_OVERLAY_PX));

            // 1. Mini Stage platform painted BEHIND Metapy (100% opaque colors for colorkey cleanliness)
            if let Some((_, stage_scale, rem_frac, _)) = &ad_frame {
                paint_mini_stage(
                    ui.painter(),
                    Pos2::new(center.x, center.y + 42.0),
                    *stage_scale,
                    *rem_frac,
                    state.phys.time_s(),
                    mood,
                    dark_mode,
                );
            }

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
            if resp.clicked() {
                if state.active_sheet != PouchSheet::None {
                    state.active_sheet = PouchSheet::None;
                    state.phys.poke();
                    state.phys.spawn_droplets(5, true, mood);
                } else if let Some(first) = state.paths.first()
                    && FormatId::from_path(first).is_some()
                {
                    emit_action(ctx, tx, OverlayAction::OpenInMain(first.clone()));
                }
            }
            if resp.secondary_clicked() {
                emit_action(ctx, tx, OverlayAction::Dismiss);
            }

            // Count badge when >= 2 files selected (hidden once Pouch-Pull options card takes over)
            if state.paths.len() >= 2 && p <= 0.35 {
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

            // Pocket indicator badge if holding items (click toggles Pocket Out bar; right-click opens main)
            if state.pocket_count > 0 && p <= 0.35 {
                let p_pos = Pos2::new(metapy_rect.left() + 10.0, metapy_rect.top() + 12.0);
                let p_rect = Rect::from_center_size(p_pos, Vec2::new(30.0, 19.0));
                let p_resp = ui
                    .allocate_rect(p_rect, Sense::click())
                    .on_hover_text(s.ov_pocket_badge_tip);
                let badge_fill = if state.pocket_menu_open {
                    accent_a
                } else {
                    palette.success
                };
                ui.painter()
                    .rect_filled(p_rect, CornerRadius::same(9), badge_fill);
                ui.painter().text(
                    p_pos,
                    Align2::CENTER_CENTER,
                    format!("P{}", state.pocket_count),
                    FontId::proportional(9.5),
                    Color32::WHITE,
                );
                if p_resp.clicked() {
                    state.pocket_menu_open = !state.pocket_menu_open;
                    if state.pocket_menu_open {
                        state.active_sheet = PouchSheet::None;
                    }
                    state.phys.poke();
                } else if p_resp.secondary_clicked() {
                    emit_action(ctx, tx, OverlayAction::OpenPocketInMain);
                }
            }

            // Radial icon fan, page dots, summary pill, and Pocket bar (fold away cleanly during Pouch-Pull)
            if radial_vis > 0.05 {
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
                let fan_r = RADIAL_RADIUS * (0.45 + 0.55 * radial_vis);
                let base_circle_r = ACTION_CIRCLE_RADIUS * radial_vis;
                let interactive = radial_vis > 0.85;

                for (i, kind) in visible_nodes.into_iter().enumerate() {
                    let t = if count <= 1 {
                        0.5
                    } else {
                        i as f32 / (count - 1) as f32
                    };
                    let angle = (start_deg + (end_deg - start_deg) * t).to_radians();
                    let pos = Pos2::new(
                        center.x + angle.cos() * fan_r,
                        center.y + angle.sin() * fan_r,
                    );
                    let r_opt = interactive.then(|| {
                        let hit =
                            Rect::from_center_size(pos, Vec2::splat(ACTION_CIRCLE_RADIUS * 2.0));
                        ui.allocate_rect(hit, Sense::click())
                    });
                    let hovered = r_opt.as_ref().is_some_and(egui::Response::hovered);
                    if hovered {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        next_hover = Some(match kind {
                            RadialKind::NextPage => {
                                format!("{} ({}/{page_count})", s.ov_more, cur_page + 1)
                            }
                            RadialKind::PrevPage => {
                                format!("{} ({}/{page_count})", s.ov_prev, cur_page + 1)
                            }
                            RadialKind::QuickCompress => {
                                format!(
                                    "{} ({})",
                                    s.ov_quick_compress,
                                    state.quick_compress.summary_badge(s)
                                )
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
                        Color32::from_rgb(0xE8, 0xED, 0xFF)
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
                        base_circle_r + 2.0
                    } else {
                        base_circle_r
                    };
                    let stroke_w = if hovered { 1.9_f32 } else { 1.4_f32 };
                    ui.painter().circle_filled(pos, draw_r, bg);
                    ui.painter()
                        .circle_stroke(pos, draw_r, Stroke::new(stroke_w, stroke_col));
                    if radial_vis > 0.6 {
                        paint_radial_vector_icon(ui.painter(), pos, kind, fg);
                    }

                    if r_opt.is_some_and(|r| r.clicked()) {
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
                                    emit_action(ctx, tx, OverlayAction::ExtractFolder(p.clone()));
                                }
                            }
                            RadialKind::ExtractHere => {
                                if let Some(p) = state.paths.first() {
                                    emit_action(ctx, tx, OverlayAction::ExtractHere(p.clone()));
                                }
                            }
                            RadialKind::Preview => {
                                if let Some(p) = state.paths.first() {
                                    emit_action(ctx, tx, OverlayAction::OpenInMain(p.clone()));
                                }
                            }
                            RadialKind::Verify => {
                                if let Some(p) = state.paths.first() {
                                    emit_action(ctx, tx, OverlayAction::VerifyArchive(p.clone()));
                                }
                            }
                            RadialKind::ArchiveDiff => {
                                if state.paths.len() == 2 {
                                    emit_action(
                                        ctx,
                                        tx,
                                        OverlayAction::DiffArchives(
                                            state.paths[0].clone(),
                                            state.paths[1].clone(),
                                        ),
                                    );
                                }
                            }
                            RadialKind::ImageDiet => {
                                state.active_sheet = PouchSheet::ImageDiet;
                                state.rendered_sheet = PouchSheet::ImageDiet;
                                state.image_sheet_cfg = state.image_diet;
                                state.pocket_menu_open = false;
                                state.ad_started_at = None;
                                state.ad_content = None;
                                state.phys.set_speaking(false);
                                state.phys.poke();
                                state.phys.spawn_droplets(7, true, mood);
                            }
                            RadialKind::QuickCompress => {
                                state.active_sheet = PouchSheet::None;
                                emit_action(
                                    ctx,
                                    tx,
                                    OverlayAction::CompressWithConfig {
                                        paths: state.paths.clone(),
                                        config: state.quick_compress,
                                    },
                                );
                            }
                            RadialKind::CompressOptions => {
                                state.active_sheet = PouchSheet::Compress;
                                state.rendered_sheet = PouchSheet::Compress;
                                state.sheet_cfg = state.quick_compress;
                                state.pocket_menu_open = false;
                                state.ad_started_at = None;
                                state.ad_content = None;
                                state.phys.set_speaking(false);
                                state.phys.poke();
                                state.phys.spawn_droplets(7, true, mood);
                            }
                            RadialKind::Encrypt => {
                                emit_action(
                                    ctx,
                                    tx,
                                    OverlayAction::EncryptInMain(state.paths.clone()),
                                );
                            }
                            RadialKind::Pocket => {
                                emit_action(ctx, tx, OverlayAction::PocketAdd(state.paths.clone()));
                            }
                            RadialKind::SendAi => {
                                emit_action(
                                    ctx,
                                    tx,
                                    OverlayAction::SendToMcpInbox(state.paths.clone()),
                                );
                            }
                            RadialKind::Delete => {
                                emit_action(
                                    ctx,
                                    tx,
                                    OverlayAction::DeletePaths(state.paths.clone()),
                                );
                            }
                        }
                    }
                }
                state.radial_page = next_page;
                state.hover_tip = next_hover;

                // Subtle page indicator dots when multiple pages exist
                let dots_y = if ad_active {
                    center.y + 72.0
                } else {
                    metapy_rect.bottom() + 6.0
                };
                if page_count > 1 && radial_vis > 0.5 {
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

                // 1-line summary pill directly beneath Metapy (or beneath Mini Stage when active)
                let summary = summarize_selection_in(&state.paths, state.dup_identical, lang);
                let pill_bg = if dark_mode {
                    Color32::from_rgb(0x16, 0x19, 0x33)
                } else {
                    Color32::from_rgb(0xFA, 0xFB, 0xFF)
                };
                let pill_text = state.hover_tip.as_deref().unwrap_or(summary.as_str());
                let pill_y = if ad_active {
                    center.y + 92.0
                } else {
                    metapy_rect.bottom() + 26.0
                };
                let pill_w = 268.0 * radial_vis;
                let pill_h = 26.0 * (0.6 + 0.4 * radial_vis);
                let pill_rect =
                    Rect::from_center_size(Pos2::new(center.x, pill_y), Vec2::new(pill_w, pill_h));
                ui.painter()
                    .rect_filled(pill_rect, CornerRadius::same(13), pill_bg);
                ui.painter().rect_stroke(
                    pill_rect,
                    CornerRadius::same(13),
                    Stroke::new(1.4_f32, palette.border),
                    egui::StrokeKind::Inside,
                );
                if radial_vis > 0.65 {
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
                }

                // Compact Pocket Out 4-chip action bar beneath the summary pill
                if interactive
                    && state.pocket_menu_open
                    && state.pocket_count > 0
                    && state.active_sheet == PouchSheet::None
                {
                    let target_dir = state
                        .paths
                        .first()
                        .map(|p| {
                            if p.is_dir() {
                                p.clone()
                            } else {
                                p.parent()
                                    .map(PathBuf::from)
                                    .unwrap_or_else(|| PathBuf::from("."))
                            }
                        })
                        .unwrap_or_else(|| PathBuf::from("."));
                    let bar_y = pill_rect.bottom() + 17.0;
                    let chips: [(&str, bool, OverlayAction); 4] = [
                        (
                            s.ov_pocket_copy,
                            false,
                            OverlayAction::PocketOutCopy(target_dir.clone()),
                        ),
                        (
                            s.ov_pocket_move,
                            false,
                            OverlayAction::PocketOutMove(target_dir),
                        ),
                        (s.tab_compress, false, OverlayAction::PocketCompress),
                        (s.ov_pocket_clear, true, OverlayAction::PocketClear),
                    ];
                    let chip_w = 62.0_f32;
                    let gap = 6.0_f32;
                    let total_w = chips.len() as f32 * chip_w + (chips.len() - 1) as f32 * gap;
                    let start_x = center.x - total_w * 0.5 + chip_w * 0.5;
                    for (idx, (label, is_danger, action)) in chips.into_iter().enumerate() {
                        let cx = start_x + idx as f32 * (chip_w + gap);
                        let crect =
                            Rect::from_center_size(Pos2::new(cx, bar_y), Vec2::new(chip_w, 22.0));
                        let resp = ui
                            .allocate_rect(crect, Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        let hovered = resp.hovered();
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
                        ui.painter().rect_filled(crect, CornerRadius::same(11), bg);
                        ui.painter().rect_stroke(
                            crect,
                            CornerRadius::same(11),
                            Stroke::new(1.2_f32, stroke_col),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            crect.center(),
                            Align2::CENTER_CENTER,
                            label,
                            FontId::proportional(10.0),
                            fg,
                        );
                        if resp.clicked() {
                            state.pocket_menu_open = false;
                            emit_action(ctx, tx, action);
                        }
                    }
                }
            }

            // Pouch-Pull Compression Options Card pulled out to the right of Metapy
            if card_t > 0.02 {
                let card_left = rect.left() + 116.0;
                let card_w = 304.0_f32;
                let card_h = 148.0_f32;
                let card_top = base_center_y - card_h * 0.5;
                let card_bg = if dark_mode {
                    Color32::from_rgb(0x15, 0x18, 0x32)
                } else {
                    Color32::from_rgb(0xFA, 0xFB, 0xFF)
                };
                let card_border = if dark_mode {
                    Color32::from_rgb(0x4A, 0x52, 0x88)
                } else {
                    Color32::from_rgb(0x92, 0x9A, 0xC2)
                };

                if card_t < 0.78 {
                    let cur_w = (card_w * card_scale).max(20.0);
                    let r = Rect::from_min_size(
                        Pos2::new(card_left, card_top),
                        Vec2::new(cur_w, card_h),
                    );
                    let cr = CornerRadius::same(14);
                    ui.painter().rect_filled(r, cr, card_bg);
                    ui.painter().rect_stroke(
                        r,
                        cr,
                        Stroke::new(1.4_f32, card_border),
                        egui::StrokeKind::Inside,
                    );
                } else {
                    let file_count = state.paths.len();
                    match state.rendered_sheet {
                        PouchSheet::ImageDiet => {
                            let mut img_cfg = state.image_sheet_cfg;
                            let act = paint_overlay_image_diet_sheet(
                                ui,
                                Pos2::new(card_left, card_top),
                                file_count,
                                &mut img_cfg,
                                state.exif_audit,
                                &palette,
                                accent_a,
                                dark_mode,
                                lang,
                            );
                            state.image_sheet_cfg = img_cfg;
                            if act.start_optimize {
                                state.image_diet = img_cfg;
                                state.active_sheet = PouchSheet::None;
                                emit_action(
                                    ctx,
                                    tx,
                                    OverlayAction::OptimizeImages {
                                        paths: state.paths.clone(),
                                        opts: img_cfg,
                                    },
                                );
                            } else if act.close {
                                state.active_sheet = PouchSheet::None;
                                state.phys.poke();
                                state.phys.spawn_droplets(5, true, mood);
                            }
                        }
                        PouchSheet::Compress | PouchSheet::None => {
                            let mut cfg = state.sheet_cfg;
                            let mut clean_preset = state.clean_preset;
                            let act = paint_overlay_compress_sheet(
                                ui,
                                Pos2::new(card_left, card_top),
                                file_count,
                                &mut cfg,
                                &mut clean_preset,
                                &palette,
                                accent_a,
                                dark_mode,
                                lang,
                            );
                            state.sheet_cfg = cfg;
                            if clean_preset != state.clean_preset {
                                state.clean_preset = clean_preset;
                                emit_action(ctx, tx, OverlayAction::SetCleanPreset(clean_preset));
                            }
                            if act.save_default {
                                state.quick_compress = cfg;
                                state.phys.poke();
                                emit_action(ctx, tx, OverlayAction::SaveQuickCompress(cfg));
                            }
                            if act.start_compress {
                                state.active_sheet = PouchSheet::None;
                                emit_action(
                                    ctx,
                                    tx,
                                    OverlayAction::CompressWithConfig {
                                        paths: state.paths.clone(),
                                        config: cfg,
                                    },
                                );
                            } else if act.open_advanced {
                                state.active_sheet = PouchSheet::None;
                                emit_action(
                                    ctx,
                                    tx,
                                    OverlayAction::OpenCompressInMain {
                                        paths: state.paths.clone(),
                                        config: cfg,
                                    },
                                );
                            } else if act.close {
                                state.active_sheet = PouchSheet::None;
                                state.phys.poke();
                                state.phys.spawn_droplets(5, true, mood);
                            }
                        }
                    }
                }

                // Opaque squishy jelly paw gripping the left edge of the options card
                let paw_bob = (state.phys.time_s() * 3.0).sin() * 1.8;
                let paw_center = Pos2::new(card_left - 2.0, base_center_y + 4.0 + paw_bob);
                let (c_primary, c_secondary, _) = mood_accent(mood);
                ui.painter().add(Shape::Ellipse(EllipseShape::filled(
                    paw_center,
                    Vec2::new(11.5 * card_scale.max(0.4), 9.5 * card_scale.max(0.4)),
                    lerp_color(c_primary, c_secondary, 0.45),
                )));
                ui.painter().add(Shape::Ellipse(EllipseShape::stroke(
                    paw_center,
                    Vec2::new(11.5 * card_scale.max(0.4), 9.5 * card_scale.max(0.4)),
                    Stroke::new(1.2_f32, lerp_color(c_secondary, Color32::WHITE, 0.45)),
                )));
                ui.painter().circle_filled(
                    paw_center + Vec2::new(-3.0, -3.0),
                    2.6 * card_scale.max(0.4),
                    lerp_color(c_secondary, Color32::WHITE, 0.72),
                );
            }

            // Overlay speech bubble & waving mini signboard when Mini Stage ad is active
            if let Some((content, stage_scale, _rem_frac, elapsed)) = ad_frame {
                let s_ui = tr(lang);
                let total_chars = content.speech.chars().count();
                let frac = (elapsed / 1.35).clamp(0.0, 1.0);
                let vis = ((total_chars as f32 * frac).ceil() as usize).max(1);
                let typed: String = content.speech.chars().take(vis).collect();
                paint_overlay_ad_props(
                    ui,
                    center,
                    metapy_center,
                    mood,
                    &state.phys,
                    &typed,
                    &content,
                    stage_scale,
                    dark_mode,
                    s_ui.ad_close_tooltip,
                    s_ui.ad_panel_tooltip,
                    tx,
                );
            }
        });

    let animating_sheet = state.sheet_anim > 0.0 && state.sheet_anim < 1.0;
    ctx.request_repaint_after(Duration::from_millis(
        if state.ad_started_at.is_some() || animating_sheet {
            16
        } else {
            32
        },
    ));
}

#[derive(Default)]
struct SheetActions {
    close: bool,
    save_default: bool,
    start_compress: bool,
    open_advanced: bool,
}

#[derive(Default)]
struct ImageSheetActions {
    close: bool,
    start_optimize: bool,
}

fn cycle_clean_preset(p: CleanExcludePreset) -> CleanExcludePreset {
    match p {
        CleanExcludePreset::None => CleanExcludePreset::OsJunk,
        CleanExcludePreset::OsJunk => CleanExcludePreset::DevClean,
        CleanExcludePreset::DevClean => CleanExcludePreset::None,
    }
}

fn cycle_jpeg_quality(q: u8) -> u8 {
    match q {
        0..=77 => 82,
        78..=86 => 90,
        87..=92 => 95,
        _ => 75,
    }
}

fn draw_sheet_chip(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    active: bool,
    primary: bool,
    accent: Color32,
    palette: &CleanroomPalette,
    font_size: f32,
) -> bool {
    let dark_mode = palette.variant == ThemeVariant::Dark;
    let resp = ui
        .allocate_rect(rect, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let (bg, border, fg, bw) = if primary {
        let base = if hovered {
            lerp_color(accent, Color32::WHITE, 0.14)
        } else {
            accent
        };
        let text_col = if dark_mode {
            Color32::from_rgb(0x0B, 0x0D, 0x1A)
        } else {
            Color32::WHITE
        };
        (base, base, text_col, 1.0_f32)
    } else if active {
        let fill = if dark_mode {
            Color32::from_rgb(0x28, 0x2E, 0x5C)
        } else {
            Color32::from_rgb(0xDF, 0xE6, 0xFF)
        };
        (fill, accent, palette.text_primary, 1.35_f32)
    } else if hovered {
        let fill = if dark_mode {
            Color32::from_rgb(0x23, 0x28, 0x4E)
        } else {
            Color32::from_rgb(0xE8, 0xEC, 0xFA)
        };
        let bd = if dark_mode {
            Color32::from_rgb(0x5B, 0x64, 0xA0)
        } else {
            Color32::from_rgb(0x88, 0x91, 0xBE)
        };
        (fill, bd, palette.text_primary, 1.2_f32)
    } else {
        let fill = if dark_mode {
            Color32::from_rgb(0x1C, 0x20, 0x40)
        } else {
            Color32::from_rgb(0xEE, 0xF1, 0xFB)
        };
        let bd = if dark_mode {
            Color32::from_rgb(0x41, 0x49, 0x7D)
        } else {
            Color32::from_rgb(0xA4, 0xAC, 0xCE)
        };
        (fill, bd, palette.text_muted, 1.1_f32)
    };
    let cr = CornerRadius::same(8);
    ui.painter().rect_filled(rect, cr, bg);
    ui.painter()
        .rect_stroke(rect, cr, Stroke::new(bw, border), egui::StrokeKind::Inside);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(font_size),
        fg,
    );
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
fn paint_overlay_compress_sheet(
    ui: &mut Ui,
    top_left: Pos2,
    file_count: usize,
    cfg: &mut QuickCompressConfig,
    clean_preset: &mut CleanExcludePreset,
    palette: &CleanroomPalette,
    accent: Color32,
    dark_mode: bool,
    lang: UiLanguage,
) -> SheetActions {
    let mut act = SheetActions::default();
    let s = tr(lang);
    let sheet_w = 304.0_f32;
    let sheet_h = 148.0_f32;
    let sheet_rect = Rect::from_min_size(top_left, Vec2::new(sheet_w, sheet_h));
    // Fully opaque card fill and border for crisp Windows `LWA_COLORKEY` rendering.
    let card_bg = if dark_mode {
        Color32::from_rgb(0x15, 0x18, 0x32)
    } else {
        Color32::from_rgb(0xFA, 0xFB, 0xFF)
    };
    let card_border = if dark_mode {
        Color32::from_rgb(0x4A, 0x52, 0x88)
    } else {
        Color32::from_rgb(0x92, 0x9A, 0xC2)
    };
    let cr = CornerRadius::same(14);
    ui.painter().rect_filled(sheet_rect, cr, card_bg);
    ui.painter().rect_stroke(
        sheet_rect,
        cr,
        Stroke::new(1.4_f32, card_border),
        egui::StrokeKind::Inside,
    );

    let left = sheet_rect.left() + 10.0;
    let inner_w = sheet_w - 20.0;
    let top = sheet_rect.top();

    // Row 0: Back (`←`) + Header + count chip + current preset badge + close `×`
    let back_rect = Rect::from_min_size(Pos2::new(left, top + 6.0), Vec2::new(22.0, 18.0));
    if draw_sheet_chip(ui, back_rect, "←", false, false, accent, palette, 10.5) {
        act.close = true;
    }
    ui.painter().text(
        Pos2::new(back_rect.right() + 6.0, top + 15.0),
        Align2::LEFT_CENTER,
        s.ov_compress_options,
        FontId::proportional(11.0),
        palette.text_primary,
    );
    let count_rect = Rect::from_min_size(
        Pos2::new(back_rect.right() + 60.0, top + 7.0),
        Vec2::new(34.0, 16.0),
    );
    ui.painter().rect_filled(
        count_rect,
        CornerRadius::same(8),
        if dark_mode {
            Color32::from_rgb(0x1C, 0x20, 0x40)
        } else {
            Color32::from_rgb(0xEE, 0xF1, 0xFB)
        },
    );
    ui.painter().text(
        count_rect.center(),
        Align2::CENTER_CENTER,
        crate::i18n::fmt_count_short(lang, file_count),
        FontId::proportional(9.5),
        palette.text_muted,
    );
    let badge_text = cfg.summary_badge(s);
    let badge_rect = Rect::from_min_size(
        Pos2::new(count_rect.right() + 5.0, top + 7.0),
        Vec2::new(82.0, 16.0),
    );
    ui.painter().rect_filled(
        badge_rect,
        CornerRadius::same(8),
        if dark_mode {
            Color32::from_rgb(0x23, 0x28, 0x50)
        } else {
            Color32::from_rgb(0xE3, 0xE8, 0xFB)
        },
    );
    ui.painter().text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        badge_text,
        FontId::proportional(9.3),
        accent,
    );
    let close_rect = Rect::from_center_size(
        Pos2::new(sheet_rect.right() - 16.0, top + 15.0),
        Vec2::splat(18.0),
    );
    let close_resp = ui
        .allocate_rect(close_rect, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().text(
        close_rect.center(),
        Align2::CENTER_CENTER,
        "×",
        FontId::proportional(13.0),
        if close_resp.hovered() {
            palette.text_primary
        } else {
            palette.text_muted
        },
    );
    if close_resp.clicked() {
        act.close = true;
    }

    // Row 1: Format selector (MPCH / ZIP / 7Z)
    let gap = 6.0_f32;
    let fmt_w = (inner_w - gap * 2.0) / 3.0;
    for (i, &fmt) in QuickCompressFormat::ALL.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(left + i as f32 * (fmt_w + gap), top + 32.0),
            Vec2::new(fmt_w, 23.0),
        );
        if draw_sheet_chip(
            ui,
            r,
            fmt.label(),
            cfg.format == fmt,
            false,
            accent,
            palette,
            10.2,
        ) {
            cfg.format = fmt;
        }
    }

    // Row 2: Compression level selector (저장 / 빠름 / 표준 / 최대)
    let lvl_w = (inner_w - gap * 3.0) / 4.0;
    for (i, &lvl) in QuickCompressLevel::ALL.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(left + i as f32 * (lvl_w + gap), top + 60.0),
            Vec2::new(lvl_w, 23.0),
        );
        if draw_sheet_chip(
            ui,
            r,
            lvl.label(s),
            cfg.level == lvl,
            false,
            accent,
            palette,
            10.0,
        ) {
            cfg.level = lvl;
        }
    }

    // Row 3: Toggles + Clean Preset cycle chip + Save Default button
    let skip_label = if cfg.skip_incompressible {
        format!("✓ {}", s.opt_skip_incomp)
    } else {
        s.opt_skip_incomp.to_owned()
    };
    let skip_rect = Rect::from_min_size(Pos2::new(left, top + 88.0), Vec2::new(92.0, 22.0));
    if draw_sheet_chip(
        ui,
        skip_rect,
        &skip_label,
        cfg.skip_incompressible,
        false,
        accent,
        palette,
        9.0,
    ) {
        cfg.skip_incompressible = !cfg.skip_incompressible;
    }

    let mut next_x = skip_rect.right() + 4.0;
    if cfg.format == QuickCompressFormat::Mpch {
        let align_label = if cfg.align_4k { "✓ 4K" } else { "4K" };
        let align_rect = Rect::from_min_size(Pos2::new(next_x, top + 88.0), Vec2::new(42.0, 22.0));
        if draw_sheet_chip(
            ui,
            align_rect,
            align_label,
            cfg.align_4k,
            false,
            accent,
            palette,
            9.0,
        ) {
            cfg.align_4k = !cfg.align_4k;
        }
        next_x = align_rect.right() + 4.0;
    }

    let save_w = 64.0_f32;
    let save_left = sheet_rect.right() - 10.0 - save_w;
    let clean_w = (save_left - 4.0 - next_x).clamp(48.0, 118.0);
    let clean_label = format!("✦ {}", clean_preset_short(*clean_preset, s));
    let clean_rect = Rect::from_min_size(Pos2::new(next_x, top + 88.0), Vec2::new(clean_w, 22.0));
    if draw_sheet_chip(
        ui,
        clean_rect,
        &clean_label,
        *clean_preset != CleanExcludePreset::None,
        false,
        accent,
        palette,
        9.0,
    ) {
        *clean_preset = cycle_clean_preset(*clean_preset);
    }

    let save_rect = Rect::from_min_size(Pos2::new(save_left, top + 88.0), Vec2::new(save_w, 22.0));
    if draw_sheet_chip(
        ui,
        save_rect,
        s.ov_sheet_save_default,
        false,
        false,
        accent,
        palette,
        9.0,
    ) {
        act.save_default = true;
    }

    // Row 4: Primary action (압축 시작) + Secondary (상세·암호)
    let start_rect = Rect::from_min_size(Pos2::new(left, top + 115.0), Vec2::new(158.0, 25.0));
    if draw_sheet_chip(
        ui,
        start_rect,
        s.ov_sheet_start,
        true,
        true,
        accent,
        palette,
        10.6,
    ) {
        act.start_compress = true;
    }
    let adv_rect = Rect::from_min_size(
        Pos2::new(start_rect.right() + 6.0, top + 115.0),
        Vec2::new(inner_w - 164.0, 25.0),
    );
    if draw_sheet_chip(
        ui,
        adv_rect,
        s.ov_sheet_advanced,
        false,
        false,
        accent,
        palette,
        10.0,
    ) {
        act.open_advanced = true;
    }

    act
}

#[allow(clippy::too_many_arguments)]
fn paint_overlay_image_diet_sheet(
    ui: &mut Ui,
    top_left: Pos2,
    file_count: usize,
    opts: &mut ImageDietOptions,
    exif_audit: ExifPrivacyAudit,
    palette: &CleanroomPalette,
    accent: Color32,
    dark_mode: bool,
    lang: UiLanguage,
) -> ImageSheetActions {
    let mut act = ImageSheetActions::default();
    let s = tr(lang);
    let sheet_w = 304.0_f32;
    let sheet_h = 148.0_f32;
    let sheet_rect = Rect::from_min_size(top_left, Vec2::new(sheet_w, sheet_h));
    // Fully opaque card fill and border for crisp Windows `LWA_COLORKEY` rendering.
    let card_bg = if dark_mode {
        Color32::from_rgb(0x15, 0x18, 0x32)
    } else {
        Color32::from_rgb(0xFA, 0xFB, 0xFF)
    };
    let card_border = if dark_mode {
        Color32::from_rgb(0x4A, 0x52, 0x88)
    } else {
        Color32::from_rgb(0x92, 0x9A, 0xC2)
    };
    let cr = CornerRadius::same(14);
    ui.painter().rect_filled(sheet_rect, cr, card_bg);
    ui.painter().rect_stroke(
        sheet_rect,
        cr,
        Stroke::new(1.4_f32, card_border),
        egui::StrokeKind::Inside,
    );

    let left = sheet_rect.left() + 10.0;
    let inner_w = sheet_w - 20.0;
    let top = sheet_rect.top();

    // Row 0: Back (`←`) + Title + count chip + quality badge + close `×`
    let back_rect = Rect::from_min_size(Pos2::new(left, top + 6.0), Vec2::new(22.0, 18.0));
    if draw_sheet_chip(ui, back_rect, "←", false, false, accent, palette, 10.5) {
        act.close = true;
    }
    ui.painter().text(
        Pos2::new(back_rect.right() + 6.0, top + 15.0),
        Align2::LEFT_CENTER,
        s.img_diet_title,
        FontId::proportional(11.0),
        palette.text_primary,
    );
    let count_rect = Rect::from_min_size(
        Pos2::new(sheet_rect.right() - 10.0 - 18.0 - 4.0 - 34.0, top + 7.0),
        Vec2::new(34.0, 16.0),
    );
    if let Some(exif_txt) = crate::i18n::fmt_exif_badge(
        lang,
        exif_audit.gps_files,
        exif_audit.camera_files,
        exif_audit.datetime_files,
    ) {
        let fg = if exif_audit.gps_files > 0 {
            palette.warning
        } else {
            accent
        };
        let bg = if dark_mode {
            Color32::from_rgb(0x2F, 0x24, 0x16)
        } else {
            Color32::from_rgb(0xFE, 0xF3, 0xC7)
        };
        let bd = if exif_audit.gps_files > 0 {
            palette.warning
        } else {
            card_border
        };
        let galley = ui
            .painter()
            .layout_no_wrap(exif_txt, FontId::proportional(8.8), fg);
        let max_w = (count_rect.left() - 4.0 - (back_rect.right() + 74.0)).max(36.0);
        let pill_w = (galley.size().x + 10.0).min(max_w);
        let pill_rect = Rect::from_min_size(
            Pos2::new(count_rect.left() - 4.0 - pill_w, top + 7.0),
            Vec2::new(pill_w, 16.0),
        );
        ui.painter()
            .rect_filled(pill_rect, CornerRadius::same(8), bg);
        ui.painter().rect_stroke(
            pill_rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, bd),
            egui::StrokeKind::Inside,
        );
        ui.painter().with_clip_rect(pill_rect.shrink(1.0)).galley(
            Pos2::new(
                pill_rect.center().x - galley.size().x * 0.5,
                pill_rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            fg,
        );
    }
    ui.painter().rect_filled(
        count_rect,
        CornerRadius::same(8),
        if dark_mode {
            Color32::from_rgb(0x1C, 0x20, 0x40)
        } else {
            Color32::from_rgb(0xEE, 0xF1, 0xFB)
        },
    );
    ui.painter().text(
        count_rect.center(),
        Align2::CENTER_CENTER,
        crate::i18n::fmt_count_short(lang, file_count),
        FontId::proportional(9.5),
        palette.text_muted,
    );
    let close_rect = Rect::from_center_size(
        Pos2::new(sheet_rect.right() - 16.0, top + 15.0),
        Vec2::splat(18.0),
    );
    let close_resp = ui
        .allocate_rect(close_rect, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().text(
        close_rect.center(),
        Align2::CENTER_CENTER,
        "×",
        FontId::proportional(13.0),
        if close_resp.hovered() {
            palette.text_primary
        } else {
            palette.text_muted
        },
    );
    if close_resp.clicked() {
        act.close = true;
    }

    // Row 1: Format selector (자동 / JPEG / WebP / PNG)
    let gap = 6.0_f32;
    let fmt_w = (inner_w - gap * 3.0) / 4.0;
    let formats = [
        (ImageDietFormat::Auto, s.img_fmt_auto),
        (ImageDietFormat::Jpeg, "JPEG"),
        (ImageDietFormat::WebP, "WebP"),
        (ImageDietFormat::Png, "PNG"),
    ];
    for (i, (fmt, lbl)) in formats.into_iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(left + i as f32 * (fmt_w + gap), top + 32.0),
            Vec2::new(fmt_w, 23.0),
        );
        if draw_sheet_chip(ui, r, lbl, opts.format == fmt, false, accent, palette, 10.0) {
            opts.format = fmt;
        }
    }

    // Row 2: Max Dim selector (원본 / 2560 / 1920 / 1280)
    let dims = [
        (ImageMaxDim::Original, s.img_dim_orig),
        (ImageMaxDim::Px2560, "2560"),
        (ImageMaxDim::Px1920, "1920"),
        (ImageMaxDim::Px1280, "1280"),
    ];
    for (i, (dim, lbl)) in dims.into_iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(left + i as f32 * (fmt_w + gap), top + 60.0),
            Vec2::new(fmt_w, 23.0),
        );
        if draw_sheet_chip(ui, r, lbl, opts.max_dim == dim, false, accent, palette, 9.8) {
            opts.max_dim = dim;
        }
    }

    // Row 3: EXIF 제거 + (커지면 유지 when !strip_exif) + JPEG quality + overwrite (4-col grid)
    let show_q = matches!(opts.format, ImageDietFormat::Auto | ImageDietFormat::Jpeg);
    let show_keep = !opts.strip_exif;
    let exif_label = if opts.strip_exif {
        format!("✓ {}", s.img_strip_exif)
    } else {
        s.img_strip_exif.to_owned()
    };
    let exif_w = if show_keep { fmt_w } else { fmt_w * 2.0 + gap };
    let exif_rect = Rect::from_min_size(Pos2::new(left, top + 88.0), Vec2::new(exif_w, 22.0));
    if draw_sheet_chip(
        ui,
        exif_rect,
        &exif_label,
        opts.strip_exif,
        false,
        accent,
        palette,
        if show_keep { 8.6 } else { 9.4 },
    ) {
        opts.strip_exif = !opts.strip_exif;
    }

    let mut next_x = exif_rect.right() + gap;
    if show_keep {
        let keep_label = if opts.keep_original_if_larger {
            format!("✓ {}", s.img_keep_original)
        } else {
            s.img_keep_original.to_owned()
        };
        let keep_rect = Rect::from_min_size(Pos2::new(next_x, top + 88.0), Vec2::new(fmt_w, 22.0));
        if draw_sheet_chip(
            ui,
            keep_rect,
            &keep_label,
            opts.keep_original_if_larger,
            false,
            accent,
            palette,
            8.3,
        ) {
            opts.keep_original_if_larger = !opts.keep_original_if_larger;
        }
        next_x = keep_rect.right() + gap;
    }

    let ov_label = if opts.overwrite_original {
        format!("✓ {}", s.img_overwrite)
    } else {
        "_diet".to_owned()
    };
    let (ov_x, ov_w) = if show_q {
        let q_lbl = format!("Q{}", opts.quality);
        let q_rect = Rect::from_min_size(Pos2::new(next_x, top + 88.0), Vec2::new(fmt_w, 22.0));
        if draw_sheet_chip(ui, q_rect, &q_lbl, false, false, accent, palette, 9.4) {
            opts.quality = cycle_jpeg_quality(opts.quality);
        }
        (q_rect.right() + gap, fmt_w)
    } else {
        (next_x, (sheet_rect.right() - 10.0) - next_x)
    };
    let ov_rect = Rect::from_min_size(Pos2::new(ov_x, top + 88.0), Vec2::new(ov_w, 22.0));
    if draw_sheet_chip(
        ui,
        ov_rect,
        &ov_label,
        opts.overwrite_original,
        false,
        accent,
        palette,
        9.0,
    ) {
        opts.overwrite_original = !opts.overwrite_original;
    }

    // Row 4: Primary CTA (다이어트 시작)
    let start_rect = Rect::from_min_size(Pos2::new(left, top + 115.0), Vec2::new(inner_w, 25.0));
    if draw_sheet_chip(
        ui,
        start_rect,
        s.img_start,
        true,
        true,
        accent,
        palette,
        10.8,
    ) {
        act.start_optimize = true;
    }

    act
}

fn paint_mini_stage(
    painter: &Painter,
    stage_center: Pos2,
    scale: f32,
    remaining_frac: f32,
    time_s: f32,
    mood: JellyMood,
    dark_mode: bool,
) {
    let sc = scale.clamp(0.01, 1.15);
    let (accent_a, accent_b, _ring) = mood_accent(mood);
    let deck_rx = 94.0 * sc;
    let deck_ry = 17.0 * sc;

    // 3D curved velvet stage skirt (opaque non-black colors to prevent LWA_COLORKEY fringe)
    let skirt_fill = if dark_mode {
        Color32::from_rgb(0x1B, 0x1E, 0x3C)
    } else {
        Color32::from_rgb(0xD5, 0xDA, 0xF2)
    };
    let deck_fill = if dark_mode {
        Color32::from_rgb(0x28, 0x2E, 0x5C)
    } else {
        Color32::from_rgb(0xF5, 0xF6, 0xFF)
    };
    let spot_fill = if dark_mode {
        Color32::from_rgb(0x4C, 0x48, 0x86)
    } else {
        Color32::from_rgb(0xFE, 0xF3, 0xC7)
    };
    let rim_col = lerp_color(accent_a, accent_b, 0.45);

    painter.add(EllipseShape {
        center: Pos2::new(stage_center.x, stage_center.y + 9.0 * sc),
        radius: Vec2::new(deck_rx, deck_ry * 1.05),
        fill: skirt_fill,
        stroke: Stroke::new(1.2_f32, rim_col),
    });
    painter.add(EllipseShape {
        center: stage_center,
        radius: Vec2::new(deck_rx, deck_ry),
        fill: deck_fill,
        stroke: Stroke::new(1.7_f32, rim_col),
    });
    painter.add(EllipseShape::filled(
        Pos2::new(stage_center.x, stage_center.y - 1.5 * sc),
        Vec2::new(deck_rx * 0.62, deck_ry * 0.62),
        spot_fill,
    ));

    // Twinkling golden footlight bulbs along the front curved lip
    let bulbs = 7usize;
    for i in 0..bulbs {
        let t = -0.78 + (1.56 * i as f32 / (bulbs - 1) as f32);
        let bx = stage_center.x + t * deck_rx;
        let by = stage_center.y + (1.0 - t * t).max(0.0).sqrt() * deck_ry * 0.94;
        let pulse = 0.72 + (time_s * 6.0 + i as f32 * 0.9).sin() * 0.28;
        let glow_col = if dark_mode {
            Color32::from_rgb(0xFD, 0xE0, 0x47)
        } else {
            Color32::from_rgb(0xF5, 0x9E, 0x0B)
        };
        painter.circle_filled(Pos2::new(bx, by), (2.7 * sc * pulse).max(1.2), glow_col);
    }

    // Thin remaining-time countdown bar along the front apron of the Mini Stage
    let bar_w = 128.0 * sc;
    let bar_h = 4.0 * sc.max(0.5);
    let bar_rect = Rect::from_center_size(
        Pos2::new(stage_center.x, stage_center.y + 19.0 * sc),
        Vec2::new(bar_w, bar_h),
    );
    let track_col = if dark_mode {
        Color32::from_rgb(0x11, 0x13, 0x2A)
    } else {
        Color32::from_rgb(0xCB, 0xD2, 0xEC)
    };
    painter.rect_filled(bar_rect, CornerRadius::same(2), track_col);
    let fill_w = (bar_w * remaining_frac.clamp(0.0, 1.0)).max(0.0);
    if fill_w > 1.0 {
        let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_h));
        painter.rect_filled(fill_rect, CornerRadius::same(2), rim_col);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_overlay_ad_props(
    ui: &mut Ui,
    base_center: Pos2,
    metapy_center: Pos2,
    mood: JellyMood,
    phys: &MetapyPhysics,
    typed_speech: &str,
    content: &OverlayAdContent,
    stage_scale: f32,
    dark_mode: bool,
    close_tooltip: &str,
    panel_tooltip: &str,
    tx: &Sender<OverlayAction>,
) {
    let sc = stage_scale.clamp(0.05, 1.08);
    let (accent_a, accent_b, _ring) = mood_accent(mood);
    let rim_col = lerp_color(accent_a, accent_b, 0.45);
    let text_col = if dark_mode {
        Color32::from_rgb(0xF8, 0xFA, 0xFC)
    } else {
        Color32::from_rgb(0x1E, 0x1B, 0x2E)
    };

    // --- A. Floating opaque frosted speech bubble cleanly ABOVE radial icons ---
    let bob = (phys.time_s() * 3.0).sin() * 1.8;
    let galley = ui.painter().layout(
        typed_speech.to_owned(),
        FontId::proportional(11.4),
        text_col,
        290.0,
    );
    let bw = (galley.size().x + 38.0).clamp(130.0, 348.0);
    let bh = (galley.size().y + 12.0).max(28.0);
    let bubble_rect = Rect::from_center_size(
        Pos2::new(base_center.x, 22.0 + bob),
        Vec2::new(bw * sc, bh * sc),
    );
    let bubble_bg = if dark_mode {
        Color32::from_rgb(0x18, 0x1B, 0x36)
    } else {
        Color32::from_rgb(0xFF, 0xFF, 0xFF)
    };
    let close_c = Pos2::new(bubble_rect.right() - 12.0, bubble_rect.center().y);
    let close_r = ui
        .interact(
            Rect::from_center_size(close_c, Vec2::splat(16.0)),
            ui.id().with("ov_ad_close"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(close_tooltip);
    let bubble_r = ui.interact(bubble_rect, ui.id().with("ov_ad_bubble"), Sense::click());
    if close_r.clicked() || bubble_r.secondary_clicked() {
        emit_action(ui.ctx(), tx, OverlayAction::DismissAd);
        return;
    }

    let painter = ui.painter();
    let cr = CornerRadius::same(13);
    painter.rect_filled(bubble_rect, cr, bubble_bg);
    painter.rect_stroke(
        bubble_rect,
        cr,
        Stroke::new(1.3_f32, rim_col),
        egui::StrokeKind::Inside,
    );
    let tail_l = Pos2::new(base_center.x - 5.5, bubble_rect.bottom() - 1.0);
    let tail_r = Pos2::new(base_center.x + 5.5, bubble_rect.bottom() - 1.0);
    let tail_tip = Pos2::new(base_center.x, bubble_rect.bottom() + 6.5 * sc);
    painter.add(Shape::convex_polygon(
        vec![tail_l, tail_r, tail_tip],
        bubble_bg,
        Stroke::NONE,
    ));
    painter.line_segment([tail_l, tail_tip], Stroke::new(1.3_f32, rim_col));
    painter.line_segment([tail_r, tail_tip], Stroke::new(1.3_f32, rim_col));

    if sc > 0.55 {
        let text_area_w = bubble_rect.width() - 20.0;
        let text_pos = Pos2::new(
            bubble_rect.left() + (text_area_w - galley.size().x) * 0.5 + 2.0,
            bubble_rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, text_col);
        let close_col = if close_r.hovered() {
            text_col
        } else if dark_mode {
            Color32::from_rgb(0x94, 0xA3, 0xB8)
        } else {
            Color32::from_rgb(0x64, 0x74, 0x8B)
        };
        let xs = Stroke::new(1.2_f32, close_col);
        painter.line_segment(
            [
                close_c + Vec2::new(-3.0, -3.0),
                close_c + Vec2::new(3.0, 3.0),
            ],
            xs,
        );
        painter.line_segment(
            [
                close_c + Vec2::new(-3.0, 3.0),
                close_c + Vec2::new(3.0, -3.0),
            ],
            xs,
        );
    }

    // --- B. Waving mini signboard ("판넬") + squishy jelly paw on lower-right ---
    let hand_pos = Pos2::new(metapy_center.x + 48.0 * sc, metapy_center.y + 12.0 * sc);
    let wave_angle = 0.14 + (phys.time_s() * 5.2).sin() * 0.10;
    let right_dir = Vec2::new(wave_angle.cos(), wave_angle.sin());
    let down_dir = Vec2::new(-wave_angle.sin(), wave_angle.cos());
    let up_dir = -down_dir;

    let board_w = 82.0 * sc;
    let board_h = 46.0 * sc;
    let stick_bottom = hand_pos - right_dir * 8.0 * sc;
    let stick_top = hand_pos + right_dir * 32.0 * sc + up_dir * 6.0 * sc;
    let board_center = stick_top + right_dir * (board_w * 0.42);

    let panel_r = ui
        .interact(
            Rect::from_center_size(board_center, Vec2::new(board_w + 8.0, board_h + 8.0)),
            ui.id().with("ov_ad_panel"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(panel_tooltip);
    if panel_r.secondary_clicked() {
        emit_action(ui.ctx(), tx, OverlayAction::DismissAd);
        return;
    }
    if panel_r.clicked() {
        emit_action(
            ui.ctx(),
            tx,
            OverlayAction::OpenSponsorUrl(content.url.clone()),
        );
        return;
    }

    let painter = ui.painter();
    painter.line_segment(
        [stick_bottom, stick_top],
        Stroke::new(4.4_f32, Color32::from_rgb(0x8B, 0x5A, 0x3C)),
    );
    painter.line_segment(
        [stick_bottom, stick_top],
        Stroke::new(2.2_f32, Color32::from_rgb(0xD9, 0xA7, 0x7A)),
    );

    let board_bg = if dark_mode {
        if panel_r.hovered() {
            Color32::from_rgb(0x28, 0x2E, 0x58)
        } else {
            Color32::from_rgb(0x1B, 0x1E, 0x38)
        }
    } else if panel_r.hovered() {
        Color32::from_rgb(0xEE, 0xF2, 0xFF)
    } else {
        Color32::from_rgb(0xFF, 0xFD, 0xF9)
    };
    let board_pts =
        rotated_rounded_rect_pts(board_center, right_dir, down_dir, board_w, board_h, 8.0);
    painter.add(Shape::convex_polygon(
        board_pts,
        board_bg,
        Stroke::new(1.7_f32, rim_col),
    ));

    let strip_pts = rotated_rounded_rect_pts(
        board_center + down_dir * (-board_h * 0.5 + 5.0 * sc),
        right_dir,
        down_dir,
        (board_w - 14.0 * sc).max(8.0),
        3.5 * sc,
        1.5,
    );
    painter.add(Shape::convex_polygon(strip_pts, rim_col, Stroke::NONE));

    if sc > 0.55 {
        let sub_g =
            painter.layout_no_wrap(content.panel_sub.clone(), FontId::monospace(7.5), accent_a);
        let sub_pos = board_center
            + right_dir * (-sub_g.size().x * 0.5)
            + down_dir * (-6.5 - sub_g.size().y * 0.5);
        let mut sub_s = egui::epaint::TextShape::new(sub_pos, sub_g, accent_a);
        sub_s.angle = wave_angle;
        painter.add(Shape::Text(sub_s));

        let title_col = if dark_mode {
            Color32::WHITE
        } else {
            Color32::from_rgb(0x22, 0x1A, 0x33)
        };
        let title_g = painter.layout_no_wrap(
            content.panel_title.clone(),
            FontId::proportional(11.8),
            title_col,
        );
        let title_pos = board_center
            + right_dir * (-title_g.size().x * 0.5)
            + down_dir * (8.5 - title_g.size().y * 0.5);
        let mut title_s = egui::epaint::TextShape::new(title_pos, title_g, title_col);
        title_s.angle = wave_angle;
        painter.add(Shape::Text(title_s));

        let sp = 0.72 + (phys.time_s() * 4.5).sin() * 0.28;
        paint_four_point_sparkle(
            painter,
            board_center + right_dir * (board_w * 0.5 + 3.0) + down_dir * (-board_h * 0.5 + 1.0),
            5.2 * sp,
            Color32::from_rgb(0xFD, 0xE0, 0x47),
        );
    }

    // Squishy jelly arm & paw gripping ON TOP of the stick
    let (c1, c2, _c3, _c4) = phys.colors();
    painter.add(EllipseShape::filled(
        Pos2::new(metapy_center.x + 36.0 * sc, metapy_center.y + 12.0 * sc),
        Vec2::new(14.0 * sc, 5.5 * sc),
        rgb_f32_to_color32(lerp_rgb(c1, c2, 0.5), 255),
    ));
    painter.add(EllipseShape {
        center: hand_pos,
        radius: Vec2::new(7.5 * sc, 6.2 * sc),
        fill: rgb_f32_to_color32(c2, 255),
        stroke: Stroke::new(1.1_f32, rgb_f32_to_color32(c1, 255)),
    });
    painter.circle_filled(hand_pos + Vec2::new(-2.0, -2.0), 1.7 * sc, Color32::WHITE);
}

fn emit_action(ctx: &egui::Context, tx: &Sender<OverlayAction>, action: OverlayAction) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "main UI receiver may close during exit"
    )]
    let _ = tx.send(action);
    ctx.request_repaint_of(egui::ViewportId::ROOT);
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
        RadialKind::ArchiveDiff => {
            let left_box = Rect::from_center_size(c + Vec2::new(-3.2, -1.5), Vec2::new(8.5, 10.0));
            let right_box = Rect::from_center_size(c + Vec2::new(3.2, 1.5), Vec2::new(8.5, 10.0));
            painter.rect_stroke(left_box, CornerRadius::same(1), s, egui::StrokeKind::Inside);
            painter.rect_stroke(
                right_box,
                CornerRadius::same(1),
                s,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([c + Vec2::new(-5.5, -2.0), c + Vec2::new(-1.0, -2.0)], s);
            painter.line_segment([c + Vec2::new(1.0, 1.5), c + Vec2::new(5.5, 1.5)], s);
            painter.line_segment([c + Vec2::new(3.2, -0.7), c + Vec2::new(3.2, 3.7)], s);
        }
        RadialKind::ImageDiet => {
            let frame = Rect::from_center_size(c, Vec2::new(14.0, 11.5));
            painter.rect_stroke(frame, CornerRadius::same(2), s, egui::StrokeKind::Inside);
            painter.circle_stroke(c + Vec2::new(-3.2, -2.2), 1.5, s);
            let mtn = vec![
                c + Vec2::new(-5.5, 4.0),
                c + Vec2::new(-1.0, -0.5),
                c + Vec2::new(1.8, 2.2),
                c + Vec2::new(4.0, 0.2),
                c + Vec2::new(5.8, 4.0),
            ];
            painter.add(egui::Shape::line(mtn, s));
        }
        RadialKind::QuickCompress => {
            // Crisp lightning bolt indicating instant pre-configured Quick Compress
            let pts = vec![
                c + Vec2::new(1.5, -7.5),
                c + Vec2::new(-5.0, 0.8),
                c + Vec2::new(-0.2, 0.8),
                c + Vec2::new(-1.5, 7.5),
                c + Vec2::new(5.0, -0.8),
                c + Vec2::new(0.2, -0.8),
                c + Vec2::new(1.5, -7.5),
            ];
            painter.add(egui::Shape::line(pts, s));
        }
        RadialKind::CompressOptions => {
            // Archive box + mini slider bars for options sheet
            let box_r = Rect::from_center_size(c + Vec2::new(-1.5, -1.0), Vec2::new(11.0, 10.0));
            painter.rect_stroke(box_r, CornerRadius::same(2), s, egui::StrokeKind::Inside);
            painter.line_segment([c + Vec2::new(-7.0, -2.5), c + Vec2::new(4.0, -2.5)], s);
            painter.line_segment([c + Vec2::new(-1.5, -2.5), c + Vec2::new(-1.5, 2.5)], s);
            painter.line_segment([c + Vec2::new(2.5, 5.5), c + Vec2::new(8.0, 5.5)], s);
            painter.circle_filled(c + Vec2::new(5.2, 5.5), 1.6, col);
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
            true,
            false,
        );
        let pages = paginate_actions(&actions);
        assert!(pages.len() >= 2);
        assert!(pages[0].contains(&RadialKind::QuickCompress));
        assert!(pages[0].contains(&RadialKind::CompressOptions));
        assert!(!pages[0].contains(&RadialKind::Delete));
        assert!(pages[1].contains(&RadialKind::Delete));
    }

    #[test]
    fn two_archives_and_images_show_expected_page_zero_actions() {
        let dir = std::env::temp_dir().join(format!("metapouch_ov_actions_{}", std::process::id()));
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let a_zip = dir.join("a.zip");
        let b_zip = dir.join("b.zip");
        let img1 = dir.join("one.png");
        let img2 = dir.join("two.jpg");
        assert!(std::fs::write(&a_zip, b"a").is_ok());
        assert!(std::fs::write(&b_zip, b"b").is_ok());
        assert!(std::fs::write(&img1, b"i1").is_ok());
        assert!(std::fs::write(&img2, b"i2").is_ok());

        let arc_actions = build_actions(&[a_zip, b_zip], true, false, true, false);
        let arc_pages = paginate_actions(&arc_actions);
        assert!(arc_pages[0].contains(&RadialKind::ArchiveDiff));

        let img_actions = build_actions(&[img1.clone(), img2], true, false, true, false);
        let img_pages = paginate_actions(&img_actions);
        assert!(img_pages[0].contains(&RadialKind::ImageDiet));

        // Single image shows ImageDiet only when normal_file_popup is enabled.
        let single_off = build_actions(std::slice::from_ref(&img1), true, false, true, false);
        assert!(!single_off.contains(&RadialKind::ImageDiet));
        let single_on = build_actions(std::slice::from_ref(&img1), true, false, true, true);
        assert!(single_on.contains(&RadialKind::ImageDiet));

        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }

    #[test]
    fn compress_sheet_opens_and_resets_on_selection_change() {
        let mut settings = MetaPouchSettings::default();
        settings.quick_compress.format = QuickCompressFormat::Zip;
        settings.quick_compress.level = QuickCompressLevel::Max;
        let mut ov = OverlayState::new(settings.mood, settings.dark_mode, UiLanguage::Ko, None);

        ov.update_selection(
            vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")],
            (100.0, 100.0),
            (0.0, 0.0, 1920.0, 1080.0),
            false,
            &settings,
        );
        ov.open_compress_sheet(&settings);
        {
            let s = ov.shared.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(s.active_sheet, PouchSheet::Compress);
            assert_eq!(s.sheet_anim, 1.0);
            assert_eq!(s.sheet_cfg.format, QuickCompressFormat::Zip);
            assert_eq!(s.sheet_cfg.level, QuickCompressLevel::Max);
        }

        ov.open_image_diet_sheet(&settings);
        {
            let s = ov.shared.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(s.active_sheet, PouchSheet::ImageDiet);
            assert_eq!(s.sheet_anim, 1.0);
        }

        // Changing selection folds the sheet cleanly
        ov.update_selection(
            vec![PathBuf::from("c.txt"), PathBuf::from("d.txt")],
            (100.0, 100.0),
            (0.0, 0.0, 1920.0, 1080.0),
            false,
            &settings,
        );
        {
            let s = ov.shared.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(s.active_sheet, PouchSheet::None);
            assert_eq!(s.sheet_anim, 0.0);
        }
    }

    #[test]
    fn ad_stage_triggers_clears_and_respects_cap() {
        let settings = MetaPouchSettings::default();
        let mut ov = OverlayState::new(settings.mood, settings.dark_mode, UiLanguage::Ko, None);
        assert!(!ov.is_ad_stage_active());

        ov.trigger_ad_stage(
            OverlayAdContent {
                speech: "hello".to_owned(),
                panel_title: "Sponsor".to_owned(),
                panel_sub: "AD".to_owned(),
                url: "https://github.com/jaon13/MetaPouch-Public/issues".to_owned(),
            },
            30.0,
        );
        assert!(ov.is_ad_stage_active());
        assert_eq!(
            ov.shared.lock().map(|s| s.ad_duration_secs).unwrap_or(0.0),
            15.0
        );

        ov.clear_ad_stage();
        assert!(!ov.is_ad_stage_active());
    }

    #[test]
    fn hide_clears_visible_and_preserves_viewport_open_until_closed() {
        let settings = MetaPouchSettings::default();
        let mut ov = OverlayState::new(settings.mood, settings.dark_mode, UiLanguage::Ko, None);
        assert!(!ov.viewport_open);

        ov.update_selection(
            vec![PathBuf::from("sample.zip")],
            (100.0, 100.0),
            (0.0, 0.0, 1920.0, 1080.0),
            false,
            &settings,
        );
        ov.viewport_open = true;
        assert!(ov.visible);

        ov.hide();
        assert!(!ov.visible);
        assert!(ov.viewport_open);

        let ctx = egui::Context::default();
        ov.close_viewport_if_needed(&ctx);
        assert!(!ov.viewport_open);
    }
}
