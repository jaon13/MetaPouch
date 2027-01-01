//! MetaPouch Phase 2: Context-Pure Metapy Jelly Glass main UI shell.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};
use fastarc_core::{
    ArchiveDiffReport, ArchiveInfo, CancelToken, CipherId, CleanExcludePreset, CodecId,
    CompressOptions, DecryptCredentials, DiffStatus, EncryptionConfig, EntryMeta, EntryTextDiff,
    ExcludeDryRunSummary, ExtractOptions, FormatId, TextDiffLineKind, format_unified_text_diff,
};
use zeroize::Zeroize;

use crate::app_log;
use crate::assistant::overlay::{OverlayAction, OverlayAdContent, OverlayState};
use crate::assistant::pocket::{
    load_pocket, pocket_out_copy, pocket_out_move, save_pocket, unique_dest_path,
};
use crate::assistant::{
    AssistantEvent, AssistantHandle, ContextCommand, is_packaged_msix, push_mcp_inbox,
};
use crate::components::hex_viewer::{EntryPreview, InspectorTab, show_inspector};
use crate::components::metapy_jelly::{
    MetapyAdProps, MetapyGlRenderer, MetapyPhysics, MetapyVisualState, paint_metapy_ad_props,
    paint_metapy_speech_bubble, show_metapy_widget,
};
use crate::components::quick_jump::{PaletteAction, ToastHost, ToastKind, show_quick_jump};
use crate::components::throughput_chart::ThroughputChart;
use crate::components::virtual_grid::{
    CategoryFilter, SortState, format_bytes, rebuild_view_indices, show_virtual_grid,
};
use crate::feed::{
    FeedSyncResult, RELEASES_URL, RemoteFeed, SPONSOR_INQUIRY_URL, STORE_DEEP_LINK,
    is_newer_version, is_safe_external_url, load_cached_feed, open_external_url, spawn_feed_sync,
};
use crate::fonts;
use crate::i18n::{
    LanguagePref, UiLanguage, clean_preset_label, fmt_ai_inbox_err, fmt_ai_inbox_sent,
    fmt_archive_stats, fmt_cipher_plain, fmt_compress_stats, fmt_count_short, fmt_delete_confirm,
    fmt_diff_headline, fmt_encrypt_ready, fmt_exclude_dry_run, fmt_exif_badge,
    fmt_finished_headline, fmt_finished_toast, fmt_img_diet_toast, fmt_items_ready,
    fmt_moved_to_trash, fmt_opened_headline, fmt_opened_toast, fmt_password_strength,
    fmt_patch_exported_toast, fmt_pocket_added, fmt_pocket_badge, fmt_pocket_out_done,
    fmt_quip_compress_done, fmt_quip_img_diet_done, fmt_trash_after_extract, fmt_update_badge, tr,
};
use crate::image_diet::{
    ExifPrivacyAudit, ImageDietFormat, ImageDietOptions, ImageLoupePreview, ImageMaxDim,
    audit_exif_privacy, is_supported_image_path,
};
use crate::settings::{
    AD_SHOW_DURATION_SECS, DEFAULT_AD_COOLDOWN_SECS, ExcludeProfile, JellyMood, MetaPouchSettings,
    QuickCompressConfig, QuickCompressFormat, QuickCompressLevel, parse_custom_excludes,
};
use crate::theme::{
    CleanroomPalette, ThemeVariant, apply_cleanroom_visuals, lerp_color, mood_accent,
    paint_gradient_pill,
};
use crate::worker::{WorkerBridge, WorkerEvent};

const PREVIEW_MAX_BYTES: usize = 64 * 1024;
const METAPY_SIZE: f32 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum AppMode {
    #[default]
    Archive,
    Compress,
    Diff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DiffFilter {
    #[default]
    All,
    Added,
    Removed,
    Modified,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ArchiveOp {
    #[default]
    Extract,
    Verify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ExtractTarget {
    #[default]
    Folder,
    Here,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CompressPreset {
    #[default]
    MpchZstd,
    Zip,
    SevenZ,
    Brotli,
    Lz4,
}

impl CompressPreset {
    const ALL: &[Self] = &[
        Self::MpchZstd,
        Self::Zip,
        Self::SevenZ,
        Self::Brotli,
        Self::Lz4,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::MpchZstd => "MPCH Zstd",
            Self::Zip => "ZIP",
            Self::SevenZ => "7Z",
            Self::Brotli => "Brotli",
            Self::Lz4 => "LZ4",
        }
    }

    const fn format(self) -> FormatId {
        match self {
            Self::Zip => FormatId::Zip,
            Self::SevenZ => FormatId::SevenZ,
            Self::MpchZstd | Self::Brotli | Self::Lz4 => FormatId::Mpch,
        }
    }

    const fn codec(self) -> CodecId {
        match self {
            Self::MpchZstd => CodecId::Zstd,
            Self::Zip => CodecId::Deflate,
            Self::SevenZ => CodecId::Xz,
            Self::Brotli => CodecId::Brotli,
            Self::Lz4 => CodecId::Lz4,
        }
    }

    const fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::MpchZstd | Self::Brotli | Self::Lz4 => "mpch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CompressLevel {
    Store,
    Fast,
    #[default]
    Normal,
    Max,
}

impl CompressLevel {
    const ALL: &[Self] = &[Self::Store, Self::Fast, Self::Normal, Self::Max];

    const fn label(self, s: &crate::i18n::Strings) -> &'static str {
        match self {
            Self::Store => s.lvl_store,
            Self::Fast => s.lvl_fast,
            Self::Normal => s.lvl_normal,
            Self::Max => s.lvl_max,
        }
    }

    const fn resolved_codec(self, preset: CompressPreset) -> CodecId {
        match self {
            Self::Store => CodecId::Store,
            Self::Fast | Self::Normal | Self::Max => preset.codec(),
        }
    }

    const fn codec_level(self, preset: CompressPreset) -> i32 {
        match (self, preset) {
            (Self::Store, _) => 0,
            (Self::Fast, CompressPreset::MpchZstd) => 1,
            (Self::Fast, CompressPreset::Zip) => 3,
            (Self::Fast, CompressPreset::SevenZ) => 2,
            (Self::Fast, CompressPreset::Brotli) => 2,
            (Self::Fast, CompressPreset::Lz4) => 1,
            (Self::Normal, CompressPreset::MpchZstd) => 9,
            (Self::Normal, CompressPreset::Zip) => 6,
            (Self::Normal, CompressPreset::SevenZ) => 5,
            (Self::Normal, CompressPreset::Brotli) => 6,
            (Self::Normal, CompressPreset::Lz4) => 1,
            (Self::Max, CompressPreset::MpchZstd) => 16,
            (Self::Max, CompressPreset::Zip) => 9,
            (Self::Max, CompressPreset::SevenZ) => 7,
            (Self::Max, CompressPreset::Brotli) => 9,
            (Self::Max, CompressPreset::Lz4) => 1,
        }
    }

    const fn chunk_size(self) -> usize {
        match self {
            Self::Store | Self::Fast => 2 * 1024 * 1024,
            Self::Normal => 4 * 1024 * 1024,
            Self::Max => 8 * 1024 * 1024,
        }
    }
}

const THREAD_CHOICES: &[usize] = &[0, 2, 4, 8];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CompressCipherChoice {
    #[default]
    Aes256Gcm,
    XChaCha20Poly1305,
    WinZipAes256,
    SevenZAes256,
}

impl CompressCipherChoice {
    const ALL: &[Self] = &[
        Self::Aes256Gcm,
        Self::XChaCha20Poly1305,
        Self::WinZipAes256,
        Self::SevenZAes256,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Aes256Gcm => "AES-256-GCM + Argon2id (.mpch)",
            Self::XChaCha20Poly1305 => "XChaCha20-Poly1305 + Argon2id (.mpch)",
            Self::WinZipAes256 => "WinZip AES-256 AE-2 (.zip)",
            Self::SevenZAes256 => "7z AES-256 (.7z)",
        }
    }

    const fn cipher_id(self) -> CipherId {
        match self {
            Self::Aes256Gcm => CipherId::Aes256Gcm,
            Self::XChaCha20Poly1305 => CipherId::XChaCha20Poly1305,
            Self::WinZipAes256 => CipherId::WinZipAes256,
            Self::SevenZAes256 => CipherId::SevenZAes256,
        }
    }

    const fn requires_zip(self) -> bool {
        matches!(self, Self::WinZipAes256)
    }

    const fn requires_7z(self) -> bool {
        matches!(self, Self::SevenZAes256)
    }

    const fn supports_keyfile(self) -> bool {
        matches!(self, Self::Aes256Gcm | Self::XChaCha20Poly1305)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Compress,
    Extract,
    Verify,
    ImageDiet,
}

#[derive(Debug, Clone)]
enum PendingArchiveAction {
    Extract { filter: Option<Vec<String>> },
    Verify,
}

struct ActiveJob {
    kind: JobKind,
    label: String,
    cancel: CancelToken,
    files_done: u64,
    files_total: Option<u64>,
    current_entry: String,
}

struct DupCheckResult {
    path_a: PathBuf,
    path_b: PathBuf,
    identical: bool,
    bytes_a: u64,
    bytes_b: u64,
}

struct LoupeState {
    open: bool,
    path: Option<PathBuf>,
    paths: Vec<PathBuf>,
    opts: ImageDietOptions,
    split: f32,
    req_id: u64,
    loading: bool,
    error: Option<String>,
    preview: Option<ImageLoupePreview>,
    orig_tex: Option<egui::TextureHandle>,
    diet_tex: Option<egui::TextureHandle>,
    exif_audit: ExifPrivacyAudit,
    last_requested: Option<(PathBuf, ImageDietOptions)>,
    debounce_at: Option<Instant>,
}

impl Default for LoupeState {
    fn default() -> Self {
        Self {
            open: false,
            path: None,
            paths: Vec::new(),
            opts: ImageDietOptions::default(),
            split: 0.5,
            req_id: 0,
            loading: false,
            error: None,
            preview: None,
            orig_tex: None,
            diet_tex: None,
            exif_audit: ExifPrivacyAudit::default(),
            last_requested: None,
            debounce_at: None,
        }
    }
}

type ExcludeDryRunKey = (Vec<PathBuf>, CleanExcludePreset, bool, String);

struct CompressState {
    inputs: Vec<PathBuf>,
    cached_meta: HashMap<PathBuf, (bool, Option<u64>)>,
    total_cached_bytes: u64,
    preset: CompressPreset,
    level: CompressLevel,
    align_4k: bool,
    skip_incompressible: bool,
    threads_pref: usize,
    encrypt_on: bool,
    cipher: CompressCipherChoice,
    password: String,
    keyfile: Option<PathBuf>,
    show_pw: bool,
    dup_result: Option<DupCheckResult>,
}

impl Default for CompressState {
    fn default() -> Self {
        Self {
            inputs: Vec::new(),
            cached_meta: HashMap::new(),
            total_cached_bytes: 0,
            preset: CompressPreset::default(),
            level: CompressLevel::Normal,
            align_4k: false,
            skip_incompressible: true,
            threads_pref: 0,
            encrypt_on: false,
            cipher: CompressCipherChoice::default(),
            password: String::new(),
            keyfile: None,
            show_pw: false,
            dup_result: None,
        }
    }
}

impl CompressState {
    fn build_options(
        &self,
        preset: CompressPreset,
        clean_preset: CleanExcludePreset,
        respect_gitignore: bool,
        custom_excludes: Vec<String>,
        encryption: Option<EncryptionConfig>,
    ) -> CompressOptions {
        let format = preset.format();
        CompressOptions {
            format: Some(format),
            codec: Some(self.level.resolved_codec(preset)),
            level: Some(self.level.codec_level(preset)),
            threads: (self.threads_pref > 0).then_some(self.threads_pref),
            chunk_size: self.level.chunk_size(),
            align_4k: format == FormatId::Mpch && self.align_4k,
            skip_incompressible: self.skip_incompressible,
            clean_preset,
            respect_gitignore,
            custom_excludes,
            encryption,
            ..CompressOptions::default()
        }
    }

    fn push_input(&mut self, path: PathBuf) {
        if self.inputs.contains(&path) {
            return;
        }
        let is_dir = path.is_dir();
        let size = (!is_dir)
            .then(|| std::fs::metadata(&path).ok().map(|m| m.len()))
            .flatten();
        if let Some(bytes) = size {
            self.total_cached_bytes = self.total_cached_bytes.saturating_add(bytes);
        }
        self.cached_meta.insert(path.clone(), (is_dir, size));
        self.inputs.push(path);
    }

    fn remove_at(&mut self, idx: usize) {
        if idx >= self.inputs.len() {
            return;
        }
        let removed = self.inputs.remove(idx);
        if let Some((_, Some(bytes))) = self.cached_meta.remove(&removed) {
            self.total_cached_bytes = self.total_cached_bytes.saturating_sub(bytes);
        }
    }

    fn clear_inputs(&mut self) {
        self.inputs.clear();
        self.cached_meta.clear();
        self.total_cached_bytes = 0;
        self.dup_result = None;
    }

    fn meta_of(&self, path: &Path) -> (bool, Option<u64>) {
        self.cached_meta.get(path).copied().unwrap_or((false, None))
    }
}

/// Primary MetaPouch desktop application shell.
pub struct FastArcApp {
    settings: MetaPouchSettings,
    mode: AppMode,
    archive_op: ArchiveOp,
    extract_target: ExtractTarget,
    theme: ThemeVariant,
    worker: WorkerBridge,
    gl_renderer: Option<Arc<Mutex<MetapyGlRenderer>>>,
    metapy_phys: MetapyPhysics,
    metapy_rect: Option<Rect>,
    last_frame: Instant,
    is_hovering_drop: bool,
    open_req_id: u64,
    preview_req_id: u64,
    archive_path: Option<PathBuf>,
    archive_info: Option<ArchiveInfo>,
    entries: Vec<EntryMeta>,
    view_indices: Vec<usize>,
    filter_text: String,
    category: CategoryFilter,
    sort: SortState,
    selected_row: Option<usize>,
    checked_paths: HashSet<String>,
    preview: Option<EntryPreview>,
    inspector_tab: InspectorTab,
    locked: bool,
    unlocked_creds: Option<DecryptCredentials>,
    pending_unlock_creds: Option<DecryptCredentials>,
    unlock_password: String,
    unlock_keyfile: Option<PathBuf>,
    show_unlock_pw: bool,
    unlock_error: Option<String>,
    pending_archive_action: Option<PendingArchiveAction>,
    compress: CompressState,
    active_job: Option<ActiveJob>,
    status_headline: String,
    chart: ThroughputChart,
    live_mb_s: f64,
    done_until: Option<Instant>,
    last_verify_ok: Option<bool>,
    modules_popover_open: bool,
    pocket_popover_open: bool,
    quick_jump_open: bool,
    quick_jump_query: String,
    toasts: ToastHost,
    pending_open: Option<PathBuf>,
    pending_diff: Option<(PathBuf, PathBuf)>,
    pending_ctx_cmd: Option<ContextCommand>,
    diff_report: Option<ArchiveDiffReport>,
    diff_loading: bool,
    diff_pair: Option<(PathBuf, PathBuf)>,
    diff_filter: DiffFilter,
    diff_return_mode: AppMode,
    diff_text_req_id: u64,
    diff_selected_path: Option<String>,
    diff_text_loading: bool,
    diff_text: Option<EntryTextDiff>,
    diff_text_error: Option<String>,
    diff_auto_select_path: Option<String>,
    diff_search: String,
    diff_focus_search: bool,
    diff_hunk_idx: usize,
    diff_scroll_to_hunk: Option<usize>,
    exclude_dry_run_req_id: u64,
    exclude_dry_run_key: Option<ExcludeDryRunKey>,
    exclude_dry_run: Option<ExcludeDryRunSummary>,
    loupe: LoupeState,
    assistant: AssistantHandle,
    overlay: OverlayState,
    overlay_tx: Sender<OverlayAction>,
    overlay_rx: Receiver<OverlayAction>,
    tray_minimize_pending: bool,
    parked_in_tray: bool,
    saved_window_rect: Option<(i32, i32, i32, i32)>,
    allow_exit: bool,
    exit_requested_at: Option<Instant>,
    main_chrome_applied: bool,
    demo_mode: bool,
    cli_theme_override: bool,
    main_ad_started_at: Option<Instant>,
    demo_ad_stage: usize,
    metapy_quip: Option<(String, Instant)>,
    metapy_poke_combo: usize,
    metapy_last_poke: Option<Instant>,
    metapy_pet_accum: f32,
    was_hovering_drop: bool,
    active_lang: UiLanguage,
    remote_feed: Option<RemoteFeed>,
    available_update_ver: Option<String>,
    feed_tx: Sender<FeedSyncResult>,
    feed_rx: Receiver<FeedSyncResult>,
    feed_checking: bool,
}

impl FastArcApp {
    /// Construct the Meta-Pouch GUI shell, loading persisted settings and initializing Metapy GL.
    #[must_use]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_archive: Option<PathBuf>,
        initial_ctx_cmd: Option<ContextCommand>,
        demo_mode: bool,
        tray_mode: bool,
        cli_lang: Option<UiLanguage>,
        cli_theme: Option<ThemeVariant>,
    ) -> Self {
        let mut settings = MetaPouchSettings::load();
        if tray_mode {
            settings.assistant_enabled = true;
        }
        if let Some(t) = cli_theme {
            // In-memory override only; never writes to saved settings.json.
            settings.dark_mode = t == ThemeVariant::Dark;
        }
        let active_lang = cli_lang.unwrap_or_else(|| settings.language.resolve());
        let s = tr(active_lang);
        let theme = cli_theme.unwrap_or(if settings.dark_mode {
            ThemeVariant::Dark
        } else {
            ThemeVariant::Light
        });
        let font_loaded = fonts::install_fonts_for_language(&cc.egui_ctx, active_lang);
        apply_cleanroom_visuals(&cc.egui_ctx, theme);

        let gl_renderer = cc
            .gl
            .as_ref()
            .and_then(|gl| MetapyGlRenderer::new(gl))
            .map(|r| Arc::new(Mutex::new(r)));

        let mut toasts = ToastHost::default();
        if font_loaded == 0 {
            toasts.push(ToastKind::Warning, s.toast_font_missing);
        }
        if demo_mode {
            toasts.push(ToastKind::Info, s.toast_demo_hint);
        }
        if tray_mode {
            toasts.push(ToastKind::Info, s.toast_tray_started);
        }

        let initial_mode = if initial_archive.is_some() {
            AppMode::Archive
        } else {
            AppMode::Compress
        };
        let status_headline = if initial_archive.is_some() {
            s.headline_loading_archive.to_owned()
        } else {
            s.headline_drop_files.to_owned()
        };

        if settings.mpch_file_assoc {
            let _reg = crate::assistant::register_mpch_association();
        }
        if !is_packaged_msix() {
            settings.start_with_windows = crate::assistant::is_autostart_enabled();
        }

        let assistant =
            AssistantHandle::start(cc.egui_ctx.clone(), settings.assistant_enabled, active_lang);
        let mut overlay = OverlayState::new(
            settings.mood,
            settings.dark_mode,
            active_lang,
            gl_renderer.clone(),
        );
        overlay.pocket = load_pocket();
        overlay.sync_shared(&settings);
        let (overlay_tx, overlay_rx) = unbounded();
        let (feed_tx, feed_rx) = unbounded();

        let (remote_feed, available_update_ver) = if settings.online_feed_enabled && !demo_mode {
            let cached = load_cached_feed().map(|(f, _)| f);
            let update_ver = cached
                .as_ref()
                .filter(|f| is_newer_version(&f.latest_version, env!("CARGO_PKG_VERSION")))
                .map(|f| f.latest_version.clone());
            spawn_feed_sync(cc.egui_ctx.clone(), feed_tx.clone(), false);
            (cached, update_ver)
        } else {
            (None, None)
        };

        let main_ad_started_at = if should_start_main_ad(
            demo_mode,
            tray_mode,
            cli_theme.is_some(),
            settings.online_feed_enabled,
            settings.is_ad_cooldown_ready(now_unix_secs(), DEFAULT_AD_COOLDOWN_SECS),
        ) {
            settings.last_ad_shown_unix_secs = now_unix_secs();
            settings.save();
            Some(Instant::now())
        } else {
            None
        };

        Self {
            metapy_phys: MetapyPhysics::new(settings.mood),
            settings,
            mode: initial_mode,
            archive_op: ArchiveOp::Extract,
            extract_target: ExtractTarget::Folder,
            theme,
            worker: WorkerBridge::new(),
            gl_renderer,
            metapy_rect: None,
            last_frame: Instant::now(),
            is_hovering_drop: false,
            open_req_id: 0,
            preview_req_id: 0,
            archive_path: None,
            archive_info: None,
            entries: Vec::new(),
            view_indices: Vec::new(),
            filter_text: String::new(),
            category: CategoryFilter::All,
            sort: SortState::default(),
            selected_row: None,
            checked_paths: HashSet::new(),
            preview: None,
            inspector_tab: InspectorTab::Hex,
            locked: false,
            unlocked_creds: None,
            pending_unlock_creds: None,
            unlock_password: String::new(),
            unlock_keyfile: None,
            show_unlock_pw: false,
            unlock_error: None,
            pending_archive_action: None,
            compress: CompressState::default(),
            active_job: None,
            status_headline,
            chart: ThroughputChart::new(),
            live_mb_s: 0.0,
            done_until: None,
            last_verify_ok: None,
            modules_popover_open: false,
            pocket_popover_open: false,
            quick_jump_open: false,
            quick_jump_query: String::new(),
            toasts,
            pending_open: initial_archive,
            pending_diff: None,
            pending_ctx_cmd: initial_ctx_cmd,
            diff_report: None,
            diff_loading: false,
            diff_pair: None,
            diff_filter: DiffFilter::All,
            diff_return_mode: initial_mode,
            diff_text_req_id: 0,
            diff_selected_path: None,
            diff_text_loading: false,
            diff_text: None,
            diff_text_error: None,
            diff_auto_select_path: None,
            diff_search: String::new(),
            diff_focus_search: false,
            diff_hunk_idx: 0,
            diff_scroll_to_hunk: None,
            exclude_dry_run_req_id: 0,
            exclude_dry_run_key: None,
            exclude_dry_run: None,
            loupe: LoupeState::default(),
            assistant,
            overlay,
            overlay_tx,
            overlay_rx,
            tray_minimize_pending: tray_mode,
            parked_in_tray: false,
            saved_window_rect: None,
            allow_exit: false,
            exit_requested_at: None,
            main_chrome_applied: false,
            demo_mode,
            cli_theme_override: cli_theme.is_some(),
            main_ad_started_at,
            demo_ad_stage: 0,
            metapy_quip: None,
            metapy_poke_combo: 0,
            metapy_last_poke: None,
            metapy_pet_accum: 0.0,
            was_hovering_drop: false,
            active_lang,
            remote_feed,
            available_update_ver,
            feed_tx,
            feed_rx,
            feed_checking: false,
        }
    }

    fn apply_language(&mut self, ctx: &egui::Context, new_lang: UiLanguage) {
        if self.active_lang == new_lang {
            return;
        }
        self.active_lang = new_lang;
        let _loaded = fonts::install_fonts_for_language(ctx, new_lang);
        self.assistant.set_language(new_lang);
        self.overlay.set_language(new_lang);
        if self.active_job.is_none() {
            let s = tr(new_lang);
            self.status_headline = match self.mode {
                AppMode::Archive => {
                    if self.locked {
                        s.headline_locked.to_owned()
                    } else if self.archive_info.is_some() {
                        fmt_opened_headline(new_lang, self.entries.len())
                    } else {
                        s.headline_no_archive.to_owned()
                    }
                }
                AppMode::Compress => {
                    if self.compress.inputs.is_empty() {
                        s.headline_drop_files.to_owned()
                    } else {
                        fmt_items_ready(new_lang, self.compress.inputs.len())
                    }
                }
                AppMode::Diff => {
                    if let Some(report) = &self.diff_report {
                        fmt_diff_headline(new_lang, report.added, report.removed, report.modified)
                    } else {
                        s.headline_diffing.to_owned()
                    }
                }
            };
        }
    }

    fn drain_feed_results(&mut self) {
        let s = tr(self.active_lang);
        while let Ok(res) = self.feed_rx.try_recv() {
            self.feed_checking = false;
            if let Some(feed) = res.feed {
                let newer = is_newer_version(&feed.latest_version, env!("CARGO_PKG_VERSION"))
                    .then(|| feed.latest_version.clone());
                self.available_update_ver = newer;
                self.remote_feed = Some(feed);
            }
            if res.manual {
                if let Some(ver) = &self.available_update_ver {
                    self.toasts
                        .push(ToastKind::Info, format!("Meta-Pouch v{ver}"));
                } else if res.fetch_ok {
                    self.toasts.push(ToastKind::Success, s.update_up_to_date);
                } else {
                    self.toasts.push(ToastKind::Warning, s.update_check_failed);
                }
            }
        }
    }

    fn open_update_destination(&mut self, ctx: &egui::Context) {
        let url = if is_packaged_msix() {
            self.remote_feed
                .as_ref()
                .and_then(|f| f.store_url.as_deref())
                .filter(|u| is_safe_external_url(u))
                .unwrap_or(STORE_DEEP_LINK)
        } else {
            self.remote_feed
                .as_ref()
                .and_then(|f| f.release_url.as_deref())
                .filter(|u| is_safe_external_url(u))
                .unwrap_or(RELEASES_URL)
        };
        let url_owned = url.to_owned();
        let _opened = open_external_url(&url_owned);
        ctx.copy_text(url_owned);
        self.toasts
            .push(ToastKind::Info, tr(self.active_lang).toast_ad_link_opened);
    }

    fn current_metapy_state(&self) -> MetapyVisualState {
        if self.is_hovering_drop {
            return MetapyVisualState::Hover;
        }
        if let Some(job) = &self.active_job {
            return match job.kind {
                JobKind::Compress | JobKind::ImageDiet => MetapyVisualState::Compressing,
                JobKind::Extract => MetapyVisualState::Extracting,
                JobKind::Verify => MetapyVisualState::Verifying,
            };
        }
        if self.mode == AppMode::Archive && self.locked {
            return MetapyVisualState::Locked;
        }
        if let Some(until) = self.done_until
            && Instant::now() < until
        {
            return MetapyVisualState::Done;
        }
        MetapyVisualState::Idle
    }

    fn save_settings(&self) {
        if self.cli_theme_override {
            return;
        }
        self.settings.save();
    }

    fn next_open_req_id(&mut self) -> u64 {
        self.open_req_id = self.open_req_id.wrapping_add(1);
        if self.open_req_id == 0 {
            self.open_req_id = 1;
        }
        self.open_req_id
    }

    fn next_preview_req_id(&mut self) -> u64 {
        self.preview_req_id = self.preview_req_id.wrapping_add(1);
        if self.preview_req_id == 0 {
            self.preview_req_id = 1;
        }
        self.preview_req_id
    }

    fn next_diff_text_req_id(&mut self) -> u64 {
        self.diff_text_req_id = self.diff_text_req_id.wrapping_add(1);
        if self.diff_text_req_id == 0 {
            self.diff_text_req_id = 1;
        }
        self.diff_text_req_id
    }

    fn clear_diff_text_state(&mut self) {
        let _ = self.next_diff_text_req_id();
        self.diff_selected_path = None;
        self.diff_text_loading = false;
        self.diff_text = None;
        self.diff_text_error = None;
        self.diff_hunk_idx = 0;
        self.diff_scroll_to_hunk = None;
    }

    fn export_diff_patch(&mut self, ctx: &egui::Context) {
        let s = tr(self.active_lang);
        if self.active_job.is_some() {
            self.toasts
                .push(ToastKind::Warning, s.toast_wait_active_job);
            return;
        }
        let Some((arc_a, arc_b)) = self.diff_pair.clone() else {
            return;
        };
        let Some(out_patch) = rfd::FileDialog::new()
            .set_file_name("patch.mpch")
            .add_filter("Meta-Pouch Patch", &["mpch"])
            .save_file()
        else {
            return;
        };
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = s.headline_patch_export.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Compress,
            label: s.job_patch_export.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: None,
            current_entry: String::new(),
        });
        let opts = CompressOptions {
            format: Some(FormatId::Mpch),
            codec: Some(CodecId::Zstd),
            level: Some(6),
            ..CompressOptions::default()
        };
        self.worker
            .export_diff_patch(arc_a, arc_b, out_patch, opts, cancel, ctx.clone());
    }

    fn maybe_refresh_exclude_dry_run(&mut self, ctx: &egui::Context) {
        if self.compress.inputs.is_empty() {
            self.exclude_dry_run_key = None;
            self.exclude_dry_run = None;
            return;
        }
        let key: ExcludeDryRunKey = (
            self.compress.inputs.clone(),
            self.settings.clean_preset,
            self.settings.respect_gitignore,
            self.settings.custom_excludes.clone(),
        );
        if self.exclude_dry_run_key.as_ref() == Some(&key) {
            return;
        }
        self.exclude_dry_run_key = Some(key);
        self.exclude_dry_run_req_id = self.exclude_dry_run_req_id.wrapping_add(1).max(1);
        let req_id = self.exclude_dry_run_req_id;
        self.worker.preview_excludes(
            req_id,
            self.compress.inputs.clone(),
            self.settings.clean_preset,
            self.settings.respect_gitignore,
            parse_custom_excludes(&self.settings.custom_excludes),
            ctx.clone(),
        );
    }

    fn open_loupe(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let Some(first) = paths.first().cloned() else {
            return;
        };
        let audit = audit_exif_privacy(&paths);
        self.loupe.open = true;
        self.loupe.path = Some(first.clone());
        self.loupe.paths = paths;
        self.loupe.opts = self.settings.image_diet;
        self.loupe.split = 0.5;
        self.loupe.error = None;
        self.loupe.exif_audit = audit;
        self.loupe.last_requested = None;
        self.loupe.debounce_at = None;
        self.request_loupe_preview(first, ctx);
    }

    fn request_loupe_preview(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.loupe.req_id = self.loupe.req_id.wrapping_add(1).max(1);
        let req_id = self.loupe.req_id;
        self.loupe.loading = true;
        self.loupe.error = None;
        self.loupe.last_requested = Some((path.clone(), self.loupe.opts));
        self.worker
            .build_loupe_preview(req_id, path, self.loupe.opts, 760, ctx.clone());
    }

    /// Launch directly into Compress mode with the Image Diet Loupe Split view open (`--test-loupe`).
    pub fn show_test_loupe(&mut self, sample_path: PathBuf) {
        self.main_ad_started_at = None;
        self.mode = AppMode::Compress;
        self.compress.clear_inputs();
        self.compress.push_input(sample_path.clone());
        let audit = audit_exif_privacy(std::slice::from_ref(&sample_path));
        self.loupe.open = true;
        self.loupe.path = Some(sample_path.clone());
        self.loupe.paths = vec![sample_path];
        self.loupe.opts = self.settings.image_diet;
        self.loupe.split = 0.5;
        self.loupe.exif_audit = audit;
        self.loupe.last_requested = None;
        self.loupe.debounce_at = Some(Instant::now());
        self.status_headline = fmt_items_ready(self.active_lang, 1);
    }

    fn request_diff_entry_text(&mut self, entry_path: String, ctx: &egui::Context) {
        let Some((arc_a, arc_b)) = self.diff_pair.clone() else {
            return;
        };
        let req_id = self.next_diff_text_req_id();
        self.diff_selected_path = Some(entry_path.clone());
        self.diff_text_loading = true;
        self.diff_text = None;
        self.diff_text_error = None;
        self.worker.diff_entry_text(
            req_id,
            arc_a,
            arc_b,
            entry_path,
            PREVIEW_MAX_BYTES,
            ctx.clone(),
        );
    }

    fn extract_diff_changed(&mut self, ctx: &egui::Context) {
        let s = tr(self.active_lang);
        if self.active_job.is_some() {
            self.toasts
                .push(ToastKind::Warning, s.toast_wait_active_job);
            return;
        }
        let (Some((_, arc_b)), Some(report)) = (self.diff_pair.clone(), self.diff_report.as_ref())
        else {
            return;
        };
        let changed_entries: Vec<String> = report
            .entries
            .iter()
            .filter(|e| matches!(e.status, DiffStatus::Added | DiffStatus::Modified))
            .map(|e| e.path.clone())
            .collect();
        if changed_entries.is_empty() {
            self.toasts.push(ToastKind::Info, s.diff_empty);
            return;
        }
        let Some(out_dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = s.headline_extracting.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Extract,
            label: s.diff_extract_changed.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(changed_entries.len() as u64),
            current_entry: String::new(),
        });
        let opts = ExtractOptions {
            filter_entries: Some(changed_entries),
            smart_extract: false,
            ..ExtractOptions::default()
        };
        self.worker
            .extract(arc_b, out_dir, None, false, opts, cancel, ctx.clone());
    }

    fn clear_archive_contents(&mut self) {
        let _ = self.next_preview_req_id();
        self.entries.clear();
        self.view_indices.clear();
        self.selected_row = None;
        self.checked_paths.clear();
        self.preview = None;
    }

    fn clear_pending_unlock(&mut self) {
        if let Some(creds) = self.pending_unlock_creds.as_mut() {
            creds.zeroize_password();
        }
        self.pending_unlock_creds = None;
    }

    fn clear_unlock_secret(&mut self) {
        if let Some(creds) = self.unlocked_creds.as_mut() {
            creds.zeroize_password();
        }
        self.unlocked_creds = None;
        self.clear_pending_unlock();
        self.unlock_password.zeroize();
        self.unlock_keyfile = None;
        self.unlock_error = None;
        self.pending_archive_action = None;
    }

    fn open_archive_path(
        &mut self,
        path: PathBuf,
        creds: Option<DecryptCredentials>,
        ctx: &egui::Context,
    ) {
        let switching_path = self.archive_path.as_ref() != Some(&path);
        self.mode = AppMode::Archive;
        self.archive_op = ArchiveOp::Extract;
        self.last_verify_ok = None;
        self.unlock_error = None;
        if switching_path || creds.is_none() {
            self.clear_archive_contents();
        }
        if creds.is_none() {
            self.clear_unlock_secret();
        }
        if switching_path {
            self.archive_path = Some(path.clone());
            self.archive_info = None;
            self.locked = false;
        }
        let req_id = self.next_open_req_id();
        self.status_headline = tr(self.active_lang).headline_inspecting.to_owned();
        self.worker.open_archive(req_id, path, creds, ctx.clone());
    }

    fn enter_compress_mode(&mut self) {
        self.mode = AppMode::Compress;
        self.modules_popover_open = false;
        if self.active_job.is_none() {
            self.status_headline = if self.compress.inputs.is_empty() {
                tr(self.active_lang).headline_drop_files.to_owned()
            } else {
                fmt_items_ready(self.active_lang, self.compress.inputs.len())
            };
        }
    }

    /// Clear currently loaded archive / compress queue and hide the main window to tray
    /// without terminating the background Explorer assistant (on Windows).
    /// On platforms without a tray icon, performs a full application exit.
    fn close_to_tray_and_clear(&mut self, ctx: &egui::Context) {
        if !cfg!(target_os = "windows") {
            self.request_full_exit(ctx);
            return;
        }
        if let Some(job) = self.active_job.take() {
            job.cancel.cancel();
        }
        let _ = self.next_open_req_id();
        self.clear_archive_contents();
        self.clear_unlock_secret();
        self.archive_path = None;
        self.archive_info = None;
        self.locked = false;
        self.last_verify_ok = None;
        self.filter_text.clear();
        self.done_until = None;
        self.live_mb_s = 0.0;
        self.modules_popover_open = false;
        self.pocket_popover_open = false;
        self.quick_jump_open = false;
        self.compress.clear_inputs();
        self.compress.password.zeroize();
        self.compress.keyfile = None;
        self.compress.encrypt_on = false;
        self.compress.show_pw = false;
        self.loupe = LoupeState::default();
        self.exclude_dry_run = None;
        self.exclude_dry_run_key = None;
        self.diff_search.clear();
        self.mode = AppMode::Compress;
        self.status_headline = tr(self.active_lang).headline_drop_files.to_owned();
        if let Some(rect) = crate::assistant::park_main_window_to_tray() {
            self.saved_window_rect = Some(rect);
        }
        self.parked_in_tray = true;
        self.main_ad_started_at = None;
        crate::assistant::trim_working_set();
    }

    fn is_main_window_visible(&self) -> bool {
        !self.parked_in_tray && !self.tray_minimize_pending
    }

    /// Restore the main window from the system tray and re-apply native rounded corners.
    fn restore_main_window(&mut self, ctx: &egui::Context) {
        self.overlay.hide();
        self.overlay.close_viewport_if_needed(ctx);
        self.assistant.suppress_current_selection();
        if cfg!(target_os = "windows") {
            let _ok = crate::assistant::unpark_main_window_from_tray(self.saved_window_rect);
            self.parked_in_tray = false;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.main_chrome_applied = false;
    }

    /// Fully exit MetaPouch: stop active jobs, wipe secrets, tear down the tray/hook thread,
    /// close secondary & root viewports, and guarantee process exit.
    fn request_full_exit(&mut self, ctx: &egui::Context) {
        if self.exit_requested_at.is_some() {
            return;
        }
        self.allow_exit = true;
        self.exit_requested_at = Some(Instant::now());
        if let Some(job) = self.active_job.take() {
            job.cancel.cancel();
        }
        self.clear_unlock_secret();
        self.compress.password.zeroize();
        self.compress.keyfile = None;
        self.overlay.hide();
        ctx.send_viewport_cmd_to(
            egui::ViewportId::from_hash_of("metapy_overlay"),
            egui::ViewportCommand::Close,
        );
        self.assistant.shutdown();
        if self.parked_in_tray && cfg!(target_os = "windows") {
            let _ok = crate::assistant::unpark_main_window_from_tray(self.saved_window_rect);
            self.parked_in_tray = false;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Force the floating Explorer overlay visible for visual/diagnostic verification.
    pub fn show_test_overlay(&mut self, sample_path: PathBuf) {
        self.settings.assistant_enabled = true;
        self.overlay.update_selection(
            vec![sample_path],
            (960.0, 540.0),
            (0.0, 0.0, 1920.0, 1040.0),
            false,
            &self.settings,
        );
    }

    /// Force the floating Explorer overlay visible WITH the temporary Mini Stage sponsor show
    /// without mutating the persisted 1-hour user cooldown timestamp.
    pub fn show_test_overlay_ad(&mut self, sample_path: PathBuf) {
        self.main_ad_started_at = None;
        self.show_test_overlay(sample_path);
        let content = self.build_sponsor_ad_content();
        self.overlay
            .trigger_ad_stage(content, AD_SHOW_DURATION_SECS);
    }

    /// Force the floating Explorer overlay visible WITH the inline compression options sheet open.
    pub fn show_test_overlay_compress(&mut self, sample_paths: Vec<PathBuf>) {
        self.main_ad_started_at = None;
        self.settings.assistant_enabled = true;
        self.overlay.update_selection(
            sample_paths,
            (960.0, 500.0),
            (0.0, 0.0, 1920.0, 1040.0),
            false,
            &self.settings,
        );
        self.overlay.open_compress_sheet(&self.settings);
    }

    /// Force the floating Explorer overlay visible WITH the Pouch-Pull Image Diet sheet open.
    pub fn show_test_overlay_image(&mut self, sample_paths: Vec<PathBuf>) {
        self.main_ad_started_at = None;
        self.settings.assistant_enabled = true;
        self.settings.img_tools = true;
        self.overlay.update_selection(
            sample_paths,
            (960.0, 500.0),
            (0.0, 0.0, 1920.0, 1040.0),
            false,
            &self.settings,
        );
        self.overlay.open_image_diet_sheet(&self.settings);
    }

    /// Launch directly into Archive Diff mode comparing `archive_a` and `archive_b` (`--test-diff`).
    pub fn show_test_diff(&mut self, archive_a: PathBuf, archive_b: PathBuf) {
        self.main_ad_started_at = None;
        self.mode = AppMode::Diff;
        self.diff_return_mode = AppMode::Compress;
        self.diff_pair = Some((archive_a.clone(), archive_b.clone()));
        self.diff_loading = true;
        self.diff_report = None;
        self.diff_filter = DiffFilter::All;
        self.diff_search.clear();
        self.clear_diff_text_state();
        self.diff_auto_select_path = Some("assets/config.json".to_owned());
        self.status_headline = tr(self.active_lang).headline_diffing.to_owned();
        self.pending_diff = Some((archive_a, archive_b));
    }

    fn start_diff_archives(&mut self, archive_a: PathBuf, archive_b: PathBuf, ctx: &egui::Context) {
        if self.mode != AppMode::Diff {
            self.diff_return_mode = self.mode;
        }
        self.mode = AppMode::Diff;
        self.diff_pair = Some((archive_a.clone(), archive_b.clone()));
        self.diff_report = None;
        self.diff_loading = true;
        self.diff_filter = DiffFilter::All;
        self.clear_diff_text_state();
        self.status_headline = tr(self.active_lang).headline_diffing.to_owned();
        self.worker.diff_archives(archive_a, archive_b, ctx.clone());
    }

    fn prompt_diff_pair(&mut self, ctx: &egui::Context) {
        let Some(files) = rfd::FileDialog::new()
            .add_filter(
                "Archives",
                &[
                    "zip", "mpch", "7z", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst",
                    "tzst", "lz4", "tlz4", "rar", "cab", "iso", "lzh", "ar", "deb",
                ],
            )
            .pick_files()
        else {
            return;
        };
        if files.len() >= 2 {
            self.start_diff_archives(files[0].clone(), files[1].clone(), ctx);
        } else if let Some(first) = files.first()
            && let Some(second) = rfd::FileDialog::new().pick_file()
        {
            self.start_diff_archives(first.clone(), second, ctx);
        }
    }

    fn start_image_diet(
        &mut self,
        paths: Vec<PathBuf>,
        opts: ImageDietOptions,
        ctx: &egui::Context,
    ) {
        if self.active_job.is_some() || paths.is_empty() {
            return;
        }
        self.settings.image_diet = opts;
        self.save_settings();
        self.overlay.sync_shared(&self.settings);
        let cancel = CancelToken::new();
        let s = tr(self.active_lang);
        self.status_headline = s.headline_img_diet.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::ImageDiet,
            label: s.job_img_diet.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(paths.len() as u64),
            current_entry: String::new(),
        });
        self.worker
            .optimize_images(paths, opts, cancel, ctx.clone());
    }

    fn build_sponsor_ad_content(&self) -> OverlayAdContent {
        let s = tr(self.active_lang);
        let remote_ad = if self.settings.online_feed_enabled && !self.demo_mode {
            self.remote_feed.as_ref().and_then(|f| f.ads.first())
        } else {
            None
        };
        if let Some(ad) = remote_ad {
            OverlayAdContent {
                speech: ad
                    .speech
                    .pick(self.active_lang)
                    .unwrap_or(s.ad_stages[0].0)
                    .to_owned(),
                panel_title: ad
                    .panel_title
                    .pick(self.active_lang)
                    .unwrap_or(s.ad_stages[0].1)
                    .to_owned(),
                panel_sub: ad
                    .panel_sub
                    .pick(self.active_lang)
                    .unwrap_or(s.ad_stages[0].2)
                    .to_owned(),
                url: ad.url.clone(),
            }
        } else {
            let st = s.ad_stages[0];
            OverlayAdContent {
                speech: st.0.to_owned(),
                panel_title: st.1.to_owned(),
                panel_sub: st.2.to_owned(),
                url: SPONSOR_INQUIRY_URL.to_owned(),
            }
        }
    }

    fn drain_worker_events(&mut self, ctx: &egui::Context) {
        while let Ok(evt) = self.worker.rx.try_recv() {
            match evt {
                WorkerEvent::Progress {
                    files_done,
                    files_total,
                    entry,
                    mb_s,
                } => {
                    if let Some(job) = &mut self.active_job {
                        job.files_done = files_done;
                        job.files_total = files_total;
                        job.current_entry = entry;
                    }
                    if mb_s > 0.0 {
                        self.live_mb_s = mb_s;
                        self.chart.push(mb_s);
                    }
                }
                WorkerEvent::Opened {
                    req_id,
                    path,
                    info,
                    entries,
                } => {
                    if req_id != self.open_req_id {
                        continue;
                    }
                    if let Some(verified) = self.pending_unlock_creds.take() {
                        if let Some(old) = self.unlocked_creds.as_mut() {
                            old.zeroize_password();
                        }
                        self.unlocked_creds = Some(verified);
                    }
                    let count = entries.len();
                    let name = file_name_display(&path);
                    let _ = self.next_preview_req_id();
                    self.mode = AppMode::Archive;
                    self.locked = false;
                    self.unlock_error = None;
                    self.archive_path = Some(path);
                    self.archive_info = Some(info);
                    self.entries = entries;
                    self.checked_paths.clear();
                    self.selected_row = None;
                    self.preview = None;
                    self.last_verify_ok = None;
                    self.view_indices = rebuild_view_indices(
                        &self.entries,
                        &self.filter_text,
                        self.category,
                        self.sort,
                    );
                    self.status_headline = fmt_opened_headline(self.active_lang, count);
                    self.toasts.push(
                        ToastKind::Success,
                        fmt_opened_toast(self.active_lang, &name, count),
                    );
                    if let Some(pending) = self.pending_archive_action.take() {
                        match pending {
                            PendingArchiveAction::Extract { filter } => {
                                self.start_extract(ctx, filter);
                            }
                            PendingArchiveAction::Verify => {
                                self.start_test(ctx);
                            }
                        }
                    }
                }
                WorkerEvent::Locked { req_id, path, info } => {
                    if req_id != 0 && req_id != self.open_req_id {
                        continue;
                    }
                    if req_id == 0 && self.archive_path.as_ref() != Some(&path) {
                        continue;
                    }
                    self.clear_pending_unlock();
                    if req_id == 0 {
                        if let Some(old) = self.unlocked_creds.as_mut() {
                            old.zeroize_password();
                        }
                        self.unlocked_creds = None;
                    }
                    self.clear_archive_contents();
                    self.active_job = None;
                    self.mode = AppMode::Archive;
                    self.archive_path = Some(path);
                    self.archive_info = Some(info);
                    self.locked = true;
                    self.unlock_error = None;
                    self.status_headline = tr(self.active_lang).headline_locked.to_owned();
                }
                WorkerEvent::WrongPassword {
                    req_id,
                    path,
                    info,
                    message,
                } => {
                    if req_id != 0 && req_id != self.open_req_id {
                        continue;
                    }
                    if req_id == 0 && self.archive_path.as_ref() != Some(&path) {
                        continue;
                    }
                    self.clear_pending_unlock();
                    if req_id == 0 {
                        if let Some(old) = self.unlocked_creds.as_mut() {
                            old.zeroize_password();
                        }
                        self.unlocked_creds = None;
                    }
                    self.clear_archive_contents();
                    self.active_job = None;
                    self.mode = AppMode::Archive;
                    self.archive_path = Some(path);
                    self.archive_info = Some(info);
                    self.locked = true;
                    let detail = message.trim();
                    let s = tr(self.active_lang);
                    self.unlock_error = Some(if detail.is_empty() {
                        s.toast_wrong_pw.to_owned()
                    } else {
                        format!("{} ({detail})", s.toast_wrong_pw)
                    });
                    self.status_headline = s.headline_check_password.to_owned();
                    self.metapy_phys.trigger_wrong_password();
                }
                WorkerEvent::SameFilesResult {
                    path_a,
                    path_b,
                    identical,
                    bytes_a,
                    bytes_b,
                } => {
                    if self.compress.inputs.len() == 2
                        && self.compress.inputs[0] == path_a
                        && self.compress.inputs[1] == path_b
                    {
                        self.compress.dup_result = Some(DupCheckResult {
                            path_a: path_a.clone(),
                            path_b: path_b.clone(),
                            identical,
                            bytes_a,
                            bytes_b,
                        });
                    }
                    if self.overlay.visible
                        && self.overlay.paths.len() == 2
                        && self.overlay.paths[0] == path_a
                        && self.overlay.paths[1] == path_b
                    {
                        self.overlay.dup_identical = Some(identical);
                        self.overlay.sync_shared(&self.settings);
                    }
                }
                WorkerEvent::PreviewLoaded {
                    req_id,
                    entry_path,
                    bytes,
                } => {
                    if req_id != self.preview_req_id {
                        continue;
                    }
                    let p = EntryPreview::from_bytes(entry_path, bytes);
                    if p.utf8_text.is_none() && self.inspector_tab == InspectorTab::Text {
                        self.inspector_tab = InspectorTab::Hex;
                    }
                    self.preview = Some(p);
                }
                WorkerEvent::PreviewFailed {
                    req_id,
                    entry_path,
                    error,
                } => {
                    if req_id != self.preview_req_id {
                        continue;
                    }
                    if error.to_ascii_lowercase().contains("password") {
                        let s = tr(self.active_lang);
                        self.locked = true;
                        self.unlock_error = Some(s.toast_need_pw_preview.to_owned());
                        self.status_headline = s.headline_locked.to_owned();
                    }
                    self.preview = Some(EntryPreview::from_error(entry_path, error));
                }
                WorkerEvent::Finished {
                    label,
                    stats,
                    open_after,
                    trash_after,
                } => {
                    let finished_kind = self.active_job.as_ref().map(|j| j.kind);
                    self.active_job = None;
                    if finished_kind == Some(JobKind::Compress) {
                        self.compress.password.zeroize();
                        let saved_pct = (100.0 - stats.ratio_pct).clamp(0.0, 99.9);
                        self.set_metapy_quip(
                            fmt_quip_compress_done(self.active_lang, saved_pct),
                            3.2,
                        );
                    }
                    self.live_mb_s = stats.throughput_mb_s;
                    self.chart.push(stats.throughput_mb_s);
                    self.done_until = Some(Instant::now() + Duration::from_secs(2));
                    self.metapy_phys.trigger_done_hop(self.settings.mood);
                    if finished_kind == Some(JobKind::Verify) {
                        self.last_verify_ok = Some(true);
                    }
                    self.status_headline =
                        fmt_finished_headline(self.active_lang, &label, stats.throughput_mb_s);
                    app_log::log_line(
                        "INFO",
                        &format!(
                            "job finished: {label} ({:.1} MiB/s, {:.0} ms, ratio={:.1}%)",
                            stats.throughput_mb_s, stats.elapsed_ms, stats.ratio_pct
                        ),
                    );
                    self.toasts.push(
                        ToastKind::Success,
                        fmt_finished_toast(
                            self.active_lang,
                            &label,
                            stats.throughput_mb_s,
                            stats.elapsed_ms,
                            stats.ratio_pct,
                        ),
                    );
                    if let Some(archive_to_trash) = trash_after {
                        let name = file_name_display(&archive_to_trash);
                        match crate::assistant::move_paths_to_trash(std::slice::from_ref(
                            &archive_to_trash,
                        )) {
                            Ok(_) => {
                                self.assistant.clear_last_selection();
                                self.toasts.push(
                                    ToastKind::Info,
                                    fmt_trash_after_extract(self.active_lang, &name),
                                );
                            }
                            Err(err) => {
                                self.toasts.push(ToastKind::Danger, err);
                            }
                        }
                    }
                    if let Some(path) = open_after {
                        self.open_archive_path(path, None, ctx);
                    }
                }
                WorkerEvent::ArchiveDiffReady(report) => {
                    self.diff_loading = false;
                    self.status_headline = fmt_diff_headline(
                        self.active_lang,
                        report.added,
                        report.removed,
                        report.modified,
                    );
                    self.diff_pair = Some((report.archive_a.clone(), report.archive_b.clone()));
                    let auto_path = self
                        .diff_auto_select_path
                        .take()
                        .filter(|target| report.entries.iter().any(|e| &e.path == target));
                    self.diff_report = Some(report);
                    self.mode = AppMode::Diff;
                    if let Some(target) = auto_path {
                        self.request_diff_entry_text(target, ctx);
                    }
                }
                WorkerEvent::DiffEntryTextLoaded { req_id, diff } => {
                    if req_id != self.diff_text_req_id {
                        continue;
                    }
                    self.diff_text_loading = false;
                    self.diff_text_error = None;
                    self.diff_text = Some(diff);
                    self.diff_hunk_idx = 0;
                    self.diff_scroll_to_hunk = None;
                }
                WorkerEvent::DiffEntryTextFailed {
                    req_id,
                    path,
                    error,
                } => {
                    if req_id != self.diff_text_req_id {
                        continue;
                    }
                    self.diff_text_loading = false;
                    self.diff_text = None;
                    self.diff_text_error = Some(format!("{path}: {error}"));
                }
                WorkerEvent::ImageDietFinished(summary) => {
                    self.active_job = None;
                    let saved_bytes = summary.bytes_saved().max(0) as u64;
                    let saved_pct = if summary.original_bytes > 0 {
                        (saved_bytes as f64 / summary.original_bytes as f64) * 100.0
                    } else {
                        0.0
                    };
                    self.done_until = Some(Instant::now() + Duration::from_secs(2));
                    self.metapy_phys.celebrate_jump(self.settings.mood);
                    self.set_metapy_quip(fmt_quip_img_diet_done(self.active_lang, saved_pct), 3.8);
                    let toast = fmt_img_diet_toast(
                        self.active_lang,
                        summary.succeeded,
                        summary.failed,
                        &format_bytes(saved_bytes),
                        saved_pct,
                    );
                    self.status_headline = toast.clone();
                    self.toasts.push(
                        if summary.failed == 0 {
                            ToastKind::Success
                        } else {
                            ToastKind::Warning
                        },
                        toast,
                    );
                }
                WorkerEvent::ExcludeDryRunReady { req_id, summary } => {
                    if req_id == self.exclude_dry_run_req_id {
                        self.exclude_dry_run = Some(summary);
                    }
                }
                WorkerEvent::LoupePreviewReady { req_id, preview } => {
                    if req_id != self.loupe.req_id {
                        continue;
                    }
                    let size = [preview.width, preview.height];
                    let orig_img =
                        egui::ColorImage::from_rgba_unmultiplied(size, &preview.orig_rgba);
                    let diet_img =
                        egui::ColorImage::from_rgba_unmultiplied(size, &preview.diet_rgba);
                    self.loupe.orig_tex = Some(ctx.load_texture(
                        "loupe_orig_tex",
                        orig_img,
                        egui::TextureOptions::LINEAR,
                    ));
                    self.loupe.diet_tex = Some(ctx.load_texture(
                        "loupe_diet_tex",
                        diet_img,
                        egui::TextureOptions::LINEAR,
                    ));
                    self.loupe.preview = Some(preview);
                    self.loupe.loading = false;
                    self.loupe.error = None;
                }
                WorkerEvent::LoupePreviewFailed { req_id, error } => {
                    if req_id != self.loupe.req_id {
                        continue;
                    }
                    self.loupe.loading = false;
                    self.loupe.error = Some(error);
                }
                WorkerEvent::PatchExportFinished { out_path, stats } => {
                    self.active_job = None;
                    self.done_until = Some(Instant::now() + Duration::from_secs(2));
                    self.metapy_phys.trigger_done_hop(self.settings.mood);
                    let toast = fmt_patch_exported_toast(
                        self.active_lang,
                        stats.added_count,
                        stats.modified_count,
                        stats.removed_count,
                        &format_bytes(stats.output_bytes),
                    );
                    self.status_headline = format!("{} · {}", toast, file_name_display(&out_path));
                    self.toasts.push(ToastKind::Success, toast);
                }
                WorkerEvent::DictTrained { out_path, size } => {
                    self.toasts.push(
                        ToastKind::Success,
                        format!("사전 학습 완료: {} ({size} B)", out_path.display()),
                    );
                }
                WorkerEvent::Error(msg) => {
                    let was_verify = self
                        .active_job
                        .as_ref()
                        .is_some_and(|j| j.kind == JobKind::Verify);
                    self.active_job = None;
                    if was_verify {
                        self.last_verify_ok = Some(false);
                    }
                    app_log::log_line("ERROR", &format!("worker error: {msg}"));
                    self.status_headline = tr(self.active_lang).headline_error.to_owned();
                    self.toasts.push(ToastKind::Danger, msg);
                    if self.parked_in_tray {
                        self.restore_main_window(ctx);
                    }
                }
            }
        }
    }

    fn set_metapy_quip(&mut self, text: String, secs: f32) {
        let dur = Duration::from_secs_f32(secs.clamp(0.5, 8.0));
        self.metapy_quip = Some((text, Instant::now() + dur));
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        self.is_hovering_drop = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if self.is_hovering_drop && !self.was_hovering_drop {
            self.metapy_phys
                .spawn_droplets(6, false, self.settings.mood);
            let text = tr(self.active_lang).quip_drop_ready.to_owned();
            self.set_metapy_quip(text, 2.2);
        }
        self.was_hovering_drop = self.is_hovering_drop;
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        self.is_hovering_drop = false;

        if dropped.len() == 1 && dropped[0].is_file() && FormatId::from_path(&dropped[0]).is_some()
        {
            self.open_archive_path(dropped[0].clone(), None, ctx);
            return;
        }

        self.mode = AppMode::Compress;
        self.compress.dup_result = None;
        for path in dropped {
            self.compress.push_input(path);
        }
        self.status_headline = fmt_items_ready(self.active_lang, self.compress.inputs.len());
        self.maybe_trigger_dup_check(ctx);
        self.maybe_refresh_exclude_dry_run(ctx);
        self.toasts.push(
            ToastKind::Info,
            fmt_items_ready(self.active_lang, self.compress.inputs.len()),
        );
    }

    fn maybe_trigger_dup_check(&mut self, ctx: &egui::Context) {
        self.compress.dup_result = None;
        if !self.settings.dup_check || self.compress.inputs.len() != 2 {
            return;
        }
        let a = &self.compress.inputs[0];
        let b = &self.compress.inputs[1];
        if a.is_file() && b.is_file() {
            self.worker
                .check_same_files(a.clone(), b.clone(), ctx.clone());
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let open_palette =
            ctx.input(|i| (i.modifiers.ctrl || i.modifiers.mac_cmd) && i.key_pressed(egui::Key::K));
        if open_palette {
            self.quick_jump_open = !self.quick_jump_open;
            if self.quick_jump_open {
                self.quick_jump_query.clear();
            }
        }
    }

    fn execute_action(&mut self, action: PaletteAction, ctx: &egui::Context) {
        match action {
            PaletteAction::OpenArchive => self.prompt_open_archive(ctx),
            PaletteAction::CreateArchive => self.enter_compress_mode(),
            PaletteAction::ExtractAll => self.start_extract(ctx, None),
            PaletteAction::ExtractSelected => {
                if self.checked_paths.is_empty() {
                    self.toasts.push(
                        ToastKind::Warning,
                        tr(self.active_lang).toast_no_selected_items,
                    );
                } else {
                    let list: Vec<String> = self.checked_paths.iter().cloned().collect();
                    self.start_extract(ctx, Some(list));
                }
            }
            PaletteAction::TestArchive => self.start_test(ctx),
            PaletteAction::TrainDict => self.prompt_train_dict(ctx),
            PaletteAction::ToggleTheme => self.toggle_theme(ctx),
            PaletteAction::JumpToEntry(idx) => {
                if let Some(entry) = self.entries.get(idx) {
                    self.mode = AppMode::Archive;
                    self.selected_row = Some(idx);
                    self.filter_text = entry.path.clone();
                    self.category = CategoryFilter::All;
                    self.view_indices = rebuild_view_indices(
                        &self.entries,
                        &self.filter_text,
                        self.category,
                        self.sort,
                    );
                    self.request_preview(idx, ctx);
                }
            }
        }
    }

    fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.theme = self.theme.toggle();
        self.settings.dark_mode = self.theme == ThemeVariant::Dark;
        apply_cleanroom_visuals(ctx, self.theme);
        self.save_settings();
    }

    fn prompt_open_archive(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Archives",
                &[
                    "zip", "zipx", "jar", "war", "apk", "epub", "whl", "nupkg", "mpch", "7z",
                    "rar", "cab", "iso", "lzh", "lha", "ar", "deb", "tar", "gz", "tgz", "bz2",
                    "tbz2", "xz", "txz", "zst", "tzst", "lz4", "tlz4", "br", "sz", "lz",
                ],
            )
            .pick_file()
        {
            self.open_archive_path(path, None, ctx);
        }
    }

    fn prompt_add_files(&mut self, ctx: &egui::Context) {
        if let Some(files) = rfd::FileDialog::new().pick_files() {
            for f in files {
                self.compress.push_input(f);
            }
            self.status_headline = fmt_items_ready(self.active_lang, self.compress.inputs.len());
            self.maybe_trigger_dup_check(ctx);
        }
    }

    fn prompt_add_folder(&mut self, ctx: &egui::Context) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.compress.push_input(dir);
            self.status_headline = fmt_items_ready(self.active_lang, self.compress.inputs.len());
            self.maybe_trigger_dup_check(ctx);
        }
    }

    fn prompt_train_dict(&mut self, ctx: &egui::Context) {
        let Some(samples_dir) = rfd::FileDialog::new()
            .set_title(tr(self.active_lang).dialog_pick_sample_dir)
            .pick_folder()
        else {
            return;
        };
        let Some(out_path) = rfd::FileDialog::new()
            .set_file_name("metapouch.dict")
            .save_file()
        else {
            return;
        };
        self.worker.train_dict(samples_dir, out_path, ctx.clone());
    }

    fn submit_unlock(&mut self, ctx: &egui::Context) {
        let Some(path) = self.archive_path.clone() else {
            return;
        };
        let pw = (!self.unlock_password.is_empty()).then(|| self.unlock_password.clone());
        let kf = self.unlock_keyfile.clone();
        if pw.is_none() && kf.is_none() {
            self.unlock_error = Some(tr(self.active_lang).toast_input_pw_or_key.to_owned());
            self.metapy_phys.trigger_wrong_password();
            return;
        }
        let creds = DecryptCredentials {
            password: pw,
            keyfile: kf,
        };
        self.clear_pending_unlock();
        self.pending_unlock_creds = Some(creds.clone());
        self.unlock_error = None;
        self.status_headline = tr(self.active_lang).headline_verifying_unlock.to_owned();
        let req_id = self.next_open_req_id();
        self.worker
            .open_archive(req_id, path, Some(creds), ctx.clone());
    }

    fn resolve_extract_dir(&self, archive: &Path) -> Option<PathBuf> {
        let parent = archive.parent().map(PathBuf::from).unwrap_or_default();
        match self.extract_target {
            ExtractTarget::Folder => {
                let stem = archive
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "extracted".to_owned());
                Some(parent.join(stem))
            }
            ExtractTarget::Here => Some(parent),
        }
    }

    fn start_extract(&mut self, ctx: &egui::Context, filter: Option<Vec<String>>) {
        let s = tr(self.active_lang);
        let Some(archive) = self.archive_path.clone() else {
            self.toasts
                .push(ToastKind::Warning, s.toast_select_archive_first);
            return;
        };
        if self.active_job.is_some() {
            return;
        }
        if self.locked {
            self.pending_archive_action = Some(PendingArchiveAction::Extract { filter });
            self.status_headline = s.headline_unlock_first.to_owned();
            self.metapy_phys.trigger_wrong_password();
            return;
        }
        let Some(out_dir) = self
            .resolve_extract_dir(&archive)
            .or_else(|| rfd::FileDialog::new().pick_folder())
        else {
            return;
        };
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = s.headline_extracting.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Extract,
            label: s.job_extract.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(self.entries.len() as u64),
            current_entry: String::new(),
        });
        let smart_parent = (self.settings.smart_extract && filter.is_none())
            .then(|| archive.parent().map(PathBuf::from))
            .flatten();
        let trash_source = self.settings.trash_after_extract && filter.is_none();
        let opts = ExtractOptions {
            filter_entries: filter,
            smart_extract: self.settings.smart_extract,
            credentials: self.unlocked_creds.clone(),
            ..ExtractOptions::default()
        };
        self.worker.extract(
            archive,
            out_dir,
            smart_parent,
            trash_source,
            opts,
            cancel,
            ctx.clone(),
        );
    }

    fn start_test(&mut self, ctx: &egui::Context) {
        let s = tr(self.active_lang);
        let Some(archive) = self.archive_path.clone() else {
            self.toasts
                .push(ToastKind::Warning, s.toast_select_archive_first);
            return;
        };
        if self.active_job.is_some() {
            return;
        }
        if self.locked {
            self.pending_archive_action = Some(PendingArchiveAction::Verify);
            self.status_headline = s.headline_unlock_first.to_owned();
            self.metapy_phys.trigger_wrong_password();
            return;
        }
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.last_verify_ok = None;
        self.status_headline = s.headline_verifying.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Verify,
            label: s.job_verify.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(self.entries.len() as u64),
            current_entry: String::new(),
        });
        self.worker
            .test_archive(archive, self.unlocked_creds.clone(), cancel, ctx.clone());
    }

    fn start_compress(&mut self, ctx: &egui::Context) {
        let s = tr(self.active_lang);
        if self.active_job.is_some() {
            return;
        }
        if self.compress.inputs.is_empty() {
            self.toasts
                .push(ToastKind::Warning, s.toast_add_compress_items);
            return;
        }
        let encryption = if self.compress.encrypt_on {
            let is_zip =
                self.compress.preset == CompressPreset::Zip || self.compress.cipher.requires_zip();
            let is_7z = self.compress.preset == CompressPreset::SevenZ
                || self.compress.cipher.requires_7z();
            let pw = (!self.compress.password.is_empty()).then(|| self.compress.password.clone());
            let kf = if is_zip || is_7z {
                None
            } else {
                self.compress.keyfile.clone()
            };
            if is_zip && pw.is_none() {
                self.toasts.push(ToastKind::Warning, s.toast_need_zip_pw);
                self.metapy_phys.trigger_wrong_password();
                return;
            }
            if is_7z && pw.is_none() {
                self.toasts.push(ToastKind::Warning, s.toast_need_7z_pw);
                self.metapy_phys.trigger_wrong_password();
                return;
            }
            if pw.is_none() && kf.is_none() {
                self.toasts.push(ToastKind::Warning, s.toast_need_pw_or_key);
                self.metapy_phys.trigger_wrong_password();
                return;
            }
            Some(EncryptionConfig {
                cipher: self.compress.cipher.cipher_id(),
                password: pw,
                keyfile: kf,
                ..EncryptionConfig::default()
            })
        } else {
            None
        };

        let first = &self.compress.inputs[0];
        let stem = first
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "archive".to_owned());
        let ext = self.compress.preset.extension();
        let default_name = format!("{stem}.{ext}");
        let mut dialog = rfd::FileDialog::new().set_file_name(&default_name);
        if let Some(parent) = first.parent() {
            dialog = dialog.set_directory(parent);
        }
        let Some(output_path) = dialog.save_file() else {
            return;
        };

        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = if self.compress.encrypt_on {
            s.headline_compressing_enc.to_owned()
        } else {
            s.headline_compressing.to_owned()
        };
        self.active_job = Some(ActiveJob {
            kind: JobKind::Compress,
            label: if self.compress.encrypt_on {
                s.job_encrypt_compress.to_owned()
            } else {
                s.job_compress.to_owned()
            },
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(self.compress.inputs.len() as u64),
            current_entry: String::new(),
        });

        app_log::log_line(
            "INFO",
            &format!(
                "job start compress: {} items -> {}",
                self.compress.inputs.len(),
                output_path.display()
            ),
        );
        let opts = self.compress.build_options(
            self.compress.preset,
            self.settings.clean_preset,
            self.settings.respect_gitignore,
            parse_custom_excludes(&self.settings.custom_excludes),
            encryption,
        );
        self.worker.compress(
            self.compress.inputs.clone(),
            output_path,
            opts,
            cancel,
            ctx.clone(),
        );
    }

    fn cancel_active_job(&mut self) {
        if let Some(job) = &self.active_job {
            job.cancel.cancel();
            self.status_headline = tr(self.active_lang).headline_stopping.to_owned();
        }
    }

    fn request_preview(&mut self, entry_idx: usize, ctx: &egui::Context) {
        let Some(archive) = self.archive_path.clone() else {
            return;
        };
        let Some((entry_path, is_dir)) = self
            .entries
            .get(entry_idx)
            .map(|entry| (entry.path.clone(), entry.is_dir))
        else {
            return;
        };
        if is_dir {
            self.preview = Some(EntryPreview::from_bytes(entry_path, Vec::new()));
            return;
        }
        let req_id = self.next_preview_req_id();
        self.preview = Some(EntryPreview::loading(entry_path.clone()));
        self.worker.load_preview(
            req_id,
            archive,
            entry_path,
            PREVIEW_MAX_BYTES,
            self.unlocked_creds.clone(),
            ctx.clone(),
        );
    }

    fn show_top_bar(&mut self, ctx: &egui::Context, palette: &CleanroomPalette) {
        let (accent_a, accent_b, _ring) = mood_accent(self.settings.mood);
        let glass_bar = if self.theme == ThemeVariant::Dark {
            Color32::from_rgba_unmultiplied(0x0D, 0x0F, 0x1E, 240)
        } else {
            Color32::from_rgba_unmultiplied(0xFA, 0xFA, 0xFF, 244)
        };
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let mut close_clicked = false;
        let mut toggle_max_clicked = false;
        let mut minimize_clicked = false;

        egui::TopBottomPanel::top("whisper_top_bar")
            .exact_height(48.0)
            .frame(
                egui::Frame::new()
                    .fill(glass_bar)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ctx, |ui| {
                // Interact with the bar background BEFORE child widgets so empty space drags
                // the frameless window while buttons cleanly win clicks.
                let bar_rect = ui.max_rect().expand2(Vec2::new(12.0, 6.0));
                let drag_resp = ui.interact(
                    bar_rect,
                    ui.id().with("custom_titlebar_drag"),
                    Sense::click_and_drag(),
                );
                if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag_resp.double_clicked() {
                    toggle_max_clicked = true;
                }

                ui.horizontal_centered(|ui| {
                    // Left: Mini Metapy emblem + brand + active context + lock status pill
                    let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    let ec = dot_rect.center();
                    ui.painter().circle_filled(
                        ec,
                        7.0,
                        Color32::from_rgba_unmultiplied(
                            accent_a.r(),
                            accent_a.g(),
                            accent_a.b(),
                            52,
                        ),
                    );
                    ui.painter()
                        .circle_filled(ec, 5.2, lerp_color(accent_a, accent_b, 0.35));
                    ui.painter().circle_filled(
                        ec + Vec2::new(-1.8, -1.8),
                        1.5,
                        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 220),
                    );

                    ui.label(
                        RichText::new("Meta-Pouch")
                            .strong()
                            .size(13.5)
                            .color(palette.text_primary),
                    );
                    ui.label(RichText::new("·").color(palette.text_muted).size(13.0));

                    let s = tr(self.active_lang);
                    let title = match self.mode {
                        AppMode::Archive => self
                            .archive_path
                            .as_deref()
                            .map_or_else(|| s.archive_default_title.to_owned(), file_name_display),
                        AppMode::Compress => s.new_archive_title.to_owned(),
                        AppMode::Diff => match &self.diff_pair {
                            Some((a, b)) => {
                                format!("{} ↔ {}", file_name_display(a), file_name_display(b))
                            }
                            None => s.diff_title.to_owned(),
                        },
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(title).size(12.5).color(palette.text_primary),
                        )
                        .truncate(),
                    );

                    if self.mode == AppMode::Archive
                        && (self.locked || self.archive_info.as_ref().is_some_and(|i| i.encrypted))
                    {
                        ui.add_space(4.0);
                        draw_lock_pill(ui, self.locked, palette, self.active_lang);
                    }

                    // Right cluster
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;

                        // Custom vector window controls (Close-to-tray, Max/Restore, Minimize)
                        if window_ctrl_button(
                            ui,
                            WindowCtrlIcon::Close,
                            palette,
                            s.btn_close_tooltip,
                        ) {
                            close_clicked = true;
                        }
                        if window_ctrl_button(
                            ui,
                            if is_maximized {
                                WindowCtrlIcon::Restore
                            } else {
                                WindowCtrlIcon::Maximize
                            },
                            palette,
                            if is_maximized {
                                s.btn_restore_tooltip
                            } else {
                                s.btn_max_tooltip
                            },
                        ) {
                            toggle_max_clicked = true;
                        }
                        if window_ctrl_button(
                            ui,
                            WindowCtrlIcon::Minimize,
                            palette,
                            s.btn_min_tooltip,
                        ) {
                            minimize_clicked = true;
                        }

                        // Subtle vertical divider between app actions and window controls
                        ui.add_space(2.0);
                        let (div_rect, _) =
                            ui.allocate_exact_size(Vec2::new(1.0, 18.0), Sense::hover());
                        ui.painter().line_segment(
                            [div_rect.center_top(), div_rect.center_bottom()],
                            Stroke::new(1.0_f32, palette.border),
                        );
                        ui.add_space(2.0);

                        // Theme toggle
                        if quiet_chip_button(ui, self.theme.label(), false, accent_a, palette) {
                            self.toggle_theme(ctx);
                        }

                        // Modules popover trigger
                        if quiet_chip_button(
                            ui,
                            s.btn_modules,
                            self.modules_popover_open,
                            accent_a,
                            palette,
                        ) {
                            self.modules_popover_open = !self.modules_popover_open;
                            if self.modules_popover_open {
                                self.pocket_popover_open = false;
                            }
                        }

                        // Persistent Metapy Pocket badge when holding stashed items
                        if !self.overlay.pocket.is_empty() {
                            let pocket_lbl =
                                fmt_pocket_badge(self.active_lang, self.overlay.pocket.len());
                            if quiet_chip_button(
                                ui,
                                &pocket_lbl,
                                self.pocket_popover_open,
                                palette.success,
                                palette,
                            ) {
                                self.pocket_popover_open = !self.pocket_popover_open;
                                if self.pocket_popover_open {
                                    self.modules_popover_open = false;
                                }
                            }
                        }

                        // Optional update notification pill when remote feed reports newer version
                        if let Some(ver) = self.available_update_ver.clone() {
                            let badge_txt = fmt_update_badge(self.active_lang, &ver);
                            if quiet_chip_button(ui, &badge_txt, true, palette.success, palette) {
                                self.open_update_destination(ctx);
                            }
                        }

                        // New compress / Open buttons
                        if quiet_chip_button(
                            ui,
                            s.btn_new_compress,
                            self.mode == AppMode::Compress,
                            accent_a,
                            palette,
                        ) {
                            self.enter_compress_mode();
                        }
                        if quiet_chip_button(ui, s.btn_open, false, accent_a, palette) {
                            self.prompt_open_archive(ctx);
                        }

                        ui.add_space(3.0);

                        // Context-pure mode tabs
                        match self.mode {
                            AppMode::Archive => {
                                segmented_pill(
                                    ui,
                                    palette,
                                    accent_a,
                                    &[
                                        (self.archive_op == ArchiveOp::Verify, s.tab_verify),
                                        (self.archive_op == ArchiveOp::Extract, s.tab_extract),
                                    ],
                                    |idx| {
                                        self.archive_op = if idx == 0 {
                                            ArchiveOp::Verify
                                        } else {
                                            ArchiveOp::Extract
                                        };
                                    },
                                );
                            }
                            AppMode::Compress => {
                                let _ =
                                    quiet_chip_button(ui, s.tab_compress, true, accent_a, palette);
                            }
                            AppMode::Diff => {
                                let _ = quiet_chip_button(ui, s.tab_diff, true, accent_a, palette);
                            }
                        }

                        ui.add_space(3.0);

                        // Mood pills (Blush | Azure | Peach | Aurora)
                        egui::Frame::new()
                            .fill(palette.neutral_badge_bg)
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(egui::Margin::symmetric(3, 2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for &mood in JellyMood::all().iter().rev() {
                                    let active = self.settings.mood == mood;
                                    let (mc, _, _) = mood_accent(mood);
                                    if mood_chip(ui, mood.label(), mc, active, palette) {
                                        self.settings.mood = mood;
                                        self.save_settings();
                                        self.metapy_phys.spawn_droplets(6, true, mood);
                                    }
                                }
                            });
                    });
                });
            });

        if minimize_clicked {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if toggle_max_clicked {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
        }
        if close_clicked {
            self.close_to_tray_and_clear(ctx);
        }
    }

    fn show_modules_popover(&mut self, ctx: &egui::Context, palette: &CleanroomPalette) {
        if !self.modules_popover_open {
            return;
        }
        let mut changed = false;
        let mut close = false;
        let mut pending_lang_pref: Option<LanguagePref> = None;
        let mut trigger_update_check = false;
        let mut open_update_now = false;
        let s = tr(self.active_lang);
        let (accent_a, _accent_b, _ring) = mood_accent(self.settings.mood);
        let card_bg = if self.theme == ThemeVariant::Dark {
            Color32::from_rgba_unmultiplied(0x13, 0x15, 0x29, 245)
        } else {
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 248)
        };

        let popover_border = if self.theme == ThemeVariant::Dark {
            Color32::from_rgb(0x3E, 0x45, 0x78)
        } else {
            Color32::from_rgb(0x9E, 0xA6, 0xCC)
        };

        egui::Area::new(egui::Id::new("modules_popover"))
            .anchor(Align2::RIGHT_TOP, egui::vec2(-16.0, 56.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.25_f32, popover_border))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(276.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(s.modules_title)
                                    .strong()
                                    .size(13.0)
                                    .color(palette.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×")
                                                    .size(14.0)
                                                    .color(palette.text_muted),
                                            )
                                            .fill(Color32::TRANSPARENT)
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);
                        ScrollArea::vertical()
                            .id_salt("modules_popover_scroll")
                            .max_height(560.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                // Language selector (Auto OS detection + 5 languages)
                                ui.label(
                                    RichText::new(s.lang_section_label)
                                        .size(11.0)
                                        .color(palette.text_muted),
                                );
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for pref in
                                        [LanguagePref::Auto, LanguagePref::Ko, LanguagePref::En]
                                    {
                                        let label = match pref {
                                            LanguagePref::Auto => s.lang_auto_label,
                                            LanguagePref::Ko => UiLanguage::Ko.chip_label(),
                                            _ => UiLanguage::En.chip_label(),
                                        };
                                        if quiet_chip_button(
                                            ui,
                                            label,
                                            self.settings.language == pref,
                                            accent_a,
                                            palette,
                                        ) {
                                            pending_lang_pref = Some(pref);
                                        }
                                    }
                                });
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for pref in
                                        [LanguagePref::Zh, LanguagePref::Ja, LanguagePref::Es]
                                    {
                                        let label = match pref {
                                            LanguagePref::Zh => UiLanguage::Zh.chip_label(),
                                            LanguagePref::Ja => UiLanguage::Ja.chip_label(),
                                            _ => UiLanguage::Es.chip_label(),
                                        };
                                        if quiet_chip_button(
                                            ui,
                                            label,
                                            self.settings.language == pref,
                                            accent_a,
                                            palette,
                                        ) {
                                            pending_lang_pref = Some(pref);
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);

                                // Quick Compress default preset (shared with Explorer overlay Quick Compress button)
                                ui.label(
                                    RichText::new(s.quick_compress_section)
                                        .size(11.0)
                                        .strong()
                                        .color(palette.text_muted),
                                );
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for &fmt in QuickCompressFormat::ALL {
                                        if quiet_chip_button(
                                            ui,
                                            fmt.label(),
                                            self.settings.quick_compress.format == fmt,
                                            accent_a,
                                            palette,
                                        ) {
                                            self.settings.quick_compress.format = fmt;
                                            changed = true;
                                        }
                                    }
                                });
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for &lvl in QuickCompressLevel::ALL {
                                        if quiet_chip_button(
                                            ui,
                                            lvl.label(s),
                                            self.settings.quick_compress.level == lvl,
                                            accent_a,
                                            palette,
                                        ) {
                                            self.settings.quick_compress.level = lvl;
                                            changed = true;
                                        }
                                    }
                                });
                                ui.add_space(2.0);
                                changed |= ui
                                    .checkbox(
                                        &mut self.settings.quick_compress.skip_incompressible,
                                        s.opt_skip_incomp,
                                    )
                                    .changed();
                                if self.settings.quick_compress.format == QuickCompressFormat::Mpch
                                {
                                    changed |= ui
                                        .checkbox(
                                            &mut self.settings.quick_compress.align_4k,
                                            s.opt_align_4k,
                                        )
                                        .changed();
                                }

                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);

                                let assistant_changed = ui
                                    .checkbox(&mut self.settings.assistant_enabled, s.opt_assistant)
                                    .changed();
                                changed |= assistant_changed;
                                if assistant_changed {
                                    self.assistant.set_enabled(self.settings.assistant_enabled);
                                    if !self.settings.assistant_enabled {
                                        self.overlay.hide();
                                    }
                                }
                                changed |= ui
                                    .checkbox(
                                        &mut self.settings.normal_file_popup,
                                        s.opt_normal_popup,
                                    )
                                    .changed();
                                let assoc_changed = ui
                                    .checkbox(&mut self.settings.mpch_file_assoc, s.opt_mpch_assoc)
                                    .changed();
                                changed |= assoc_changed;
                                if assoc_changed {
                                    let res = if self.settings.mpch_file_assoc {
                                        crate::assistant::register_mpch_association()
                                    } else {
                                        crate::assistant::unregister_mpch_association()
                                    };
                                    match res {
                                        Ok(()) => self.toasts.push(
                                            ToastKind::Success,
                                            if self.settings.mpch_file_assoc {
                                                s.assoc_registered
                                            } else {
                                                s.assoc_removed
                                            },
                                        ),
                                        Err(err) => self.toasts.push(
                                            ToastKind::Danger,
                                            format!("{}: {err}", s.assoc_failed),
                                        ),
                                    }
                                }
                                if !is_packaged_msix() {
                                    let autostart_changed = ui
                                        .checkbox(
                                            &mut self.settings.start_with_windows,
                                            s.opt_autostart,
                                        )
                                        .changed();
                                    if autostart_changed {
                                        match crate::assistant::set_autostart(
                                            self.settings.start_with_windows,
                                        ) {
                                            Ok(()) => {
                                                changed = true;
                                                self.toasts.push(
                                                    ToastKind::Success,
                                                    if self.settings.start_with_windows {
                                                        s.autostart_enabled
                                                    } else {
                                                        s.autostart_disabled
                                                    },
                                                );
                                            }
                                            Err(err) => {
                                                self.settings.start_with_windows =
                                                    !self.settings.start_with_windows;
                                                self.toasts.push(
                                                    ToastKind::Danger,
                                                    format!("{}: {err}", s.autostart_failed),
                                                );
                                            }
                                        }
                                    }
                                }
                                let dup_changed = ui
                                    .checkbox(&mut self.settings.dup_check, s.opt_dup_check)
                                    .changed();
                                changed |= dup_changed;
                                changed |= ui
                                    .checkbox(&mut self.settings.metapy_pocket, s.opt_pocket)
                                    .changed();
                                changed |= ui
                                    .checkbox(&mut self.settings.smart_extract, s.opt_smart_extract)
                                    .changed();
                                changed |= ui
                                    .checkbox(
                                        &mut self.settings.trash_after_extract,
                                        s.opt_trash_after_extract,
                                    )
                                    .changed();
                                changed |= ui
                                    .checkbox(
                                        &mut self.settings.clean_compress,
                                        s.opt_clean_compress,
                                    )
                                    .changed();
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for preset in [
                                        CleanExcludePreset::None,
                                        CleanExcludePreset::OsJunk,
                                        CleanExcludePreset::DevClean,
                                    ] {
                                        if quiet_chip_button(
                                            ui,
                                            clean_preset_label(preset, s),
                                            self.settings.clean_preset == preset,
                                            accent_a,
                                            palette,
                                        ) {
                                            self.settings.clean_preset = preset;
                                            changed = true;
                                        }
                                    }
                                });
                                changed |= ui
                                    .checkbox(
                                        &mut self.settings.respect_gitignore,
                                        s.opt_respect_gitignore,
                                    )
                                    .changed();
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(s.custom_excludes_label)
                                            .size(11.0)
                                            .color(palette.text_muted),
                                    );
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(
                                                &mut self.settings.custom_excludes,
                                            )
                                            .hint_text(s.custom_excludes_hint)
                                            .desired_width(ui.available_width().max(80.0)),
                                        )
                                        .changed();
                                });
                                changed |= ui
                                    .checkbox(&mut self.settings.img_tools, s.opt_img_tools)
                                    .changed();
                                changed |= ui
                                    .checkbox(
                                        &mut self.settings.online_feed_enabled,
                                        s.opt_online_feed,
                                    )
                                    .changed();
                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(2.0);
                                changed |= ui
                                    .checkbox(&mut self.settings.mcp_ai_enabled, s.opt_mcp_ai)
                                    .changed();

                                if dup_changed && self.settings.dup_check {
                                    self.maybe_trigger_dup_check(ctx);
                                }

                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(4.0);

                                let update_label = if let Some(ver) = &self.available_update_ver {
                                    format!("{} (v{ver})", s.btn_check_update)
                                } else if self.feed_checking {
                                    s.btn_checking_update.to_owned()
                                } else {
                                    format!(
                                        "{} (v{})",
                                        s.btn_check_update,
                                        env!("CARGO_PKG_VERSION")
                                    )
                                };
                                let update_btn = egui::Button::new(
                                    RichText::new(update_label).size(11.5).color(
                                        if self.available_update_ver.is_some() {
                                            palette.success
                                        } else {
                                            palette.text_primary
                                        },
                                    ),
                                )
                                .fill(palette.neutral_badge_bg)
                                .stroke(Stroke::new(
                                    0.8_f32,
                                    if self.available_update_ver.is_some() {
                                        palette.success
                                    } else {
                                        palette.border
                                    },
                                ))
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(ui.available_width(), 28.0));
                                if ui.add(update_btn).clicked() {
                                    if self.available_update_ver.is_some() {
                                        open_update_now = true;
                                    } else if !self.feed_checking {
                                        trigger_update_check = true;
                                    }
                                }
                                ui.add_space(4.0);
                                let sponsor_btn = egui::Button::new(
                                    RichText::new(s.btn_sponsor_inquiry)
                                        .size(11.5)
                                        .color(accent_a),
                                )
                                .fill(palette.neutral_badge_bg)
                                .stroke(Stroke::new(0.8_f32, palette.border))
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(ui.available_width(), 28.0));
                                if ui.add(sponsor_btn).clicked() {
                                    let _opened = open_external_url(SPONSOR_INQUIRY_URL);
                                    ctx.copy_text(SPONSOR_INQUIRY_URL.to_owned());
                                    self.toasts.push(ToastKind::Info, s.sponsor_link_copied);
                                }
                                ui.add_space(4.0);
                                let quit_btn = egui::Button::new(
                                    RichText::new(s.btn_quit_app)
                                        .size(11.5)
                                        .color(palette.danger),
                                )
                                .fill(palette.danger_bg)
                                .stroke(Stroke::new(0.8_f32, palette.danger))
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(ui.available_width(), 28.0));
                                if ui.add(quit_btn).clicked() {
                                    self.request_full_exit(ctx);
                                }
                            });
                    });
            });

        if let Some(pref) = pending_lang_pref {
            self.settings.language = pref;
            changed = true;
            let resolved = pref.resolve();
            self.apply_language(ctx, resolved);
        }
        if open_update_now {
            self.open_update_destination(ctx);
        }
        if trigger_update_check {
            self.feed_checking = true;
            spawn_feed_sync(ctx.clone(), self.feed_tx.clone(), true);
        }
        if changed {
            self.save_settings();
            self.overlay.sync_shared(&self.settings);
        }
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.modules_popover_open = false;
        }
    }

    fn show_central_body(&mut self, ctx: &egui::Context, palette: &CleanroomPalette) {
        let (accent_a, accent_b, _ring) = mood_accent(self.settings.mood);
        let state = self.current_metapy_state();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(palette.window_bg))
            .show(ctx, |ui| {
                let full_rect = ui.max_rect();
                paint_aura_backdrop(
                    ui.painter(),
                    full_rect,
                    palette,
                    accent_a,
                    accent_b,
                    self.theme,
                    self.metapy_rect.map(|r| r.center()),
                );

                let pad = 18.0;
                let inner = full_rect.shrink(pad);
                let avail_w = inner.width().max(600.0);
                let hero_w = (avail_w * 0.37).clamp(280.0, 420.0);

                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                    ui.horizontal_top(|ui| {
                        // Left Hero Column
                        ui.allocate_ui_with_layout(
                            Vec2::new(hero_w, inner.height()),
                            egui::Layout::top_down(egui::Align::Center),
                            |ui| {
                                self.show_hero_column(ctx, ui, palette, state, accent_a, accent_b);
                            },
                        );

                        ui.add_space(16.0);

                        // Right Frosted Contents Column
                        let right_w = (ui.available_width()).max(260.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(right_w, inner.height()),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                self.show_contents_column(ctx, ui, palette, accent_a);
                            },
                        );
                    });
                });
            });
    }

    fn show_hero_column(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        state: MetapyVisualState,
        accent_a: Color32,
        accent_b: Color32,
    ) {
        let s = tr(self.active_lang);
        let busy_or_locked =
            self.active_job.is_some() || (self.mode == AppMode::Archive && self.locked);
        let mut timed_ad_state: Option<(f32, f32, f32)> = None;
        if self.demo_mode && !busy_or_locked {
            const STAGE_LEN: f32 = 3.2;
            let t = self.metapy_phys.time_s();
            let stage = ((t / STAGE_LEN) as usize) % s.ad_stages.len();
            let elapsed_in_stage = t % STAGE_LEN;
            if stage != self.demo_ad_stage {
                self.demo_ad_stage = stage;
                self.metapy_phys.poke();
                self.metapy_phys.spawn_droplets(5, true, self.settings.mood);
            }
            self.metapy_phys.set_speaking(elapsed_in_stage < 2.25);
        } else if busy_or_locked || !self.settings.online_feed_enabled {
            self.main_ad_started_at = None;
            self.metapy_phys.set_speaking(false);
        } else {
            if self.main_ad_started_at.is_none()
                && should_start_main_ad(
                    self.demo_mode,
                    self.parked_in_tray,
                    self.cli_theme_override,
                    self.settings.online_feed_enabled,
                    self.settings
                        .is_ad_cooldown_ready(now_unix_secs(), DEFAULT_AD_COOLDOWN_SECS),
                )
            {
                self.settings.last_ad_shown_unix_secs = now_unix_secs();
                self.save_settings();
                self.main_ad_started_at = Some(Instant::now());
                self.metapy_phys.poke();
                self.metapy_phys.spawn_droplets(5, true, self.settings.mood);
            }
            if let Some(started) = self.main_ad_started_at {
                let elapsed = started.elapsed().as_secs_f32();
                if elapsed >= AD_SHOW_DURATION_SECS {
                    self.main_ad_started_at = None;
                    self.metapy_phys.set_speaking(false);
                } else {
                    let reveal = if elapsed < 0.45 {
                        let p = (elapsed / 0.45).clamp(0.0, 1.0);
                        1.0 - (1.0 - p).powi(3)
                    } else if AD_SHOW_DURATION_SECS - elapsed < 0.45 {
                        let p = ((AD_SHOW_DURATION_SECS - elapsed) / 0.45).clamp(0.0, 1.0);
                        p * p * (3.0 - 2.0 * p)
                    } else {
                        1.0
                    };
                    let rem_frac = (1.0 - elapsed / AD_SHOW_DURATION_SECS).clamp(0.0, 1.0);
                    self.metapy_phys.set_speaking(elapsed < 4.0);
                    timed_ad_state = Some((elapsed, reveal, rem_frac));
                }
            } else {
                self.metapy_phys.set_speaking(false);
            }
        }
        let show_ad_props = (self.demo_mode && !busy_or_locked) || timed_ad_state.is_some();

        // Clear expired interaction speech bubble.
        if let Some((_, expires_at)) = &self.metapy_quip
            && Instant::now() >= *expires_at
        {
            self.metapy_quip = None;
        }
        let show_quip = !show_ad_props && self.metapy_quip.is_some();

        let bubble_overhang = if show_ad_props || show_quip {
            26.0
        } else {
            0.0
        };
        let mut core_below_top = METAPY_SIZE + 76.0;
        if self.mode == AppMode::Archive && self.locked {
            core_below_top += 110.0;
        }
        if self.active_job.is_some() {
            core_below_top += 64.0;
        }
        let total_visual_h = bubble_overhang + core_below_top;
        let min_visual_top = if show_ad_props || show_quip {
            20.0
        } else {
            12.0
        };
        let avail_h = ui.available_height();
        let ideal_visual_top = ((avail_h - total_visual_h) * 0.44).max(min_visual_top);
        let top_pad = ideal_visual_top + bubble_overhang;
        ui.add_space(top_pad);

        // Metapy Jelly widget (200x200)
        let (rect, _resp) = ui.allocate_exact_size(Vec2::splat(METAPY_SIZE), Sense::hover());
        self.metapy_rect = Some(rect);
        let dark_mode = self.theme == ThemeVariant::Dark;
        let metapy_resp = show_metapy_widget(
            ui,
            rect,
            self.settings.mood,
            state,
            &mut self.metapy_phys,
            self.gl_renderer.as_ref(),
            dark_mode,
        );
        if metapy_resp.double_clicked() {
            let next_mood = match self.settings.mood {
                JellyMood::Blush => JellyMood::Azure,
                JellyMood::Azure => JellyMood::Peach,
                JellyMood::Peach => JellyMood::Aurora,
                JellyMood::Aurora => JellyMood::Blush,
            };
            self.settings.mood = next_mood;
            self.save_settings();
            self.overlay.sync_shared(&self.settings);
            self.metapy_phys.celebrate_jump(next_mood);
            self.set_metapy_quip(s.quip_mood_jump.to_owned(), 2.4);
        } else if metapy_resp.dragged() {
            let delta = metapy_resp.drag_delta();
            self.metapy_phys.pet(delta.x, delta.y, self.settings.mood);
            self.metapy_pet_accum += delta.length();
            if self.metapy_pet_accum >= 28.0 {
                self.metapy_pet_accum = 0.0;
                self.set_metapy_quip(s.quip_pet.to_owned(), 2.0);
            }
        } else if metapy_resp.clicked() {
            let now = Instant::now();
            if self
                .metapy_last_poke
                .is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_millis(1800))
            {
                self.metapy_poke_combo = self.metapy_poke_combo.wrapping_add(1);
            } else {
                self.metapy_poke_combo = 0;
            }
            self.metapy_last_poke = Some(now);
            let idx = self.metapy_poke_combo % s.quip_pokes.len();
            self.set_metapy_quip(s.quip_pokes[idx].to_owned(), 2.0);
        }
        if !metapy_resp.dragged() {
            self.metapy_pet_accum = (self.metapy_pet_accum * 0.85).max(0.0);
        }

        if show_quip && let Some((quip_text, _)) = &self.metapy_quip {
            paint_metapy_speech_bubble(
                ui,
                rect,
                self.settings.mood,
                &self.metapy_phys,
                quip_text,
                dark_mode,
            );
        }

        if show_ad_props {
            let remote_ad = if self.settings.online_feed_enabled && !self.demo_mode {
                self.remote_feed.as_ref().and_then(|f| f.ads.first())
            } else {
                None
            };
            let (full_speech, panel_title, panel_sub, target_url): (&str, &str, &str, &str) =
                if let Some(ad) = remote_ad {
                    (
                        ad.speech.pick(self.active_lang).unwrap_or(s.idle_ad.0),
                        ad.panel_title.pick(self.active_lang).unwrap_or(s.idle_ad.1),
                        ad.panel_sub.pick(self.active_lang).unwrap_or(s.idle_ad.2),
                        ad.url.as_str(),
                    )
                } else if self.demo_mode {
                    let st = s.ad_stages[self.demo_ad_stage % s.ad_stages.len()];
                    (st.0, st.1, st.2, SPONSOR_INQUIRY_URL)
                } else {
                    (s.idle_ad.0, s.idle_ad.1, s.idle_ad.2, SPONSOR_INQUIRY_URL)
                };
            let speech_buf;
            let speech_text = if self.demo_mode {
                let elapsed_in_stage = self.metapy_phys.time_s() % 3.2;
                let total_chars = full_speech.chars().count();
                let frac = (elapsed_in_stage / 1.35).clamp(0.0, 1.0);
                let visible_chars = ((total_chars as f32 * frac).ceil() as usize).max(1);
                speech_buf = full_speech.chars().take(visible_chars).collect::<String>();
                speech_buf.as_str()
            } else if let Some((elapsed, _, _)) = timed_ad_state {
                let total_chars = full_speech.chars().count();
                let frac = (elapsed / 1.35).clamp(0.0, 1.0);
                let visible_chars = ((total_chars as f32 * frac).ceil() as usize).max(1);
                speech_buf = full_speech.chars().take(visible_chars).collect::<String>();
                speech_buf.as_str()
            } else {
                full_speech
            };
            let (reveal, remaining_frac) = match timed_ad_state {
                Some((_, rev, rem)) => (rev, Some(rem)),
                None => (1.0, None),
            };
            let props = MetapyAdProps {
                speech_text,
                panel_title,
                panel_sub,
                close_tooltip: s.ad_close_tooltip,
                panel_tooltip: s.ad_panel_tooltip,
                dark_mode,
                reveal,
                remaining_frac,
            };
            let (panel_resp, dismiss_clicked) =
                paint_metapy_ad_props(ui, rect, self.settings.mood, &self.metapy_phys, &props);
            if dismiss_clicked {
                self.main_ad_started_at = None;
                self.metapy_phys.set_speaking(false);
            }
            if panel_resp.clicked() {
                let url_owned = target_url.to_owned();
                let opened = open_external_url(&url_owned);
                ctx.copy_text(url_owned);
                self.main_ad_started_at = None;
                self.metapy_phys.set_speaking(false);
                self.metapy_phys.poke();
                self.metapy_phys.spawn_droplets(5, true, self.settings.mood);
                self.toasts.push(
                    ToastKind::Info,
                    if opened {
                        s.toast_ad_link_opened
                    } else {
                        s.toast_ad_link_copied
                    },
                );
            }
        }

        ui.add_space(12.0);

        // Crisp 1-line status headline
        ui.label(
            RichText::new(&self.status_headline)
                .strong()
                .size(17.5)
                .color(palette.text_primary),
        );

        ui.add_space(6.0);

        // Accurate real mono telemetry
        let (tele_primary, tele_secondary) = self.build_telemetry_lines();
        ui.label(
            RichText::new(tele_primary)
                .monospace()
                .size(11.5)
                .color(accent_a),
        );
        if let Some(sub) = tele_secondary {
            ui.add_space(2.0);
            ui.label(
                RichText::new(sub)
                    .monospace()
                    .size(10.5)
                    .color(palette.text_muted),
            );
        }

        // Inline Password Unlock Capsule when locked
        if self.mode == AppMode::Archive && self.locked {
            ui.add_space(14.0);
            self.show_unlock_capsule(ctx, ui, palette, accent_a, accent_b);
        }

        // Thin mood progress bar during active job
        if let Some(job) = &self.active_job {
            ui.add_space(16.0);
            let frac = match job.files_total {
                Some(total) if total > 0 => (job.files_done as f32 / total as f32).clamp(0.0, 1.0),
                _ => ((self.metapy_phys.time_s() * 0.6).sin() * 0.35 + 0.5).clamp(0.08, 0.92),
            };
            let bar_w = (ui.available_width() - 36.0).clamp(180.0, 290.0);
            let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 6.0), Sense::hover());
            ui.painter()
                .rect_filled(bar_rect, CornerRadius::same(3), palette.neutral_badge_bg);
            let fill_w = (bar_rect.width() * frac).max(6.0);
            let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_rect.height()));
            paint_gradient_pill(ui.painter(), fill_rect, accent_a, accent_b, 3.0);

            ui.add_space(6.0);
            let caption = match job.files_total {
                Some(total) => format!(
                    "{} · {}/{} · {:.0} MiB/s · PEAK {:.0}",
                    job.label,
                    job.files_done,
                    total,
                    self.live_mb_s,
                    self.chart.peak()
                ),
                None => format!(
                    "{} · {} · {:.0} MiB/s",
                    job.label, job.files_done, self.live_mb_s
                ),
            };
            ui.label(
                RichText::new(caption)
                    .monospace()
                    .size(10.5)
                    .color(palette.text_muted),
            );
            if !job.current_entry.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(&job.current_entry)
                            .monospace()
                            .size(9.5)
                            .color(palette.text_muted),
                    )
                    .truncate(),
                );
            }
        }

        // Sleek inline toast notifications in the open hero space below 매타피
        let remaining_h = ui.available_height();
        if remaining_h > 44.0 {
            ui.add_space((remaining_h * 0.12).clamp(12.0, 22.0));
            let toast_w = (ui.available_width() - 28.0).clamp(160.0, 320.0);
            self.toasts.show_inline(ui, palette, toast_w);
        }
    }

    fn build_telemetry_lines(&self) -> (String, Option<String>) {
        let s = tr(self.active_lang);
        match self.mode {
            AppMode::Archive => {
                if let Some(info) = &self.archive_info {
                    let line1 = format!(
                        "{} · {} · {}",
                        format_display_name(info.format),
                        cipher_display_name(info.cipher, self.active_lang),
                        format_bytes(info.file_size),
                    );
                    let line2 = if self.locked && self.entries.is_empty() {
                        Some(s.headline_header_only_locked.to_owned())
                    } else {
                        let compressed_str =
                            if info.total_compressed == 0 && info.total_uncompressed > 0 {
                                format_bytes(info.file_size)
                            } else {
                                format_bytes(info.total_compressed)
                            };
                        Some(fmt_archive_stats(
                            self.active_lang,
                            info.entry_count,
                            &format_bytes(info.total_uncompressed),
                            &compressed_str,
                            info.ratio_pct,
                        ))
                    };
                    (line1, line2)
                } else {
                    (s.headline_no_archive.to_owned(), None)
                }
            }
            AppMode::Compress => {
                let cipher_str = if self.compress.encrypt_on {
                    cipher_display_name(self.compress.cipher.cipher_id(), self.active_lang)
                } else {
                    s.enc_none
                };
                let line1 = format!(
                    "{} · {} · {}",
                    format_display_name(self.compress.preset.format()),
                    codec_display_name(self.compress.preset.codec()),
                    cipher_str
                );
                let total_bytes = self.compress.total_cached_bytes;
                let line2 = (!self.compress.inputs.is_empty()).then(|| {
                    fmt_compress_stats(
                        self.active_lang,
                        self.compress.inputs.len(),
                        &format_bytes(total_bytes),
                    )
                });
                (line1, line2)
            }
            AppMode::Diff => {
                let line1 = match &self.diff_pair {
                    Some((a, b)) => format!("{} ↔ {}", file_name_display(a), file_name_display(b)),
                    None => s.diff_title.to_owned(),
                };
                let line2 = self.diff_report.as_ref().map(|r| {
                    format!(
                        "+{} {} · -{} {} · ~{} {} · ={} {}",
                        r.added,
                        s.diff_added,
                        r.removed,
                        s.diff_removed,
                        r.modified,
                        s.diff_modified,
                        r.unchanged,
                        s.diff_unchanged
                    )
                });
                (line1, line2)
            }
        }
    }

    fn show_unlock_capsule(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        accent_a: Color32,
        accent_b: Color32,
    ) {
        let border_col = if self.unlock_error.is_some() {
            palette.danger
        } else {
            Color32::from_rgba_unmultiplied(accent_a.r(), accent_a.g(), accent_a.b(), 140)
        };
        let card_bg = if self.theme == ThemeVariant::Dark {
            Color32::from_rgba_unmultiplied(0x16, 0x16, 0x2B, 224)
        } else {
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 232)
        };

        let s = tr(self.active_lang);
        let mut submit = false;
        egui::Frame::new()
            .fill(card_bg)
            .stroke(Stroke::new(1.2_f32, border_col))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 24.0).clamp(240.0, 320.0));
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let input = ui.add(
                            egui::TextEdit::singleline(&mut self.unlock_password)
                                .password(!self.show_unlock_pw)
                                .hint_text(s.pw_placeholder)
                                .desired_width((ui.available_width() - 56.0).max(120.0)),
                        );
                        if input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        let eye_label = if self.show_unlock_pw {
                            s.btn_hide
                        } else {
                            s.btn_show
                        };
                        if ui.small_button(eye_label).clicked() {
                            self.show_unlock_pw = !self.show_unlock_pw;
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.small_button(s.btn_add_keyfile).clicked()
                            && let Some(kf) = rfd::FileDialog::new().pick_file()
                        {
                            self.unlock_keyfile = Some(kf);
                        }
                        if let Some(kf) = self.unlock_keyfile.clone() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(file_name_display(&kf))
                                        .monospace()
                                        .size(10.0)
                                        .color(palette.text_muted),
                                )
                                .truncate(),
                            );
                            if ui.small_button("×").clicked() {
                                self.unlock_keyfile = None;
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if gradient_cta_button(
                                ui,
                                s.btn_unlock_open,
                                accent_a,
                                accent_b,
                                68.0,
                                28.0,
                            ) {
                                submit = true;
                            }
                        });
                    });

                    if let Some(err) = &self.unlock_error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).size(11.0).color(palette.danger));
                    }
                });
            });

        if submit {
            self.submit_unlock(ctx);
        }
    }

    fn show_contents_column(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        accent_a: Color32,
    ) {
        let glass_bg = if self.theme == ThemeVariant::Dark {
            Color32::from_rgba_unmultiplied(0x11, 0x13, 0x26, 204)
        } else {
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 218)
        };

        egui::Frame::new()
            .fill(glass_bg)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(CornerRadius::same(18))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                match self.mode {
                    AppMode::Archive => self.show_archive_contents(ctx, ui, palette, accent_a),
                    AppMode::Compress => self.show_compress_contents(ctx, ui, palette, accent_a),
                    AppMode::Diff => self.show_diff_contents(ctx, ui, palette, accent_a),
                }
            });
    }

    fn show_archive_contents(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        accent_a: Color32,
    ) {
        let s = tr(self.active_lang);
        // Search & category filter toolbar
        ui.horizontal(|ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.filter_text)
                    .hint_text(s.search_hint)
                    .desired_width((ui.available_width() - 296.0).clamp(120.0, 260.0)),
            );
            let mut rebuild = search.changed();
            for &cat in CategoryFilter::ALL {
                let selected = self.category == cat;
                if quiet_chip_button(
                    ui,
                    cat.label_in(self.active_lang),
                    selected,
                    accent_a,
                    palette,
                ) {
                    self.category = cat;
                    rebuild = true;
                }
            }
            if rebuild {
                self.view_indices = rebuild_view_indices(
                    &self.entries,
                    &self.filter_text,
                    self.category,
                    self.sort,
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(fmt_count_short(self.active_lang, self.view_indices.len()))
                        .monospace()
                        .size(11.0)
                        .color(palette.text_muted),
                );
            });
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        if self.locked && self.entries.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(s.locked_panel_title)
                            .strong()
                            .size(14.0)
                            .color(palette.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(s.locked_panel_desc)
                            .size(12.0)
                            .color(palette.text_muted),
                    );
                });
            });
            return;
        }

        let has_preview = self.preview.is_some();
        let avail_h = ui.available_height().max(160.0);
        let grid_h = if has_preview {
            (avail_h * 0.60).max(120.0)
        } else {
            avail_h
        };

        let actions = ui
            .allocate_ui(Vec2::new(ui.available_width(), grid_h), |ui| {
                show_virtual_grid(
                    ui,
                    palette,
                    &self.entries,
                    &self.view_indices,
                    &mut self.selected_row,
                    &mut self.checked_paths,
                    &mut self.sort,
                    self.active_lang,
                )
            })
            .inner;

        if actions.sort_changed {
            self.view_indices =
                rebuild_view_indices(&self.entries, &self.filter_text, self.category, self.sort);
        }
        if let Some(entry_idx) = actions.preview_entry {
            self.request_preview(entry_idx, ctx);
        }
        if let Some(single) = actions.extract_single {
            self.start_extract(ctx, Some(vec![single]));
        }
        if let Some(path_str) = actions.copy_path {
            ctx.copy_text(path_str);
            self.toasts.push(ToastKind::Info, s.toast_path_copied);
        }

        if has_preview {
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            let mut close_preview = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(s.preview_title)
                        .strong()
                        .size(11.0)
                        .color(palette.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("×").size(13.0).color(palette.text_muted),
                            )
                            .fill(Color32::TRANSPARENT)
                            .frame(false),
                        )
                        .clicked()
                    {
                        close_preview = true;
                    }
                });
            });
            show_inspector(
                ui,
                palette,
                self.preview.as_ref(),
                &mut self.inspector_tab,
                self.active_lang,
            );
            if close_preview {
                self.preview = None;
            }
        }
    }

    fn show_compress_contents(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        accent_a: Color32,
    ) {
        let s = tr(self.active_lang);
        ui.horizontal(|ui| {
            if quiet_chip_button(ui, s.btn_add_files, false, accent_a, palette) {
                self.prompt_add_files(ctx);
            }
            if quiet_chip_button(ui, s.btn_add_folder, false, accent_a, palette) {
                self.prompt_add_folder(ctx);
            }
            if !self.compress.inputs.is_empty()
                && quiet_chip_button(ui, s.btn_clear, false, accent_a, palette)
            {
                self.compress.clear_inputs();
                self.loupe.open = false;
                self.exclude_dry_run = None;
                self.exclude_dry_run_key = None;
                self.status_headline = s.headline_drop_files.to_owned();
            }
            let two_archives = self.compress.inputs.len() == 2
                && self
                    .compress
                    .inputs
                    .iter()
                    .all(|p| p.is_file() && FormatId::from_path(p).is_some());
            if two_archives && quiet_chip_button(ui, s.ov_archive_diff, false, accent_a, palette) {
                let a = self.compress.inputs[0].clone();
                let b = self.compress.inputs[1].clone();
                self.start_diff_archives(a, b, ctx);
            }
            let all_images = self.settings.img_tools
                && !self.compress.inputs.is_empty()
                && self
                    .compress
                    .inputs
                    .iter()
                    .all(|p| !p.is_dir() && is_supported_image_path(p));
            if all_images
                && quiet_chip_button(ui, s.loupe_compare_btn, self.loupe.open, accent_a, palette)
            {
                if self.loupe.open {
                    self.loupe.open = false;
                } else {
                    let imgs = self.compress.inputs.clone();
                    self.open_loupe(imgs, ctx);
                }
            }
            if all_images && quiet_chip_button(ui, s.ov_image_diet, false, accent_a, palette) {
                let imgs = self.compress.inputs.clone();
                let opts = self.settings.image_diet;
                self.start_image_diet(imgs, opts, ctx);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let total_bytes = self.compress.total_cached_bytes;
                ui.label(
                    RichText::new(format!(
                        "{}개 · {}",
                        self.compress.inputs.len(),
                        format_bytes(total_bytes)
                    ))
                    .monospace()
                    .size(11.0)
                    .color(palette.text_muted),
                );

                // Instant BLAKE3 duplicate comparison pill
                if self.settings.dup_check
                    && self.compress.inputs.len() == 2
                    && let Some(dup) = &self.compress.dup_result
                {
                    let (label, fg, bg) = if dup.identical {
                        ("✓ 내용 완전 동일", palette.success, palette.success_bg)
                    } else {
                        ("내용 다름", palette.text_muted, palette.neutral_badge_bg)
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            let tip = format!(
                                "{} ({}) vs {} ({})",
                                file_name_display(&dup.path_a),
                                format_bytes(dup.bytes_a),
                                file_name_display(&dup.path_b),
                                format_bytes(dup.bytes_b),
                            );
                            ui.label(RichText::new(label).strong().size(10.5).color(fg))
                                .on_hover_text(tip);
                        });
                }
            });
        });

        ui.add_space(6.0);
        if self.loupe.open {
            self.show_loupe_panel(ctx, ui, palette, accent_a);
            return;
        }
        self.show_compress_settings_bar(ctx, ui, palette, accent_a);
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        if self.compress.inputs.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(s.compress_drop_title)
                            .strong()
                            .size(14.0)
                            .color(palette.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(s.compress_drop_desc)
                            .size(12.0)
                            .color(palette.text_muted),
                    );
                });
            });
            return;
        }

        let mut remove_idx = None;
        ScrollArea::vertical()
            .id_salt("compress_queue_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (idx, path) in self.compress.inputs.iter().enumerate() {
                    let (is_dir, cached_size) = self.compress.meta_of(path);
                    let size_txt = cached_size.map(format_bytes).unwrap_or_else(|| {
                        if is_dir {
                            s.folder_word.to_owned()
                        } else {
                            "-".to_owned()
                        }
                    });
                    let row_bg = if idx.is_multiple_of(2) {
                        palette.row_bg
                    } else {
                        palette.row_stripe
                    };
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(
                            row_bg.r(),
                            row_bg.g(),
                            row_bg.b(),
                            180,
                        ))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (tag, tag_col) = if is_dir {
                                    ("DIR", palette.info)
                                } else {
                                    ("FILE", accent_a)
                                };
                                ui.label(
                                    RichText::new(tag)
                                        .monospace()
                                        .strong()
                                        .size(9.5)
                                        .color(tag_col),
                                );
                                ui.vertical(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(file_name_display(path))
                                                .strong()
                                                .size(12.5)
                                                .color(palette.text_primary),
                                        )
                                        .truncate(),
                                    );
                                    if let Some(parent) = path.parent() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(parent.to_string_lossy().as_ref())
                                                    .size(10.0)
                                                    .color(palette.text_muted),
                                            )
                                            .truncate(),
                                        );
                                    }
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×")
                                                        .size(13.0)
                                                        .color(palette.text_muted),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                        ui.label(
                                            RichText::new(size_txt)
                                                .monospace()
                                                .size(11.0)
                                                .color(palette.text_muted),
                                        );
                                    },
                                );
                            });
                        });
                    ui.add_space(4.0);
                }
            });

        if let Some(idx) = remove_idx {
            self.compress.remove_at(idx);
            self.status_headline = if self.compress.inputs.is_empty() {
                s.headline_drop_files.to_owned()
            } else {
                fmt_items_ready(self.active_lang, self.compress.inputs.len())
            };
            self.maybe_trigger_dup_check(ctx);
            self.maybe_refresh_exclude_dry_run(ctx);
        }
    }

    fn show_loupe_panel(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        accent_a: Color32,
    ) {
        let s = tr(self.active_lang);
        let (_, accent_b, _) = mood_accent(self.settings.mood);
        if let Some(due) = self.loupe.debounce_at
            && Instant::now() >= due
        {
            self.loupe.debounce_at = None;
            if let Some(path) = self.loupe.path.clone() {
                self.request_loupe_preview(path, ctx);
            }
        }

        let card_border = if self.theme == ThemeVariant::Dark {
            Color32::from_rgb(0x36, 0x3C, 0x6A)
        } else {
            Color32::from_rgb(0xA6, 0xAE, 0xD4)
        };
        let mut close_loupe = false;
        let mut start_diet = false;
        let mut opts_changed = false;

        // Header row: title + filename + EXIF privacy badge + close button
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(s.loupe_title)
                    .strong()
                    .size(12.5)
                    .color(palette.text_primary),
            );
            if let Some(p) = &self.loupe.path {
                ui.add(
                    egui::Label::new(
                        RichText::new(file_name_display(p))
                            .monospace()
                            .size(11.0)
                            .color(palette.text_muted),
                    )
                    .truncate(),
                );
            }
            if let Some(exif_txt) = fmt_exif_badge(
                self.active_lang,
                self.loupe.exif_audit.gps_files,
                self.loupe.exif_audit.camera_files,
                self.loupe.exif_audit.datetime_files,
            ) {
                let is_gps = self.loupe.exif_audit.gps_files > 0;
                let (fg, bg) = if is_gps {
                    (palette.warning, palette.warning_bg)
                } else {
                    (accent_a, palette.neutral_badge_bg)
                };
                egui::Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(1.0_f32, fg))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(exif_txt).strong().size(10.5).color(fg));
                    });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if quiet_chip_button(ui, s.loupe_close, false, accent_a, palette) {
                    close_loupe = true;
                }
            });
        });

        ui.add_space(6.0);

        // Split Before/After canvas
        let controls_reserve = 112.0_f32;
        let canvas_h = (ui.available_height() - controls_reserve).max(160.0);
        let canvas_w = ui.available_width().max(220.0);
        let (canvas_rect, canvas_resp) =
            ui.allocate_exact_size(Vec2::new(canvas_w, canvas_h), Sense::click_and_drag());
        let canvas_bg = if self.theme == ThemeVariant::Dark {
            Color32::from_rgb(0x0B, 0x0D, 0x1A)
        } else {
            Color32::from_rgb(0xEC, 0xEF, 0xF9)
        };
        ui.painter()
            .rect_filled(canvas_rect, CornerRadius::same(12), canvas_bg);
        ui.painter().rect_stroke(
            canvas_rect,
            CornerRadius::same(12),
            Stroke::new(1.0_f32, card_border),
            egui::StrokeKind::Inside,
        );

        if let (Some(orig_tex), Some(diet_tex), Some(prev)) = (
            &self.loupe.orig_tex,
            &self.loupe.diet_tex,
            &self.loupe.preview,
        ) {
            let pw = prev.width.max(1) as f32;
            let ph = prev.height.max(1) as f32;
            let inner = canvas_rect.shrink(6.0);
            let scale = (inner.width() / pw).min(inner.height() / ph);
            let draw_size = Vec2::new(pw * scale, ph * scale);
            let img_rect = Rect::from_center_size(inner.center(), draw_size);

            if (canvas_resp.dragged() || canvas_resp.clicked())
                && let Some(pos) = canvas_resp.interact_pointer_pos()
            {
                self.loupe.split = ((pos.x - img_rect.left()) / img_rect.width()).clamp(0.0, 1.0);
            }
            if canvas_resp.hovered() || canvas_resp.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }

            let split = self.loupe.split.clamp(0.0, 1.0);
            let split_x = img_rect.left() + img_rect.width() * split;
            let left_rect = Rect::from_min_max(img_rect.min, Pos2::new(split_x, img_rect.max.y));
            let right_rect = Rect::from_min_max(Pos2::new(split_x, img_rect.min.y), img_rect.max);

            if left_rect.width() > 0.5 {
                let uv_left = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(split, 1.0));
                ui.painter()
                    .image(orig_tex.id(), left_rect, uv_left, Color32::WHITE);
            }
            if right_rect.width() > 0.5 {
                let uv_right = Rect::from_min_max(Pos2::new(split, 0.0), Pos2::new(1.0, 1.0));
                ui.painter()
                    .image(diet_tex.id(), right_rect, uv_right, Color32::WHITE);
            }

            // Vertical curtain line and circular drag handle
            ui.painter().line_segment(
                [
                    Pos2::new(split_x, img_rect.top()),
                    Pos2::new(split_x, img_rect.bottom()),
                ],
                Stroke::new(2.0_f32, Color32::WHITE),
            );
            let handle_c = Pos2::new(split_x, img_rect.center().y);
            ui.painter().circle_filled(handle_c, 13.0, accent_a);
            ui.painter()
                .circle_stroke(handle_c, 13.0, Stroke::new(1.8_f32, Color32::WHITE));
            ui.painter().text(
                handle_c,
                Align2::CENTER_CENTER,
                "◄►",
                FontId::proportional(9.5),
                Color32::WHITE,
            );

            // Corner Before / After labels
            let tag_bg = Color32::from_rgba_unmultiplied(0x0D, 0x0F, 0x1E, 210);
            let before_rect =
                Rect::from_min_size(img_rect.min + Vec2::splat(8.0), Vec2::new(56.0, 20.0));
            ui.painter()
                .rect_filled(before_rect, CornerRadius::same(6), tag_bg);
            ui.painter().text(
                before_rect.center(),
                Align2::CENTER_CENTER,
                s.loupe_before,
                FontId::proportional(10.0),
                Color32::WHITE,
            );
            let after_rect = Rect::from_min_size(
                Pos2::new(img_rect.right() - 68.0, img_rect.top() + 8.0),
                Vec2::new(60.0, 20.0),
            );
            ui.painter()
                .rect_filled(after_rect, CornerRadius::same(6), accent_a);
            ui.painter().text(
                after_rect.center(),
                Align2::CENTER_CENTER,
                s.loupe_after,
                FontId::proportional(10.0),
                Color32::WHITE,
            );
        } else if let Some(err) = &self.loupe.error {
            ui.painter().text(
                canvas_rect.center(),
                Align2::CENTER_CENTER,
                err,
                FontId::proportional(12.0),
                palette.danger,
            );
        } else {
            ui.painter().text(
                canvas_rect.center(),
                Align2::CENTER_CENTER,
                s.loupe_loading,
                FontId::proportional(12.5),
                palette.text_muted,
            );
        }

        ui.add_space(6.0);

        // Live byte delta bar
        ui.horizontal(|ui| {
            if let Some(prev) = &self.loupe.preview {
                let delta_pct = if prev.orig_bytes > 0 {
                    ((prev.diet_bytes as f64 - prev.orig_bytes as f64) / prev.orig_bytes as f64)
                        * 100.0
                } else {
                    0.0
                };
                let delta_col = if prev.diet_bytes <= prev.orig_bytes {
                    palette.success
                } else {
                    palette.warning
                };
                let delta_txt = format!(
                    "{} -> {} ({delta_pct:+.1}%)",
                    format_bytes(prev.orig_bytes),
                    format_bytes(prev.diet_bytes),
                );
                ui.label(
                    RichText::new(delta_txt)
                        .monospace()
                        .strong()
                        .size(11.5)
                        .color(delta_col),
                );
                ui.label(
                    RichText::new(format!("· {}×{}", prev.width, prev.height))
                        .monospace()
                        .size(10.5)
                        .color(palette.text_muted),
                );
            }
            if self.loupe.loading {
                ui.label(
                    RichText::new(s.loupe_loading)
                        .size(10.5)
                        .color(palette.text_muted),
                );
            }
        });

        ui.add_space(4.0);

        // Controls card: format chips + max-dim chips + Q60..Q95 slider + EXIF strip + Start CTA
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0_f32, card_border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    for (fmt, lbl) in [
                        (ImageDietFormat::Auto, s.img_fmt_auto),
                        (ImageDietFormat::Jpeg, "JPEG"),
                        (ImageDietFormat::WebP, "WebP"),
                        (ImageDietFormat::Png, "PNG"),
                    ] {
                        if quiet_chip_button(
                            ui,
                            lbl,
                            self.loupe.opts.format == fmt,
                            accent_a,
                            palette,
                        ) {
                            self.loupe.opts.format = fmt;
                            opts_changed = true;
                        }
                    }
                    ui.separator();
                    for (dim, lbl) in [
                        (ImageMaxDim::Original, s.img_dim_orig),
                        (ImageMaxDim::Px2560, "2560"),
                        (ImageMaxDim::Px1920, "1920"),
                        (ImageMaxDim::Px1280, "1280"),
                    ] {
                        if quiet_chip_button(
                            ui,
                            lbl,
                            self.loupe.opts.max_dim == dim,
                            accent_a,
                            palette,
                        ) {
                            self.loupe.opts.max_dim = dim;
                            opts_changed = true;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    opts_changed |= ui
                        .add(
                            egui::Slider::new(&mut self.loupe.opts.quality, 60..=95)
                                .prefix("Q")
                                .text(s.loupe_quality),
                        )
                        .changed();
                    opts_changed |= ui
                        .checkbox(&mut self.loupe.opts.strip_exif, s.img_strip_exif)
                        .changed();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if gradient_cta_button(ui, s.img_start, accent_a, accent_b, 118.0, 28.0) {
                            start_diet = true;
                        }
                    });
                });
            });

        if opts_changed {
            self.loupe.debounce_at = Some(Instant::now() + Duration::from_millis(120));
            ctx.request_repaint_after(Duration::from_millis(130));
        }
        if start_diet {
            let paths = self.loupe.paths.clone();
            let opts = self.loupe.opts;
            self.start_image_diet(paths, opts, ctx);
        }
        if close_loupe {
            self.loupe.open = false;
        }
    }

    fn show_compress_settings_bar(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        accent_a: Color32,
    ) {
        let s = tr(self.active_lang);
        let is_mpch = self.compress.preset.format() == FormatId::Mpch;
        let card_border = if self.theme == ThemeVariant::Dark {
            Color32::from_rgb(0x36, 0x3C, 0x6A)
        } else {
            Color32::from_rgb(0xA6, 0xAE, 0xD4)
        };
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0_f32, card_border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                    ui.label(
                        RichText::new(s.compress_level_label)
                            .size(11.0)
                            .strong()
                            .color(palette.text_muted),
                    );
                    let lvl_items = [
                        (
                            self.compress.level == CompressLevel::Store,
                            CompressLevel::Store.label(s),
                        ),
                        (
                            self.compress.level == CompressLevel::Fast,
                            CompressLevel::Fast.label(s),
                        ),
                        (
                            self.compress.level == CompressLevel::Normal,
                            CompressLevel::Normal.label(s),
                        ),
                        (
                            self.compress.level == CompressLevel::Max,
                            CompressLevel::Max.label(s),
                        ),
                    ];
                    segmented_pill(ui, palette, accent_a, &lvl_items, |idx| {
                        self.compress.level = CompressLevel::ALL[idx];
                    });

                    ui.separator();

                    ui.label(
                        RichText::new(s.opt_threads)
                            .size(11.0)
                            .strong()
                            .color(palette.text_muted),
                    );
                    for &t in THREAD_CHOICES {
                        let lbl_buf;
                        let lbl = if t == 0 {
                            s.threads_auto
                        } else {
                            lbl_buf = format!("{t}");
                            lbl_buf.as_str()
                        };
                        if quiet_chip_button(
                            ui,
                            lbl,
                            self.compress.threads_pref == t,
                            accent_a,
                            palette,
                        ) {
                            self.compress.threads_pref = t;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(10.0, 4.0);
                    ui.label(
                        RichText::new(s.clean_preset_label)
                            .size(11.0)
                            .strong()
                            .color(palette.text_muted),
                    );
                    let clean_items = [
                        (
                            self.settings.clean_preset == CleanExcludePreset::None,
                            s.clean_none,
                        ),
                        (
                            self.settings.clean_preset == CleanExcludePreset::OsJunk,
                            s.clean_os_junk,
                        ),
                        (
                            self.settings.clean_preset == CleanExcludePreset::DevClean,
                            s.clean_dev_clean,
                        ),
                    ];
                    let clean_presets = [
                        CleanExcludePreset::None,
                        CleanExcludePreset::OsJunk,
                        CleanExcludePreset::DevClean,
                    ];
                    let mut new_preset = None;
                    segmented_pill(ui, palette, accent_a, &clean_items, |idx| {
                        new_preset = Some(clean_presets[idx]);
                    });
                    if let Some(p) = new_preset
                        && p != self.settings.clean_preset
                    {
                        self.settings.clean_preset = p;
                        self.save_settings();
                        self.overlay.sync_shared(&self.settings);
                    }
                    ui.separator();
                    ui.checkbox(&mut self.compress.skip_incompressible, s.opt_skip_incomp);
                    if is_mpch {
                        ui.checkbox(&mut self.compress.align_4k, s.opt_align_4k);
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                    let mut exclude_changed = ui
                        .checkbox(
                            &mut self.settings.respect_gitignore,
                            s.opt_respect_gitignore,
                        )
                        .changed();
                    ui.separator();
                    ui.label(
                        RichText::new(s.custom_excludes_label)
                            .size(11.0)
                            .strong()
                            .color(palette.text_muted),
                    );
                    let excl_w = (ui.available_width() - 4.0).max(120.0);
                    exclude_changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.custom_excludes)
                                .hint_text(s.custom_excludes_hint)
                                .desired_width(excl_w),
                        )
                        .changed();
                    if exclude_changed {
                        self.save_settings();
                        self.overlay.sync_shared(&self.settings);
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    ui.label(
                        RichText::new(s.exclude_profile_label)
                            .size(11.0)
                            .strong()
                            .color(palette.text_muted),
                    );
                    let mut profile_changed = false;
                    for &profile in ExcludeProfile::ALL {
                        let active = profile.is_active_in(&self.settings.custom_excludes);
                        if quiet_chip_button(ui, profile.label(s), active, accent_a, palette) {
                            self.settings.custom_excludes =
                                profile.toggle_in(&self.settings.custom_excludes);
                            profile_changed = true;
                        }
                    }
                    if profile_changed {
                        self.save_settings();
                        self.overlay.sync_shared(&self.settings);
                    }
                    if let Some(summary) = &self.exclude_dry_run {
                        let (fg, bg) = if summary.excluded_files > 0 {
                            (palette.warning, palette.warning_bg)
                        } else {
                            (palette.text_muted, palette.neutral_badge_bg)
                        };
                        let pill_txt = fmt_exclude_dry_run(
                            self.active_lang,
                            summary.excluded_files,
                            &format_bytes(summary.excluded_bytes),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let tip = if summary.sample_excluded.is_empty() {
                                pill_txt.clone()
                            } else {
                                summary.sample_excluded.join("\n")
                            };
                            egui::Frame::new()
                                .fill(bg)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(8, 2))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(pill_txt).size(10.5).color(fg));
                                })
                                .response
                                .on_hover_text(tip);
                        });
                    }
                });
                self.maybe_refresh_exclude_dry_run(ctx);
            });
    }

    fn show_diff_contents(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        palette: &CleanroomPalette,
        accent_a: Color32,
    ) {
        let s = tr(self.active_lang);
        let mut extract_changed_clicked = false;
        let mut export_patch_clicked = false;
        let has_changed_entries = self
            .diff_report
            .as_ref()
            .is_some_and(|r| r.added > 0 || r.modified > 0);
        let pair_label = match &self.diff_pair {
            Some((a, b)) => format!("{}  ↔  {}", file_name_display(a), file_name_display(b)),
            None => s.diff_title.to_owned(),
        };
        ui.add(
            egui::Label::new(
                RichText::new(&pair_label)
                    .strong()
                    .size(13.0)
                    .color(palette.text_primary),
            )
            .truncate(),
        )
        .on_hover_text(pair_label);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            if has_changed_entries
                && quiet_chip_button(ui, s.diff_extract_changed, true, palette.success, palette)
            {
                extract_changed_clicked = true;
            }
            if has_changed_entries
                && quiet_chip_button(ui, s.diff_patch_btn, false, accent_a, palette)
            {
                export_patch_clicked = true;
            }
            if quiet_chip_button(ui, s.diff_open_pair, false, accent_a, palette) {
                self.prompt_diff_pair(ctx);
            }
            if quiet_chip_button(ui, s.diff_back, false, accent_a, palette) {
                self.mode = if self.diff_return_mode == AppMode::Diff {
                    AppMode::Compress
                } else {
                    self.diff_return_mode
                };
            }
        });

        if export_patch_clicked {
            self.export_diff_patch(ctx);
        }
        if extract_changed_clicked {
            self.extract_diff_changed(ctx);
        }

        ui.add_space(6.0);
        if self.diff_loading {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(s.diff_loading)
                        .size(13.0)
                        .color(palette.text_muted),
                );
            });
            return;
        }
        let Some(report) = self.diff_report.as_ref() else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(s.diff_empty)
                        .size(13.0)
                        .color(palette.text_muted),
                );
            });
            return;
        };

        // Summary pills, clickable status filter bar, and compact path search (`/`)
        let no_text_focus = !ctx.wants_keyboard_input();
        if no_text_focus && ctx.input(|i| i.key_pressed(egui::Key::Slash)) {
            self.diff_focus_search = true;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            let total = report.entries.len();
            let filters = [
                (DiffFilter::All, format!("{} {total}", s.cat_all), accent_a),
                (
                    DiffFilter::Added,
                    format!("+{} {}", report.added, s.diff_added),
                    palette.success,
                ),
                (
                    DiffFilter::Removed,
                    format!("-{} {}", report.removed, s.diff_removed),
                    palette.danger,
                ),
                (
                    DiffFilter::Modified,
                    format!("~{} {}", report.modified, s.diff_modified),
                    palette.warning,
                ),
                (
                    DiffFilter::Unchanged,
                    format!("={} {}", report.unchanged, s.diff_unchanged),
                    palette.text_muted,
                ),
            ];
            for (kind, lbl, col) in filters {
                if quiet_chip_button(ui, &lbl, self.diff_filter == kind, col, palette) {
                    self.diff_filter = kind;
                }
            }
            let search_resp = ui.add(
                egui::TextEdit::singleline(&mut self.diff_search)
                    .hint_text(s.diff_search_hint)
                    .desired_width(146.0),
            );
            if self.diff_focus_search {
                search_resp.request_focus();
                self.diff_focus_search = false;
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        let search_lower = self.diff_search.trim().to_ascii_lowercase();
        let visible: Vec<_> = report
            .entries
            .iter()
            .filter(|e| match self.diff_filter {
                DiffFilter::All => true,
                DiffFilter::Added => e.status == DiffStatus::Added,
                DiffFilter::Removed => e.status == DiffStatus::Removed,
                DiffFilter::Modified => e.status == DiffStatus::Modified,
                DiffFilter::Unchanged => e.status == DiffStatus::Unchanged,
            })
            .filter(|e| {
                search_lower.is_empty() || e.path.to_ascii_lowercase().contains(&search_lower)
            })
            .cloned()
            .collect();

        if no_text_focus && !visible.is_empty() {
            let down = ctx.input(|i| i.key_pressed(egui::Key::ArrowDown));
            let up = ctx.input(|i| i.key_pressed(egui::Key::ArrowUp));
            if down || up {
                let cur_idx = self
                    .diff_selected_path
                    .as_deref()
                    .and_then(|sel| visible.iter().position(|e| e.path == sel));
                let next_idx = if down {
                    cur_idx.map_or(0, |i| (i + 1) % visible.len())
                } else {
                    cur_idx.map_or(visible.len() - 1, |i| {
                        if i == 0 { visible.len() - 1 } else { i - 1 }
                    })
                };
                let next_path = visible[next_idx].path.clone();
                self.request_diff_entry_text(next_path, ctx);
            }
        }

        if visible.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(s.diff_empty)
                        .size(12.5)
                        .color(palette.text_muted),
                );
            });
            return;
        }

        let has_drawer = self.diff_selected_path.is_some();
        let avail_h = ui.available_height().max(180.0);
        let list_h = if has_drawer {
            (avail_h * 0.44).max(110.0)
        } else {
            (avail_h - 24.0).max(110.0)
        };
        let mut clicked_path: Option<String> = None;
        let selected_ref = self.diff_selected_path.as_deref();

        ui.allocate_ui(Vec2::new(ui.available_width(), list_h), |ui| {
            ScrollArea::vertical()
                .id_salt("archive_diff_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (idx, entry) in visible.into_iter().enumerate() {
                        let is_selected = selected_ref == Some(entry.path.as_str());
                        let (badge, fg, row_tint) = match entry.status {
                            DiffStatus::Added => ("+", palette.success, palette.success_bg),
                            DiffStatus::Removed => ("-", palette.danger, palette.danger_bg),
                            DiffStatus::Modified => ("~", palette.warning, palette.warning_bg),
                            DiffStatus::Unchanged => (
                                "=",
                                palette.text_muted,
                                if idx.is_multiple_of(2) {
                                    palette.row_bg
                                } else {
                                    palette.row_stripe
                                },
                            ),
                        };
                        let size_txt = match (entry.size_a, entry.size_b) {
                            (None, Some(b)) => format!("—  →  {}", format_bytes(b)),
                            (Some(a), None) => format!("{}  →  —", format_bytes(a)),
                            (Some(a), Some(b)) if a != b => {
                                format!("{}  →  {}", format_bytes(a), format_bytes(b))
                            }
                            (Some(a), Some(_)) => format_bytes(a),
                            (None, None) => "-".to_owned(),
                        };
                        let row_stroke = if is_selected {
                            Stroke::new(1.3_f32, accent_a)
                        } else {
                            Stroke::NONE
                        };
                        let frame_resp = egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(
                                row_tint.r(),
                                row_tint.g(),
                                row_tint.b(),
                                if is_selected {
                                    240
                                } else if entry.status == DiffStatus::Unchanged {
                                    150
                                } else {
                                    200
                                },
                            ))
                            .stroke(row_stroke)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(10, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(badge)
                                            .monospace()
                                            .strong()
                                            .size(12.5)
                                            .color(fg),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&entry.path)
                                                .monospace()
                                                .size(11.5)
                                                .color(
                                                    if entry.status == DiffStatus::Unchanged
                                                        && !is_selected
                                                    {
                                                        palette.text_muted
                                                    } else {
                                                        palette.text_primary
                                                    },
                                                ),
                                        )
                                        .truncate(),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(size_txt)
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(fg),
                                            );
                                        },
                                    );
                                });
                            });
                        let click_resp = ui
                            .interact(
                                frame_resp.response.rect,
                                ui.id().with(("diff_row", idx, &entry.path)),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if click_resp.clicked() {
                            clicked_path = Some(entry.path);
                        }
                        ui.add_space(3.0);
                    }
                });
        });

        if let Some(path) = clicked_path {
            self.request_diff_entry_text(path, ctx);
        }

        if let Some(sel_path) = self.diff_selected_path.clone() {
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            let mut close_drawer = false;
            let mut copy_unified = false;
            let hunk_starts: Vec<usize> = self
                .diff_text
                .as_ref()
                .filter(|d| !d.is_binary)
                .map(|d| {
                    d.lines
                        .iter()
                        .enumerate()
                        .filter_map(|(i, line)| {
                            let is_changed = line.kind != TextDiffLineKind::Context;
                            let prev_ctx =
                                i == 0 || d.lines[i - 1].kind == TextDiffLineKind::Context;
                            (is_changed && prev_ctx).then_some(i)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let drawer_bg = if self.theme == ThemeVariant::Dark {
                Color32::from_rgb(0x0C, 0x0E, 0x1E)
            } else {
                Color32::from_rgb(0xF6, 0xF7, 0xFE)
            };
            let drawer_h = ui.available_height().max(96.0);
            egui::Frame::new()
                .fill(drawer_bg)
                .stroke(Stroke::new(1.0_f32, palette.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(ui.available_width(), drawer_h - 14.0));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&sel_path)
                                    .monospace()
                                    .strong()
                                    .size(11.0)
                                    .color(accent_a),
                            )
                            .truncate(),
                        );
                        if let Some(diff) = &self.diff_text
                            && diff.truncated
                        {
                            ui.label(
                                RichText::new(format!("· {}", s.diff_text_truncated))
                                    .size(10.0)
                                    .color(palette.warning),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×").size(13.0).color(palette.text_muted),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .frame(false),
                                )
                                .clicked()
                            {
                                close_drawer = true;
                            }
                            if self.diff_text.is_some()
                                && quiet_chip_button(ui, s.diff_copy_btn, false, accent_a, palette)
                            {
                                copy_unified = true;
                            }
                            if !hunk_starts.is_empty() {
                                if ui
                                    .small_button("▼")
                                    .on_hover_text(s.diff_hunk_next_tip)
                                    .clicked()
                                {
                                    self.diff_hunk_idx =
                                        (self.diff_hunk_idx + 1) % hunk_starts.len();
                                    self.diff_scroll_to_hunk =
                                        Some(hunk_starts[self.diff_hunk_idx]);
                                }
                                if ui
                                    .small_button("▲")
                                    .on_hover_text(s.diff_hunk_prev_tip)
                                    .clicked()
                                {
                                    self.diff_hunk_idx = if self.diff_hunk_idx == 0 {
                                        hunk_starts.len() - 1
                                    } else {
                                        self.diff_hunk_idx - 1
                                    };
                                    self.diff_scroll_to_hunk =
                                        Some(hunk_starts[self.diff_hunk_idx]);
                                }
                                let shown_idx = (self.diff_hunk_idx % hunk_starts.len()) + 1;
                                ui.label(
                                    RichText::new(format!("{shown_idx}/{}", hunk_starts.len()))
                                        .monospace()
                                        .size(10.0)
                                        .color(palette.text_muted),
                                );
                            }
                        });
                    });
                    ui.add_space(4.0);

                    if self.diff_text_loading {
                        ui.label(
                            RichText::new(s.diff_text_loading)
                                .size(11.5)
                                .color(palette.text_muted),
                        );
                    } else if let Some(err) = &self.diff_text_error {
                        ui.label(RichText::new(err).size(11.0).color(palette.danger));
                    } else if let Some(diff) = &self.diff_text {
                        if diff.is_binary {
                            ui.label(
                                RichText::new(s.diff_text_binary)
                                    .size(11.5)
                                    .color(palette.text_muted),
                            );
                        } else if diff.lines.is_empty() {
                            ui.label(
                                RichText::new(s.diff_text_empty)
                                    .size(11.5)
                                    .color(palette.text_muted),
                            );
                        } else {
                            let added_bg = if self.theme == ThemeVariant::Dark {
                                Color32::from_rgba_unmultiplied(0x16, 0xA3, 0x4A, 48)
                            } else {
                                Color32::from_rgba_unmultiplied(0x16, 0xA3, 0x4A, 32)
                            };
                            let removed_bg = if self.theme == ThemeVariant::Dark {
                                Color32::from_rgba_unmultiplied(0xDC, 0x26, 0x26, 48)
                            } else {
                                Color32::from_rgba_unmultiplied(0xDC, 0x26, 0x26, 30)
                            };
                            let scroll_target = self.diff_scroll_to_hunk.take();
                            ScrollArea::both()
                                .id_salt("diff_text_drawer_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for (line_idx, line) in diff.lines.iter().enumerate() {
                                        let (prefix, fg, bg) = match line.kind {
                                            TextDiffLineKind::Added => {
                                                ("+", palette.success, added_bg)
                                            }
                                            TextDiffLineKind::Removed => {
                                                ("-", palette.danger, removed_bg)
                                            }
                                            TextDiffLineKind::Context => {
                                                (" ", palette.text_muted, Color32::TRANSPARENT)
                                            }
                                        };
                                        let old_no = line.old_line.map_or_else(
                                            || "   ".to_owned(),
                                            |n| format!("{n:>3}"),
                                        );
                                        let new_no = line.new_line.map_or_else(
                                            || "   ".to_owned(),
                                            |n| format!("{n:>3}"),
                                        );
                                        let rendered =
                                            format!("{old_no} {new_no} {prefix} {}", line.text);
                                        let row_r = ui.available_width();
                                        let row_resp = egui::Frame::new()
                                            .fill(bg)
                                            .inner_margin(egui::Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.set_min_width(row_r.max(200.0));
                                                ui.label(
                                                    RichText::new(rendered)
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(fg),
                                                );
                                            });
                                        if scroll_target == Some(line_idx) {
                                            row_resp
                                                .response
                                                .scroll_to_me(Some(egui::Align::Center));
                                        }
                                    }
                                });
                        }
                    }
                });
            if copy_unified && let Some(diff) = &self.diff_text {
                ctx.copy_text(format_unified_text_diff(diff));
                self.toasts.push(ToastKind::Success, s.diff_copy_toast);
            }
            if close_drawer {
                self.clear_diff_text_state();
            }
        } else {
            ui.add_space(4.0);
            ui.label(
                RichText::new(s.diff_text_hint)
                    .size(10.5)
                    .color(palette.text_muted),
            );
        }
    }

    fn show_action_capsule(&mut self, ctx: &egui::Context, palette: &CleanroomPalette) {
        let (accent_a, accent_b, _ring) = mood_accent(self.settings.mood);
        let glass_bg = if self.theme == ThemeVariant::Dark {
            Color32::from_rgba_unmultiplied(0x0F, 0x11, 0x22, 238)
        } else {
            Color32::from_rgba_unmultiplied(0xFA, 0xFA, 0xFF, 240)
        };
        let is_running = self.active_job.is_some();
        let s = tr(self.active_lang);

        egui::TopBottomPanel::bottom("action_capsule")
            .frame(
                egui::Frame::new()
                    .fill(glass_bg)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(egui::Margin::symmetric(18, 10)),
            )
            .show(ctx, |ui| {
                // Optional inline encryption drawer for Compress mode
                if self.mode == AppMode::Compress && self.compress.encrypt_on {
                    self.show_encrypt_drawer(ui, palette, accent_a);
                    ui.add_space(8.0);
                }

                ui.horizontal(|ui| {
                    match self.mode {
                        AppMode::Archive => match self.archive_op {
                            ArchiveOp::Extract => {
                                segmented_pill(
                                    ui,
                                    palette,
                                    accent_a,
                                    &[
                                        (
                                            self.extract_target == ExtractTarget::Folder,
                                            s.target_folder,
                                        ),
                                        (self.extract_target == ExtractTarget::Here, s.target_here),
                                    ],
                                    |idx| {
                                        self.extract_target = if idx == 0 {
                                            ExtractTarget::Folder
                                        } else {
                                            ExtractTarget::Here
                                        };
                                    },
                                );
                                ui.add_space(6.0);
                                if let Some(path) = &self.archive_path
                                    && let Some(dest) = self.resolve_extract_dir(path)
                                {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "→ {}",
                                                file_name_display(&dest)
                                            ))
                                            .monospace()
                                            .size(11.0)
                                            .color(palette.text_muted),
                                        )
                                        .truncate(),
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let cta_label = if is_running {
                                            s.btn_stop
                                        } else if self.extract_target == ExtractTarget::Folder {
                                            s.target_folder
                                        } else {
                                            s.target_here
                                        };
                                        if gradient_cta_button(
                                            ui,
                                            cta_label,
                                            if is_running { palette.danger } else { accent_a },
                                            if is_running {
                                                palette.warning
                                            } else {
                                                accent_b
                                            },
                                            136.0,
                                            34.0,
                                        ) {
                                            if is_running {
                                                self.cancel_active_job();
                                            } else {
                                                self.start_extract(ctx, None);
                                            }
                                        }
                                    },
                                );
                            }
                            ArchiveOp::Verify => {
                                ui.label(
                                    RichText::new(s.verify_desc)
                                        .size(12.5)
                                        .color(palette.text_primary),
                                );
                                if let Some(ok) = self.last_verify_ok {
                                    let (txt, fg, bg) = if ok {
                                        (s.verify_ok, palette.success, palette.success_bg)
                                    } else {
                                        (s.verify_fail, palette.danger, palette.danger_bg)
                                    };
                                    egui::Frame::new()
                                        .fill(bg)
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(egui::Margin::symmetric(8, 3))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(txt).strong().size(10.5).color(fg),
                                            );
                                        });
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let cta_label = if is_running {
                                            s.btn_stop
                                        } else {
                                            s.btn_run_verify
                                        };
                                        if gradient_cta_button(
                                            ui,
                                            cta_label,
                                            if is_running { palette.danger } else { accent_a },
                                            if is_running {
                                                palette.warning
                                            } else {
                                                accent_b
                                            },
                                            136.0,
                                            34.0,
                                        ) {
                                            if is_running {
                                                self.cancel_active_job();
                                            } else {
                                                self.start_test(ctx);
                                            }
                                        }
                                    },
                                );
                            }
                        },
                        AppMode::Compress => {
                            // Preset pills
                            for &preset in CompressPreset::ALL {
                                let selected = self.compress.preset == preset;
                                if quiet_chip_button(
                                    ui,
                                    preset.label(),
                                    selected,
                                    accent_a,
                                    palette,
                                ) {
                                    self.compress.preset = preset;
                                    if matches!(
                                        preset,
                                        CompressPreset::Zip | CompressPreset::SevenZ
                                    ) {
                                        self.compress.keyfile = None;
                                    }
                                    if self.compress.encrypt_on {
                                        if preset == CompressPreset::Zip {
                                            self.compress.cipher =
                                                CompressCipherChoice::WinZipAes256;
                                        } else if preset == CompressPreset::SevenZ {
                                            self.compress.cipher =
                                                CompressCipherChoice::SevenZAes256;
                                        } else if !self.compress.cipher.supports_keyfile() {
                                            self.compress.cipher = CompressCipherChoice::Aes256Gcm;
                                        }
                                    }
                                }
                            }
                            ui.separator();
                            let enc_label = if self.compress.encrypt_on {
                                s.enc_on
                            } else {
                                s.enc_off
                            };
                            if quiet_chip_button(
                                ui,
                                enc_label,
                                self.compress.encrypt_on,
                                accent_a,
                                palette,
                            ) {
                                self.compress.encrypt_on = !self.compress.encrypt_on;
                                if self.compress.encrypt_on {
                                    if self.compress.preset == CompressPreset::Zip {
                                        self.compress.cipher = CompressCipherChoice::WinZipAes256;
                                        self.compress.keyfile = None;
                                    } else if self.compress.preset == CompressPreset::SevenZ {
                                        self.compress.cipher = CompressCipherChoice::SevenZAes256;
                                        self.compress.keyfile = None;
                                    } else if !self.compress.cipher.supports_keyfile() {
                                        self.compress.cipher = CompressCipherChoice::Aes256Gcm;
                                    }
                                } else {
                                    self.compress.password.zeroize();
                                    self.compress.keyfile = None;
                                }
                            }

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let cta_label = if is_running {
                                        s.btn_stop
                                    } else if self.compress.encrypt_on {
                                        s.btn_start_encrypt
                                    } else {
                                        s.btn_start_compress
                                    };
                                    if gradient_cta_button(
                                        ui,
                                        cta_label,
                                        if is_running { palette.danger } else { accent_a },
                                        if is_running {
                                            palette.warning
                                        } else {
                                            accent_b
                                        },
                                        136.0,
                                        34.0,
                                    ) {
                                        if is_running {
                                            self.cancel_active_job();
                                        } else {
                                            self.start_compress(ctx);
                                        }
                                    }
                                },
                            );
                        }
                        AppMode::Diff => {
                            if quiet_chip_button(ui, s.diff_open_pair, false, accent_a, palette) {
                                self.prompt_diff_pair(ctx);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if gradient_cta_button(
                                        ui,
                                        s.diff_back,
                                        accent_a,
                                        accent_b,
                                        124.0,
                                        34.0,
                                    ) {
                                        self.mode = if self.diff_return_mode == AppMode::Diff {
                                            AppMode::Compress
                                        } else {
                                            self.diff_return_mode
                                        };
                                    }
                                },
                            );
                        }
                    }
                });
            });
    }

    fn show_encrypt_drawer(&mut self, ui: &mut Ui, palette: &CleanroomPalette, accent_a: Color32) {
        let drawer_bg = Color32::from_rgba_unmultiplied(
            palette.card_bg.r(),
            palette.card_bg.g(),
            palette.card_bg.b(),
            220,
        );
        egui::Frame::new()
            .fill(drawer_bg)
            .stroke(Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(accent_a.r(), accent_a.g(), accent_a.b(), 110),
            ))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for &cipher in CompressCipherChoice::ALL {
                        let active = self.compress.cipher == cipher;
                        if quiet_chip_button(ui, cipher.label(), active, accent_a, palette) {
                            self.compress.cipher = cipher;
                            if cipher.requires_zip() {
                                self.compress.preset = CompressPreset::Zip;
                                self.compress.keyfile = None;
                            } else if cipher.requires_7z() {
                                self.compress.preset = CompressPreset::SevenZ;
                                self.compress.keyfile = None;
                            } else if matches!(
                                self.compress.preset,
                                CompressPreset::Zip | CompressPreset::SevenZ
                            ) {
                                self.compress.preset = CompressPreset::MpchZstd;
                            }
                        }
                    }
                });
                ui.add_space(6.0);
                let s = tr(self.active_lang);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.compress.password)
                            .password(!self.compress.show_pw)
                            .hint_text(s.enc_pw_placeholder)
                            .desired_width(240.0),
                    );
                    let eye = if self.compress.show_pw {
                        s.btn_hide
                    } else {
                        s.btn_show
                    };
                    if ui.small_button(eye).clicked() {
                        self.compress.show_pw = !self.compress.show_pw;
                    }
                    if self.compress.cipher.supports_keyfile() {
                        if ui.small_button(s.btn_add_keyfile).clicked()
                            && let Some(kf) = rfd::FileDialog::new().pick_file()
                        {
                            self.compress.keyfile = Some(kf);
                        }
                        if let Some(kf) = self.compress.keyfile.clone() {
                            ui.label(
                                RichText::new(file_name_display(&kf))
                                    .monospace()
                                    .size(10.5)
                                    .color(palette.text_muted),
                            );
                            if ui.small_button("×").clicked() {
                                self.compress.keyfile = None;
                            }
                        }
                    }
                    ui.add_space(8.0);
                    let (score, s_label, s_col) =
                        password_strength(&self.compress.password, palette, self.active_lang);
                    let (bar_rect, _) =
                        ui.allocate_exact_size(Vec2::new(84.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(
                        bar_rect,
                        CornerRadius::same(3),
                        palette.neutral_badge_bg,
                    );
                    if score > 0.0 {
                        let fill = Rect::from_min_size(
                            bar_rect.min,
                            Vec2::new(bar_rect.width() * score, bar_rect.height()),
                        );
                        ui.painter().rect_filled(fill, CornerRadius::same(3), s_col);
                    }
                    ui.label(RichText::new(s_label).size(10.5).color(s_col));
                });
            });
    }

    fn show_drop_overlay(&self, ctx: &egui::Context, palette: &CleanroomPalette) {
        if !self.is_hovering_drop {
            return;
        }
        let (accent_a, _, _) = mood_accent(self.settings.mood);
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("drop_overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let painter = ui.painter_at(screen);
                painter.rect_filled(screen, 0.0, palette.overlay_backdrop);
                let inner = screen.shrink(28.0);
                painter.rect_stroke(
                    inner,
                    CornerRadius::same(22),
                    Stroke::new(2.2_f32, accent_a),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    screen.center(),
                    Align2::CENTER_CENTER,
                    tr(self.active_lang).drop_overlay_label,
                    FontId::proportional(20.0),
                    Color32::WHITE,
                );
            });
    }
    fn handle_assistant_events(&mut self, ctx: &egui::Context) {
        while let Some(evt) = self.assistant.try_recv() {
            match evt {
                AssistantEvent::SelectionChanged {
                    paths,
                    anchor,
                    work_area,
                    is_fullscreen,
                } => {
                    if self.is_main_window_visible() {
                        self.overlay.hide();
                        self.overlay.close_viewport_if_needed(ctx);
                        continue;
                    }
                    self.overlay.update_selection(
                        paths.clone(),
                        anchor,
                        work_area,
                        is_fullscreen,
                        &self.settings,
                    );
                    if self.overlay.visible
                        && self.settings.dup_check
                        && paths.len() == 2
                        && paths[0].is_file()
                        && paths[1].is_file()
                    {
                        self.worker.check_same_files(
                            paths[0].clone(),
                            paths[1].clone(),
                            ctx.clone(),
                        );
                    }
                }
                AssistantEvent::ContextMenuOpened | AssistantEvent::SelectionCleared => {
                    self.overlay.hide();
                }
                AssistantEvent::TrayOpenMain => {
                    self.restore_main_window(ctx);
                }
                AssistantEvent::TrayToggleAssistant => {
                    self.settings.assistant_enabled = !self.settings.assistant_enabled;
                    self.assistant.set_enabled(self.settings.assistant_enabled);
                    if !self.settings.assistant_enabled {
                        self.overlay.hide();
                    }
                    self.save_settings();
                    self.toasts.push(
                        ToastKind::Info,
                        if self.settings.assistant_enabled {
                            tr(self.active_lang).toast_assistant_on
                        } else {
                            tr(self.active_lang).toast_assistant_off
                        },
                    );
                }
                AssistantEvent::TrayQuit => {
                    self.request_full_exit(ctx);
                }
                AssistantEvent::OpenExternalPath(path) => {
                    self.restore_main_window(ctx);
                    self.open_archive_path(path, None, ctx);
                }
                AssistantEvent::ContextCommand(cmd) => {
                    self.handle_context_command(cmd, ctx);
                }
            }
        }
    }

    fn persist_pocket(&self) {
        if let Err(err) = save_pocket(&self.overlay.pocket) {
            eprintln!("Meta-Pouch: failed to persist pocket.json: {err}");
        }
        self.overlay.sync_shared(&self.settings);
    }

    fn add_to_pocket(&mut self, paths: Vec<PathBuf>) {
        let mut added = 0usize;
        for p in paths {
            if !self.overlay.pocket.contains(&p) {
                self.overlay.pocket.push(p);
                added += 1;
            }
        }
        self.persist_pocket();
        self.toasts.push(
            ToastKind::Info,
            fmt_pocket_added(self.active_lang, added, self.overlay.pocket.len()),
        );
    }

    fn execute_pocket_out(&mut self, dest_dir: &Path, moved: bool, ctx: &egui::Context) {
        let s = tr(self.active_lang);
        if self.overlay.pocket.is_empty() {
            self.restore_main_window(ctx);
            self.toasts.push(ToastKind::Warning, s.pocket_empty);
            return;
        }
        let items = self.overlay.pocket.clone();
        let result = if moved {
            pocket_out_move(&items, dest_dir)
        } else {
            pocket_out_copy(&items, dest_dir)
        };
        match result {
            Ok(count) => {
                self.overlay.pocket.clear();
                self.pocket_popover_open = false;
                self.persist_pocket();
                self.assistant.clear_last_selection();
                self.toasts.push(
                    ToastKind::Success,
                    fmt_pocket_out_done(self.active_lang, count, moved),
                );
            }
            Err(err) => {
                self.restore_main_window(ctx);
                self.toasts.push(ToastKind::Danger, err);
            }
        }
    }

    fn handle_context_command(&mut self, cmd: ContextCommand, ctx: &egui::Context) {
        match cmd {
            ContextCommand::ExtractFolder(archive) => {
                self.overlay.hide();
                let parent = archive.parent().map(PathBuf::from).unwrap_or_default();
                let stem = archive
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "extracted".to_owned());
                self.restore_main_window(ctx);
                self.run_overlay_extract(archive, parent.join(stem), ctx);
            }
            ContextCommand::ExtractHere(archive) => {
                self.overlay.hide();
                let parent = archive.parent().map(PathBuf::from).unwrap_or_default();
                self.restore_main_window(ctx);
                self.run_overlay_extract(archive, parent, ctx);
            }
            ContextCommand::CompressMpch(path) => {
                self.overlay.hide();
                self.restore_main_window(ctx);
                self.run_overlay_compress(vec![path], CompressPreset::MpchZstd, ctx);
            }
            ContextCommand::CompressZip(path) => {
                self.overlay.hide();
                self.restore_main_window(ctx);
                self.run_overlay_compress(vec![path], CompressPreset::Zip, ctx);
            }
            ContextCommand::PocketIn(path) => {
                self.add_to_pocket(vec![path]);
            }
            ContextCommand::PocketOutCopy(dest_dir) => {
                self.execute_pocket_out(&dest_dir, false, ctx);
            }
            ContextCommand::PocketOutMove(dest_dir) => {
                self.execute_pocket_out(&dest_dir, true, ctx);
            }
            ContextCommand::PocketCompress(dest_dir) => {
                let s = tr(self.active_lang);
                if self.overlay.pocket.is_empty() {
                    self.restore_main_window(ctx);
                    self.toasts.push(ToastKind::Warning, s.pocket_empty);
                    return;
                }
                let items = std::mem::take(&mut self.overlay.pocket);
                self.pocket_popover_open = false;
                self.persist_pocket();
                self.restore_main_window(ctx);
                let output =
                    unique_dest_path(&dest_dir, std::ffi::OsStr::new("metapy_pocket.mpch"));
                self.run_compress_to_output(items, output, CompressPreset::MpchZstd, ctx);
            }
            ContextCommand::PocketClear => {
                self.overlay.pocket.clear();
                self.pocket_popover_open = false;
                self.persist_pocket();
                self.toasts
                    .push(ToastKind::Info, tr(self.active_lang).pocket_clear_all);
            }
        }
    }

    fn show_pocket_popover(&mut self, ctx: &egui::Context, palette: &CleanroomPalette) {
        if !self.pocket_popover_open {
            return;
        }
        let s = tr(self.active_lang);
        let (accent_a, _accent_b, _ring) = mood_accent(self.settings.mood);
        let card_bg = if self.theme == ThemeVariant::Dark {
            Color32::from_rgba_unmultiplied(0x13, 0x15, 0x29, 245)
        } else {
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 248)
        };
        let mut remove_idx: Option<usize> = None;
        let mut clear_all = false;
        let mut copy_out = false;
        let mut move_out = false;
        let mut compress_all = false;
        let mut close = false;

        let popover_border = if self.theme == ThemeVariant::Dark {
            Color32::from_rgb(0x3E, 0x45, 0x78)
        } else {
            Color32::from_rgb(0x9E, 0xA6, 0xCC)
        };

        egui::Window::new("pocket_popover")
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::RIGHT_TOP, Vec2::new(-18.0, 56.0))
            .fixed_size(Vec2::new(320.0, 0.0))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.25_f32, popover_border))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} ({})",
                                    s.pocket_popover_title,
                                    self.overlay.pocket.len()
                                ))
                                .size(13.0)
                                .strong()
                                .color(palette.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("×").clicked() {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);

                        if self.overlay.pocket.is_empty() {
                            ui.label(
                                RichText::new(s.pocket_empty)
                                    .size(11.5)
                                    .color(palette.text_muted),
                            );
                        } else {
                            ScrollArea::vertical()
                                .max_height(180.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for (idx, p) in self.overlay.pocket.iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(file_name_display(p))
                                                        .size(11.5)
                                                        .color(palette.text_primary),
                                                );
                                                if let Some(parent) = p.parent() {
                                                    ui.label(
                                                        RichText::new(
                                                            parent.to_string_lossy().into_owned(),
                                                        )
                                                        .size(9.5)
                                                        .color(palette.text_muted),
                                                    );
                                                }
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.small_button("×").clicked() {
                                                        remove_idx = Some(idx);
                                                    }
                                                },
                                            );
                                        });
                                        ui.add_space(2.0);
                                    }
                                });
                            ui.add_space(8.0);
                            let btn_w = ui.available_width();
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(s.pocket_copy_to_folder)
                                            .size(11.5)
                                            .color(Color32::WHITE),
                                    )
                                    .fill(palette.success)
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(Vec2::new(btn_w, 28.0)),
                                )
                                .clicked()
                            {
                                copy_out = true;
                            }
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(s.pocket_move_to_folder)
                                            .size(11.5)
                                            .color(accent_a),
                                    )
                                    .fill(palette.neutral_badge_bg)
                                    .stroke(Stroke::new(0.8_f32, palette.border))
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(Vec2::new(btn_w, 28.0)),
                                )
                                .clicked()
                            {
                                move_out = true;
                            }
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(s.pocket_compress_all)
                                            .size(11.5)
                                            .color(palette.text_primary),
                                    )
                                    .fill(palette.neutral_badge_bg)
                                    .stroke(Stroke::new(0.8_f32, palette.border))
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(Vec2::new(btn_w, 28.0)),
                                )
                                .clicked()
                            {
                                compress_all = true;
                            }
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(s.pocket_clear_all)
                                            .size(11.5)
                                            .color(palette.danger),
                                    )
                                    .fill(palette.danger_bg)
                                    .stroke(Stroke::new(0.8_f32, palette.danger))
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(Vec2::new(btn_w, 26.0)),
                                )
                                .clicked()
                            {
                                clear_all = true;
                            }
                        }
                    });
            });

        if close {
            self.pocket_popover_open = false;
        }
        if let Some(idx) = remove_idx
            && idx < self.overlay.pocket.len()
        {
            self.overlay.pocket.remove(idx);
            self.persist_pocket();
            if self.overlay.pocket.is_empty() {
                self.pocket_popover_open = false;
            }
        }
        if clear_all {
            self.overlay.pocket.clear();
            self.pocket_popover_open = false;
            self.persist_pocket();
        }
        if copy_out && let Some(dest) = rfd::FileDialog::new().pick_folder() {
            self.execute_pocket_out(&dest, false, ctx);
        }
        if move_out && let Some(dest) = rfd::FileDialog::new().pick_folder() {
            self.execute_pocket_out(&dest, true, ctx);
        }
        if compress_all {
            let items = std::mem::take(&mut self.overlay.pocket);
            self.pocket_popover_open = false;
            self.persist_pocket();
            if !items.is_empty() {
                let dest_dir = items[0]
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."));
                let output =
                    unique_dest_path(&dest_dir, std::ffi::OsStr::new("metapy_pocket.mpch"));
                self.run_compress_to_output(items, output, CompressPreset::MpchZstd, ctx);
            }
        }
    }

    fn handle_overlay_actions(&mut self, ctx: &egui::Context) {
        let pending: Vec<OverlayAction> = self.overlay_rx.try_iter().collect();
        for action in pending {
            match action {
                OverlayAction::Dismiss => {
                    self.overlay.hide();
                    self.assistant.suppress_current_selection();
                }
                OverlayAction::DismissAd => {
                    self.overlay.clear_ad_stage();
                }
                OverlayAction::OpenSponsorUrl(url) => {
                    self.overlay.clear_ad_stage();
                    let opened = open_external_url(&url);
                    ctx.copy_text(url);
                    let s = tr(self.active_lang);
                    self.toasts.push(
                        ToastKind::Info,
                        if opened {
                            s.toast_ad_link_opened
                        } else {
                            s.toast_ad_link_copied
                        },
                    );
                }
                OverlayAction::OpenInMain(path) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.open_archive_path(path, None, ctx);
                }
                OverlayAction::ExtractFolder(archive) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    let parent = archive.parent().map(PathBuf::from).unwrap_or_default();
                    let stem = archive
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "extracted".to_owned());
                    self.run_overlay_extract(archive, parent.join(stem), ctx);
                }
                OverlayAction::ExtractHere(archive) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    let parent = archive.parent().map(PathBuf::from).unwrap_or_default();
                    self.run_overlay_extract(archive, parent, ctx);
                }
                OverlayAction::VerifyArchive(archive) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.pending_archive_action = Some(PendingArchiveAction::Verify);
                    self.open_archive_path(archive, None, ctx);
                }
                OverlayAction::DiffArchives(a, b) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.start_diff_archives(a, b, ctx);
                }
                OverlayAction::OptimizeImages { paths, opts } => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.start_image_diet(paths, opts, ctx);
                }
                OverlayAction::SetCleanPreset(preset) => {
                    self.settings.clean_preset = preset;
                    self.save_settings();
                    self.overlay.sync_shared(&self.settings);
                }
                OverlayAction::CompressWithConfig { paths, config } => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.run_overlay_compress_cfg(paths, config, ctx);
                }
                OverlayAction::OpenCompressInMain { paths, config } => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.mode = AppMode::Compress;
                    self.compress.clear_inputs();
                    for p in paths {
                        self.compress.push_input(p);
                    }
                    self.compress.preset = match config.format {
                        QuickCompressFormat::Mpch => CompressPreset::MpchZstd,
                        QuickCompressFormat::Zip => CompressPreset::Zip,
                        QuickCompressFormat::SevenZ => CompressPreset::SevenZ,
                    };
                    self.compress.level = match config.level {
                        QuickCompressLevel::Store => CompressLevel::Store,
                        QuickCompressLevel::Fast => CompressLevel::Fast,
                        QuickCompressLevel::Normal => CompressLevel::Normal,
                        QuickCompressLevel::Max => CompressLevel::Max,
                    };
                    self.compress.skip_incompressible = config.skip_incompressible;
                    self.compress.align_4k = config.align_4k;
                    self.compress.encrypt_on = false;
                    self.status_headline =
                        fmt_items_ready(self.active_lang, self.compress.inputs.len());
                    self.maybe_trigger_dup_check(ctx);
                }
                OverlayAction::SaveQuickCompress(config) => {
                    self.settings.quick_compress = config;
                    self.save_settings();
                    self.overlay.sync_shared(&self.settings);
                    self.toasts.push(
                        ToastKind::Success,
                        tr(self.active_lang).toast_quick_preset_saved,
                    );
                }
                OverlayAction::EncryptInMain(paths) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.mode = AppMode::Compress;
                    self.compress.clear_inputs();
                    for p in paths {
                        self.compress.push_input(p);
                    }
                    self.compress.encrypt_on = true;
                    if self.compress.preset == CompressPreset::Zip {
                        self.compress.cipher = CompressCipherChoice::WinZipAes256;
                        self.compress.keyfile = None;
                    } else if self.compress.preset == CompressPreset::SevenZ {
                        self.compress.cipher = CompressCipherChoice::SevenZAes256;
                        self.compress.keyfile = None;
                    }
                    self.status_headline =
                        fmt_encrypt_ready(self.active_lang, self.compress.inputs.len());
                    self.maybe_trigger_dup_check(ctx);
                }
                OverlayAction::PocketAdd(paths) => {
                    self.add_to_pocket(paths);
                }
                OverlayAction::PocketOutCopy(dest_dir) => {
                    self.overlay.hide();
                    self.execute_pocket_out(&dest_dir, false, ctx);
                }
                OverlayAction::PocketOutMove(dest_dir) => {
                    self.overlay.hide();
                    self.execute_pocket_out(&dest_dir, true, ctx);
                }
                OverlayAction::PocketCompress => {
                    let items = std::mem::take(&mut self.overlay.pocket);
                    self.pocket_popover_open = false;
                    self.persist_pocket();
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    if !items.is_empty() {
                        let dest_dir = items[0]
                            .parent()
                            .map(PathBuf::from)
                            .unwrap_or_else(|| PathBuf::from("."));
                        let output =
                            unique_dest_path(&dest_dir, std::ffi::OsStr::new("metapy_pocket.mpch"));
                        self.run_compress_to_output(items, output, CompressPreset::MpchZstd, ctx);
                    }
                }
                OverlayAction::PocketClear => {
                    self.overlay.pocket.clear();
                    self.pocket_popover_open = false;
                    self.persist_pocket();
                    self.toasts
                        .push(ToastKind::Info, tr(self.active_lang).pocket_clear_all);
                }
                OverlayAction::OpenPocketInMain => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.pocket_popover_open = true;
                }
                OverlayAction::SendToMcpInbox(paths) => {
                    self.overlay.hide();
                    match push_mcp_inbox(&paths, None) {
                        Ok(_) => {
                            let joined = paths
                                .iter()
                                .map(|p| p.to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join("\n");
                            ctx.copy_text(joined);
                            self.toasts.push(
                                ToastKind::Success,
                                fmt_ai_inbox_sent(self.active_lang, paths.len()),
                            );
                        }
                        Err(err) => {
                            self.toasts.push(
                                ToastKind::Danger,
                                fmt_ai_inbox_err(self.active_lang, &err.to_string()),
                            );
                        }
                    }
                }
                OverlayAction::DeletePaths(paths) => {
                    self.overlay.hide();
                    self.confirm_and_delete_paths(&paths);
                }
            }
        }
    }

    fn run_overlay_extract(&mut self, archive: PathBuf, out_dir: PathBuf, ctx: &egui::Context) {
        let s = tr(self.active_lang);
        if self.active_job.is_some() {
            app_log::log_line("WARN", "run_overlay_extract ignored: active job running");
            self.toasts
                .push(ToastKind::Warning, s.toast_wait_active_job);
            return;
        }
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = s.headline_extracting.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Extract,
            label: s.job_extract.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: None,
            current_entry: String::new(),
        });
        app_log::log_line(
            "INFO",
            &format!(
                "job start extract: {} -> {}",
                archive.display(),
                out_dir.display()
            ),
        );
        let smart_parent = self
            .settings
            .smart_extract
            .then(|| archive.parent().map(PathBuf::from))
            .flatten();
        let trash_source = self.settings.trash_after_extract;
        let opts = ExtractOptions {
            smart_extract: self.settings.smart_extract,
            ..ExtractOptions::default()
        };
        self.worker.extract(
            archive,
            out_dir,
            smart_parent,
            trash_source,
            opts,
            cancel,
            ctx.clone(),
        );
    }

    fn run_overlay_compress_cfg(
        &mut self,
        paths: Vec<PathBuf>,
        config: QuickCompressConfig,
        ctx: &egui::Context,
    ) {
        if self.active_job.is_some() {
            app_log::log_line(
                "WARN",
                "run_overlay_compress_cfg ignored: active job running",
            );
            self.toasts.push(
                ToastKind::Warning,
                tr(self.active_lang).toast_wait_active_job,
            );
            return;
        }
        if paths.is_empty() {
            return;
        }
        let first = &paths[0];
        let parent = first.parent().map(PathBuf::from).unwrap_or_default();
        let stem = first
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "archive".to_owned());
        let file_name = format!("{stem}.{}", config.format.extension());
        let output = unique_dest_path(&parent, std::ffi::OsStr::new(&file_name));
        let cancel = CancelToken::new();
        let s = tr(self.active_lang);
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = s.headline_compressing.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Compress,
            label: s.job_quick_compress.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(paths.len() as u64),
            current_entry: String::new(),
        });
        app_log::log_line(
            "INFO",
            &format!(
                "job start quick_compress: {} items -> {}",
                paths.len(),
                output.display()
            ),
        );
        let threads = (self.compress.threads_pref > 0).then_some(self.compress.threads_pref);
        let opts = config.to_compress_options(
            threads,
            self.settings.clean_preset,
            self.settings.respect_gitignore,
            parse_custom_excludes(&self.settings.custom_excludes),
        );
        self.worker
            .compress(paths, output, opts, cancel, ctx.clone());
    }

    fn run_overlay_compress(
        &mut self,
        paths: Vec<PathBuf>,
        preset: CompressPreset,
        ctx: &egui::Context,
    ) {
        if self.active_job.is_some() {
            app_log::log_line("WARN", "run_overlay_compress ignored: active job running");
            self.toasts.push(
                ToastKind::Warning,
                tr(self.active_lang).toast_wait_active_job,
            );
            return;
        }
        if paths.is_empty() {
            return;
        }
        let first = &paths[0];
        let parent = first.parent().map(PathBuf::from).unwrap_or_default();
        let stem = first
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "archive".to_owned());
        let output = parent.join(format!("{stem}.{}", preset.extension()));
        self.run_compress_to_output(paths, output, preset, ctx);
    }

    fn run_compress_to_output(
        &mut self,
        paths: Vec<PathBuf>,
        output: PathBuf,
        preset: CompressPreset,
        ctx: &egui::Context,
    ) {
        if self.active_job.is_some() {
            app_log::log_line("WARN", "run_compress_to_output ignored: active job running");
            self.toasts.push(
                ToastKind::Warning,
                tr(self.active_lang).toast_wait_active_job,
            );
            return;
        }
        if paths.is_empty() {
            return;
        }
        let cancel = CancelToken::new();
        let s = tr(self.active_lang);
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = s.headline_compressing.to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Compress,
            label: s.job_quick_compress.to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(paths.len() as u64),
            current_entry: String::new(),
        });
        app_log::log_line(
            "INFO",
            &format!(
                "job start compress_to_output: {} items -> {}",
                paths.len(),
                output.display()
            ),
        );
        let opts = self.compress.build_options(
            preset,
            self.settings.clean_preset,
            self.settings.respect_gitignore,
            parse_custom_excludes(&self.settings.custom_excludes),
            None,
        );
        self.worker
            .compress(paths, output, opts, cancel, ctx.clone());
    }

    fn confirm_and_delete_paths(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let mut preview_lines: Vec<String> = paths
            .iter()
            .take(5)
            .map(|p| format!("• {}", file_name_display(p)))
            .collect();
        if paths.len() > 5 {
            preview_lines.push(format!("• +{}", paths.len() - 5));
        }
        let (title, msg) =
            fmt_delete_confirm(self.active_lang, paths.len(), &preview_lines.join("\n"));
        let choice = rfd::MessageDialog::new()
            .set_title(title)
            .set_description(msg)
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show();
        if choice != rfd::MessageDialogResult::Ok {
            return;
        }
        match crate::assistant::move_paths_to_trash(paths) {
            Ok(moved) => {
                self.assistant.clear_last_selection();
                self.toasts
                    .push(ToastKind::Info, fmt_moved_to_trash(self.active_lang, moved));
            }
            Err(err) => {
                self.toasts.push(ToastKind::Danger, err);
            }
        }
    }
}

impl eframe::App for FastArcApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::TRANSPARENT.to_array()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(t) = self.exit_requested_at {
            if t.elapsed() >= Duration::from_millis(300) {
                std::process::exit(0);
            }
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }

        if self.tray_minimize_pending {
            if cfg!(target_os = "windows") {
                // Wait until winit finishes initial window setup so `WS_EX_TOOLWINDOW` sticks.
                if ctx.cumulative_pass_nr() >= 2
                    && let Some(rect) = crate::assistant::park_main_window_to_tray()
                {
                    self.saved_window_rect = Some(rect);
                    self.parked_in_tray = true;
                    self.tray_minimize_pending = false;
                    self.main_ad_started_at = None;
                    crate::assistant::trim_working_set();
                } else {
                    ctx.request_repaint();
                }
            } else {
                self.tray_minimize_pending = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        } else if !self.parked_in_tray && !self.main_chrome_applied {
            self.main_chrome_applied = crate::assistant::configure_main_window_chrome();
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_exit {
            if cfg!(target_os = "windows") {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_to_tray_and_clear(ctx);
            } else {
                self.request_full_exit(ctx);
            }
        }

        if let Some(path) = self.pending_open.take() {
            self.open_archive_path(path, None, ctx);
        }
        if let Some((a, b)) = self.pending_diff.take() {
            self.start_diff_archives(a, b, ctx);
        }
        if let Some(cmd) = self.pending_ctx_cmd.take() {
            self.handle_context_command(cmd, ctx);
        }

        self.handle_assistant_events(ctx);
        self.handle_overlay_actions(ctx);
        self.drain_feed_results();
        self.drain_worker_events(ctx);

        if self.is_main_window_visible() && self.overlay.visible {
            self.overlay.hide();
        }
        self.overlay.close_viewport_if_needed(ctx);

        // Zero-CPU tray sleep: when parked with no overlay/job pending, skip all physics,
        // hidden OpenGL UI painting, and repaint timers. The assistant thread calls
        // `ctx.request_repaint()` immediately on Explorer selection, tray click, or IPC.
        if self.parked_in_tray
            && !self.overlay.visible
            && self.active_job.is_none()
            && self.pending_open.is_none()
            && self.pending_diff.is_none()
            && self.pending_ctx_cmd.is_none()
            && !self.tray_minimize_pending
        {
            return;
        }

        self.handle_shortcuts(ctx);
        self.handle_dropped_files(ctx);
        handle_frameless_resize(ctx);

        // Advance Metapy spring-damper physics before rendering.
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_frame = now;
        let state = self.current_metapy_state();
        let pointer_norm = compute_pointer_norm(ctx, self.metapy_rect);
        self.metapy_phys
            .step(dt, state, self.settings.mood, pointer_norm);

        let palette = CleanroomPalette::for_variant(self.theme);

        self.show_top_bar(ctx, &palette);
        self.show_action_capsule(ctx, &palette);
        self.show_central_body(ctx, &palette);
        self.show_modules_popover(ctx, &palette);
        self.show_pocket_popover(ctx, &palette);
        self.show_drop_overlay(ctx, &palette);
        self.overlay
            .show_viewport(ctx, &self.settings, &self.overlay_tx);

        if let Some(action) = show_quick_jump(
            ctx,
            &palette,
            &mut self.quick_jump_open,
            &mut self.quick_jump_query,
            &self.entries,
            self.active_lang,
        ) {
            self.execute_action(action, ctx);
        }

        // Crisp 1px outer frame border around the frameless window when not maximized.
        if !ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            let fg = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("window_border"),
            ));
            fg.rect_stroke(
                ctx.screen_rect(),
                CornerRadius::ZERO,
                Stroke::new(1.0_f32, palette.border),
                egui::StrokeKind::Inside,
            );
        }

        // Smooth 60fps during animations/jobs, low-power gentle breathing at idle.
        if self.active_job.is_some()
            || self.is_hovering_drop
            || self.demo_mode
            || self.main_ad_started_at.is_some()
            || self.metapy_quip.is_some()
            || self.metapy_phys.is_animating(state)
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.assistant.shutdown();
        self.clear_unlock_secret();
        self.compress.password.zeroize();
        self.compress.keyfile = None;
        if let (Some(gl), Some(renderer)) = (gl, self.gl_renderer.take()) {
            let mut guard = renderer.lock().unwrap_or_else(PoisonError::into_inner);
            guard.destroy(gl);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowCtrlIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn window_ctrl_button(
    ui: &mut Ui,
    icon: WindowCtrlIcon,
    palette: &CleanroomPalette,
    tooltip: &str,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::click());
    let hovered = resp.hovered();
    let is_close = icon == WindowCtrlIcon::Close;
    if hovered {
        let fill = if is_close {
            Color32::from_rgb(0xE1, 0x1D, 0x48)
        } else {
            palette.neutral_badge_bg
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    }
    let fg = if hovered && is_close {
        Color32::WHITE
    } else if hovered {
        palette.text_primary
    } else {
        palette.text_muted
    };
    let s = Stroke::new(1.4_f32, fg);
    let c = rect.center();
    match icon {
        WindowCtrlIcon::Minimize => {
            ui.painter()
                .line_segment([c + Vec2::new(-5.0, 0.5), c + Vec2::new(5.0, 0.5)], s);
        }
        WindowCtrlIcon::Maximize => {
            let box_r = Rect::from_center_size(c, Vec2::splat(9.5));
            ui.painter()
                .rect_stroke(box_r, CornerRadius::same(2), s, egui::StrokeKind::Inside);
        }
        WindowCtrlIcon::Restore => {
            let back = Rect::from_center_size(c + Vec2::new(1.5, -1.5), Vec2::splat(7.5));
            let front = Rect::from_center_size(c + Vec2::new(-1.5, 1.5), Vec2::splat(7.5));
            ui.painter()
                .rect_stroke(back, CornerRadius::same(1), s, egui::StrokeKind::Inside);
            ui.painter()
                .rect_filled(front, CornerRadius::same(1), palette.surface_bg);
            ui.painter()
                .rect_stroke(front, CornerRadius::same(1), s, egui::StrokeKind::Inside);
        }
        WindowCtrlIcon::Close => {
            let d = 4.6_f32;
            ui.painter()
                .line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], s);
            ui.painter()
                .line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], s);
        }
    }
    resp.on_hover_text(tooltip).clicked()
}

fn handle_frameless_resize(ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let screen = ctx.screen_rect();
    let edge = 6.0_f32;
    let corner = 12.0_f32;

    let near_l = pos.x - screen.left() <= edge;
    let near_r = screen.right() - pos.x <= edge;
    let near_t = pos.y - screen.top() <= edge;
    let near_b = screen.bottom() - pos.y <= edge;
    let c_l = pos.x - screen.left() <= corner;
    let c_r = screen.right() - pos.x <= corner;
    let c_t = pos.y - screen.top() <= corner;
    let c_b = screen.bottom() - pos.y <= corner;

    let target = if (near_l || near_t) && c_l && c_t {
        Some((
            egui::ResizeDirection::NorthWest,
            egui::CursorIcon::ResizeNwSe,
        ))
    } else if (near_r || near_t) && c_r && c_t {
        Some((
            egui::ResizeDirection::NorthEast,
            egui::CursorIcon::ResizeNeSw,
        ))
    } else if (near_l || near_b) && c_l && c_b {
        Some((
            egui::ResizeDirection::SouthWest,
            egui::CursorIcon::ResizeNeSw,
        ))
    } else if (near_r || near_b) && c_r && c_b {
        Some((
            egui::ResizeDirection::SouthEast,
            egui::CursorIcon::ResizeNwSe,
        ))
    } else if near_l {
        Some((
            egui::ResizeDirection::West,
            egui::CursorIcon::ResizeHorizontal,
        ))
    } else if near_r {
        Some((
            egui::ResizeDirection::East,
            egui::CursorIcon::ResizeHorizontal,
        ))
    } else if near_t {
        Some((
            egui::ResizeDirection::North,
            egui::CursorIcon::ResizeVertical,
        ))
    } else if near_b {
        Some((
            egui::ResizeDirection::South,
            egui::CursorIcon::ResizeVertical,
        ))
    } else {
        None
    };

    if let Some((dir, icon)) = target {
        ctx.set_cursor_icon(icon);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }
}

fn compute_pointer_norm(ctx: &egui::Context, rect: Option<Rect>) -> (f32, f32) {
    let (Some(pos), Some(r)) = (ctx.pointer_latest_pos(), rect) else {
        return (0.0, 0.0);
    };
    let dx = (pos.x - r.center().x) / (r.width().max(1.0) * 1.6);
    let dy = (pos.y - r.center().y) / (r.height().max(1.0) * 1.6);
    (dx.clamp(-1.0, 1.0), dy.clamp(-1.0, 1.0))
}

fn paint_aura_backdrop(
    painter: &Painter,
    rect: Rect,
    palette: &CleanroomPalette,
    accent_a: Color32,
    accent_b: Color32,
    theme: ThemeVariant,
    metapy_center: Option<Pos2>,
) {
    let strips = 18usize;
    let bottom = if theme == ThemeVariant::Dark {
        lerp_color(palette.window_bg, accent_b, 0.09)
    } else {
        lerp_color(palette.window_bg, accent_a, 0.06)
    };
    for i in 0..strips {
        let t = i as f32 / strips as f32;
        let y0 = rect.top() + rect.height() * (i as f32 / strips as f32);
        let y1 = rect.top() + rect.height() * ((i + 1) as f32 / strips as f32);
        let c = lerp_color(palette.window_bg, bottom, t);
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(rect.left(), y0), Pos2::new(rect.right(), y1)),
            0.0,
            c,
        );
    }
    let inner_w = (rect.width() - 36.0).max(600.0);
    let hero_w = (inner_w * 0.37).clamp(280.0, 420.0);
    let glow_center = metapy_center
        .unwrap_or_else(|| Pos2::new(rect.left() + 18.0 + hero_w * 0.5, rect.center().y - 36.0));
    let radius = 210.0_f32
        .min((glow_center.y - rect.top()).max(0.0))
        .min((glow_center.x - rect.left()).max(0.0))
        .max(60.0);
    let k = if theme == ThemeVariant::Dark {
        0.08_f32
    } else {
        0.05_f32
    };
    let center_color = Color32::from_rgba_premultiplied(
        (f32::from(accent_a.r()) * k) as u8,
        (f32::from(accent_a.g()) * k) as u8,
        (f32::from(accent_a.b()) * k) as u8,
        (255.0_f32 * k) as u8,
    );
    let segs: usize = 36;
    let uv = egui::epaint::WHITE_UV;
    let mut mesh = egui::Mesh::default();
    mesh.vertices.push(egui::epaint::Vertex {
        pos: glow_center,
        uv,
        color: center_color,
    });
    for i in 0..=segs {
        let angle = (i as f32 / segs as f32) * std::f32::consts::TAU;
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(
                glow_center.x + angle.cos() * radius,
                glow_center.y + angle.sin() * radius,
            ),
            uv,
            color: Color32::TRANSPARENT,
        });
    }
    for i in 1..=segs as u32 {
        mesh.indices.extend_from_slice(&[0, i, i + 1]);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn draw_lock_pill(ui: &mut Ui, locked: bool, palette: &CleanroomPalette, lang: UiLanguage) {
    let s = tr(lang);
    let (fg, bg, text) = if locked {
        (palette.danger, palette.danger_bg, s.locked_pill)
    } else {
        (palette.success, palette.success_bg, s.unlocked_pill)
    };
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                draw_padlock_icon(ui.painter(), icon_rect.center(), locked, fg);
                ui.label(RichText::new(text).strong().size(10.5).color(fg));
            });
        });
}

fn draw_padlock_icon(painter: &Painter, center: Pos2, locked: bool, color: Color32) {
    let body = Rect::from_center_size(Pos2::new(center.x, center.y + 2.0), Vec2::new(7.5, 5.5));
    painter.rect_filled(body, CornerRadius::same(1), color);
    let shackle_shift = if locked { 0.0 } else { 1.4 };
    painter.circle_stroke(
        Pos2::new(center.x + shackle_shift, center.y - 2.0),
        2.6,
        Stroke::new(1.3_f32, color),
    );
}

fn mood_chip(
    ui: &mut Ui,
    label: &str,
    dot_color: Color32,
    active: bool,
    palette: &CleanroomPalette,
) -> bool {
    let fill = if active {
        Color32::from_rgba_unmultiplied(dot_color.r(), dot_color.g(), dot_color.b(), 44)
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        palette.text_primary
    } else {
        palette.text_muted
    };
    let btn = egui::Button::new(RichText::new(label).size(10.5).strong().color(fg))
        .fill(fill)
        .stroke(if active {
            Stroke::new(1.0_f32, dot_color)
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(11))
        .min_size(Vec2::new(0.0, 22.0));
    ui.add(btn).clicked()
}

fn quiet_chip_button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    accent: Color32,
    palette: &CleanroomPalette,
) -> bool {
    let fill = if active {
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 48)
    } else if palette.variant == ThemeVariant::Dark {
        Color32::from_rgb(0x1E, 0x22, 0x42)
    } else {
        Color32::from_rgb(0xE8, 0xEC, 0xFA)
    };
    let fg = if active {
        palette.text_primary
    } else if palette.variant == ThemeVariant::Dark {
        Color32::from_rgb(0xC2, 0xC8, 0xE6)
    } else {
        Color32::from_rgb(0x32, 0x37, 0x58)
    };
    let stroke = if active {
        Stroke::new(1.25_f32, accent)
    } else if palette.variant == ThemeVariant::Dark {
        Stroke::new(1.0_f32, Color32::from_rgb(0x40, 0x47, 0x7A))
    } else {
        Stroke::new(1.0_f32, Color32::from_rgb(0x9A, 0xA2, 0xC9))
    };
    let btn = egui::Button::new(RichText::new(label).size(11.5).color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(12))
        .min_size(Vec2::new(0.0, 26.0));
    ui.add(btn).clicked()
}

fn segmented_pill(
    ui: &mut Ui,
    palette: &CleanroomPalette,
    accent: Color32,
    items: &[(bool, &str)],
    mut on_select: impl FnMut(usize),
) {
    egui::Frame::new()
        .fill(palette.neutral_badge_bg)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(3, 2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (idx, &(active, label)) in items.iter().enumerate() {
                let fill = if active {
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 52)
                } else {
                    Color32::TRANSPARENT
                };
                let fg = if active {
                    palette.text_primary
                } else {
                    palette.text_muted
                };
                let btn = egui::Button::new(RichText::new(label).size(11.5).strong().color(fg))
                    .fill(fill)
                    .stroke(if active {
                        Stroke::new(1.0_f32, accent)
                    } else {
                        Stroke::NONE
                    })
                    .corner_radius(CornerRadius::same(11))
                    .min_size(Vec2::new(0.0, 24.0));
                if ui.add(btn).clicked() {
                    on_select(idx);
                }
            }
        });
}

fn gradient_cta_button(
    ui: &mut Ui,
    label: &str,
    c_left: Color32,
    c_right: Color32,
    width: f32,
    height: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = resp.hovered();
    let left = if hovered {
        lerp_color(c_left, Color32::WHITE, 0.14)
    } else {
        c_left
    };
    let right = if hovered {
        lerp_color(c_right, Color32::WHITE, 0.14)
    } else {
        c_right
    };
    paint_gradient_pill(ui.painter(), rect, left, right, height * 0.5);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        Color32::WHITE,
    );
    resp.clicked()
}

fn password_strength(
    pw: &str,
    palette: &CleanroomPalette,
    lang: UiLanguage,
) -> (f32, &'static str, Color32) {
    if pw.is_empty() {
        return (0.0, fmt_password_strength(lang, 0), palette.text_muted);
    }
    let len = pw.chars().count();
    let mut variety = 0u8;
    if pw.chars().any(|c| c.is_ascii_lowercase()) {
        variety += 1;
    }
    if pw.chars().any(|c| c.is_ascii_uppercase()) {
        variety += 1;
    }
    if pw.chars().any(|c| c.is_ascii_digit()) {
        variety += 1;
    }
    if pw.chars().any(|c| !c.is_alphanumeric()) {
        variety += 1;
    }
    let score = (len.min(16) as f32 / 16.0) * 0.65 + (f32::from(variety) / 4.0) * 0.35;
    if score >= 0.80 {
        (score, fmt_password_strength(lang, 4), palette.success)
    } else if score >= 0.60 {
        (score, fmt_password_strength(lang, 3), palette.info)
    } else if score >= 0.38 {
        (score, fmt_password_strength(lang, 2), palette.warning)
    } else {
        (
            score.max(0.14),
            fmt_password_strength(lang, 1),
            palette.danger,
        )
    }
}

#[must_use]
const fn should_start_main_ad(
    demo_mode: bool,
    suppressed_mode: bool,
    cli_theme_override: bool,
    online_feed_enabled: bool,
    cooldown_ready: bool,
) -> bool {
    !demo_mode && !suppressed_mode && !cli_theme_override && online_feed_enabled && cooldown_ready
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn file_name_display(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

const fn format_display_name(fmt: FormatId) -> &'static str {
    match fmt {
        FormatId::Zip => "ZIP",
        FormatId::Tar => "TAR",
        FormatId::TarGz => "TAR.GZ",
        FormatId::TarBz2 => "TAR.BZ2",
        FormatId::TarXz => "TAR.XZ",
        FormatId::TarZst => "TAR.ZST",
        FormatId::TarLz4 => "TAR.LZ4",
        FormatId::TarBr => "TAR.BR",
        FormatId::TarSz => "TAR.SZ",
        FormatId::TarLz => "TAR.LZ",
        FormatId::SevenZ => "7Z",
        FormatId::Mpch => "MPCH",
        FormatId::Rar => "RAR",
        FormatId::Cab => "CAB",
        FormatId::Iso => "ISO",
        FormatId::Lzh => "LZH",
        FormatId::Ar => "AR/DEB",
        FormatId::SingleZst | FormatId::SingleSeekableZst => "ZST",
        FormatId::SingleGz => "GZ",
        FormatId::SingleBz2 => "BZ2",
        FormatId::SingleXz => "XZ",
        FormatId::SingleLz4 => "LZ4",
        FormatId::SingleBr => "BR",
        FormatId::SingleSz => "SZ",
        FormatId::SingleLz => "LZ",
    }
}

const fn codec_display_name(codec: CodecId) -> &'static str {
    match codec {
        CodecId::Store => "Store",
        CodecId::Deflate => "Deflate",
        CodecId::Zstd => "Zstd",
        CodecId::Lz4 => "LZ4",
        CodecId::Brotli => "Brotli",
        CodecId::Bzip2 => "BZip2",
        CodecId::Xz => "XZ",
        CodecId::Lzma => "LZMA",
        CodecId::Snappy => "Snappy",
        CodecId::Lzip => "Lzip",
    }
}

const fn cipher_display_name(cipher: CipherId, lang: UiLanguage) -> &'static str {
    match cipher {
        CipherId::None => fmt_cipher_plain(lang),
        CipherId::Aes256Gcm => "AES-256-GCM",
        CipherId::XChaCha20Poly1305 => "XChaCha20-Poly1305",
        CipherId::WinZipAes256 => "WinZip AES-256",
        CipherId::SevenZAes256 => "7z AES-256",
    }
}

#[cfg(test)]
mod tests {
    use super::should_start_main_ad;

    #[test]
    fn main_ad_requires_online_feed_and_no_suppression() {
        assert!(should_start_main_ad(false, false, false, true, true));
        assert!(!should_start_main_ad(false, false, false, false, true));
        assert!(!should_start_main_ad(false, false, false, true, false));
        assert!(!should_start_main_ad(true, false, false, true, true));
        assert!(!should_start_main_ad(false, true, false, true, true));
        assert!(!should_start_main_ad(false, false, true, true, true));
    }
}
