use std::fs;
use std::path::{Path, PathBuf};

use fastarc_core::io_util::{
    collect_inputs_filtered, collect_inputs_with_rules, should_exclude_entry,
};
use fastarc_core::{
    ArchiveDiffReport, CancelToken, CipherId, CleanExcludePreset, CompressOptions,
    DecryptCredentials, DiffStatus, EncryptionConfig, EntryTextDiff, ExtractOptions, FastArcEngine,
    FormatId, NoopProgress, Result, SmartExtractDecision, TextDiffLine, TextDiffLineKind,
    diff_archive_entry_text, diff_archives, export_diff_patch_mpch, format_unified_text_diff,
    plan_smart_extract, preview_inputs_with_rules,
};
use tempfile::TempDir;

fn write_file(path: &Path, content: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn find_status(report: &ArchiveDiffReport, path: &str) -> Option<DiffStatus> {
    report
        .entries
        .iter()
        .find(|e| e.path == path)
        .map(|e| e.status)
}

#[test]
fn defaults_match_contract() {
    assert_eq!(
        CompressOptions::default().clean_preset,
        CleanExcludePreset::None
    );
    assert!(ExtractOptions::default().smart_extract);
}

#[test]
fn should_exclude_entry_rules() {
    // None never excludes anything
    assert!(!should_exclude_entry(
        ".DS_Store",
        false,
        CleanExcludePreset::None
    ));
    assert!(!should_exclude_entry(
        "node_modules",
        true,
        CleanExcludePreset::None
    ));

    // OsJunk rules
    for name in [
        ".DS_Store",
        ".ds_store",
        "Thumbs.db",
        "THUMBS.DB",
        "desktop.ini",
        "._secret.txt",
        "__MACOSX",
    ] {
        assert!(
            should_exclude_entry(name, false, CleanExcludePreset::OsJunk),
            "expected OsJunk to exclude file '{name}'"
        );
    }
    assert!(should_exclude_entry(
        "__MACOSX",
        true,
        CleanExcludePreset::OsJunk
    ));
    assert!(!should_exclude_entry(
        "node_modules",
        true,
        CleanExcludePreset::OsJunk
    ));
    assert!(!should_exclude_entry(
        "main.rs",
        false,
        CleanExcludePreset::OsJunk
    ));

    // DevClean rules (superset of OsJunk)
    assert!(should_exclude_entry(
        ".DS_Store",
        false,
        CleanExcludePreset::DevClean
    ));
    for dir in [
        ".git",
        "node_modules",
        "target",
        "bin",
        "obj",
        "__pycache__",
        ".venv",
        ".next",
        ".nuxt",
        ".cache",
        "dist",
        "build",
        ".vs",
        ".idea",
    ] {
        assert!(
            should_exclude_entry(dir, true, CleanExcludePreset::DevClean),
            "expected DevClean to exclude dir '{dir}'"
        );
        // Same-named regular files must not be mistakenly dropped as dev directories.
        assert!(
            !should_exclude_entry(dir, false, CleanExcludePreset::DevClean),
            "did not expect DevClean to exclude regular file '{dir}'"
        );
    }
    assert!(!should_exclude_entry(
        "build_notes.md",
        false,
        CleanExcludePreset::DevClean
    ));
    assert!(!should_exclude_entry(
        "src",
        true,
        CleanExcludePreset::DevClean
    ));
}

#[test]
fn collect_inputs_filtered_and_compress_exclude_junk() -> Result<()> {
    let tmp = TempDir::new()?;
    let proj = tmp.path().join("myproj");

    write_file(&proj.join("src/main.rs"), b"fn main() {}\n")?;
    write_file(&proj.join("Cargo.toml"), b"[package]\nname = \"myproj\"\n")?;
    write_file(&proj.join(".DS_Store"), b"mac-junk")?;
    write_file(&proj.join("Thumbs.db"), b"win-junk")?;
    write_file(&proj.join("desktop.ini"), b"ini-junk")?;
    write_file(&proj.join("._Cargo.toml"), b"appledouble")?;
    write_file(&proj.join("__MACOSX/._main.rs"), b"macos-meta")?;
    write_file(
        &proj.join("node_modules/pkg/index.js"),
        b"module.exports={}",
    )?;
    write_file(&proj.join("target/debug/app"), b"binary")?;
    write_file(&proj.join(".git/config"), b"[core]\n")?;
    write_file(&proj.join("dist/bundle.js"), b"minified")?;

    let inputs = vec![proj.clone()];

    let all_items = collect_inputs_filtered(&inputs, CleanExcludePreset::None)?;
    assert!(
        all_items
            .iter()
            .any(|i| i.entry_name.contains("node_modules/"))
    );
    assert!(
        all_items
            .iter()
            .any(|i| i.entry_name.ends_with(".DS_Store"))
    );

    let os_items = collect_inputs_filtered(&inputs, CleanExcludePreset::OsJunk)?;
    assert!(!os_items.iter().any(|i| i.entry_name.ends_with(".DS_Store")));
    assert!(!os_items.iter().any(|i| i.entry_name.ends_with("Thumbs.db")));
    assert!(
        !os_items
            .iter()
            .any(|i| i.entry_name.ends_with("desktop.ini"))
    );
    assert!(!os_items.iter().any(|i| i.entry_name.contains("__MACOSX")));
    assert!(!os_items.iter().any(|i| i.entry_name.contains("._")));
    assert!(
        os_items
            .iter()
            .any(|i| i.entry_name.contains("node_modules/pkg/index.js"))
    );

    let dev_items = collect_inputs_filtered(&inputs, CleanExcludePreset::DevClean)?;
    let dev_files: Vec<&str> = dev_items
        .iter()
        .filter(|i| !i.is_dir)
        .map(|i| i.entry_name.as_str())
        .collect();
    assert_eq!(dev_files, vec!["myproj/Cargo.toml", "myproj/src/main.rs"]);

    // Verify end-to-end compression honors opts.clean_preset for ZIP, MPCH, TAR.
    let cancel = CancelToken::new();
    for (ext, fmt) in [
        ("zip", FormatId::Zip),
        ("mpch", FormatId::Mpch),
        ("tar", FormatId::Tar),
    ] {
        let out_archive = tmp.path().join(format!("clean.{ext}"));
        let opts = CompressOptions {
            format: Some(fmt),
            clean_preset: CleanExcludePreset::DevClean,
            ..Default::default()
        };
        let _stats = FastArcEngine::compress(&inputs, &out_archive, &opts, &NoopProgress, &cancel)?;
        let entries = FastArcEngine::list(&out_archive)?;
        let file_paths: Vec<String> = entries
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| e.path)
            .collect();
        assert_eq!(
            file_paths,
            vec![
                "myproj/Cargo.toml".to_owned(),
                "myproj/src/main.rs".to_owned()
            ],
            "unexpected entries in {ext} archive"
        );
    }

    Ok(())
}

#[test]
fn smart_extract_single_root_vs_multi_root() -> Result<()> {
    let tmp = TempDir::new()?;
    let cancel = CancelToken::new();
    let parent_dir = tmp.path().join("dest");

    // 1. Single-root folder (+ __MACOSX noise ignored) -> ExtractDirect(parent_dir)
    let single_root = tmp.path().join("project_root");
    let macosx = tmp.path().join("__MACOSX");
    write_file(&single_root.join("src/lib.rs"), b"pub fn hi() {}\n")?;
    write_file(&single_root.join("README.md"), b"hello\n")?;
    write_file(&macosx.join("._README.md"), b"junk")?;
    let single_zip = tmp.path().join("single.zip");
    let _s = FastArcEngine::compress(
        &[single_root, macosx],
        &single_zip,
        &CompressOptions {
            format: Some(FormatId::Zip),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    assert_eq!(
        plan_smart_extract(&single_zip, &parent_dir, None)?,
        SmartExtractDecision::ExtractDirect(parent_dir.clone())
    );

    // 2. Multi-root archive -> ExtractToSubfolder(parent_dir/bundle)
    let dir_a = tmp.path().join("alpha");
    let dir_b = tmp.path().join("beta");
    write_file(&dir_a.join("a.txt"), b"a")?;
    write_file(&dir_b.join("b.txt"), b"b")?;
    let multi_tar_gz = tmp.path().join("bundle.tar.gz");
    let _s = FastArcEngine::compress(
        &[dir_a, dir_b],
        &multi_tar_gz,
        &CompressOptions {
            format: Some(FormatId::TarGz),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    assert_eq!(
        plan_smart_extract(&multi_tar_gz, &parent_dir, None)?,
        SmartExtractDecision::ExtractToSubfolder(parent_dir.join("bundle"))
    );

    // 3. Single loose file at root -> ExtractToSubfolder(parent_dir/loose)
    let loose_file = tmp.path().join("notes.txt");
    write_file(&loose_file, b"loose content")?;
    let loose_zip = tmp.path().join("loose.zip");
    let _s = FastArcEngine::compress(
        &[loose_file],
        &loose_zip,
        &CompressOptions {
            format: Some(FormatId::Zip),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    assert_eq!(
        plan_smart_extract(&loose_zip, &parent_dir, None)?,
        SmartExtractDecision::ExtractToSubfolder(parent_dir.join("loose"))
    );

    // 4. Encrypted single-root .mpch with credentials -> ExtractDirect(parent_dir)
    let enc_root = tmp.path().join("secret_dir");
    write_file(&enc_root.join("data.txt"), b"classified")?;
    let enc_mpch = tmp.path().join("secret.mpch");
    let _s = FastArcEngine::compress(
        &[enc_root],
        &enc_mpch,
        &CompressOptions {
            format: Some(FormatId::Mpch),
            encryption: Some(EncryptionConfig {
                cipher: CipherId::Aes256Gcm,
                password: Some("pw-smart-123".to_owned()),
                keyfile: None,
                argon2_mem_kib: 8 * 1024,
                argon2_time_cost: 1,
                argon2_lanes: 1,
            }),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let creds = DecryptCredentials {
        password: Some("pw-smart-123".to_owned()),
        keyfile: None,
    };
    assert_eq!(
        plan_smart_extract(&enc_mpch, &parent_dir, Some(&creds))?,
        SmartExtractDecision::ExtractDirect(parent_dir)
    );

    Ok(())
}

#[test]
fn diff_archives_cross_format_zip_vs_mpch() -> Result<()> {
    let tmp = TempDir::new()?;
    let cancel = CancelToken::new();

    let v1 = tmp.path().join("v1");
    let v2 = tmp.path().join("v2");

    // Unchanged (non-empty)
    write_file(&v1.join("same.txt"), b"identical payload across formats")?;
    write_file(&v2.join("same.txt"), b"identical payload across formats")?;
    // Unchanged (empty)
    write_file(&v1.join("empty.txt"), b"")?;
    write_file(&v2.join("empty.txt"), b"")?;
    // Modified (same size! forces cross-format content BLAKE3 check)
    write_file(&v1.join("same_len.txt"), b"abcdef")?;
    write_file(&v2.join("same_len.txt"), b"abcXYZ")?;
    // Modified (different size)
    write_file(&v1.join("resized.txt"), b"short")?;
    write_file(&v2.join("resized.txt"), b"much longer content")?;
    // Removed (only in v1)
    write_file(&v1.join("old.txt"), b"gone in v2")?;
    // Added (only in v2)
    write_file(&v2.join("new.txt"), b"hello v2")?;

    let zip_v1 = tmp.path().join("v1.zip");
    let mpch_v2 = tmp.path().join("v2.mpch");

    let inputs_v1: Vec<PathBuf> = fs::read_dir(&v1)?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .collect();
    let inputs_v2: Vec<PathBuf> = fs::read_dir(&v2)?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .collect();

    let _s1 = FastArcEngine::compress(
        &inputs_v1,
        &zip_v1,
        &CompressOptions {
            format: Some(FormatId::Zip),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let _s2 = FastArcEngine::compress(
        &inputs_v2,
        &mpch_v2,
        &CompressOptions {
            format: Some(FormatId::Mpch),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;

    let report = diff_archives(&zip_v1, &mpch_v2, None, None)?;
    assert_eq!(report.added, 1);
    assert_eq!(report.removed, 1);
    assert_eq!(report.modified, 2);
    assert_eq!(report.unchanged, 2);
    assert_eq!(report.entries.len(), 6);

    assert_eq!(
        find_status(&report, "same.txt"),
        Some(DiffStatus::Unchanged)
    );
    assert_eq!(
        find_status(&report, "empty.txt"),
        Some(DiffStatus::Unchanged)
    );
    assert_eq!(
        find_status(&report, "same_len.txt"),
        Some(DiffStatus::Modified)
    );
    assert_eq!(
        find_status(&report, "resized.txt"),
        Some(DiffStatus::Modified)
    );
    assert_eq!(find_status(&report, "old.txt"), Some(DiffStatus::Removed));
    assert_eq!(find_status(&report, "new.txt"), Some(DiffStatus::Added));

    // Verify encrypted MPCH diffing works with credentials.
    let enc_mpch_v2 = tmp.path().join("v2_enc.mpch");
    let _s3 = FastArcEngine::compress(
        &inputs_v2,
        &enc_mpch_v2,
        &CompressOptions {
            format: Some(FormatId::Mpch),
            encryption: Some(EncryptionConfig {
                cipher: CipherId::Aes256Gcm,
                password: Some("diff-pw".to_owned()),
                keyfile: None,
                argon2_mem_kib: 8 * 1024,
                argon2_time_cost: 1,
                argon2_lanes: 1,
            }),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let creds = DecryptCredentials {
        password: Some("diff-pw".to_owned()),
        keyfile: None,
    };
    let enc_report = diff_archives(&zip_v1, &enc_mpch_v2, None, Some(&creds))?;
    assert_eq!(enc_report.added, 1);
    assert_eq!(enc_report.removed, 1);
    assert_eq!(enc_report.modified, 2);
    assert_eq!(enc_report.unchanged, 2);

    Ok(())
}

#[test]
fn gitignore_and_custom_glob_excludes_work_across_formats() -> Result<()> {
    let tmp = TempDir::new()?;
    let proj = tmp.path().join("proj");

    write_file(
        &proj.join(".gitignore"),
        b"# ignore logs and generated dir\n*.log\n!keep.log\n/root_only.tmp\ngenerated/\n",
    )?;
    write_file(&proj.join("sub/.gitignore"), b"*.bak\n")?;

    write_file(&proj.join("src/main.rs"), b"fn main() {}\n")?;
    write_file(&proj.join("debug.log"), b"drop me\n")?;
    write_file(&proj.join("sub/trace.log"), b"drop me too\n")?;
    write_file(&proj.join("keep.log"), b"keep via negation\n")?;
    write_file(&proj.join("root_only.tmp"), b"anchored drop\n")?;
    write_file(&proj.join("sub/root_only.tmp"), b"keep nested\n")?;
    write_file(&proj.join("generated/out.js"), b"gen\n")?;
    write_file(&proj.join("sub/old.bak"), b"scoped drop\n")?;
    write_file(&proj.join("top.bak"), b"keep outside sub\n")?;
    write_file(&proj.join("secret/key.pem"), b"top-secret\n")?;
    write_file(&proj.join("secret/deep/token.txt"), b"deep-secret\n")?;
    write_file(&proj.join("note1.txt"), b"single char wildcard\n")?;
    write_file(&proj.join("note12.txt"), b"not matched by ?\n")?;

    let inputs = vec![proj];

    // With respect_gitignore = false and no custom rules, ignored files remain.
    let raw_items = collect_inputs_with_rules(&inputs, CleanExcludePreset::None, false, &[])?;
    assert!(raw_items.iter().any(|i| i.entry_name == "proj/debug.log"));
    assert!(
        raw_items
            .iter()
            .any(|i| i.entry_name == "proj/generated/out.js")
    );
    assert!(raw_items.iter().any(|i| i.entry_name == "proj/sub/old.bak"));

    // With respect_gitignore = true only.
    let gi_items = collect_inputs_with_rules(&inputs, CleanExcludePreset::None, true, &[])?;
    let gi_files: Vec<&str> = gi_items
        .iter()
        .filter(|i| !i.is_dir)
        .map(|i| i.entry_name.as_str())
        .collect();
    assert!(!gi_files.contains(&"proj/debug.log"));
    assert!(!gi_files.contains(&"proj/sub/trace.log"));
    assert!(gi_files.contains(&"proj/keep.log"));
    assert!(!gi_files.contains(&"proj/root_only.tmp"));
    assert!(gi_files.contains(&"proj/sub/root_only.tmp"));
    assert!(!gi_files.contains(&"proj/generated/out.js"));
    assert!(!gi_items.iter().any(|i| i.entry_name == "proj/generated/"));
    assert!(!gi_files.contains(&"proj/sub/old.bak"));
    assert!(gi_files.contains(&"proj/top.bak"));
    assert!(gi_files.contains(&"proj/secret/key.pem"));

    // Custom globs work even when respect_gitignore == false.
    let custom_only = collect_inputs_with_rules(
        &inputs,
        CleanExcludePreset::None,
        false,
        &[
            "*.log".to_owned(),
            "secret/**".to_owned(),
            "note?.txt".to_owned(),
        ],
    )?;
    let custom_files: Vec<&str> = custom_only
        .iter()
        .filter(|i| !i.is_dir)
        .map(|i| i.entry_name.as_str())
        .collect();
    assert!(!custom_files.contains(&"proj/debug.log"));
    assert!(!custom_files.contains(&"proj/keep.log"));
    assert!(!custom_files.contains(&"proj/secret/key.pem"));
    assert!(!custom_files.contains(&"proj/secret/deep/token.txt"));
    assert!(!custom_only.iter().any(|i| i.entry_name == "proj/secret/"));
    assert!(!custom_files.contains(&"proj/note1.txt"));
    assert!(custom_files.contains(&"proj/note12.txt"));
    assert!(custom_files.contains(&"proj/generated/out.js"));

    // End-to-end compression honors respect_gitignore + custom_excludes across all 5 container formats.
    let cancel = CancelToken::new();
    for (ext, fmt) in [
        ("zip", FormatId::Zip),
        ("mpch", FormatId::Mpch),
        ("tar", FormatId::Tar),
        ("7z", FormatId::SevenZ),
        ("cab", FormatId::Cab),
    ] {
        let out_archive = tmp.path().join(format!("rules.{ext}"));
        let opts = CompressOptions {
            format: Some(fmt),
            respect_gitignore: true,
            custom_excludes: vec!["secret/**".to_owned(), "note?.txt".to_owned()],
            ..Default::default()
        };
        let _stats = FastArcEngine::compress(&inputs, &out_archive, &opts, &NoopProgress, &cancel)?;
        let files: Vec<String> = FastArcEngine::list(&out_archive)?
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| e.path)
            .collect();
        assert!(
            files.iter().any(|p| p == "proj/src/main.rs"),
            "missing main.rs in {ext}"
        );
        assert!(
            files.iter().any(|p| p == "proj/keep.log"),
            "missing negated keep.log in {ext}"
        );
        assert!(
            !files.iter().any(|p| p.ends_with("debug.log")),
            "debug.log leaked into {ext}"
        );
        assert!(
            !files.iter().any(|p| p.contains("generated/")),
            "generated/ leaked into {ext}"
        );
        assert!(
            !files.iter().any(|p| p.contains("secret/")),
            "secret/ leaked into {ext}"
        );
        assert!(
            !files.iter().any(|p| p.ends_with("note1.txt")),
            "note1.txt leaked into {ext}"
        );
    }

    Ok(())
}

#[test]
fn diff_archive_entry_text_covers_text_binary_missing_and_truncation() -> Result<()> {
    let tmp = TempDir::new()?;
    let cancel = CancelToken::new();

    let v1 = tmp.path().join("v1");
    let v2 = tmp.path().join("v2");

    // Modified text with 10 unchanged lines before and after to verify 3-line context.
    let mut old_text = String::new();
    let mut new_text = String::new();
    for i in 1..=10 {
        old_text.push_str(&format!("line {i}\n"));
        new_text.push_str(&format!("line {i}\n"));
    }
    old_text.push_str("old middle\n");
    new_text.push_str("new middle\n");
    for i in 12..=21 {
        old_text.push_str(&format!("line {i}\n"));
        new_text.push_str(&format!("line {i}\n"));
    }
    write_file(&v1.join("config.txt"), old_text.as_bytes())?;
    write_file(&v2.join("config.txt"), new_text.as_bytes())?;

    // Identical text.
    write_file(&v1.join("same.txt"), b"alpha\nbeta\n")?;
    write_file(&v2.join("same.txt"), b"alpha\nbeta\n")?;

    // Binary (null byte).
    write_file(&v1.join("blob.bin"), b"\x89PNG\x00\x01\x02")?;
    write_file(&v2.join("blob.bin"), b"\x89PNG\x00\x01\x03")?;

    // Invalid UTF-8 (no null byte).
    write_file(&v1.join("bad_utf8.dat"), b"hello \xff\xfe world")?;
    write_file(&v2.join("bad_utf8.dat"), b"hello \xff\xfd world")?;

    // Added-only and removed-only entries.
    write_file(&v2.join("added.txt"), b"added one\nadded two\n")?;
    write_file(&v1.join("removed.txt"), b"gone one\ngone two\n")?;

    // Large file (> 2,000 diff output lines) to verify line cap & truncation flag.
    let huge_new: String = (1..=2_200).map(|i| format!("row {i}\n")).collect();
    write_file(&v2.join("huge.txt"), huge_new.as_bytes())?;

    let inputs_v1: Vec<PathBuf> = fs::read_dir(&v1)?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .collect();
    let inputs_v2: Vec<PathBuf> = fs::read_dir(&v2)?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .collect();

    let zip_v1 = tmp.path().join("v1.zip");
    let mpch_v2 = tmp.path().join("v2.mpch");
    let _s1 = FastArcEngine::compress(
        &inputs_v1,
        &zip_v1,
        &CompressOptions {
            format: Some(FormatId::Zip),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let _s2 = FastArcEngine::compress(
        &inputs_v2,
        &mpch_v2,
        &CompressOptions {
            format: Some(FormatId::Mpch),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;

    // 1. Modified text with 3 context lines on each side.
    let mod_diff =
        diff_archive_entry_text(&zip_v1, &mpch_v2, "config.txt", None, None, 256 * 1024)?;
    assert!(!mod_diff.is_binary);
    assert!(!mod_diff.truncated);
    assert_eq!(mod_diff.lines.len(), 8); // 3 before + 1 removed + 1 added + 3 after
    assert_eq!(mod_diff.lines[0].kind, TextDiffLineKind::Context);
    assert_eq!(mod_diff.lines[0].old_line, Some(8));
    assert_eq!(mod_diff.lines[0].new_line, Some(8));
    assert_eq!(mod_diff.lines[3].kind, TextDiffLineKind::Removed);
    assert_eq!(mod_diff.lines[3].old_line, Some(11));
    assert_eq!(mod_diff.lines[3].new_line, None);
    assert_eq!(mod_diff.lines[3].text, "old middle");
    assert_eq!(mod_diff.lines[4].kind, TextDiffLineKind::Added);
    assert_eq!(mod_diff.lines[4].old_line, None);
    assert_eq!(mod_diff.lines[4].new_line, Some(11));
    assert_eq!(mod_diff.lines[4].text, "new middle");
    assert_eq!(mod_diff.lines[7].kind, TextDiffLineKind::Context);
    assert_eq!(mod_diff.lines[7].old_line, Some(14));
    assert_eq!(mod_diff.lines[7].new_line, Some(14));

    // 2. Identical text produces empty diff.
    let same_diff = diff_archive_entry_text(&zip_v1, &mpch_v2, "same.txt", None, None, 256 * 1024)?;
    assert!(!same_diff.is_binary);
    assert!(!same_diff.truncated);
    assert!(same_diff.lines.is_empty());

    // 3. Binary detection (null byte & invalid UTF-8).
    let bin_diff = diff_archive_entry_text(&zip_v1, &mpch_v2, "blob.bin", None, None, 256 * 1024)?;
    assert!(bin_diff.is_binary);
    assert!(bin_diff.lines.is_empty());

    let utf8_diff =
        diff_archive_entry_text(&zip_v1, &mpch_v2, "bad_utf8.dat", None, None, 256 * 1024)?;
    assert!(utf8_diff.is_binary);
    assert!(utf8_diff.lines.is_empty());

    // 4. Added-only entry.
    let added_diff =
        diff_archive_entry_text(&zip_v1, &mpch_v2, "added.txt", None, None, 256 * 1024)?;
    assert!(!added_diff.is_binary);
    assert!(!added_diff.truncated);
    assert_eq!(added_diff.lines.len(), 2);
    assert!(
        added_diff
            .lines
            .iter()
            .all(|l| l.kind == TextDiffLineKind::Added && l.old_line.is_none())
    );
    assert_eq!(added_diff.lines[0].new_line, Some(1));
    assert_eq!(added_diff.lines[1].text, "added two");

    // 5. Removed-only entry.
    let removed_diff =
        diff_archive_entry_text(&zip_v1, &mpch_v2, "removed.txt", None, None, 256 * 1024)?;
    assert!(!removed_diff.is_binary);
    assert!(!removed_diff.truncated);
    assert_eq!(removed_diff.lines.len(), 2);
    assert!(
        removed_diff
            .lines
            .iter()
            .all(|l| l.kind == TextDiffLineKind::Removed && l.new_line.is_none())
    );
    assert_eq!(removed_diff.lines[0].old_line, Some(1));
    assert_eq!(removed_diff.lines[1].text, "gone two");

    // 6. Output line cap (2,000 lines).
    let huge_diff = diff_archive_entry_text(&zip_v1, &mpch_v2, "huge.txt", None, None, 256 * 1024)?;
    assert!(!huge_diff.is_binary);
    assert!(huge_diff.truncated);
    assert_eq!(huge_diff.lines.len(), 2_000);

    // 7. Encrypted MPCH text diff with credentials.
    let enc_mpch = tmp.path().join("v2_enc.mpch");
    let _s3 = FastArcEngine::compress(
        &inputs_v2,
        &enc_mpch,
        &CompressOptions {
            format: Some(FormatId::Mpch),
            encryption: Some(EncryptionConfig {
                cipher: CipherId::Aes256Gcm,
                password: Some("text-diff-pw".to_owned()),
                keyfile: None,
                argon2_mem_kib: 8 * 1024,
                argon2_time_cost: 1,
                argon2_lanes: 1,
            }),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let creds = DecryptCredentials {
        password: Some("text-diff-pw".to_owned()),
        keyfile: None,
    };
    let enc_diff = diff_archive_entry_text(
        &zip_v1,
        &enc_mpch,
        "config.txt",
        None,
        Some(&creds),
        256 * 1024,
    )?;
    assert!(!enc_diff.is_binary);
    assert_eq!(enc_diff.lines.len(), 8);

    Ok(())
}

#[test]
fn mpchignore_always_loaded_and_preview_dry_run_summary() -> Result<()> {
    let tmp = TempDir::new()?;
    let proj = tmp.path().join("proj");

    write_file(&proj.join(".gitignore"), b"*.log\n")?;
    write_file(&proj.join(".mpchignore"), b"*.tmp\n!keep.tmp\nsecret/\n")?;
    write_file(&proj.join("sub/.mpchignore"), b"*.bak\n")?;

    let main_bytes = b"fn main() {}\n";
    let keep_tmp_bytes = b"keep-me";
    let log_bytes = b"log-data-1234";
    let top_bak_bytes = b"top-bak";
    let sub_bak_bytes = b"sub-bak-drop";
    let secret_bytes = b"top-secret-token";
    let nm_bytes = b"module.exports = {};";

    write_file(&proj.join("src/main.rs"), main_bytes)?;
    write_file(&proj.join("keep.tmp"), keep_tmp_bytes)?;
    write_file(&proj.join("app.log"), log_bytes)?;
    write_file(&proj.join("top.bak"), top_bak_bytes)?;
    write_file(&proj.join("sub/drop.bak"), sub_bak_bytes)?;
    write_file(&proj.join("secret/token.txt"), secret_bytes)?;
    write_file(&proj.join("node_modules/pkg/index.js"), nm_bytes)?;

    // Add 30 excluded `.tmp` files to verify `sample_excluded` is capped at 24.
    let tmp_payload = b"12345";
    for idx in 0..30 {
        write_file(&proj.join(format!("junk_{idx:02}.tmp")), tmp_payload)?;
    }

    let inputs = vec![proj];

    // `.mpchignore` must apply even when `respect_gitignore == false`.
    let items_no_gi = collect_inputs_with_rules(&inputs, CleanExcludePreset::None, false, &[])?;
    let files_no_gi: Vec<&str> = items_no_gi
        .iter()
        .filter(|i| !i.is_dir)
        .map(|i| i.entry_name.as_str())
        .collect();
    assert!(files_no_gi.contains(&"proj/src/main.rs"));
    assert!(files_no_gi.contains(&"proj/keep.tmp"));
    assert!(files_no_gi.contains(&"proj/app.log"));
    assert!(files_no_gi.contains(&"proj/top.bak"));
    assert!(files_no_gi.contains(&"proj/node_modules/pkg/index.js"));
    assert!(!files_no_gi.contains(&"proj/sub/drop.bak"));
    assert!(!files_no_gi.contains(&"proj/secret/token.txt"));
    assert!(!files_no_gi.contains(&"proj/junk_00.tmp"));

    // Dry-run matches exact included/excluded counts and byte totals (respect_gitignore = false).
    let expected_excluded_no_gi_files = 30 + 1 + 1; // 30 .tmp + sub/drop.bak + secret/token.txt
    let expected_excluded_no_gi_bytes =
        30 * tmp_payload.len() as u64 + sub_bak_bytes.len() as u64 + secret_bytes.len() as u64;
    let expected_included_no_gi_bytes: u64 = items_no_gi
        .iter()
        .filter(|i| !i.is_dir)
        .map(|i| i.size)
        .sum();

    let preview_no_gi = preview_inputs_with_rules(&inputs, CleanExcludePreset::None, false, &[])?;
    assert_eq!(preview_no_gi.included_files, files_no_gi.len());
    assert_eq!(preview_no_gi.included_bytes, expected_included_no_gi_bytes);
    assert_eq!(preview_no_gi.excluded_files, expected_excluded_no_gi_files);
    assert_eq!(preview_no_gi.excluded_bytes, expected_excluded_no_gi_bytes);
    assert_eq!(preview_no_gi.sample_excluded.len(), 24);

    // Dry-run with respect_gitignore = true + DevClean also counts app.log and node_modules/.
    let preview_full = preview_inputs_with_rules(&inputs, CleanExcludePreset::DevClean, true, &[])?;
    assert_eq!(
        preview_full.excluded_files,
        expected_excluded_no_gi_files + 2
    );
    assert_eq!(
        preview_full.excluded_bytes,
        expected_excluded_no_gi_bytes + log_bytes.len() as u64 + nm_bytes.len() as u64
    );
    assert_eq!(preview_full.sample_excluded.len(), 24);

    // Compression honors `.mpchignore` even when `respect_gitignore == false`.
    let out_mpch = tmp.path().join("mpchignore.mpch");
    let cancel = CancelToken::new();
    let _stats = FastArcEngine::compress(
        &inputs,
        &out_mpch,
        &CompressOptions {
            format: Some(FormatId::Mpch),
            respect_gitignore: false,
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let archived: Vec<String> = FastArcEngine::list(&out_mpch)?
        .into_iter()
        .filter(|e| !e.is_dir)
        .map(|e| e.path)
        .collect();
    assert!(archived.iter().any(|p| p == "proj/src/main.rs"));
    assert!(archived.iter().any(|p| p == "proj/keep.tmp"));
    assert!(archived.iter().any(|p| p == "proj/app.log"));
    assert!(!archived.iter().any(|p| p.contains("secret/")));
    assert!(!archived.iter().any(|p| p.ends_with("drop.bak")));
    assert!(!archived.iter().any(|p| p.ends_with("junk_00.tmp")));

    Ok(())
}

#[test]
fn export_diff_patch_mpch_holds_only_added_modified_and_manifest() -> Result<()> {
    let tmp = TempDir::new()?;
    let cancel = CancelToken::new();

    let v1 = tmp.path().join("v1");
    let v2 = tmp.path().join("v2");

    write_file(&v1.join("unchanged.txt"), b"stay same\n")?;
    write_file(&v2.join("unchanged.txt"), b"stay same\n")?;

    write_file(&v1.join("removed.txt"), b"goodbye\n")?;

    write_file(&v1.join("modified.txt"), b"old version\n")?;
    write_file(&v2.join("modified.txt"), b"new version\n")?;

    write_file(&v1.join("sub/nested_mod.txt"), b"before\n")?;
    write_file(&v2.join("sub/nested_mod.txt"), b"after!\n")?;

    write_file(&v2.join("added.txt"), b"brand new\n")?;
    write_file(&v2.join("sub/nested_add.txt"), b"nested new\n")?;

    let inputs_v1: Vec<PathBuf> = fs::read_dir(&v1)?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .collect();
    let inputs_v2: Vec<PathBuf> = fs::read_dir(&v2)?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .collect();

    let zip_v1 = tmp.path().join("v1.zip");
    let zip_v2 = tmp.path().join("v2.zip");
    let _s1 = FastArcEngine::compress(
        &inputs_v1,
        &zip_v1,
        &CompressOptions {
            format: Some(FormatId::Zip),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let _s2 = FastArcEngine::compress(
        &inputs_v2,
        &zip_v2,
        &CompressOptions {
            format: Some(FormatId::Zip),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;

    let out_patch = tmp.path().join("delta.mpch");
    let stats = export_diff_patch_mpch(
        &zip_v1,
        &zip_v2,
        &out_patch,
        None,
        None,
        &CompressOptions::default(),
        &NoopProgress,
        &cancel,
    )?;

    assert_eq!(stats.added_count, 2);
    assert_eq!(stats.modified_count, 2);
    assert_eq!(stats.removed_count, 1);
    assert!(stats.output_bytes > 0);
    assert_eq!(FastArcEngine::detect_format(&out_patch)?, FormatId::Mpch);

    let files: Vec<String> = FastArcEngine::list(&out_patch)?
        .into_iter()
        .filter(|e| !e.is_dir)
        .map(|e| e.path)
        .collect();
    assert_eq!(
        files,
        vec![
            "_metapouch_patch.json",
            "added.txt",
            "modified.txt",
            "sub/nested_add.txt",
            "sub/nested_mod.txt",
        ]
    );
    assert!(!files.iter().any(|p| p == "unchanged.txt"));
    assert!(!files.iter().any(|p| p == "removed.txt"));

    let mod_bytes = FastArcEngine::read_entry_preview(&out_patch, "modified.txt", 1024)?;
    assert_eq!(mod_bytes, b"new version\n");

    let manifest_bytes =
        FastArcEngine::read_entry_preview(&out_patch, "_metapouch_patch.json", 64 * 1024)?;
    let manifest_text = String::from_utf8(manifest_bytes).map_err(|e| {
        fastarc_core::FastArcError::InvalidArchive(format!("manifest utf8 error: {e}"))
    })?;
    assert!(manifest_text.contains("\"archive_a\""));
    assert!(manifest_text.contains("\"archive_b\""));
    assert!(manifest_text.contains("\"added\": [\"added.txt\", \"sub/nested_add.txt\"]"));
    assert!(manifest_text.contains("\"modified\": [\"modified.txt\", \"sub/nested_mod.txt\"]"));
    assert!(manifest_text.contains("\"removed\": [\"removed.txt\"]"));

    // Removal-only patch still emits valid `.mpch` containing `_metapouch_patch.json`.
    let rem_patch = tmp.path().join("removal_only.mpch");
    let rem_stats = export_diff_patch_mpch(
        &zip_v2,
        &zip_v1,
        &rem_patch,
        None,
        None,
        &CompressOptions::default(),
        &NoopProgress,
        &cancel,
    )?;
    assert_eq!(rem_stats.added_count, 1);
    assert_eq!(rem_stats.modified_count, 2);
    assert_eq!(rem_stats.removed_count, 2);
    assert_eq!(FastArcEngine::detect_format(&rem_patch)?, FormatId::Mpch);

    let v3_dir = tmp.path().join("v3_only_removed");
    write_file(&v3_dir.join("unchanged.txt"), b"stay same\n")?;
    let zip_v3 = tmp.path().join("v3.zip");
    let _s3 = FastArcEngine::compress(
        &[v3_dir.join("unchanged.txt")],
        &zip_v3,
        &CompressOptions {
            format: Some(FormatId::Zip),
            ..Default::default()
        },
        &NoopProgress,
        &cancel,
    )?;
    let only_rem_patch = tmp.path().join("only_rem.mpch");
    let only_rem_stats = export_diff_patch_mpch(
        &zip_v2,
        &zip_v3,
        &only_rem_patch,
        None,
        None,
        &CompressOptions::default(),
        &NoopProgress,
        &cancel,
    )?;
    assert_eq!(only_rem_stats.added_count, 0);
    assert_eq!(only_rem_stats.modified_count, 0);
    assert_eq!(only_rem_stats.removed_count, 4);
    let only_rem_files: Vec<String> = FastArcEngine::list(&only_rem_patch)?
        .into_iter()
        .filter(|e| !e.is_dir)
        .map(|e| e.path)
        .collect();
    assert_eq!(only_rem_files, vec!["_metapouch_patch.json"]);

    Ok(())
}

#[test]
fn format_unified_text_diff_formats_headers_and_prefixes() {
    let diff = EntryTextDiff {
        path: "assets/config.json".to_owned(),
        is_binary: false,
        truncated: false,
        lines: vec![
            TextDiffLine {
                kind: TextDiffLineKind::Context,
                old_line: Some(1),
                new_line: Some(1),
                text: "{".to_owned(),
            },
            TextDiffLine {
                kind: TextDiffLineKind::Removed,
                old_line: Some(2),
                new_line: None,
                text: "  \"debug\": true".to_owned(),
            },
            TextDiffLine {
                kind: TextDiffLineKind::Added,
                old_line: None,
                new_line: Some(2),
                text: "  \"debug\": false".to_owned(),
            },
            TextDiffLine {
                kind: TextDiffLineKind::Context,
                old_line: Some(3),
                new_line: Some(3),
                text: "}".to_owned(),
            },
        ],
    };

    assert_eq!(
        format_unified_text_diff(&diff),
        "--- a/assets/config.json\n+++ b/assets/config.json\n {\n-  \"debug\": true\n+  \"debug\": false\n }\n"
    );

    let bin_diff = EntryTextDiff {
        path: "img/logo.png".to_owned(),
        is_binary: true,
        truncated: false,
        lines: Vec::new(),
    };
    assert_eq!(
        format_unified_text_diff(&bin_diff),
        "--- a/img/logo.png\n+++ b/img/logo.png\nBinary files differ\n"
    );
}
