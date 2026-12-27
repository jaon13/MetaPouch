//! MetaPouch Phase 2: Context-Pure Metapy Jelly Glass main UI shell.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};
use fastarc_core::{
    ArchiveInfo, CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials,
    EncryptionConfig, EntryMeta, ExtractOptions, FormatId,
};
use zeroize::Zeroize;

use crate::assistant::overlay::{OverlayAction, OverlayState};
use crate::assistant::{AssistantEvent, AssistantHandle, push_mcp_inbox};
use crate::components::hex_viewer::{EntryPreview, InspectorTab, show_inspector};
use crate::components::metapy_jelly::{
    MetapyAdProps, MetapyGlRenderer, MetapyPhysics, MetapyVisualState, paint_metapy_ad_props,
    show_metapy_widget,
};
use crate::components::quick_jump::{PaletteAction, ToastHost, ToastKind, show_quick_jump};
use crate::components::throughput_chart::ThroughputChart;
use crate::components::virtual_grid::{
    CategoryFilter, SortState, format_bytes, rebuild_view_indices, show_virtual_grid,
};
use crate::fonts;
use crate::settings::{JellyMood, MetaPouchSettings};
use crate::theme::{
    CleanroomPalette, ThemeVariant, apply_cleanroom_visuals, lerp_color, mood_accent,
    paint_gradient_pill,
};
use crate::worker::{WorkerBridge, WorkerEvent};

const PREVIEW_MAX_BYTES: usize = 64 * 1024;
const METAPY_SIZE: f32 = 200.0;
const SPONSOR_INQUIRY_URL: &str = "https://github.com/jaon13/MetaPouch/issues";
const SPONSOR_DEMO_STAGES: &[(&str, &str, &str)] = &[
    (
        "저기요~! 여기 광고 달아보실래요?",
        "광고 문의",
        "AD · SPONSOR",
    ),
    (
        "추적 없는 100% 오프라인 자리예요!",
        "제휴 환영",
        "100% OFFLINE",
    ),
    ("기업 라이선스 · 제휴 환영해요!", "B2B 문의", "ENTERPRISE"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum AppMode {
    #[default]
    Archive,
    Compress,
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

    const fn level(self) -> i32 {
        match self {
            Self::MpchZstd => 3,
            Self::Zip => 5,
            Self::SevenZ => 5,
            Self::Brotli => 6,
            Self::Lz4 => 1,
        }
    }

    const fn align_4k(self) -> bool {
        !matches!(self, Self::Zip | Self::SevenZ)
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

#[derive(Default)]
struct CompressState {
    inputs: Vec<PathBuf>,
    cached_meta: HashMap<PathBuf, (bool, Option<u64>)>,
    total_cached_bytes: u64,
    preset: CompressPreset,
    encrypt_on: bool,
    cipher: CompressCipherChoice,
    password: String,
    keyfile: Option<PathBuf>,
    show_pw: bool,
    dup_result: Option<DupCheckResult>,
}

impl CompressState {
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
    quick_jump_open: bool,
    quick_jump_query: String,
    toasts: ToastHost,
    pending_open: Option<PathBuf>,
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
    sponsor_ad_visible: bool,
    demo_ad_stage: usize,
}

impl FastArcApp {
    /// Construct the MetaPouch GUI shell, loading persisted settings and initializing Metapy GL.
    #[must_use]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_archive: Option<PathBuf>,
        demo_mode: bool,
        tray_mode: bool,
    ) -> Self {
        let mut settings = MetaPouchSettings::load();
        if tray_mode {
            settings.assistant_enabled = true;
        }
        let theme = if settings.dark_mode {
            ThemeVariant::Dark
        } else {
            ThemeVariant::Light
        };
        let font_loaded = fonts::install_cjk_fallback_fonts(&cc.egui_ctx);
        apply_cleanroom_visuals(&cc.egui_ctx, theme);

        let gl_renderer = cc
            .gl
            .as_ref()
            .and_then(|gl| MetapyGlRenderer::new(gl))
            .map(|r| Arc::new(Mutex::new(r)));

        let mut toasts = ToastHost::default();
        if font_loaded.is_none() {
            toasts.push(
                ToastKind::Warning,
                "시스템 한글 폰트를 찾지 못해 기본 폰트로 표시합니다.",
            );
        }
        if demo_mode {
            toasts.push(
                ToastKind::Info,
                "매타피를 클릭하거나 파일을 끌어다 놓아 MetaPouch를 체험해 보세요.",
            );
        }
        if tray_mode {
            toasts.push(
                ToastKind::Info,
                "트레이 모드로 시작됐어요. 탐색기에서 파일을 선택해 보세요.",
            );
        }

        let initial_mode = if initial_archive.is_some() {
            AppMode::Archive
        } else {
            AppMode::Compress
        };
        let status_headline = if initial_archive.is_some() {
            "아카이브를 불러오는 중...".to_owned()
        } else {
            "압축할 파일을 담아주세요".to_owned()
        };

        if settings.mpch_file_assoc {
            let _reg = crate::assistant::register_mpch_association();
        }

        let assistant = AssistantHandle::start(cc.egui_ctx.clone(), settings.assistant_enabled);
        let overlay = OverlayState::new(settings.mood, settings.dark_mode, gl_renderer.clone());
        let (overlay_tx, overlay_rx) = unbounded();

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
            quick_jump_open: false,
            quick_jump_query: String::new(),
            toasts,
            pending_open: initial_archive,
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
            sponsor_ad_visible: true,
            demo_ad_stage: 0,
        }
    }

    fn current_metapy_state(&self) -> MetapyVisualState {
        if self.is_hovering_drop {
            return MetapyVisualState::Hover;
        }
        if let Some(job) = &self.active_job {
            return match job.kind {
                JobKind::Compress => MetapyVisualState::Compressing,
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
        self.status_headline = "아카이브를 살펴보는 중...".to_owned();
        self.worker.open_archive(req_id, path, creds, ctx.clone());
    }

    fn enter_compress_mode(&mut self) {
        self.mode = AppMode::Compress;
        self.modules_popover_open = false;
        if self.active_job.is_none() {
            self.status_headline = if self.compress.inputs.is_empty() {
                "압축할 파일을 담아주세요".to_owned()
            } else {
                format!("{}개 항목이 준비됐어요", self.compress.inputs.len())
            };
        }
    }

    /// Clear currently loaded archive / compress queue and hide the main window to tray
    /// without terminating the background Explorer assistant.
    fn close_to_tray_and_clear(&mut self, ctx: &egui::Context) {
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
        self.quick_jump_open = false;
        self.compress.clear_inputs();
        self.compress.password.zeroize();
        self.compress.keyfile = None;
        self.compress.encrypt_on = false;
        self.compress.show_pw = false;
        self.mode = AppMode::Compress;
        self.status_headline = "압축할 파일을 담아주세요".to_owned();
        if cfg!(target_os = "windows") {
            if let Some(rect) = crate::assistant::park_main_window_to_tray() {
                self.saved_window_rect = Some(rect);
            }
            self.parked_in_tray = true;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }

    /// Restore the main window from the system tray and re-apply native rounded corners.
    fn restore_main_window(&mut self, ctx: &egui::Context) {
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
                    self.live_mb_s = mb_s;
                    self.chart.push(mb_s);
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
                    self.status_headline = format!("열기 완료 · {count}개 항목");
                    self.toasts.push(
                        ToastKind::Success,
                        format!("{name} 불러오기 완료 ({count}개 항목)"),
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
                    self.status_headline = "잠겨 있어요 — 비밀번호가 필요해요".to_owned();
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
                    self.unlock_error = Some(if detail.is_empty() {
                        "비밀번호 또는 키파일이 맞지 않아요.".to_owned()
                    } else {
                        format!("비밀번호 또는 키파일이 맞지 않아요. ({detail})")
                    });
                    self.status_headline = "비밀번호를 다시 확인해 주세요".to_owned();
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
                        self.locked = true;
                        self.unlock_error =
                            Some("이 파일 미리보기에 비밀번호가 필요해요.".to_owned());
                        self.status_headline = "잠겨 있어요 — 비밀번호가 필요해요".to_owned();
                    }
                    self.preview = Some(EntryPreview::from_error(entry_path, error));
                }
                WorkerEvent::Finished {
                    label,
                    stats,
                    open_after,
                } => {
                    let finished_kind = self.active_job.as_ref().map(|j| j.kind);
                    self.active_job = None;
                    if finished_kind == Some(JobKind::Compress) {
                        self.compress.password.zeroize();
                    }
                    self.live_mb_s = stats.throughput_mb_s;
                    self.chart.push(stats.throughput_mb_s);
                    self.done_until = Some(Instant::now() + Duration::from_secs(2));
                    self.metapy_phys.trigger_done_hop(self.settings.mood);
                    if finished_kind == Some(JobKind::Verify) {
                        self.last_verify_ok = Some(true);
                    }
                    self.status_headline =
                        format!("{label} 완료 · {:.0} MiB/s", stats.throughput_mb_s);
                    self.toasts.push(
                        ToastKind::Success,
                        format!(
                            "{label} 완료 — {:.1} MiB/s ({:.0} ms, {:.1}%)",
                            stats.throughput_mb_s, stats.elapsed_ms, stats.ratio_pct
                        ),
                    );
                    if let Some(path) = open_after {
                        self.open_archive_path(path, None, ctx);
                    }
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
                    self.status_headline = "작업 중 오류가 발생했어요".to_owned();
                    self.toasts.push(ToastKind::Danger, msg);
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        self.is_hovering_drop = ctx.input(|i| !i.raw.hovered_files.is_empty());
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
        self.status_headline = format!("{}개 항목이 준비됐어요", self.compress.inputs.len());
        self.maybe_trigger_dup_check(ctx);
        self.toasts.push(
            ToastKind::Info,
            format!(
                "{}개 항목이 압축 대기열에 추가됐어요.",
                self.compress.inputs.len()
            ),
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
                    self.toasts
                        .push(ToastKind::Warning, "선택된 항목이 없습니다.");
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
            self.status_headline = format!("{}개 항목이 준비됐어요", self.compress.inputs.len());
            self.maybe_trigger_dup_check(ctx);
        }
    }

    fn prompt_add_folder(&mut self, ctx: &egui::Context) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.compress.push_input(dir);
            self.status_headline = format!("{}개 항목이 준비됐어요", self.compress.inputs.len());
            self.maybe_trigger_dup_check(ctx);
        }
    }

    fn prompt_train_dict(&mut self, ctx: &egui::Context) {
        let Some(samples_dir) = rfd::FileDialog::new()
            .set_title("샘플 폴더 선택")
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
            self.unlock_error = Some("비밀번호 또는 키파일을 입력해 주세요.".to_owned());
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
        self.status_headline = "잠금을 확인하는 중...".to_owned();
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
        let Some(archive) = self.archive_path.clone() else {
            self.toasts
                .push(ToastKind::Warning, "먼저 압축 파일을 열어주세요.");
            return;
        };
        if self.active_job.is_some() {
            return;
        }
        if self.locked {
            self.pending_archive_action = Some(PendingArchiveAction::Extract { filter });
            self.status_headline = "먼저 잠금을 해제해 주세요".to_owned();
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
        self.status_headline = "압축을 풀고 있어요...".to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Extract,
            label: "해제".to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(self.entries.len() as u64),
            current_entry: String::new(),
        });
        let opts = ExtractOptions {
            filter_entries: filter,
            credentials: self.unlocked_creds.clone(),
            ..ExtractOptions::default()
        };
        self.worker
            .extract(archive, out_dir, opts, cancel, ctx.clone());
    }

    fn start_test(&mut self, ctx: &egui::Context) {
        let Some(archive) = self.archive_path.clone() else {
            self.toasts
                .push(ToastKind::Warning, "먼저 압축 파일을 열어주세요.");
            return;
        };
        if self.active_job.is_some() {
            return;
        }
        if self.locked {
            self.pending_archive_action = Some(PendingArchiveAction::Verify);
            self.status_headline = "먼저 잠금을 해제해 주세요".to_owned();
            self.metapy_phys.trigger_wrong_password();
            return;
        }
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.last_verify_ok = None;
        self.status_headline = "무결성을 검사하는 중...".to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Verify,
            label: "무결성 검사".to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(self.entries.len() as u64),
            current_entry: String::new(),
        });
        self.worker
            .test_archive(archive, self.unlocked_creds.clone(), cancel, ctx.clone());
    }

    fn start_compress(&mut self, ctx: &egui::Context) {
        if self.active_job.is_some() {
            return;
        }
        if self.compress.inputs.is_empty() {
            self.toasts
                .push(ToastKind::Warning, "압축할 파일이나 폴더를 추가해 주세요.");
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
                self.toasts.push(
                    ToastKind::Warning,
                    "WinZip AES-256 압축에는 비밀번호가 필요합니다.",
                );
                self.metapy_phys.trigger_wrong_password();
                return;
            }
            if is_7z && pw.is_none() {
                self.toasts.push(
                    ToastKind::Warning,
                    "7z AES-256 압축에는 비밀번호가 필요합니다.",
                );
                self.metapy_phys.trigger_wrong_password();
                return;
            }
            if pw.is_none() && kf.is_none() {
                self.toasts.push(
                    ToastKind::Warning,
                    "암호화를 켜려면 비밀번호 또는 키파일을 입력해 주세요.",
                );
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
            "안전하게 암호화 압축 중...".to_owned()
        } else {
            "압축을 진행하고 있어요...".to_owned()
        };
        self.active_job = Some(ActiveJob {
            kind: JobKind::Compress,
            label: if self.compress.encrypt_on {
                "암호화 압축".to_owned()
            } else {
                "압축".to_owned()
            },
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(self.compress.inputs.len() as u64),
            current_entry: String::new(),
        });

        let opts = CompressOptions {
            format: Some(self.compress.preset.format()),
            codec: Some(self.compress.preset.codec()),
            level: Some(self.compress.preset.level()),
            align_4k: self.compress.preset.align_4k(),
            skip_incompressible: true,
            encryption,
            ..CompressOptions::default()
        };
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
            self.status_headline = "중지하는 중...".to_owned();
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
                        RichText::new("MetaPouch")
                            .strong()
                            .size(13.5)
                            .color(palette.text_primary),
                    );
                    ui.label(RichText::new("·").color(palette.text_muted).size(13.0));

                    let title = match self.mode {
                        AppMode::Archive => self
                            .archive_path
                            .as_deref()
                            .map_or_else(|| "아카이브".to_owned(), file_name_display),
                        AppMode::Compress => "새 압축파일 만들기".to_owned(),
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
                        draw_lock_pill(ui, self.locked, palette);
                    }

                    // Right cluster
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;

                        // Custom vector window controls (Close-to-tray, Max/Restore, Minimize)
                        if window_ctrl_button(
                            ui,
                            WindowCtrlIcon::Close,
                            palette,
                            "창 닫기 (열린 내용 비우고 트레이 유지 · 완전 종료는 트레이 우클릭)",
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
                                "이전 크기로"
                            } else {
                                "최대화"
                            },
                        ) {
                            toggle_max_clicked = true;
                        }
                        if window_ctrl_button(ui, WindowCtrlIcon::Minimize, palette, "최소화") {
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
                            "모듈",
                            self.modules_popover_open,
                            accent_a,
                            palette,
                        ) {
                            self.modules_popover_open = !self.modules_popover_open;
                        }

                        // New compress / Open buttons
                        if quiet_chip_button(
                            ui,
                            "새 압축",
                            self.mode == AppMode::Compress,
                            accent_a,
                            palette,
                        ) {
                            self.enter_compress_mode();
                        }
                        if quiet_chip_button(ui, "열기", false, accent_a, palette) {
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
                                        (self.archive_op == ArchiveOp::Verify, "검사"),
                                        (self.archive_op == ArchiveOp::Extract, "해제"),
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
                                let _ = quiet_chip_button(ui, "압축", true, accent_a, palette);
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
        let card_bg = if self.theme == ThemeVariant::Dark {
            Color32::from_rgba_unmultiplied(0x13, 0x15, 0x29, 245)
        } else {
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 248)
        };

        egui::Area::new(egui::Id::new("modules_popover"))
            .anchor(Align2::RIGHT_TOP, egui::vec2(-16.0, 56.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(250.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("모듈 설정")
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

                        let assistant_changed = ui
                            .checkbox(&mut self.settings.assistant_enabled, "매타피 도우미 반응")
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
                                "단일 일반 파일/폴더도 팝업 (기본 OFF)",
                            )
                            .changed();
                        let assoc_changed = ui
                            .checkbox(&mut self.settings.mpch_file_assoc, ".mpch 아이콘·파일 연결")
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
                                        ".mpch 아이콘과 연결을 등록했어요."
                                    } else {
                                        ".mpch 파일 연결을 해제했어요."
                                    },
                                ),
                                Err(err) => self
                                    .toasts
                                    .push(ToastKind::Danger, format!("연결 변경 실패: {err}")),
                            }
                        }
                        let dup_changed = ui
                            .checkbox(&mut self.settings.dup_check, "BLAKE3 중복 파일 검사")
                            .changed();
                        changed |= dup_changed;
                        changed |= ui
                            .checkbox(&mut self.settings.metapy_pocket, "매타피 포켓 빠른 보관")
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.settings.clean_compress,
                                "깔끔 압축 (OS 찌꺼기 제외)",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(&mut self.settings.img_tools, "이미지 최적화 도구")
                            .changed();
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(2.0);
                        changed |= ui
                            .checkbox(
                                &mut self.settings.mcp_ai_enabled,
                                "MCP / 외부 AI 연동 (기본 OFF)",
                            )
                            .changed();

                        if dup_changed && self.settings.dup_check {
                            self.maybe_trigger_dup_check(ctx);
                        }

                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);
                        let (accent_a, _accent_b, _ring) = mood_accent(self.settings.mood);
                        let sponsor_btn = egui::Button::new(
                            RichText::new("기업 라이선스 · 광고/제휴 문의")
                                .size(11.5)
                                .color(accent_a),
                        )
                        .fill(palette.neutral_badge_bg)
                        .stroke(Stroke::new(0.8_f32, palette.border))
                        .corner_radius(CornerRadius::same(10))
                        .min_size(Vec2::new(ui.available_width(), 28.0));
                        if ui.add(sponsor_btn).clicked() {
                            ctx.copy_text(SPONSOR_INQUIRY_URL.to_owned());
                            self.toasts.push(
                                ToastKind::Info,
                                "라이선스 · 광고/제휴 문의 링크를 복사했어요.",
                            );
                        }
                        ui.add_space(4.0);
                        let quit_btn = egui::Button::new(
                            RichText::new("MetaPouch 완전 종료")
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

        if changed {
            self.save_settings();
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
        let show_ad_props = self.sponsor_ad_visible
            && self.active_job.is_none()
            && !(self.mode == AppMode::Archive && self.locked);
        if show_ad_props && self.demo_mode {
            const STAGE_LEN: f32 = 3.2;
            let t = self.metapy_phys.time_s();
            let stage = ((t / STAGE_LEN) as usize) % SPONSOR_DEMO_STAGES.len();
            let elapsed_in_stage = t % STAGE_LEN;
            if stage != self.demo_ad_stage {
                self.demo_ad_stage = stage;
                self.metapy_phys.poke();
                self.metapy_phys.spawn_droplets(5, true, self.settings.mood);
            }
            self.metapy_phys.set_speaking(elapsed_in_stage < 2.25);
        } else {
            self.metapy_phys.set_speaking(false);
        }

        let bubble_overhang = if show_ad_props { 26.0 } else { 0.0 };
        let mut core_below_top = METAPY_SIZE + 76.0;
        if self.mode == AppMode::Archive && self.locked {
            core_below_top += 110.0;
        }
        if self.active_job.is_some() {
            core_below_top += 64.0;
        }
        let total_visual_h = bubble_overhang + core_below_top;
        let min_visual_top = if show_ad_props { 20.0 } else { 12.0 };
        let avail_h = ui.available_height();
        let ideal_visual_top = ((avail_h - total_visual_h) * 0.44).max(min_visual_top);
        let top_pad = ideal_visual_top + bubble_overhang;
        ui.add_space(top_pad);

        // Metapy Jelly widget (200x200)
        let (rect, _resp) = ui.allocate_exact_size(Vec2::splat(METAPY_SIZE), Sense::hover());
        self.metapy_rect = Some(rect);
        let dark_mode = self.theme == ThemeVariant::Dark;
        let _ = show_metapy_widget(
            ui,
            rect,
            self.settings.mood,
            state,
            &mut self.metapy_phys,
            self.gl_renderer.as_ref(),
            dark_mode,
        );

        if show_ad_props {
            let (full_speech, panel_title, panel_sub) = if self.demo_mode {
                SPONSOR_DEMO_STAGES[self.demo_ad_stage]
            } else {
                (
                    "기업 라이선스 · 광고/제휴 문의 환영해요!",
                    "광고 문의",
                    "AD · SPONSOR",
                )
            };
            let speech_buf;
            let speech_text = if self.demo_mode {
                let elapsed_in_stage = self.metapy_phys.time_s() % 3.2;
                let total_chars = full_speech.chars().count();
                let frac = (elapsed_in_stage / 1.35).clamp(0.0, 1.0);
                let visible_chars = ((total_chars as f32 * frac).ceil() as usize).max(1);
                speech_buf = full_speech.chars().take(visible_chars).collect::<String>();
                speech_buf.as_str()
            } else {
                full_speech
            };
            let props = MetapyAdProps {
                speech_text,
                panel_title,
                panel_sub,
                dark_mode,
            };
            let (panel_resp, dismiss_clicked) =
                paint_metapy_ad_props(ui, rect, self.settings.mood, &self.metapy_phys, &props);
            if dismiss_clicked {
                self.sponsor_ad_visible = false;
                self.metapy_phys.set_speaking(false);
            }
            if panel_resp.clicked() {
                ctx.copy_text(SPONSOR_INQUIRY_URL.to_owned());
                self.metapy_phys.poke();
                self.metapy_phys.spawn_droplets(5, true, self.settings.mood);
                self.toasts
                    .push(ToastKind::Info, "광고 · 제휴 문의 링크를 복사했어요.");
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
        match self.mode {
            AppMode::Archive => {
                if let Some(info) = &self.archive_info {
                    let line1 = format!(
                        "{} · {} · {}",
                        format_display_name(info.format),
                        cipher_display_name(info.cipher),
                        format_bytes(info.file_size),
                    );
                    let line2 = if self.locked && self.entries.is_empty() {
                        Some("헤더 정보만 로드됨 (잠김)".to_owned())
                    } else {
                        Some(format!(
                            "{}개 항목 · {} -> {} ({:.1}%)",
                            info.entry_count,
                            format_bytes(info.total_uncompressed),
                            format_bytes(info.total_compressed),
                            info.ratio_pct
                        ))
                    };
                    (line1, line2)
                } else {
                    ("아카이브 없음".to_owned(), None)
                }
            }
            AppMode::Compress => {
                let cipher_str = if self.compress.encrypt_on {
                    cipher_display_name(self.compress.cipher.cipher_id())
                } else {
                    "암호화 없음"
                };
                let line1 = format!(
                    "{} · {} · {}",
                    format_display_name(self.compress.preset.format()),
                    codec_display_name(self.compress.preset.codec()),
                    cipher_str
                );
                let total_bytes = self.compress.total_cached_bytes;
                let line2 = (!self.compress.inputs.is_empty()).then(|| {
                    format!(
                        "{}개 항목 · 원본 {}",
                        self.compress.inputs.len(),
                        format_bytes(total_bytes)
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
                                .hint_text("비밀번호 입력...")
                                .desired_width((ui.available_width() - 56.0).max(120.0)),
                        );
                        if input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        let eye_label = if self.show_unlock_pw {
                            "숨김"
                        } else {
                            "보기"
                        };
                        if ui.small_button(eye_label).clicked() {
                            self.show_unlock_pw = !self.show_unlock_pw;
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.small_button("+ 키파일").clicked()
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
                            if gradient_cta_button(ui, "열기", accent_a, accent_b, 64.0, 28.0) {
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
        // Search & category filter toolbar
        ui.horizontal(|ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.filter_text)
                    .hint_text("파일 검색... (Ctrl+K)")
                    .desired_width((ui.available_width() - 250.0).clamp(130.0, 320.0)),
            );
            let mut rebuild = search.changed();
            for &cat in CategoryFilter::ALL {
                let selected = self.category == cat;
                if quiet_chip_button(ui, cat.label(), selected, accent_a, palette) {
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
                    RichText::new(format!("{}개", self.view_indices.len()))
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
                        RichText::new("암호화된 아카이브입니다")
                            .strong()
                            .size(14.0)
                            .color(palette.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("왼쪽에서 비밀번호 또는 키파일을 입력해 잠금을 해제하세요.")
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
            self.toasts.push(ToastKind::Info, "경로를 복사했어요.");
        }

        if has_preview {
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            let mut close_preview = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("미리보기")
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
            show_inspector(ui, palette, self.preview.as_ref(), &mut self.inspector_tab);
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
        ui.horizontal(|ui| {
            if quiet_chip_button(ui, "+ 파일", false, accent_a, palette) {
                self.prompt_add_files(ctx);
            }
            if quiet_chip_button(ui, "+ 폴더", false, accent_a, palette) {
                self.prompt_add_folder(ctx);
            }
            if !self.compress.inputs.is_empty()
                && quiet_chip_button(ui, "비우기", false, accent_a, palette)
            {
                self.compress.clear_inputs();
                self.status_headline = "압축할 파일을 담아주세요".to_owned();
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
        ui.separator();
        ui.add_space(6.0);

        if self.compress.inputs.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("파일이나 폴더를 여기에 끌어다 놓으세요")
                            .strong()
                            .size(14.0)
                            .color(palette.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "두 개의 일반 파일을 넣으면 BLAKE3로 동일 여부를 바로 알려드려요.",
                        )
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
                            "폴더".to_owned()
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
                "압축할 파일을 담아주세요".to_owned()
            } else {
                format!("{}개 항목이 준비됐어요", self.compress.inputs.len())
            };
            self.maybe_trigger_dup_check(ctx);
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
                                            "폴더에 풀기",
                                        ),
                                        (self.extract_target == ExtractTarget::Here, "여기에 풀기"),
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
                                            "중지"
                                        } else if self.extract_target == ExtractTarget::Folder {
                                            "폴더에 풀기"
                                        } else {
                                            "여기에 풀기"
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
                                    RichText::new("BLAKE3 / CRC32 전체 블록 검사")
                                        .size(12.5)
                                        .color(palette.text_primary),
                                );
                                if let Some(ok) = self.last_verify_ok {
                                    let (txt, fg, bg) = if ok {
                                        ("무결성 정상", palette.success, palette.success_bg)
                                    } else {
                                        ("오류 발견", palette.danger, palette.danger_bg)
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
                                            "중지"
                                        } else {
                                            "무결성 검사"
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
                                "암호화 ON"
                            } else {
                                "암호화 OFF"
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
                                        "중지"
                                    } else if self.compress.encrypt_on {
                                        "암호화 압축"
                                    } else {
                                        "압축 시작"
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
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.compress.password)
                            .password(!self.compress.show_pw)
                            .hint_text("암호화 비밀번호 입력...")
                            .desired_width(240.0),
                    );
                    let eye = if self.compress.show_pw {
                        "숨김"
                    } else {
                        "보기"
                    };
                    if ui.small_button(eye).clicked() {
                        self.compress.show_pw = !self.compress.show_pw;
                    }
                    if self.compress.cipher.supports_keyfile() {
                        if ui.small_button("+ 키파일").clicked()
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
                        password_strength(&self.compress.password, palette);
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
                    "여기에 놓아 열기 또는 새 압축하기",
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
                            "매타피 어시스턴트가 켜졌어요."
                        } else {
                            "매타피 어시스턴트가 꺼졌어요."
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
                OverlayAction::OpenInMain(path) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.open_archive_path(path, None, ctx);
                }
                OverlayAction::ExtractFolder(archive) => {
                    self.overlay.hide();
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
                    let parent = archive.parent().map(PathBuf::from).unwrap_or_default();
                    self.run_overlay_extract(archive, parent, ctx);
                }
                OverlayAction::VerifyArchive(archive) => {
                    self.overlay.hide();
                    self.restore_main_window(ctx);
                    self.pending_archive_action = Some(PendingArchiveAction::Verify);
                    self.open_archive_path(archive, None, ctx);
                }
                OverlayAction::CompressMpch(paths) => {
                    self.overlay.hide();
                    self.run_overlay_compress(paths, CompressPreset::MpchZstd, ctx);
                }
                OverlayAction::CompressZip(paths) => {
                    self.overlay.hide();
                    self.run_overlay_compress(paths, CompressPreset::Zip, ctx);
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
                        format!("{}개 항목 암호화 압축 준비", self.compress.inputs.len());
                    self.maybe_trigger_dup_check(ctx);
                }
                OverlayAction::PocketAdd(paths) => {
                    let mut added = 0usize;
                    for p in paths {
                        if !self.overlay.pocket.contains(&p) {
                            self.overlay.pocket.push(p);
                            added += 1;
                        }
                    }
                    self.overlay.sync_shared(&self.settings);
                    self.toasts.push(
                        ToastKind::Info,
                        format!(
                            "매타피 포켓에 {added}개 추가 (총 {}개)",
                            self.overlay.pocket.len()
                        ),
                    );
                }
                OverlayAction::PocketCompress => {
                    let items = std::mem::take(&mut self.overlay.pocket);
                    self.overlay.hide();
                    if !items.is_empty() {
                        self.run_overlay_compress(items, CompressPreset::MpchZstd, ctx);
                    }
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
                                format!("AI inbox에 {}개 경로를 전달했어요.", paths.len()),
                            );
                        }
                        Err(err) => {
                            self.toasts
                                .push(ToastKind::Danger, format!("AI inbox 저장 실패: {err}"));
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
        if self.active_job.is_some() {
            self.toasts.push(
                ToastKind::Warning,
                "진행 중인 작업이 끝난 뒤 시도해 주세요.",
            );
            return;
        }
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = "압축을 풀고 있어요...".to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Extract,
            label: "해제".to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: None,
            current_entry: String::new(),
        });
        let opts = ExtractOptions::default();
        self.worker
            .extract(archive, out_dir, opts, cancel, ctx.clone());
    }

    fn run_overlay_compress(
        &mut self,
        paths: Vec<PathBuf>,
        preset: CompressPreset,
        ctx: &egui::Context,
    ) {
        if self.active_job.is_some() || paths.is_empty() {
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
        let cancel = CancelToken::new();
        self.chart.clear();
        self.live_mb_s = 0.0;
        self.status_headline = "압축을 진행하고 있어요...".to_owned();
        self.active_job = Some(ActiveJob {
            kind: JobKind::Compress,
            label: "빠른 압축".to_owned(),
            cancel: cancel.clone(),
            files_done: 0,
            files_total: Some(paths.len() as u64),
            current_entry: String::new(),
        });
        let opts = CompressOptions {
            format: Some(preset.format()),
            codec: Some(preset.codec()),
            level: Some(preset.level()),
            align_4k: preset.align_4k(),
            skip_incompressible: true,
            ..CompressOptions::default()
        };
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
            preview_lines.push(format!("• 외 {}개", paths.len() - 5));
        }
        let msg = format!(
            "선택한 {}개 항목을 휴지통으로 이동할까요?\n\n{}\n\n(Windows 휴지통에서 언제든 복원할 수 있어요.)",
            paths.len(),
            preview_lines.join("\n")
        );
        let choice = rfd::MessageDialog::new()
            .set_title("MetaPouch 휴지통 이동 확인")
            .set_description(msg)
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show();
        if choice != rfd::MessageDialogResult::Ok {
            return;
        }
        match crate::assistant::move_paths_to_trash(paths) {
            Ok(moved) => {
                self.assistant.clear_last_selection();
                self.toasts.push(
                    ToastKind::Info,
                    format!("{moved}개 항목을 휴지통으로 이동했어요."),
                );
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
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_to_tray_and_clear(ctx);
        }

        if let Some(path) = self.pending_open.take() {
            self.open_archive_path(path, None, ctx);
        }

        self.handle_assistant_events(ctx);
        self.handle_overlay_actions(ctx);
        self.drain_worker_events(ctx);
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
        self.show_drop_overlay(ctx, &palette);
        self.overlay
            .show_viewport(ctx, &self.settings, &self.overlay_tx);

        if let Some(action) = show_quick_jump(
            ctx,
            &palette,
            &mut self.quick_jump_open,
            &mut self.quick_jump_query,
            &self.entries,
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

fn draw_lock_pill(ui: &mut Ui, locked: bool, palette: &CleanroomPalette) {
    let (fg, bg, text) = if locked {
        (palette.danger, palette.danger_bg, "잠김")
    } else {
        (palette.success, palette.success_bg, "잠금 해제됨")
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
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 38)
    } else {
        palette.neutral_badge_bg
    };
    let fg = if active {
        palette.text_primary
    } else {
        palette.text_muted
    };
    let stroke = if active {
        Stroke::new(1.0_f32, accent)
    } else {
        Stroke::new(0.8_f32, palette.border)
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

fn password_strength(pw: &str, palette: &CleanroomPalette) -> (f32, &'static str, Color32) {
    if pw.is_empty() {
        return (0.0, "미입력", palette.text_muted);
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
        (score, "매우 강함", palette.success)
    } else if score >= 0.60 {
        (score, "강함", palette.info)
    } else if score >= 0.38 {
        (score, "보통", palette.warning)
    } else {
        (score.max(0.14), "약함", palette.danger)
    }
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

const fn cipher_display_name(cipher: CipherId) -> &'static str {
    match cipher {
        CipherId::None => "평문",
        CipherId::Aes256Gcm => "AES-256-GCM",
        CipherId::XChaCha20Poly1305 => "XChaCha20-Poly1305",
        CipherId::WinZipAes256 => "WinZip AES-256",
        CipherId::SevenZAes256 => "7z AES-256",
    }
}
