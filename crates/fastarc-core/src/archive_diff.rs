//! Zero-extraction archive diffing across any two supported archive formats.
//!
//! Compares normalized file paths, uncompressed sizes, and checksums. When sizes match
//! and checksums are missing or cross-format (for example, ZIP CRC32 vs MPCH BLAKE3),
//! computes BLAKE3 digests over in-memory entry previews capped at 16 MiB to confirm
//! equality without extracting to disk.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engine::FastArcEngine;
use crate::error::{FastArcError, Result};
use crate::types::{
    CancelToken, CleanExcludePreset, CompressOptions, DecryptCredentials, EntryMeta,
    ExtractOptions, FormatId, ProgressSink,
};

/// Maximum bytes read into memory per entry when falling back to content BLAKE3 hashing.
const DIFF_PREVIEW_CAP_BYTES: usize = 16 * 1024 * 1024;
/// Number of unchanged context lines kept on each side of an edit hunk.
const DIFF_CONTEXT_LINES: usize = 3;
/// Hard upper bound on emitted diff lines to keep GUI rendering responsive.
const MAX_DIFF_OUTPUT_LINES: usize = 2_000;
/// Maximum DP table cells (`old_mid * new_mid`) allowed for exact LCS diffing.
const MAX_LCS_CELLS: usize = 4_000_000;

/// Classification of a file path when comparing archive A against archive B.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffStatus {
    Added,
    Removed,
    Modified,
    Unchanged,
}

/// Per-entry diff record inside [`ArchiveDiffReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveDiffEntry {
    pub path: String,
    pub status: DiffStatus,
    pub size_a: Option<u64>,
    pub size_b: Option<u64>,
    pub hash_a: Option<String>,
    pub hash_b: Option<String>,
}

/// Summary and full entry list produced by [`diff_archives`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveDiffReport {
    pub archive_a: PathBuf,
    pub archive_b: PathBuf,
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    pub unchanged: usize,
    pub entries: Vec<ArchiveDiffEntry>,
}

fn normalize_diff_path(raw: &str) -> String {
    raw.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn index_files(entries: Vec<EntryMeta>) -> BTreeMap<String, EntryMeta> {
    let mut map = BTreeMap::new();
    for entry in entries {
        if entry.is_dir {
            continue;
        }
        let norm = normalize_diff_path(&entry.path);
        if norm.is_empty() {
            continue;
        }
        map.insert(norm, entry);
    }
    map
}

fn preview_blake3_hex(
    archive: &Path,
    entry_path: &str,
    creds: Option<&DecryptCredentials>,
) -> Result<String> {
    let bytes = FastArcEngine::read_entry_preview_with_credentials(
        archive,
        entry_path,
        DIFF_PREVIEW_CAP_BYTES,
        creds,
    )?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// Compare two archives without extracting them to disk.
///
/// Entries present only in `archive_b` are reported as [`DiffStatus::Added`];
/// entries only in `archive_a` as [`DiffStatus::Removed`]; entries present in both
/// are classified as [`DiffStatus::Modified`] or [`DiffStatus::Unchanged`].
pub fn diff_archives(
    archive_a: &Path,
    archive_b: &Path,
    creds_a: Option<&DecryptCredentials>,
    creds_b: Option<&DecryptCredentials>,
) -> Result<ArchiveDiffReport> {
    let format_a = FastArcEngine::detect_format(archive_a)?;
    let format_b = FastArcEngine::detect_format(archive_b)?;

    let map_a = index_files(FastArcEngine::list_with_credentials(archive_a, creds_a)?);
    let map_b = index_files(FastArcEngine::list_with_credentials(archive_b, creds_b)?);

    let mut added = 0usize;
    let mut removed = 0usize;
    let mut modified = 0usize;
    let mut unchanged = 0usize;
    let mut entries = Vec::with_capacity(map_a.len().max(map_b.len()));

    let mut all_paths: BTreeMap<&str, (Option<&EntryMeta>, Option<&EntryMeta>)> = BTreeMap::new();
    for (path, meta) in &map_a {
        all_paths.entry(path.as_str()).or_default().0 = Some(meta);
    }
    for (path, meta) in &map_b {
        all_paths.entry(path.as_str()).or_default().1 = Some(meta);
    }

    for (path, (opt_a, opt_b)) in all_paths {
        let entry = match (opt_a, opt_b) {
            (None, Some(b)) => {
                added += 1;
                ArchiveDiffEntry {
                    path: path.to_owned(),
                    status: DiffStatus::Added,
                    size_a: None,
                    size_b: Some(b.uncompressed_size),
                    hash_a: None,
                    hash_b: b.checksum_hex.clone(),
                }
            }
            (Some(a), None) => {
                removed += 1;
                ArchiveDiffEntry {
                    path: path.to_owned(),
                    status: DiffStatus::Removed,
                    size_a: Some(a.uncompressed_size),
                    size_b: None,
                    hash_a: a.checksum_hex.clone(),
                    hash_b: None,
                }
            }
            (Some(a), Some(b)) => {
                let (status, hash_a, hash_b) = if a.uncompressed_size != b.uncompressed_size {
                    (
                        DiffStatus::Modified,
                        a.checksum_hex.clone(),
                        b.checksum_hex.clone(),
                    )
                } else if a.uncompressed_size == 0 {
                    (
                        DiffStatus::Unchanged,
                        a.checksum_hex.clone(),
                        b.checksum_hex.clone(),
                    )
                } else {
                    let norm_a = a.checksum_hex.as_deref().map(str::to_ascii_lowercase);
                    let norm_b = b.checksum_hex.as_deref().map(str::to_ascii_lowercase);
                    match (norm_a, norm_b) {
                        (Some(ha), Some(hb)) if !ha.is_empty() && ha == hb => (
                            DiffStatus::Unchanged,
                            a.checksum_hex.clone(),
                            b.checksum_hex.clone(),
                        ),
                        (Some(ha), Some(hb)) if ha.len() == hb.len() && ha.len() == 64 => (
                            DiffStatus::Modified,
                            a.checksum_hex.clone(),
                            b.checksum_hex.clone(),
                        ),
                        (Some(ha), Some(hb))
                            if format_a == format_b && ha.len() == hb.len() && ha.len() == 8 =>
                        {
                            (
                                DiffStatus::Modified,
                                a.checksum_hex.clone(),
                                b.checksum_hex.clone(),
                            )
                        }
                        _ => {
                            let ba = preview_blake3_hex(archive_a, &a.path, creds_a)?;
                            let bb = preview_blake3_hex(archive_b, &b.path, creds_b)?;
                            let st = if ba == bb {
                                DiffStatus::Unchanged
                            } else {
                                DiffStatus::Modified
                            };
                            (st, Some(ba), Some(bb))
                        }
                    }
                };

                match status {
                    DiffStatus::Unchanged => unchanged += 1,
                    DiffStatus::Modified => modified += 1,
                    DiffStatus::Added | DiffStatus::Removed => {}
                }

                ArchiveDiffEntry {
                    path: path.to_owned(),
                    status,
                    size_a: Some(a.uncompressed_size),
                    size_b: Some(b.uncompressed_size),
                    hash_a,
                    hash_b,
                }
            }
            (None, None) => continue,
        };
        entries.push(entry);
    }

    Ok(ArchiveDiffReport {
        archive_a: archive_a.to_path_buf(),
        archive_b: archive_b.to_path_buf(),
        added,
        removed,
        modified,
        unchanged,
        entries,
    })
}

/// Classification of a single line inside [`EntryTextDiff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDiffLineKind {
    Context,
    Added,
    Removed,
}

/// Single line entry emitted by [`diff_archive_entry_text`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDiffLine {
    pub kind: TextDiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

/// Output statistics returned by [`export_diff_patch_mpch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchBundleStats {
    pub added_count: usize,
    pub modified_count: usize,
    pub removed_count: usize,
    pub output_bytes: u64,
}

const PATCH_MANIFEST_NAME: &str = "_metapouch_patch.json";
static NEXT_PATCH_DIR_ID: AtomicU64 = AtomicU64::new(0);

struct TempPatchDir {
    path: PathBuf,
}

impl TempPatchDir {
    fn create() -> Result<Self> {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for _ in 0..64 {
            let seq = NEXT_PATCH_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let candidate = base.join(format!("metapouch_patch_{pid}_{nanos}_{seq}"));
            match fs::create_dir(&candidate) {
                Ok(()) => return Ok(Self { path: candidate }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(FastArcError::Io(err)),
            }
        }
        Err(FastArcError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary patch directory",
        )))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempPatchDir {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.path).is_err() {
            // Best-effort cleanup of temporary staging directory on drop.
        }
    }
}

fn push_json_escaped(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let code = c as u32;
                let _written = write!(out, "\\u{code:04x}");
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_json_string_array(out: &mut String, items: &[String]) {
    out.push('[');
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_json_escaped(out, item);
    }
    out.push(']');
}

fn format_patch_manifest_json(
    archive_a: &Path,
    archive_b: &Path,
    added: &[String],
    modified: &[String],
    removed: &[String],
) -> String {
    let mut out = String::new();
    out.push_str("{\n  \"archive_a\": ");
    push_json_escaped(&mut out, &archive_a.to_string_lossy());
    out.push_str(",\n  \"archive_b\": ");
    push_json_escaped(&mut out, &archive_b.to_string_lossy());
    out.push_str(",\n  \"added\": ");
    push_json_string_array(&mut out, added);
    out.push_str(",\n  \"modified\": ");
    push_json_string_array(&mut out, modified);
    out.push_str(",\n  \"removed\": ");
    push_json_string_array(&mut out, removed);
    out.push_str("\n}\n");
    out
}

/// Export a delta `.mpch` patch bundle containing only entries that are `Added` or
/// `Modified` in `archive_b` relative to `archive_a`, plus `_metapouch_patch.json`.
pub fn export_diff_patch_mpch(
    archive_a: &Path,
    archive_b: &Path,
    out_patch: &Path,
    creds_a: Option<&DecryptCredentials>,
    creds_b: Option<&DecryptCredentials>,
    opts: &CompressOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<PatchBundleStats> {
    if cancel.is_cancelled() {
        return Err(FastArcError::Cancelled);
    }
    let report = diff_archives(archive_a, archive_b, creds_a, creds_b)?;
    let raw_map_b = index_files(FastArcEngine::list_with_credentials(archive_b, creds_b)?);

    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut removed = Vec::new();
    let mut extract_entries = Vec::new();

    for entry in &report.entries {
        match entry.status {
            DiffStatus::Added => {
                added.push(entry.path.clone());
                let raw_path = raw_map_b
                    .get(&entry.path)
                    .map_or(entry.path.as_str(), |meta| meta.path.as_str());
                extract_entries.push(raw_path.to_owned());
            }
            DiffStatus::Modified => {
                modified.push(entry.path.clone());
                let raw_path = raw_map_b
                    .get(&entry.path)
                    .map_or(entry.path.as_str(), |meta| meta.path.as_str());
                extract_entries.push(raw_path.to_owned());
            }
            DiffStatus::Removed => {
                removed.push(entry.path.clone());
            }
            DiffStatus::Unchanged => {}
        }
    }

    let staging = TempPatchDir::create()?;

    if !extract_entries.is_empty() {
        let extract_opts = ExtractOptions {
            threads: opts.threads,
            overwrite: true,
            filter_entries: Some(extract_entries),
            verify_checksums: true,
            credentials: creds_b.cloned(),
            smart_extract: false,
        };
        let _extract_stats =
            FastArcEngine::extract(archive_b, staging.path(), &extract_opts, progress, cancel)?;
    }

    if cancel.is_cancelled() {
        return Err(FastArcError::Cancelled);
    }

    let manifest_json =
        format_patch_manifest_json(archive_a, archive_b, &added, &modified, &removed);
    fs::write(staging.path().join(PATCH_MANIFEST_NAME), manifest_json)?;

    let mut patch_inputs = Vec::new();
    for dent in fs::read_dir(staging.path())? {
        patch_inputs.push(dent?.path());
    }
    patch_inputs.sort();

    if let Some(parent) = out_patch.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut patch_opts = opts.clone();
    patch_opts.format = Some(FormatId::Mpch);
    patch_opts.clean_preset = CleanExcludePreset::None;
    patch_opts.respect_gitignore = false;
    patch_opts.custom_excludes.clear();

    let _compress_stats =
        FastArcEngine::compress(&patch_inputs, out_patch, &patch_opts, progress, cancel)?;
    let output_bytes = fs::metadata(out_patch)?.len();

    Ok(PatchBundleStats {
        added_count: added.len(),
        modified_count: modified.len(),
        removed_count: removed.len(),
        output_bytes,
    })
}

/// Format an [`EntryTextDiff`] as unified diff text suitable for clipboard copy.
#[must_use]
pub fn format_unified_text_diff(diff: &EntryTextDiff) -> String {
    let mut out = String::new();
    out.push_str("--- a/");
    out.push_str(&diff.path);
    out.push('\n');
    out.push_str("+++ b/");
    out.push_str(&diff.path);
    out.push('\n');
    if diff.is_binary {
        out.push_str("Binary files differ\n");
        return out;
    }
    for line in &diff.lines {
        let prefix = match line.kind {
            TextDiffLineKind::Context => ' ',
            TextDiffLineKind::Added => '+',
            TextDiffLineKind::Removed => '-',
        };
        out.push(prefix);
        out.push_str(&line.text);
        out.push('\n');
    }
    out
}

/// Bounded unified text diff for one archive entry across two archives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryTextDiff {
    pub path: String,
    pub is_binary: bool,
    pub truncated: bool,
    pub lines: Vec<TextDiffLine>,
}

fn read_optional_entry_preview(
    archive: &Path,
    entry_path: &str,
    max_bytes: usize,
    creds: Option<&DecryptCredentials>,
) -> Result<(Vec<u8>, bool)> {
    if max_bytes == 0 {
        return Ok((Vec::new(), false));
    }
    let read_limit = max_bytes.saturating_add(1);
    match FastArcEngine::read_entry_preview_with_credentials(archive, entry_path, read_limit, creds)
    {
        Ok(mut bytes) => {
            if bytes.len() > max_bytes {
                bytes.truncate(max_bytes);
                Ok((bytes, true))
            } else {
                Ok((bytes, false))
            }
        }
        Err(FastArcError::InvalidArchive(msg)) if msg.contains("entry not found") => {
            Ok((Vec::new(), false))
        }
        Err(e) => Err(e),
    }
}

fn decode_preview_utf8(bytes: &[u8], was_truncated: bool) -> Option<&str> {
    if bytes.contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Some(s),
        Err(err) => {
            if was_truncated && err.error_len().is_none() {
                std::str::from_utf8(&bytes[..err.valid_up_to()]).ok()
            } else {
                None
            }
        }
    }
}

fn compute_lcs_middle<'a>(old_mid: &[&'a str], new_mid: &[&'a str]) -> Vec<TextDiffLine> {
    let m = old_mid.len();
    let n = new_mid.len();
    let stride = n + 1;
    let mut dp = vec![0u32; (m + 1) * stride];

    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * stride + j] = if old_mid[i] == new_mid[j] {
                dp[(i + 1) * stride + (j + 1)] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }

    let mut ops = Vec::with_capacity(m + n);
    let (mut i, mut j) = (0usize, 0usize);
    while i < m && j < n {
        if old_mid[i] == new_mid[j] {
            ops.push(TextDiffLine {
                kind: TextDiffLineKind::Context,
                old_line: Some(i),
                new_line: Some(j),
                text: old_mid[i].to_owned(),
            });
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
            ops.push(TextDiffLine {
                kind: TextDiffLineKind::Removed,
                old_line: Some(i),
                new_line: None,
                text: old_mid[i].to_owned(),
            });
            i += 1;
        } else {
            ops.push(TextDiffLine {
                kind: TextDiffLineKind::Added,
                old_line: None,
                new_line: Some(j),
                text: new_mid[j].to_owned(),
            });
            j += 1;
        }
    }
    while i < m {
        ops.push(TextDiffLine {
            kind: TextDiffLineKind::Removed,
            old_line: Some(i),
            new_line: None,
            text: old_mid[i].to_owned(),
        });
        i += 1;
    }
    while j < n {
        ops.push(TextDiffLine {
            kind: TextDiffLineKind::Added,
            old_line: None,
            new_line: Some(j),
            text: new_mid[j].to_owned(),
        });
        j += 1;
    }
    ops
}

fn push_bounded(out: &mut Vec<TextDiffLine>, line: TextDiffLine, truncated: &mut bool) -> bool {
    if out.len() >= MAX_DIFF_OUTPUT_LINES {
        *truncated = true;
        return false;
    }
    out.push(line);
    true
}

fn build_unified_diff_lines(old_lines: &[&str], new_lines: &[&str]) -> (Vec<TextDiffLine>, bool) {
    let mut prefix = 0usize;
    let min_len = old_lines.len().min(new_lines.len());
    while prefix < min_len && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    let rem_old = old_lines.len() - prefix;
    let rem_new = new_lines.len() - prefix;
    let max_suffix = rem_old.min(rem_new);
    while suffix < max_suffix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_mid = &old_lines[prefix..old_lines.len() - suffix];
    let new_mid = &new_lines[prefix..new_lines.len() - suffix];
    if old_mid.is_empty() && new_mid.is_empty() {
        return (Vec::new(), false);
    }

    let mut truncated = false;
    let mut raw_ops: Vec<TextDiffLine> = Vec::new();
    let pre_start = prefix.saturating_sub(DIFF_CONTEXT_LINES);
    for (idx, line) in old_lines.iter().enumerate().take(prefix).skip(pre_start) {
        raw_ops.push(TextDiffLine {
            kind: TextDiffLineKind::Context,
            old_line: Some(idx + 1),
            new_line: Some(idx + 1),
            text: (*line).to_owned(),
        });
    }

    let cells = old_mid.len().saturating_mul(new_mid.len());
    if cells <= MAX_LCS_CELLS {
        let mid_ops = compute_lcs_middle(old_mid, new_mid);
        for mut op in mid_ops {
            if let Some(ol) = op.old_line.as_mut() {
                *ol += prefix + 1;
            }
            if let Some(nl) = op.new_line.as_mut() {
                *nl += prefix + 1;
            }
            raw_ops.push(op);
        }
    } else {
        truncated = true;
        for (i, line) in old_mid.iter().enumerate() {
            raw_ops.push(TextDiffLine {
                kind: TextDiffLineKind::Removed,
                old_line: Some(prefix + i + 1),
                new_line: None,
                text: (*line).to_owned(),
            });
            if raw_ops.len() >= MAX_DIFF_OUTPUT_LINES + DIFF_CONTEXT_LINES {
                break;
            }
        }
        for (j, line) in new_mid.iter().enumerate() {
            raw_ops.push(TextDiffLine {
                kind: TextDiffLineKind::Added,
                old_line: None,
                new_line: Some(prefix + j + 1),
                text: (*line).to_owned(),
            });
            if raw_ops.len() >= MAX_DIFF_OUTPUT_LINES + DIFF_CONTEXT_LINES {
                break;
            }
        }
    }

    let suf_take = suffix.min(DIFF_CONTEXT_LINES);
    let old_suf_start = old_lines.len() - suffix;
    let new_suf_start = new_lines.len() - suffix;
    for k in 0..suf_take {
        raw_ops.push(TextDiffLine {
            kind: TextDiffLineKind::Context,
            old_line: Some(old_suf_start + k + 1),
            new_line: Some(new_suf_start + k + 1),
            text: old_lines[old_suf_start + k].to_owned(),
        });
    }

    let mut keep = vec![false; raw_ops.len()];
    for (idx, op) in raw_ops.iter().enumerate() {
        if op.kind != TextDiffLineKind::Context {
            let start = idx.saturating_sub(DIFF_CONTEXT_LINES);
            let end = (idx + DIFF_CONTEXT_LINES + 1).min(raw_ops.len());
            for flag in &mut keep[start..end] {
                *flag = true;
            }
        }
    }

    let mut out = Vec::new();
    for (op, should_keep) in raw_ops.into_iter().zip(keep) {
        if should_keep && !push_bounded(&mut out, op, &mut truncated) {
            break;
        }
    }
    (out, truncated)
}

/// Compute a bounded unified line diff for a single entry across two archives.
///
/// Missing entries on either side are treated as empty byte slices so added-only
/// and removed-only entries render cleanly. Returns `is_binary = true` when either
/// side contains a null byte or invalid UTF-8.
pub fn diff_archive_entry_text(
    archive_a: &Path,
    archive_b: &Path,
    entry_path: &str,
    creds_a: Option<&DecryptCredentials>,
    creds_b: Option<&DecryptCredentials>,
    max_bytes: usize,
) -> Result<EntryTextDiff> {
    let (bytes_a, trunc_a) =
        read_optional_entry_preview(archive_a, entry_path, max_bytes, creds_a)?;
    let (bytes_b, trunc_b) =
        read_optional_entry_preview(archive_b, entry_path, max_bytes, creds_b)?;

    let (Some(text_a), Some(text_b)) = (
        decode_preview_utf8(&bytes_a, trunc_a),
        decode_preview_utf8(&bytes_b, trunc_b),
    ) else {
        return Ok(EntryTextDiff {
            path: entry_path.to_owned(),
            is_binary: true,
            truncated: trunc_a || trunc_b,
            lines: Vec::new(),
        });
    };

    let old_lines: Vec<&str> = text_a.lines().collect();
    let new_lines: Vec<&str> = text_b.lines().collect();
    let (lines, diff_truncated) = build_unified_diff_lines(&old_lines, &new_lines);

    Ok(EntryTextDiff {
        path: entry_path.to_owned(),
        is_binary: false,
        truncated: trunc_a || trunc_b || diff_truncated,
        lines,
    })
}
