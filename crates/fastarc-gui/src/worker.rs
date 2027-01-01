//! Non-blocking background worker runner wrapping `FastArcEngine` with live progress
//! and cooperative cancellation.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, unbounded};
use fastarc_core::{
    ArchiveDiffReport, ArchiveInfo, CancelToken, CleanExcludePreset, CodecId, CompressOptions,
    DecryptCredentials, EntryMeta, EntryTextDiff, ExcludeDryRunSummary, ExtractOptions,
    FastArcEngine, FastArcError, FormatId, OperationStats, PatchBundleStats, ProgressEvent,
    ProgressSink, SmartExtractDecision, compute_archive_ratio_pct, diff_archive_entry_text,
    diff_archives, export_diff_patch_mpch, plan_smart_extract, preview_inputs_with_rules,
};

use crate::image_diet::{
    ImageDietOptions, ImageDietSummary, ImageLoupePreview, build_loupe_preview,
    optimize_images_with_progress,
};

#[derive(Debug)]
pub enum WorkerEvent {
    Progress {
        files_done: u64,
        files_total: Option<u64>,
        entry: String,
        mb_s: f64,
    },
    Opened {
        req_id: u64,
        path: PathBuf,
        info: ArchiveInfo,
        entries: Vec<EntryMeta>,
    },
    Locked {
        req_id: u64,
        path: PathBuf,
        info: ArchiveInfo,
    },
    WrongPassword {
        req_id: u64,
        path: PathBuf,
        info: ArchiveInfo,
        message: String,
    },
    SameFilesResult {
        path_a: PathBuf,
        path_b: PathBuf,
        identical: bool,
        bytes_a: u64,
        bytes_b: u64,
    },
    PreviewLoaded {
        req_id: u64,
        entry_path: String,
        bytes: Vec<u8>,
    },
    PreviewFailed {
        req_id: u64,
        entry_path: String,
        error: String,
    },
    Finished {
        label: String,
        stats: OperationStats,
        open_after: Option<PathBuf>,
        trash_after: Option<PathBuf>,
    },
    ArchiveDiffReady(ArchiveDiffReport),
    DiffEntryTextLoaded {
        req_id: u64,
        diff: EntryTextDiff,
    },
    DiffEntryTextFailed {
        req_id: u64,
        path: String,
        error: String,
    },
    ImageDietFinished(ImageDietSummary),
    ExcludeDryRunReady {
        req_id: u64,
        summary: ExcludeDryRunSummary,
    },
    LoupePreviewReady {
        req_id: u64,
        preview: ImageLoupePreview,
    },
    LoupePreviewFailed {
        req_id: u64,
        error: String,
    },
    PatchExportFinished {
        out_path: PathBuf,
        stats: PatchBundleStats,
    },
    DictTrained {
        out_path: PathBuf,
        size: usize,
    },
    Error(String),
}

fn emit(tx: &Sender<WorkerEvent>, evt: WorkerEvent) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "dropping worker event when UI receiver disconnects is safe"
    )]
    let _ = tx.send(evt);
}

fn emit_archive_error(tx: &Sender<WorkerEvent>, archive: PathBuf, label: &str, err: FastArcError) {
    match err {
        FastArcError::PasswordRequired(_) => match FastArcEngine::info(&archive) {
            Ok(info) => emit(
                tx,
                WorkerEvent::Locked {
                    req_id: 0,
                    path: archive,
                    info,
                },
            ),
            Err(_) => emit(tx, WorkerEvent::Error(format!("{label}: {err}"))),
        },
        FastArcError::InvalidPassword(message) => match FastArcEngine::info(&archive) {
            Ok(info) => emit(
                tx,
                WorkerEvent::WrongPassword {
                    req_id: 0,
                    path: archive,
                    info,
                    message,
                },
            ),
            Err(_) => emit(
                tx,
                WorkerEvent::Error(format!(
                    "{label}: invalid password or keyfile for '{message}'"
                )),
            ),
        },
        other => emit(tx, WorkerEvent::Error(format!("{label}: {other}"))),
    }
}

fn rebuild_info_from_entries(info: &mut ArchiveInfo, entries: &[EntryMeta]) {
    let mut codec_map: HashMap<CodecId, usize> = HashMap::new();
    let mut total_uncompressed = 0u64;
    let mut total_compressed = 0u64;
    for e in entries {
        if !e.is_dir {
            *codec_map.entry(e.codec).or_insert(0) += 1;
            total_uncompressed = total_uncompressed.saturating_add(e.uncompressed_size);
            total_compressed = total_compressed.saturating_add(e.compressed_size);
        }
    }
    let ratio_pct = compute_archive_ratio_pct(total_uncompressed, total_compressed, info.file_size);
    let mut codec_counts: Vec<(CodecId, usize)> = codec_map.into_iter().collect();
    codec_counts.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
    info.entry_count = entries.len();
    info.total_uncompressed = total_uncompressed;
    info.total_compressed = total_compressed;
    info.ratio_pct = ratio_pct;
    info.codec_counts = codec_counts;
}

fn hash_reader_blake3(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    loop {
        let n = reader.read(buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

fn compare_files_blake3(path_a: &Path, path_b: &Path) -> std::io::Result<(bool, u64, u64)> {
    let mut file_a = File::open(path_a)?;
    let mut file_b = File::open(path_b)?;
    let bytes_a = file_a.metadata()?.len();
    let bytes_b = file_b.metadata()?.len();
    if bytes_a != bytes_b {
        return Ok((false, bytes_a, bytes_b));
    }
    let mut buf = vec![0u8; 64 * 1024];
    let hash_a = hash_reader_blake3(&mut file_a, &mut buf)?;
    let hash_b = hash_reader_blake3(&mut file_b, &mut buf)?;
    Ok((hash_a == hash_b, bytes_a, bytes_b))
}

struct ChannelProgress {
    tx: Sender<WorkerEvent>,
    started: Instant,
    last_emit_ms: AtomicU64,
}

impl ProgressSink for ChannelProgress {
    fn on_progress(&self, event: &ProgressEvent) {
        let elapsed_ms = self.started.elapsed().as_millis() as u64;
        let prev = self.last_emit_ms.load(Ordering::Relaxed);
        // Throttle UI updates to ~20 Hz to avoid channel saturation on 100k-file jobs.
        if elapsed_ms.saturating_sub(prev) < 50 && event.files_done > 1 {
            return;
        }
        self.last_emit_ms.store(elapsed_ms, Ordering::Relaxed);
        let secs = self.started.elapsed().as_secs_f64();
        let mb_s = if secs > 0.001 {
            (event.bytes_done as f64 / (1024.0 * 1024.0)) / secs
        } else {
            0.0
        };
        emit(
            &self.tx,
            WorkerEvent::Progress {
                files_done: event.files_done,
                files_total: event.files_total,
                entry: event.current_entry.clone(),
                mb_s,
            },
        );
    }
}

pub struct WorkerBridge {
    tx: Sender<WorkerEvent>,
    pub rx: Receiver<WorkerEvent>,
}

impl Default for WorkerBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerBridge {
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = unbounded();
        Self { tx, rx }
    }

    pub fn open_archive(
        &self,
        req_id: u64,
        path: PathBuf,
        creds: Option<DecryptCredentials>,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut info = match FastArcEngine::info(&path) {
                Ok(info) => info,
                Err(e) => {
                    emit(&tx, WorkerEvent::Error(format!("열기 실패: {e}")));
                    ctx.request_repaint();
                    return;
                }
            };
            if info.encrypted && matches!(info.format, FormatId::Zip | FormatId::SevenZ) {
                if creds.is_none() {
                    emit(&tx, WorkerEvent::Locked { req_id, path, info });
                    ctx.request_repaint();
                    return;
                }
                match FastArcEngine::verify_credentials(&path, creds.as_ref()) {
                    Ok(()) => {}
                    Err(FastArcError::PasswordRequired(_)) => {
                        emit(&tx, WorkerEvent::Locked { req_id, path, info });
                        ctx.request_repaint();
                        return;
                    }
                    Err(FastArcError::InvalidPassword(message)) => {
                        emit(
                            &tx,
                            WorkerEvent::WrongPassword {
                                req_id,
                                path,
                                info,
                                message,
                            },
                        );
                        ctx.request_repaint();
                        return;
                    }
                    Err(e) => {
                        emit(&tx, WorkerEvent::Error(format!("열기 실패: {e}")));
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            match FastArcEngine::list_with_credentials(&path, creds.as_ref()) {
                Ok(entries) => {
                    if matches!(info.format, FormatId::Mpch | FormatId::SevenZ) && info.encrypted {
                        rebuild_info_from_entries(&mut info, &entries);
                    }
                    emit(
                        &tx,
                        WorkerEvent::Opened {
                            req_id,
                            path,
                            info,
                            entries,
                        },
                    );
                }
                Err(FastArcError::PasswordRequired(_)) => {
                    emit(&tx, WorkerEvent::Locked { req_id, path, info });
                }
                Err(FastArcError::InvalidPassword(message)) => {
                    emit(
                        &tx,
                        WorkerEvent::WrongPassword {
                            req_id,
                            path,
                            info,
                            message,
                        },
                    );
                }
                Err(e) => {
                    emit(&tx, WorkerEvent::Error(format!("열기 실패: {e}")));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn load_preview(
        &self,
        req_id: u64,
        archive: PathBuf,
        entry_path: String,
        max_bytes: usize,
        creds: Option<DecryptCredentials>,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            match FastArcEngine::read_entry_preview_with_credentials(
                &archive,
                &entry_path,
                max_bytes,
                creds.as_ref(),
            ) {
                Ok(bytes) => {
                    emit(
                        &tx,
                        WorkerEvent::PreviewLoaded {
                            req_id,
                            entry_path,
                            bytes,
                        },
                    );
                }
                Err(e) => {
                    emit(
                        &tx,
                        WorkerEvent::PreviewFailed {
                            req_id,
                            entry_path,
                            error: e.to_string(),
                        },
                    );
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn compress(
        &self,
        inputs: Vec<PathBuf>,
        output: PathBuf,
        opts: CompressOptions,
        cancel: CancelToken,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let sink = ChannelProgress {
                tx: tx.clone(),
                started: Instant::now(),
                last_emit_ms: AtomicU64::new(0),
            };
            match FastArcEngine::compress(&inputs, &output, &opts, &sink, &cancel) {
                Ok(stats) => {
                    emit(
                        &tx,
                        WorkerEvent::Finished {
                            label: "압축 완료".to_owned(),
                            stats,
                            open_after: Some(output),
                            trash_after: None,
                        },
                    );
                }
                Err(e) => {
                    emit(&tx, WorkerEvent::Error(format!("압축 실패: {e}")));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn extract(
        &self,
        archive: PathBuf,
        out_dir: PathBuf,
        smart_parent: Option<PathBuf>,
        trash_source: bool,
        opts: ExtractOptions,
        cancel: CancelToken,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let sink = ChannelProgress {
                tx: tx.clone(),
                started: Instant::now(),
                last_emit_ms: AtomicU64::new(0),
            };
            let target_dir = if opts.smart_extract
                && opts.filter_entries.is_none()
                && let Some(parent) = smart_parent.as_deref()
            {
                match plan_smart_extract(&archive, parent, opts.credentials.as_ref()) {
                    Ok(
                        SmartExtractDecision::ExtractDirect(dir)
                        | SmartExtractDecision::ExtractToSubfolder(dir),
                    ) => dir,
                    Err(e) => {
                        emit_archive_error(&tx, archive, "해제 실패", e);
                        ctx.request_repaint();
                        return;
                    }
                }
            } else {
                out_dir
            };
            match FastArcEngine::extract(&archive, &target_dir, &opts, &sink, &cancel) {
                Ok(stats) => {
                    emit(
                        &tx,
                        WorkerEvent::Finished {
                            label: "해제 완료".to_owned(),
                            stats,
                            open_after: None,
                            trash_after: trash_source.then_some(archive),
                        },
                    );
                }
                Err(e) => {
                    emit_archive_error(&tx, archive, "해제 실패", e);
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn test_archive(
        &self,
        archive: PathBuf,
        creds: Option<DecryptCredentials>,
        cancel: CancelToken,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let sink = ChannelProgress {
                tx: tx.clone(),
                started: Instant::now(),
                last_emit_ms: AtomicU64::new(0),
            };
            match FastArcEngine::test_with_credentials(
                &archive,
                None,
                creds.as_ref(),
                &sink,
                &cancel,
            ) {
                Ok(stats) => {
                    emit(
                        &tx,
                        WorkerEvent::Finished {
                            label: "무결성 검증 PASS".to_owned(),
                            stats,
                            open_after: None,
                            trash_after: None,
                        },
                    );
                }
                Err(e) => {
                    emit_archive_error(&tx, archive, "검증 실패", e);
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn train_dict(&self, samples_dir: PathBuf, out_path: PathBuf, ctx: egui::Context) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            match FastArcEngine::train_dict(&samples_dir, &out_path, 112_640) {
                Ok(size) => {
                    emit(&tx, WorkerEvent::DictTrained { out_path, size });
                }
                Err(e) => {
                    emit(&tx, WorkerEvent::Error(format!("사전 학습 실패: {e}")));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn check_same_files(&self, path_a: PathBuf, path_b: PathBuf, ctx: egui::Context) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let Ok((identical, bytes_a, bytes_b)) = compare_files_blake3(&path_a, &path_b) else {
                return;
            };
            emit(
                &tx,
                WorkerEvent::SameFilesResult {
                    path_a,
                    path_b,
                    identical,
                    bytes_a,
                    bytes_b,
                },
            );
            ctx.request_repaint();
        });
    }

    pub fn diff_archives(&self, archive_a: PathBuf, archive_b: PathBuf, ctx: egui::Context) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            match diff_archives(&archive_a, &archive_b, None, None) {
                Ok(report) => emit(&tx, WorkerEvent::ArchiveDiffReady(report)),
                Err(e) => emit(&tx, WorkerEvent::Error(format!("비교 실패: {e}"))),
            }
            ctx.request_repaint();
        });
    }

    pub fn diff_entry_text(
        &self,
        req_id: u64,
        archive_a: PathBuf,
        archive_b: PathBuf,
        entry_path: String,
        max_bytes: usize,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            match diff_archive_entry_text(
                &archive_a,
                &archive_b,
                &entry_path,
                None,
                None,
                max_bytes,
            ) {
                Ok(diff) => emit(&tx, WorkerEvent::DiffEntryTextLoaded { req_id, diff }),
                Err(e) => emit(
                    &tx,
                    WorkerEvent::DiffEntryTextFailed {
                        req_id,
                        path: entry_path,
                        error: e.to_string(),
                    },
                ),
            }
            ctx.request_repaint();
        });
    }

    pub fn optimize_images(
        &self,
        paths: Vec<PathBuf>,
        opts: ImageDietOptions,
        cancel: CancelToken,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress_ctx = ctx.clone();
            let last_emit_ms = AtomicU64::new(0);
            let started = Instant::now();
            match optimize_images_with_progress(&paths, &opts, &cancel, |done, total, entry| {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let prev = last_emit_ms.load(Ordering::Relaxed);
                if elapsed_ms.saturating_sub(prev) < 50 && done > 1 && done < total {
                    return;
                }
                last_emit_ms.store(elapsed_ms, Ordering::Relaxed);
                emit(
                    &progress_tx,
                    WorkerEvent::Progress {
                        files_done: done as u64,
                        files_total: Some(total as u64),
                        entry: entry.to_owned(),
                        mb_s: 0.0,
                    },
                );
                progress_ctx.request_repaint();
            }) {
                Ok(summary) => emit(&tx, WorkerEvent::ImageDietFinished(summary)),
                Err(e) => emit(
                    &tx,
                    WorkerEvent::Error(format!("이미지 다이어트 실패: {e}")),
                ),
            }
            ctx.request_repaint();
        });
    }

    pub fn preview_excludes(
        &self,
        req_id: u64,
        inputs: Vec<PathBuf>,
        preset: CleanExcludePreset,
        respect_gitignore: bool,
        custom_excludes: Vec<String>,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            if let Ok(summary) =
                preview_inputs_with_rules(&inputs, preset, respect_gitignore, &custom_excludes)
            {
                emit(&tx, WorkerEvent::ExcludeDryRunReady { req_id, summary });
                ctx.request_repaint();
            }
        });
    }

    pub fn build_loupe_preview(
        &self,
        req_id: u64,
        path: PathBuf,
        opts: ImageDietOptions,
        max_preview_px: u32,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            match build_loupe_preview(&path, &opts, max_preview_px) {
                Ok(preview) => emit(&tx, WorkerEvent::LoupePreviewReady { req_id, preview }),
                Err(error) => emit(&tx, WorkerEvent::LoupePreviewFailed { req_id, error }),
            }
            ctx.request_repaint();
        });
    }

    pub fn export_diff_patch(
        &self,
        archive_a: PathBuf,
        archive_b: PathBuf,
        out_patch: PathBuf,
        opts: CompressOptions,
        cancel: CancelToken,
        ctx: egui::Context,
    ) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let sink = ChannelProgress {
                tx: tx.clone(),
                started: Instant::now(),
                last_emit_ms: AtomicU64::new(0),
            };
            match export_diff_patch_mpch(
                &archive_a, &archive_b, &out_patch, None, None, &opts, &sink, &cancel,
            ) {
                Ok(stats) => emit(
                    &tx,
                    WorkerEvent::PatchExportFinished {
                        out_path: out_patch,
                        stats,
                    },
                ),
                Err(e) => emit(&tx, WorkerEvent::Error(format!("패치 생성 실패: {e}"))),
            }
            ctx.request_repaint();
        });
    }
}
