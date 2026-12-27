use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

use clap::Parser;
use fastarc_core::crypto::{MpchCryptoParams, derive_mpch_keys};
use fastarc_core::{
    CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EncryptionConfig,
    ExtractOptions, FastArcEngine, FormatId, NoopProgress,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

const BENCH_PASSWORD: &str = "BenchPass!2026";
const ARGON2_MEM_KIB: u32 = 65_536;
const ARGON2_TIME_COST: u32 = 3;
const ARGON2_LANES: u32 = 4;

#[derive(Debug, Parser)]
#[command(
    name = "fastarc-bench",
    about = "Head-to-head MetaPouch vs Bandizip (bz.exe) vs Windows tar.exe (libarchive) benchmark"
)]
struct Args {
    /// Working directory for generated corpora and archives (defaults to temp dir)
    #[arg(long)]
    work_dir: Option<PathBuf>,
    /// Output Markdown report path
    #[arg(long, default_value = "BENCHMARK_REPORT.md")]
    report: PathBuf,
    /// Number of measured iterations per scenario
    #[arg(long, default_value_t = 3)]
    runs: usize,
    /// Path to Bandizip CLI (bz.exe)
    #[arg(long, default_value = r"C:\Program Files\Bandizip\bz.exe")]
    bz_exe: PathBuf,
    /// Path to Windows built-in tar.exe (bsdtar / libarchive)
    #[arg(long, default_value = r"C:\Windows\System32\tar.exe")]
    tar_exe: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
struct BenchRow {
    corpus: String,
    scenario: String,
    tool: String,
    comp_ms: f64,
    comp_mbs: f64,
    ext_ms: f64,
    ext_mbs: f64,
    archive_mb: f64,
    ratio_pct: f64,
    verified: bool,
}

#[derive(Debug, Clone)]
struct EnvInfo {
    cpu_summary: String,
    logical_cpus: usize,
    rustc_version: String,
    bz_exe: PathBuf,
    bz_present: bool,
    bz_version: Option<String>,
    bz_zip_aes_supported: bool,
    bz_zipx_aes_supported: bool,
    tar_exe: PathBuf,
    tar_present: bool,
    tar_version: Option<String>,
    tar_supports_zstd: bool,
    tar_supports_gz_level: bool,
    tar_supports_zip_level: bool,
    tar_supports_zstd_level: bool,
    argon2_kdf_ms: f64,
}

type Manifest = BTreeMap<String, String>;
type ManifestSummary = (u64, usize, Manifest);

struct Corpus {
    name: &'static str,
    dir: PathBuf,
    raw_bytes: u64,
    file_count: usize,
    manifest: BTreeMap<String, String>,
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bench error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let temp_holder;
    let work_dir = match args.work_dir {
        Some(d) => d,
        None => {
            temp_holder = tempfile::tempdir()?;
            temp_holder.path().to_path_buf()
        }
    };
    fs::create_dir_all(&work_dir)?;
    let corpora_dir = work_dir.join("corpora");
    let arc_dir = work_dir.join("archives");
    let ext_dir = work_dir.join("extracted");
    let probe_dir = work_dir.join("probe");
    fs::create_dir_all(&corpora_dir)?;
    fs::create_dir_all(&arc_dir)?;
    fs::create_dir_all(&ext_dir)?;
    clean_dir(&probe_dir)?;

    let runs = args.runs.max(1);
    let env = probe_env(&args.bz_exe, &args.tar_exe, &probe_dir, runs)?;
    clean_dir(&probe_dir)?;

    println!("CPU: {} ({} logical)", env.cpu_summary, env.logical_cpus);
    println!("rustc: {}", env.rustc_version);
    println!(
        "Bandizip bz.exe: {} (present={}, zip_aes={}, zipx_aes={})",
        env.bz_exe.display(),
        env.bz_present,
        env.bz_zip_aes_supported,
        env.bz_zipx_aes_supported
    );
    println!(
        "Windows tar.exe: {} (present={}, zstd={}, gz_lvl={}, zip_lvl={}, zstd_lvl={})",
        env.tar_exe.display(),
        env.tar_present,
        env.tar_supports_zstd,
        env.tar_supports_gz_level,
        env.tar_supports_zip_level,
        env.tar_supports_zstd_level
    );
    println!(
        "Argon2id KDF ({ARGON2_MEM_KIB} KiB, t={ARGON2_TIME_COST}, p={ARGON2_LANES}): {:.1} ms median",
        env.argon2_kdf_ms
    );

    println!("Generating deterministic corpora...");
    let corpora = vec![
        gen_large_text(&corpora_dir)?,
        gen_many_small(&corpora_dir)?,
        gen_mixed_media(&corpora_dir)?,
    ];

    let mut rows: Vec<BenchRow> = Vec::new();
    let mut compat_notes: Vec<String> = Vec::new();
    let mut skipped_notes: Vec<String> = Vec::new();

    if env.bz_present && !env.bz_zip_aes_supported {
        if env.bz_zipx_aes_supported {
            skipped_notes.push(
                "- `Bandizip` `ZIP (WinZip AES-256)`: skipped — `bz.exe` CLI `-fmt:zip -p:` emits legacy ZipCrypto (no `0x9901` AES-256 extra field) and exposes no AES-256 switch for `.zip`; `-fmt:zipx -p:` emits WinZip AE-2 AES-256 with XZ-95 instead.".to_owned(),
            );
        } else {
            skipped_notes.push(
                "- `Bandizip` `ZIP (WinZip AES-256)`: skipped — `bz.exe` CLI did not emit a `0x9901` WinZip AES-256 header when probed with `-p:`.".to_owned(),
            );
        }
    }
    if env.tar_present && !env.tar_supports_zstd {
        skipped_notes.push(
            "- `tar.exe` `TAR.ZST (L3)`: skipped — installed `bsdtar` does not support `--zstd`."
                .to_owned(),
        );
    }

    let zip_aes_cfg = EncryptionConfig {
        cipher: CipherId::WinZipAes256,
        password: Some(BENCH_PASSWORD.to_owned()),
        keyfile: None,
        argon2_mem_kib: ARGON2_MEM_KIB,
        argon2_time_cost: ARGON2_TIME_COST,
        argon2_lanes: ARGON2_LANES,
    };
    let mpch_gcm_cfg = EncryptionConfig {
        cipher: CipherId::Aes256Gcm,
        password: Some(BENCH_PASSWORD.to_owned()),
        keyfile: None,
        argon2_mem_kib: ARGON2_MEM_KIB,
        argon2_time_cost: ARGON2_TIME_COST,
        argon2_lanes: ARGON2_LANES,
    };
    let mpch_xchacha_cfg = EncryptionConfig {
        cipher: CipherId::XChaCha20Poly1305,
        password: Some(BENCH_PASSWORD.to_owned()),
        keyfile: None,
        argon2_mem_kib: ARGON2_MEM_KIB,
        argon2_time_cost: ARGON2_TIME_COST,
        argon2_lanes: ARGON2_LANES,
    };
    let sevenz_aes_cfg = EncryptionConfig {
        cipher: CipherId::SevenZAes256,
        password: Some(BENCH_PASSWORD.to_owned()),
        keyfile: None,
        argon2_mem_kib: ARGON2_MEM_KIB,
        argon2_time_cost: ARGON2_TIME_COST,
        argon2_lanes: ARGON2_LANES,
    };
    let bench_creds = DecryptCredentials {
        password: Some(BENCH_PASSWORD.to_owned()),
        keyfile: None,
    };

    for corpus in &corpora {
        println!(
            "\n=== Corpus: {} ({:.2} MiB, {} files) ===",
            corpus.name,
            corpus.raw_bytes as f64 / 1_048_576.0,
            corpus.file_count
        );

        // 1. ZIP (Deflate L5): MetaPouch vs Bandizip vs tar.exe
        let mp_zip = arc_dir.join(format!("{}_metapouch.zip", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "ZIP (Deflate L5)",
            &mp_zip,
            &ext_dir,
            FormatId::Zip,
            CodecId::Deflate,
            Some(5),
            None,
            runs,
        )?);

        if env.bz_present {
            let bz_zip = arc_dir.join(format!("{}_bz.zip", corpus.name));
            rows.push(bench_bandizip(
                &env.bz_exe,
                corpus,
                "ZIP (Deflate L5)",
                &bz_zip,
                &ext_dir,
                "zip",
                Some(5),
                None,
                runs,
            )?);

            let bz_test_ok = Command::new(&env.bz_exe)
                .args(["t", "-y"])
                .arg(&mp_zip)
                .output()?
                .status
                .success();
            let cross_dir = ext_dir.join(format!("{}_cross_bz_zip", corpus.name));
            clean_dir(&cross_dir)?;
            let _stats = FastArcEngine::extract(
                &bz_zip,
                &cross_dir,
                &ExtractOptions::default(),
                &NoopProgress,
                &CancelToken::new(),
            )?;
            let mp_ext_bz_ok = verify_tree(&cross_dir, &corpus.manifest);
            clean_dir(&cross_dir)?;
            compat_notes.push(format!(
                "- `{}` ZIP cross-compat: `bz.exe t metapouch.zip` = {}, `metapouch x bz.zip` SHA-256 = {}",
                corpus.name,
                pass_str(bz_test_ok),
                pass_str(mp_ext_bz_ok)
            ));
        }

        if env.tar_present {
            let tar_zip = arc_dir.join(format!("{}_tar.zip", corpus.name));
            let label = if env.tar_supports_zip_level {
                "ZIP (Deflate L5)"
            } else {
                "ZIP (Deflate)"
            };
            rows.push(bench_tar(
                &env.tar_exe,
                corpus,
                label,
                &tar_zip,
                &ext_dir,
                TarMode::Zip {
                    with_level: env.tar_supports_zip_level,
                },
                runs,
            )?);

            let tar_test_ok = Command::new(&env.tar_exe)
                .args(["-tf"])
                .arg(&mp_zip)
                .output()?
                .status
                .success();
            let cross_dir = ext_dir.join(format!("{}_cross_tar_zip", corpus.name));
            clean_dir(&cross_dir)?;
            let _stats = FastArcEngine::extract(
                &tar_zip,
                &cross_dir,
                &ExtractOptions::default(),
                &NoopProgress,
                &CancelToken::new(),
            )?;
            let mp_ext_tar_ok = verify_tree(&cross_dir, &corpus.manifest);
            clean_dir(&cross_dir)?;
            compat_notes.push(format!(
                "- `{}` ZIP cross-compat (`tar.exe`): `tar.exe -tf metapouch.zip` = {}, `metapouch x tar.zip` SHA-256 = {}",
                corpus.name,
                pass_str(tar_test_ok),
                pass_str(mp_ext_tar_ok)
            ));
        }

        // 2. ZIP (WinZip AES-256): MetaPouch vs Bandizip (if supported on -fmt:zip)
        let mp_zip_aes = arc_dir.join(format!("{}_metapouch_aes.zip", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "ZIP (WinZip AES-256)",
            &mp_zip_aes,
            &ext_dir,
            FormatId::Zip,
            CodecId::Deflate,
            Some(5),
            Some(&zip_aes_cfg),
            runs,
        )?);

        if env.bz_present {
            if env.bz_zip_aes_supported {
                let bz_zip_aes = arc_dir.join(format!("{}_bz_aes.zip", corpus.name));
                rows.push(bench_bandizip(
                    &env.bz_exe,
                    corpus,
                    "ZIP (WinZip AES-256)",
                    &bz_zip_aes,
                    &ext_dir,
                    "zip",
                    Some(5),
                    Some(BENCH_PASSWORD),
                    runs,
                )?);
            }
            let bz_test_aes = Command::new(&env.bz_exe)
                .args(["t", "-y", &format!("-p:{BENCH_PASSWORD}")])
                .arg(&mp_zip_aes)
                .output()?
                .status
                .success();
            compat_notes.push(format!(
                "- `{}` ZIP (WinZip AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.zip` = {}",
                corpus.name,
                pass_str(bz_test_aes)
            ));

            if env.bz_zipx_aes_supported && corpus.name == "mixed_media" {
                let bz_zipx = arc_dir.join(format!("{}_bz_aes.zipx", corpus.name));
                let bz_ok = Command::new(&env.bz_exe)
                    .args([
                        "c",
                        "-fmt:zipx",
                        "-l:5",
                        "-r",
                        "-y",
                        &format!("-p:{BENCH_PASSWORD}"),
                    ])
                    .arg(&bz_zipx)
                    .arg(&corpus.dir)
                    .output()?
                    .status
                    .success();
                if bz_ok && bz_zipx.is_file() {
                    let cross_dir = ext_dir.join(format!("{}_cross_bz_zipx", corpus.name));
                    clean_dir(&cross_dir)?;
                    let ext_res = FastArcEngine::extract(
                        &bz_zipx,
                        &cross_dir,
                        &ExtractOptions {
                            credentials: Some(bench_creds.clone()),
                            ..ExtractOptions::default()
                        },
                        &NoopProgress,
                        &CancelToken::new(),
                    );
                    let mp_ext_zipx_ok =
                        ext_res.is_ok() && verify_tree(&cross_dir, &corpus.manifest);
                    clean_dir(&cross_dir)?;
                    compat_notes.push(format!(
                        "- `{}` ZIPX (AE-2 AES-256, XZ-95) cross-compat: `metapouch x bz_aes.zipx` SHA-256 = {}",
                        corpus.name,
                        pass_str(mp_ext_zipx_ok)
                    ));
                }
            }
        }

        // 3. TAR.GZ (L5): MetaPouch vs Bandizip vs tar.exe
        let mp_tgz = arc_dir.join(format!("{}_metapouch.tar.gz", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "TAR.GZ (L5)",
            &mp_tgz,
            &ext_dir,
            FormatId::TarGz,
            CodecId::Deflate,
            Some(5),
            None,
            runs,
        )?);
        if env.bz_present {
            let bz_tgz = arc_dir.join(format!("{}_bz.tar.gz", corpus.name));
            rows.push(bench_bandizip(
                &env.bz_exe,
                corpus,
                "TAR.GZ (L5)",
                &bz_tgz,
                &ext_dir,
                "tgz",
                Some(5),
                None,
                runs,
            )?);
            let bz_test_tgz = Command::new(&env.bz_exe)
                .args(["t", "-y"])
                .arg(&mp_tgz)
                .output()?
                .status
                .success();
            compat_notes.push(format!(
                "- `{}` TAR.GZ cross-compat: `bz.exe t metapouch.tar.gz` = {}",
                corpus.name,
                pass_str(bz_test_tgz)
            ));
        }
        if env.tar_present {
            let tar_tgz = arc_dir.join(format!("{}_tar.tar.gz", corpus.name));
            let label = if env.tar_supports_gz_level {
                "TAR.GZ (L5)"
            } else {
                "TAR.GZ"
            };
            rows.push(bench_tar(
                &env.tar_exe,
                corpus,
                label,
                &tar_tgz,
                &ext_dir,
                TarMode::Gz {
                    with_level: env.tar_supports_gz_level,
                },
                runs,
            )?);

            let tar_test_tgz = Command::new(&env.tar_exe)
                .args(["-tzf"])
                .arg(&mp_tgz)
                .output()?
                .status
                .success();
            let cross_dir = ext_dir.join(format!("{}_cross_tar_tgz", corpus.name));
            clean_dir(&cross_dir)?;
            let _stats = FastArcEngine::extract(
                &tar_tgz,
                &cross_dir,
                &ExtractOptions::default(),
                &NoopProgress,
                &CancelToken::new(),
            )?;
            let mp_ext_tar_tgz = verify_tree(&cross_dir, &corpus.manifest);
            clean_dir(&cross_dir)?;
            compat_notes.push(format!(
                "- `{}` TAR.GZ cross-compat (`tar.exe`): `tar.exe -tzf metapouch.tar.gz` = {}, `metapouch x tar.tar.gz` SHA-256 = {}",
                corpus.name,
                pass_str(tar_test_tgz),
                pass_str(mp_ext_tar_tgz)
            ));
        }

        // 4. ZIP (Zstd-93 L3): MetaPouch
        let mp_zzip = arc_dir.join(format!("{}_metapouch_zstd.zip", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "ZIP (Zstd-93 L3)",
            &mp_zzip,
            &ext_dir,
            FormatId::Zip,
            CodecId::Zstd,
            Some(3),
            None,
            runs,
        )?);

        // 5. TAR.ZST (L3): MetaPouch vs tar.exe (if bsdtar supports --zstd)
        let mp_tzst = arc_dir.join(format!("{}_metapouch.tar.zst", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "TAR.ZST (L3)",
            &mp_tzst,
            &ext_dir,
            FormatId::TarZst,
            CodecId::Zstd,
            Some(3),
            None,
            runs,
        )?);
        if env.tar_present && env.tar_supports_zstd {
            let tar_tzst = arc_dir.join(format!("{}_tar.tar.zst", corpus.name));
            let label = if env.tar_supports_zstd_level {
                "TAR.ZST (L3)"
            } else {
                "TAR.ZST"
            };
            rows.push(bench_tar(
                &env.tar_exe,
                corpus,
                label,
                &tar_tzst,
                &ext_dir,
                TarMode::Zstd {
                    with_level: env.tar_supports_zstd_level,
                },
                runs,
            )?);

            let tar_test_zst = Command::new(&env.tar_exe)
                .args(["--zstd", "-tf"])
                .arg(&mp_tzst)
                .output()?
                .status
                .success();
            let cross_dir = ext_dir.join(format!("{}_cross_tar_zst", corpus.name));
            clean_dir(&cross_dir)?;
            let _stats = FastArcEngine::extract(
                &tar_tzst,
                &cross_dir,
                &ExtractOptions::default(),
                &NoopProgress,
                &CancelToken::new(),
            )?;
            let mp_ext_tar_zst = verify_tree(&cross_dir, &corpus.manifest);
            clean_dir(&cross_dir)?;
            compat_notes.push(format!(
                "- `{}` TAR.ZST cross-compat (`tar.exe`): `tar.exe --zstd -tf metapouch.tar.zst` = {}, `metapouch x tar.tar.zst` SHA-256 = {}",
                corpus.name,
                pass_str(tar_test_zst),
                pass_str(mp_ext_tar_zst)
            ));
        }

        // 6. MPCH (Zstd L3, 4KB aligned, BLAKE3)
        let mp_mpch_zstd = arc_dir.join(format!("{}_metapouch_zstd.mpch", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "MPCH (Zstd L3)",
            &mp_mpch_zstd,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Zstd,
            Some(3),
            None,
            runs,
        )?);

        // 7. MPCH (LZ4)
        let mp_mpch_lz4 = arc_dir.join(format!("{}_metapouch_lz4.mpch", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "MPCH (LZ4)",
            &mp_mpch_lz4,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Lz4,
            None,
            None,
            runs,
        )?);

        // 8. MPCH (Brotli L5)
        let mp_mpch_br = arc_dir.join(format!("{}_metapouch_br.mpch", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "MPCH (Brotli L5)",
            &mp_mpch_br,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Brotli,
            Some(5),
            None,
            runs,
        )?);

        // 9. MPCH (AES-256-GCM, Zstd L3, Argon2id 64 MiB / t=3 / p=4)
        let mp_mpch_gcm = arc_dir.join(format!("{}_metapouch_gcm.mpch", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "MPCH (AES-256-GCM)",
            &mp_mpch_gcm,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Zstd,
            Some(3),
            Some(&mpch_gcm_cfg),
            runs,
        )?);

        // 10. MPCH (XChaCha20-Poly1305, Zstd L3, Argon2id 64 MiB / t=3 / p=4)
        let mp_mpch_xchacha = arc_dir.join(format!("{}_metapouch_xchacha.mpch", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "MPCH (XChaCha20-Poly1305)",
            &mp_mpch_xchacha,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Zstd,
            Some(3),
            Some(&mpch_xchacha_cfg),
            runs,
        )?);

        // 11. 7z (LZMA2 L5): MetaPouch vs Bandizip full compress + extract
        let mp_7z = arc_dir.join(format!("{}_metapouch.7z", corpus.name));
        rows.push(bench_metapouch(
            corpus,
            "7z (LZMA2 L5)",
            &mp_7z,
            &ext_dir,
            FormatId::SevenZ,
            CodecId::Xz,
            Some(5),
            None,
            runs,
        )?);
        if env.bz_present {
            let bz_7z = arc_dir.join(format!("{}_bz.7z", corpus.name));
            rows.push(bench_bandizip(
                &env.bz_exe,
                corpus,
                "7z (LZMA2 L5)",
                &bz_7z,
                &ext_dir,
                "7z",
                Some(5),
                None,
                runs,
            )?);

            let bz_test_7z = Command::new(&env.bz_exe)
                .args(["t", "-y"])
                .arg(&mp_7z)
                .output()?
                .status
                .success();
            let cross_dir = ext_dir.join(format!("{}_cross_bz_7z", corpus.name));
            clean_dir(&cross_dir)?;
            let mp_ext_bz_ok = FastArcEngine::extract(
                &bz_7z,
                &cross_dir,
                &ExtractOptions::default(),
                &NoopProgress,
                &CancelToken::new(),
            )
            .is_ok()
                && verify_tree(&cross_dir, &corpus.manifest);
            clean_dir(&cross_dir)?;
            compat_notes.push(format!(
                "- `{}` 7z cross-compat: `bz.exe t metapouch.7z` = {}, `metapouch x bz.7z` SHA-256 = {}",
                corpus.name,
                pass_str(bz_test_7z),
                pass_str(mp_ext_bz_ok)
            ));
        }

        // 12. 7z (AES-256 L5): MetaPouch vs Bandizip encrypted compress + extract
        if corpus.name != "many_small" {
            let mp_7z_aes = arc_dir.join(format!("{}_metapouch_aes.7z", corpus.name));
            rows.push(bench_metapouch(
                corpus,
                "7z (AES-256 L5)",
                &mp_7z_aes,
                &ext_dir,
                FormatId::SevenZ,
                CodecId::Xz,
                Some(5),
                Some(&sevenz_aes_cfg),
                runs,
            )?);
            if env.bz_present {
                let bz_7z_aes = arc_dir.join(format!("{}_bz_aes.7z", corpus.name));
                rows.push(bench_bandizip(
                    &env.bz_exe,
                    corpus,
                    "7z (AES-256 L5)",
                    &bz_7z_aes,
                    &ext_dir,
                    "7z",
                    Some(5),
                    Some(BENCH_PASSWORD),
                    runs,
                )?);

                let bz_test_7z_aes = Command::new(&env.bz_exe)
                    .args(["t", "-y", &format!("-p:{BENCH_PASSWORD}")])
                    .arg(&mp_7z_aes)
                    .output()?
                    .status
                    .success();
                let cross_dir = ext_dir.join(format!("{}_cross_bz_7z_aes", corpus.name));
                clean_dir(&cross_dir)?;
                let mp_ext_bz_aes_ok = FastArcEngine::extract(
                    &bz_7z_aes,
                    &cross_dir,
                    &ExtractOptions {
                        credentials: Some(bench_creds.clone()),
                        ..ExtractOptions::default()
                    },
                    &NoopProgress,
                    &CancelToken::new(),
                )
                .is_ok()
                    && verify_tree(&cross_dir, &corpus.manifest);
                clean_dir(&cross_dir)?;
                compat_notes.push(format!(
                    "- `{}` 7z (AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.7z` = {}, `metapouch x -p:... bz_aes.7z` SHA-256 = {}",
                    corpus.name,
                    pass_str(bz_test_7z_aes),
                    pass_str(mp_ext_bz_aes_ok)
                ));
            }
        }

        // 13. CAB (MSZIP): MetaPouch compress + extract, opponent extract probes
        if corpus.name != "many_small" {
            let mp_cab = arc_dir.join(format!("{}_metapouch.cab", corpus.name));
            rows.push(bench_metapouch(
                corpus,
                "CAB (MSZIP)",
                &mp_cab,
                &ext_dir,
                FormatId::Cab,
                CodecId::Deflate,
                None,
                None,
                runs,
            )?);
            if env.bz_present {
                let bz_test_cab = Command::new(&env.bz_exe)
                    .args(["t", "-y"])
                    .arg(&mp_cab)
                    .output()?
                    .status
                    .success();
                compat_notes.push(format!(
                    "- `{}` CAB cross-compat: `bz.exe t metapouch.cab` = {}",
                    corpus.name,
                    pass_str(bz_test_cab)
                ));
                if let Some(row) = bench_extract_only_tool(
                    corpus,
                    "CAB (MSZIP)",
                    "Bandizip",
                    &mp_cab,
                    &ext_dir,
                    runs,
                    |arc, out| {
                        Command::new(&env.bz_exe)
                            .args(["x", "-aoa", "-y"])
                            .arg(format!("-o:{}", out.display()))
                            .arg(arc)
                            .output()
                            .map(|o| o.status.success())
                            .unwrap_or(false)
                    },
                )? {
                    rows.push(row);
                }
            }
            if env.tar_present {
                if let Some(row) = bench_extract_only_tool(
                    corpus,
                    "CAB (MSZIP)",
                    "tar.exe",
                    &mp_cab,
                    &ext_dir,
                    runs,
                    |arc, out| {
                        Command::new(&env.tar_exe)
                            .arg("-xf")
                            .arg(arc)
                            .arg("-C")
                            .arg(out)
                            .output()
                            .map(|o| o.status.success())
                            .unwrap_or(false)
                    },
                )? {
                    rows.push(row);
                } else {
                    skipped_notes.push(format!(
                        "- `{}` `tar.exe` `CAB (MSZIP)` extract: skipped — `tar.exe` probe failed or did not match manifest.",
                        corpus.name
                    ));
                }
            }
        }

        // 14. AR (GNU): MetaPouch compress + extract (flat filenames only)
        if corpus.name == "large_text" {
            let mp_ar = arc_dir.join(format!("{}_metapouch.ar", corpus.name));
            rows.push(bench_metapouch(
                corpus,
                "AR (GNU)",
                &mp_ar,
                &ext_dir,
                FormatId::Ar,
                CodecId::Store,
                None,
                None,
                runs,
            )?);
            if env.tar_present
                && let Some(row) = bench_extract_only_tool(
                    corpus,
                    "AR (GNU)",
                    "tar.exe",
                    &mp_ar,
                    &ext_dir,
                    runs,
                    |arc, out| {
                        Command::new(&env.tar_exe)
                            .arg("-xf")
                            .arg(arc)
                            .arg("-C")
                            .arg(out)
                            .output()
                            .map(|o| o.status.success())
                            .unwrap_or(false)
                    },
                )?
            {
                rows.push(row);
            }
        }

        // 15. ISO (9660+Joliet), RAR5 (Stored), LZH (-lh0-) extract benchmarks on large_text (120 MiB)
        if corpus.name == "large_text" {
            let flat_files = read_flat_corpus_files(&corpus.dir)?;

            // Build deterministic ISO, RAR5, and LZH fixtures (not timed).
            let iso_fix = arc_dir.join("large_text_fixture.iso");
            build_iso_fixture(&flat_files, &iso_fix, corpus.raw_bytes)?;
            let rar_fix = arc_dir.join("large_text_fixture.rar");
            build_stored_rar5_fixture(&flat_files, &rar_fix)?;
            let lzh_fix = arc_dir.join("large_text_fixture.lzh");
            build_stored_lzh_fixture(&flat_files, &lzh_fix)?;

            for (scenario, fixture, ext_tag) in [
                ("ISO (9660+Joliet)", iso_fix.as_path(), "iso"),
                ("RAR5 (Stored)", rar_fix.as_path(), "rar"),
                ("LZH (-lh0-)", lzh_fix.as_path(), "lzh"),
            ] {
                if let Some(row) = bench_extract_only_tool(
                    corpus,
                    scenario,
                    "MetaPouch",
                    fixture,
                    &ext_dir,
                    runs,
                    |arc, out| {
                        FastArcEngine::extract(
                            arc,
                            out,
                            &ExtractOptions::default(),
                            &NoopProgress,
                            &CancelToken::new(),
                        )
                        .is_ok()
                    },
                )? {
                    rows.push(row);
                } else {
                    return Err(
                        format!("MetaPouch extract verification failed for {scenario}").into(),
                    );
                }

                if env.bz_present {
                    if let Some(row) = bench_extract_only_tool(
                        corpus,
                        scenario,
                        "Bandizip",
                        fixture,
                        &ext_dir,
                        runs,
                        |arc, out| {
                            Command::new(&env.bz_exe)
                                .args(["x", "-aoa", "-y"])
                                .arg(format!("-o:{}", out.display()))
                                .arg(arc)
                                .output()
                                .map(|o| o.status.success())
                                .unwrap_or(false)
                        },
                    )? {
                        compat_notes.push(format!(
                            "- `{}` {scenario} cross-compat: `bz.exe x fixture.{ext_tag}` SHA-256 = PASS",
                            corpus.name
                        ));
                        rows.push(row);
                    } else {
                        skipped_notes.push(format!(
                            "- `{}` `Bandizip` `{scenario}` extract: skipped — `bz.exe` probe failed or did not match manifest.",
                            corpus.name
                        ));
                    }
                }

                if env.tar_present {
                    if let Some(row) = bench_extract_only_tool(
                        corpus,
                        scenario,
                        "tar.exe",
                        fixture,
                        &ext_dir,
                        runs,
                        |arc, out| {
                            Command::new(&env.tar_exe)
                                .arg("-xf")
                                .arg(arc)
                                .arg("-C")
                                .arg(out)
                                .output()
                                .map(|o| o.status.success())
                                .unwrap_or(false)
                        },
                    )? {
                        compat_notes.push(format!(
                            "- `{}` {scenario} cross-compat (`tar.exe`): `tar.exe -xf fixture.{ext_tag}` SHA-256 = PASS",
                            corpus.name
                        ));
                        rows.push(row);
                    } else {
                        skipped_notes.push(format!(
                            "- `{}` `tar.exe` `{scenario}` extract: skipped — `tar.exe` probe failed or did not match manifest.",
                            corpus.name
                        ));
                    }
                }
            }
        }
    }

    let md = render_markdown(&rows, &compat_notes, &skipped_notes, &env);
    fs::write(&args.report, &md)?;
    println!("\nReport written to {}", args.report.display());
    println!("\n{md}");
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum TarMode {
    Gz { with_level: bool },
    Zip { with_level: bool },
    Zstd { with_level: bool },
}

impl TarMode {
    fn tag(self) -> &'static str {
        match self {
            Self::Gz { .. } => "tgz",
            Self::Zip { .. } => "zip",
            Self::Zstd { .. } => "tzst",
        }
    }
}

fn probe_env(
    bz_exe: &Path,
    tar_exe: &Path,
    probe_dir: &Path,
    runs: usize,
) -> Result<EnvInfo, Box<dyn std::error::Error>> {
    let logical_cpus = fastarc_core::resolve_threads(None);
    let cpu_summary = detect_cpu_summary(logical_cpus);
    let rustc_version =
        first_output_line("rustc", &["--version"]).unwrap_or_else(|| "unknown".to_owned());

    let bz_present = bz_exe.is_file();
    let (bz_version, bz_zip_aes_supported, bz_zipx_aes_supported) = if bz_present {
        probe_bz(bz_exe, probe_dir)
    } else {
        (None, false, false)
    };

    let tar_present = tar_exe.is_file();
    let (
        tar_version,
        tar_supports_zstd,
        tar_supports_gz_level,
        tar_supports_zip_level,
        tar_supports_zstd_level,
    ) = if tar_present {
        probe_tar(tar_exe, probe_dir)
    } else {
        (None, false, false, false, false)
    };

    let argon2_kdf_ms = measure_argon2_kdf(runs)?;

    Ok(EnvInfo {
        cpu_summary,
        logical_cpus,
        rustc_version,
        bz_exe: bz_exe.to_path_buf(),
        bz_present,
        bz_version,
        bz_zip_aes_supported,
        bz_zipx_aes_supported,
        tar_exe: tar_exe.to_path_buf(),
        tar_present,
        tar_version,
        tar_supports_zstd,
        tar_supports_gz_level,
        tar_supports_zip_level,
        tar_supports_zstd_level,
        argon2_kdf_ms,
    })
}

fn detect_cpu_summary(logical_cpus: usize) -> String {
    #[cfg(target_os = "windows")]
    {
        let cmd = "$c = Get-CimInstance Win32_Processor | Select-Object -First 1; if ($c) { \"$($c.Name.Trim()) ($($c.NumberOfCores)C/$($c.NumberOfLogicalProcessors)T)\" }";
        if let Some(line) = first_output_line("powershell", &["-NoProfile", "-Command", cmd]) {
            return line;
        }
    }
    format!("unknown ({logical_cpus} logical threads)")
}

fn first_output_line(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned)
}

fn probe_bz(bz_exe: &Path, probe_dir: &Path) -> (Option<String>, bool, bool) {
    let version = Command::new(bz_exe).output().ok().and_then(|out| {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        stdout
            .lines()
            .chain(stderr.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_owned)
    });

    let sample = probe_dir.join("probe.txt");
    if fs::write(
        &sample,
        b"metapouch probe payload for encryption detection\n",
    )
    .is_err()
    {
        return (version, false, false);
    }

    let zip_out = probe_dir.join("probe_enc.zip");
    let zip_aes = Command::new(bz_exe)
        .args([
            "c",
            "-fmt:zip",
            "-l:5",
            "-y",
            &format!("-p:{BENCH_PASSWORD}"),
        ])
        .arg(&zip_out)
        .arg(&sample)
        .output()
        .is_ok_and(|o| o.status.success())
        && zip_uses_winzip_aes(&zip_out);

    let zipx_out = probe_dir.join("probe_enc.zipx");
    let zipx_aes = Command::new(bz_exe)
        .args([
            "c",
            "-fmt:zipx",
            "-l:5",
            "-y",
            &format!("-p:{BENCH_PASSWORD}"),
        ])
        .arg(&zipx_out)
        .arg(&sample)
        .output()
        .is_ok_and(|o| o.status.success())
        && zip_uses_winzip_aes(&zipx_out);

    (version, zip_aes, zipx_aes)
}

fn zip_uses_winzip_aes(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Some(sig) = bytes.get(0..4) else {
        return false;
    };
    if sig != b"PK\x03\x04" {
        return false;
    }
    let (Some(method_bytes), Some(name_len_bytes), Some(extra_len_bytes)) =
        (bytes.get(8..10), bytes.get(26..28), bytes.get(28..30))
    else {
        return false;
    };
    let method = u16::from_le_bytes([method_bytes[0], method_bytes[1]]);
    if method != 99 {
        return false;
    }
    let name_len = usize::from(u16::from_le_bytes([name_len_bytes[0], name_len_bytes[1]]));
    let extra_len = usize::from(u16::from_le_bytes([extra_len_bytes[0], extra_len_bytes[1]]));
    let Some(extra_start) = 30usize.checked_add(name_len) else {
        return false;
    };
    let Some(extra_end) = extra_start.checked_add(extra_len) else {
        return false;
    };
    let Some(mut extra) = bytes.get(extra_start..extra_end) else {
        return false;
    };
    while let Some(hdr) = extra.get(0..4) {
        let tag = u16::from_le_bytes([hdr[0], hdr[1]]);
        let sz = usize::from(u16::from_le_bytes([hdr[2], hdr[3]]));
        let Some(next) = 4usize.checked_add(sz) else {
            return false;
        };
        if tag == 0x9901 && sz == 7 {
            return extra
                .get(4..11)
                .is_some_and(|d| d[2] == b'A' && d[3] == b'E' && d[4] == 3);
        }
        let Some(rest) = extra.get(next..) else {
            return false;
        };
        extra = rest;
    }
    false
}

fn probe_tar(tar_exe: &Path, probe_dir: &Path) -> (Option<String>, bool, bool, bool, bool) {
    let version = Command::new(tar_exe)
        .arg("--version")
        .output()
        .ok()
        .and_then(|out| {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            stdout
                .lines()
                .chain(stderr.lines())
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_owned)
        });

    let sample = probe_dir.join("probe.txt");
    if !sample.is_file()
        && fs::write(
            &sample,
            b"metapouch probe payload for tar capability check\n",
        )
        .is_err()
    {
        return (version, false, false, false, false);
    }

    let tar_gz_lvl = Command::new(tar_exe)
        .args(["-czf"])
        .arg(probe_dir.join("p.tar.gz"))
        .args(["--options", "gzip:compression-level=5", "-C"])
        .arg(probe_dir)
        .arg("probe.txt")
        .output()
        .is_ok_and(|o| o.status.success());

    let tar_zip_lvl = Command::new(tar_exe)
        .args(["-a", "-cf"])
        .arg(probe_dir.join("p.zip"))
        .args(["--options", "zip:compression-level=5", "-C"])
        .arg(probe_dir)
        .arg("probe.txt")
        .output()
        .is_ok_and(|o| o.status.success());

    let tar_zst_lvl = Command::new(tar_exe)
        .args(["--zstd", "--options", "zstd:compression-level=3", "-cf"])
        .arg(probe_dir.join("p_opt.tar.zst"))
        .args(["-C"])
        .arg(probe_dir)
        .arg("probe.txt")
        .output()
        .is_ok_and(|o| o.status.success());

    let tar_zst = tar_zst_lvl
        || Command::new(tar_exe)
            .args(["--zstd", "-cf"])
            .arg(probe_dir.join("p.tar.zst"))
            .args(["-C"])
            .arg(probe_dir)
            .arg("probe.txt")
            .output()
            .is_ok_and(|o| o.status.success());

    (version, tar_zst, tar_gz_lvl, tar_zip_lvl, tar_zst_lvl)
}

fn measure_argon2_kdf(runs: usize) -> Result<f64, Box<dyn std::error::Error>> {
    let creds = DecryptCredentials {
        password: Some(BENCH_PASSWORD.to_owned()),
        keyfile: None,
    };
    let params = MpchCryptoParams {
        cipher: CipherId::Aes256Gcm,
        mem_kib: ARGON2_MEM_KIB,
        time_cost: ARGON2_TIME_COST,
        lanes: ARGON2_LANES,
        salt: [0x5Au8; 32],
        nonce_prefix: [0xA5u8; 24],
        keyfile_used: false,
    };
    // Warmup
    let _keys = derive_mpch_keys(&creds, &params)?;
    median_ms(runs, || {
        let t = Instant::now();
        let _keys = derive_mpch_keys(&creds, &params)?;
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })
}

#[allow(clippy::too_many_arguments)]
fn bench_metapouch(
    corpus: &Corpus,
    scenario: &str,
    archive: &Path,
    ext_root: &Path,
    format: FormatId,
    codec: CodecId,
    level: Option<i32>,
    encryption: Option<&EncryptionConfig>,
    runs: usize,
) -> Result<BenchRow, Box<dyn std::error::Error>> {
    let opts = CompressOptions {
        format: Some(format),
        codec: Some(codec),
        level,
        encryption: encryption.cloned(),
        ..CompressOptions::default()
    };
    let ext_opts = ExtractOptions {
        credentials: encryption.map(|enc| DecryptCredentials {
            password: enc.password.clone(),
            keyfile: enc.keyfile.clone(),
        }),
        ..ExtractOptions::default()
    };
    let cancel = CancelToken::new();
    let inputs = vec![corpus.dir.clone()];

    // Warmup
    let _stats = FastArcEngine::compress(&inputs, archive, &opts, &NoopProgress, &cancel)?;
    let comp_ms = median_ms(runs, || {
        let t = Instant::now();
        let _stats = FastArcEngine::compress(&inputs, archive, &opts, &NoopProgress, &cancel)?;
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let arc_sz = fs::metadata(archive)?.len();

    let out_dir = ext_root.join(format!(
        "{}_mp_{}",
        corpus.name,
        scenario.replace([' ', '(', ')', '.', '-'], "_")
    ));
    let ext_ms = median_ms(runs, || {
        clean_dir(&out_dir)?;
        let t = Instant::now();
        let _stats = FastArcEngine::extract(archive, &out_dir, &ext_opts, &NoopProgress, &cancel)?;
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let verified = verify_tree(&out_dir, &corpus.manifest);
    clean_dir(&out_dir)?;

    let mb = corpus.raw_bytes as f64 / 1_048_576.0;
    let row = BenchRow {
        corpus: corpus.name.to_owned(),
        scenario: scenario.to_owned(),
        tool: "MetaPouch".to_owned(),
        comp_ms,
        comp_mbs: mb / (comp_ms / 1000.0),
        ext_ms,
        ext_mbs: mb / (ext_ms / 1000.0),
        archive_mb: arc_sz as f64 / 1_048_576.0,
        ratio_pct: (arc_sz as f64 / corpus.raw_bytes as f64) * 100.0,
        verified,
    };
    println!(
        "  [MetaPouch] {:<25} comp {:>7.1} ms ({:>7.1} MB/s) | ext {:>7.1} ms ({:>7.1} MB/s) | {:.1}% | ok={}",
        row.scenario,
        row.comp_ms,
        row.comp_mbs,
        row.ext_ms,
        row.ext_mbs,
        row.ratio_pct,
        row.verified
    );
    Ok(row)
}

#[allow(clippy::too_many_arguments)]
fn bench_bandizip(
    bz_exe: &Path,
    corpus: &Corpus,
    scenario: &str,
    archive: &Path,
    ext_root: &Path,
    fmt: &str,
    level: Option<i32>,
    password: Option<&str>,
    runs: usize,
) -> Result<BenchRow, Box<dyn std::error::Error>> {
    let lvl_arg = format!("-l:{}", level.unwrap_or(5));
    let fmt_arg = format!("-fmt:{fmt}");
    let pw_arg = password.map(|pw| format!("-p:{pw}"));

    let run_compress = || -> Result<f64, Box<dyn std::error::Error>> {
        if archive.exists() {
            fs::remove_file(archive)?;
        }
        let t = Instant::now();
        let mut cmd = Command::new(bz_exe);
        cmd.args(["c", &fmt_arg, &lvl_arg, "-r", "-y"]);
        if let Some(ref p) = pw_arg {
            cmd.arg(p);
        }
        let out = cmd.arg(archive).arg(&corpus.dir).output()?;
        if !out.status.success() {
            return Err(format!(
                "bz compress failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    };

    // Warmup
    let _warmup = run_compress()?;
    let comp_ms = median_ms(runs, run_compress)?;
    let arc_sz = fs::metadata(archive)?.len();

    let out_dir = ext_root.join(format!(
        "{}_bz_{}",
        corpus.name,
        scenario.replace([' ', '(', ')', '.', '-'], "_")
    ));
    let ext_ms = median_ms(runs, || {
        clean_dir(&out_dir)?;
        let t = Instant::now();
        let mut cmd = Command::new(bz_exe);
        cmd.args(["x", "-aoa", "-y"])
            .arg(format!("-o:{}", out_dir.display()));
        if let Some(ref p) = pw_arg {
            cmd.arg(p);
        }
        let out = cmd.arg(archive).output()?;
        if !out.status.success() {
            return Err(format!(
                "bz extract failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let verified = verify_tree(&out_dir, &corpus.manifest);
    clean_dir(&out_dir)?;

    let mb = corpus.raw_bytes as f64 / 1_048_576.0;
    let row = BenchRow {
        corpus: corpus.name.to_owned(),
        scenario: scenario.to_owned(),
        tool: "Bandizip".to_owned(),
        comp_ms,
        comp_mbs: mb / (comp_ms / 1000.0),
        ext_ms,
        ext_mbs: mb / (ext_ms / 1000.0),
        archive_mb: arc_sz as f64 / 1_048_576.0,
        ratio_pct: (arc_sz as f64 / corpus.raw_bytes as f64) * 100.0,
        verified,
    };
    println!(
        "  [Bandizip ] {:<25} comp {:>7.1} ms ({:>7.1} MB/s) | ext {:>7.1} ms ({:>7.1} MB/s) | {:.1}% | ok={}",
        row.scenario,
        row.comp_ms,
        row.comp_mbs,
        row.ext_ms,
        row.ext_mbs,
        row.ratio_pct,
        row.verified
    );
    Ok(row)
}

fn bench_tar(
    tar_exe: &Path,
    corpus: &Corpus,
    scenario: &str,
    archive: &Path,
    ext_root: &Path,
    mode: TarMode,
    runs: usize,
) -> Result<BenchRow, Box<dyn std::error::Error>> {
    let parent = corpus
        .dir
        .parent()
        .ok_or("corpus directory has no parent")?;
    let name = corpus
        .dir
        .file_name()
        .ok_or("corpus directory has no file name")?;

    let run_compress = || -> Result<f64, Box<dyn std::error::Error>> {
        if archive.exists() {
            fs::remove_file(archive)?;
        }
        let t = Instant::now();
        let mut cmd = Command::new(tar_exe);
        match mode {
            TarMode::Gz { with_level } => {
                cmd.args(["-czf"]).arg(archive);
                if with_level {
                    cmd.args(["--options", "gzip:compression-level=5"]);
                }
            }
            TarMode::Zip { with_level } => {
                cmd.args(["-a", "-cf"]).arg(archive);
                if with_level {
                    cmd.args(["--options", "zip:compression-level=5"]);
                }
            }
            TarMode::Zstd { with_level } => {
                cmd.arg("--zstd");
                if with_level {
                    cmd.args(["--options", "zstd:compression-level=3"]);
                }
                cmd.arg("-cf").arg(archive);
            }
        }
        let out = cmd.arg("-C").arg(parent).arg(name).output()?;
        if !out.status.success() {
            return Err(format!(
                "tar.exe compress failed ({}): {}",
                mode.tag(),
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    };

    // Warmup
    let _warmup = run_compress()?;
    let comp_ms = median_ms(runs, run_compress)?;
    let arc_sz = fs::metadata(archive)?.len();

    let out_dir = ext_root.join(format!("{}_tar_{}", corpus.name, mode.tag()));
    let ext_ms = median_ms(runs, || {
        clean_dir(&out_dir)?;
        let t = Instant::now();
        let mut cmd = Command::new(tar_exe);
        match mode {
            TarMode::Gz { .. } => {
                cmd.arg("-xzf").arg(archive);
            }
            TarMode::Zip { .. } => {
                cmd.arg("-xf").arg(archive);
            }
            TarMode::Zstd { .. } => {
                cmd.args(["--zstd", "-xf"]).arg(archive);
            }
        }
        let out = cmd.arg("-C").arg(&out_dir).output()?;
        if !out.status.success() {
            return Err(format!(
                "tar.exe extract failed ({}): {}",
                mode.tag(),
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let verified = verify_tree(&out_dir, &corpus.manifest);
    clean_dir(&out_dir)?;

    let mb = corpus.raw_bytes as f64 / 1_048_576.0;
    let row = BenchRow {
        corpus: corpus.name.to_owned(),
        scenario: scenario.to_owned(),
        tool: "tar.exe".to_owned(),
        comp_ms,
        comp_mbs: mb / (comp_ms / 1000.0),
        ext_ms,
        ext_mbs: mb / (ext_ms / 1000.0),
        archive_mb: arc_sz as f64 / 1_048_576.0,
        ratio_pct: (arc_sz as f64 / corpus.raw_bytes as f64) * 100.0,
        verified,
    };
    println!(
        "  [tar.exe  ] {:<25} comp {:>7.1} ms ({:>7.1} MB/s) | ext {:>7.1} ms ({:>7.1} MB/s) | {:.1}% | ok={}",
        row.scenario,
        row.comp_ms,
        row.comp_mbs,
        row.ext_ms,
        row.ext_mbs,
        row.ratio_pct,
        row.verified
    );
    Ok(row)
}

fn median_ms(
    runs: usize,
    mut f: impl FnMut() -> Result<f64, Box<dyn std::error::Error>>,
) -> Result<f64, Box<dyn std::error::Error>> {
    let mut times = Vec::with_capacity(runs);
    for _ in 0..runs {
        times.push(f()?);
    }
    times.sort_by(f64::total_cmp);
    Ok(times[times.len() / 2])
}

fn render_markdown(
    rows: &[BenchRow],
    compat: &[String],
    skipped: &[String],
    env: &EnvInfo,
) -> String {
    let mut md = String::new();
    md.push_str("# MetaPouch vs Bandizip (`bz.exe`) vs Windows `tar.exe` Benchmark Report\n\n");
    md.push_str("## Environment\n\n");
    md.push_str(&format!("- CPU: `{}`\n", env.cpu_summary));
    md.push_str(&format!("- Logical CPUs: {}\n", env.logical_cpus));
    md.push_str(&format!("- Rust compiler: `{}`\n", env.rustc_version));
    md.push_str(&format!(
        "- Bandizip CLI: `{}` (detected: {}, version: `{}`)\n",
        env.bz_exe.display(),
        env.bz_present,
        env.bz_version.as_deref().unwrap_or("n/a")
    ));
    md.push_str(&format!(
        "- Windows `tar.exe`: `{}` (detected: {}, version: `{}`, `--zstd`: {})\n",
        env.tar_exe.display(),
        env.tar_present,
        env.tar_version.as_deref().unwrap_or("n/a"),
        env.tar_supports_zstd
    ));
    md.push_str(&format!(
        "- Standalone Argon2id KDF cost (`mem_kib={ARGON2_MEM_KIB}`, `time_cost={ARGON2_TIME_COST}`, `lanes={ARGON2_LANES}`): **{:.1} ms** median per derive (fixed per-archive overhead on both encrypt and decrypt for `.mpch`)\n",
        env.argon2_kdf_ms
    ));
    md.push_str("- Metric: Median of repeated runs (MiB/s computed on raw input size; higher is faster). CLI binary: `metapouch.exe` (bench harness: `fastarc-bench.exe`).\n\n");

    md.push_str("## Results\n\n");
    md.push_str("| Corpus | Scenario | Tool | Comp ms | Comp MiB/s | Ext ms | Ext MiB/s | Size MiB | Ratio % | SHA-256 |\n");
    md.push_str("|---|---|---|---:|---:|---:|---:|---:|---:|---|\n");
    for r in rows {
        let comp_ms = if r.comp_ms > 0.0 {
            format!("{:.1}", r.comp_ms)
        } else {
            "-".to_owned()
        };
        let comp_mbs = if r.comp_mbs > 0.0 {
            format!("{:.1}", r.comp_mbs)
        } else {
            "-".to_owned()
        };
        md.push_str(&format!(
            "| `{}` | {} | **{}** | {} | {} | {:.1} | {:.1} | {:.2} | {:.1}% | {} |\n",
            r.corpus,
            r.scenario,
            r.tool,
            comp_ms,
            comp_mbs,
            r.ext_ms,
            r.ext_mbs,
            r.archive_mb,
            r.ratio_pct,
            pass_str(r.verified)
        ));
    }

    append_speedup_section(&mut md, rows, "Bandizip");
    append_speedup_section(&mut md, rows, "tar.exe");

    if !skipped.is_empty() {
        md.push_str("\n## Capability Notes & Skipped Scenarios\n\n");
        for s in skipped {
            md.push_str(s);
            md.push('\n');
        }
    }

    if !compat.is_empty() {
        md.push_str("\n## Cross-Compatibility Verification\n\n");
        for c in compat {
            md.push_str(c);
            md.push('\n');
        }
    }

    md.push_str("\n## Methodology Notes\n\n");
    md.push_str(&format!(
        "- Encrypted `.mpch` scenarios (`AES-256-GCM`, `XChaCha20-Poly1305`) include a full Argon2id key derivation (`{ARGON2_MEM_KIB} KiB`, `t={ARGON2_TIME_COST}`, `p={ARGON2_LANES}`, ~{:.1} ms) on every compress and extract call. On smaller or very fast corpora (e.g., `many_small`), KDF latency dominates total wall-clock time relative to payload compression.\n",
        env.argon2_kdf_ms
    ));
    md.push_str("- `ZIP (WinZip AES-256)` uses WinZip AE-2 with PBKDF2-HMAC-SHA1 (1,000 rounds) + AES-256-CTR + HMAC-SHA1-80, keeping overhead minimal compared to Argon2id while maintaining broad archiver compatibility.\n");
    md.push_str("- `MetaPouch` verification uses SHA-256 tree comparison across all extracted files against the source corpus manifest.\n");
    md.push_str("- `ISO (9660+Joliet)`, `RAR5 (Stored)`, and `LZH (-lh0-)` measure extraction throughput on deterministic 120 MiB fixtures generated from `large_text` (RAR write is proprietary; ISO and LZH are extract-only in MetaPouch).\n");
    md.push_str("- `AR (GNU)` is a flat-filename container (Unix `ar` spec uses `/` as the GNU name-table terminator); tested on `large_text` (3 flat files) only, and MetaPouch rejects duplicate basenames when archiving subdirectories.\n");
    md
}

fn bench_extract_only_tool(
    corpus: &Corpus,
    scenario: &str,
    tool: &str,
    archive: &Path,
    ext_root: &Path,
    runs: usize,
    mut extract_fn: impl FnMut(&Path, &Path) -> bool,
) -> Result<Option<BenchRow>, Box<dyn std::error::Error>> {
    let out_dir = ext_root.join(format!(
        "{}_{}_{}",
        corpus.name,
        tool.replace('.', "_").to_ascii_lowercase(),
        scenario.replace([' ', '(', ')', '.', '-', '+'], "_")
    ));
    clean_dir(&out_dir)?;
    if !extract_fn(archive, &out_dir) || !verify_tree(&out_dir, &corpus.manifest) {
        clean_dir(&out_dir)?;
        return Ok(None);
    }

    let ext_ms = median_ms(runs, || {
        clean_dir(&out_dir)?;
        let t = Instant::now();
        if !extract_fn(archive, &out_dir) {
            return Err(format!("{tool} extract failed on {scenario}").into());
        }
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let verified = verify_tree(&out_dir, &corpus.manifest);
    clean_dir(&out_dir)?;

    let arc_sz = fs::metadata(archive)?.len();
    let mb = corpus.raw_bytes as f64 / 1_048_576.0;
    let row = BenchRow {
        corpus: corpus.name.to_owned(),
        scenario: scenario.to_owned(),
        tool: tool.to_owned(),
        comp_ms: 0.0,
        comp_mbs: 0.0,
        ext_ms,
        ext_mbs: mb / (ext_ms / 1000.0),
        archive_mb: arc_sz as f64 / 1_048_576.0,
        ratio_pct: (arc_sz as f64 / corpus.raw_bytes as f64) * 100.0,
        verified,
    };
    println!(
        "  [{:<9}] {:<25} comp       - (      - MB/s) | ext {:>7.1} ms ({:>7.1} MB/s) | {:.1}% | ok={}",
        row.tool, row.scenario, row.ext_ms, row.ext_mbs, row.ratio_pct, row.verified
    );
    Ok(Some(row))
}

type FlatFile = (String, Vec<u8>);

fn read_flat_corpus_files(dir: &Path) -> Result<Vec<FlatFile>, Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let bytes = fs::read(entry.path())?;
            files.push((name, bytes));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn build_iso_fixture(
    files: &[(String, Vec<u8>)],
    out_path: &Path,
    raw_bytes: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    use hadris_iso::joliet::JolietLevel;
    use hadris_iso::read::PathSeparator;
    use hadris_iso::write::options::{CreationFeatures, IsoFormatOptions};
    use hadris_iso::write::{File as IsoFile, InputFiles, IsoImageWriter};
    use std::io::Cursor;
    use std::sync::Arc;

    let input_files = InputFiles {
        path_separator: PathSeparator::ForwardSlash,
        files: files
            .iter()
            .map(|(name, bytes)| IsoFile::File {
                name: Arc::new(name.clone()),
                contents: bytes.clone(),
            })
            .collect(),
    };
    let options = IsoFormatOptions {
        volume_name: "METAPOUCH".to_owned(),
        system_id: None,
        volume_set_id: None,
        publisher_id: None,
        preparer_id: None,
        application_id: None,
        sector_size: 2048,
        path_separator: PathSeparator::ForwardSlash,
        features: CreationFeatures {
            joliet: Some(JolietLevel::Level3),
            ..CreationFeatures::default()
        },
        strict_charset: false,
    };
    let cap = (raw_bytes as usize).saturating_add(8 * 1024 * 1024);
    let mut buf = Cursor::new(vec![0u8; cap]);
    IsoImageWriter::create(&mut buf, input_files, options)?;
    fs::write(out_path, buf.into_inner())?;
    Ok(())
}

fn push_rar5_vint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn build_rar5_block(hdr_type: u64, flags: u64, body: &[u8], data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    push_rar5_vint(&mut payload, hdr_type);
    push_rar5_vint(&mut payload, flags);
    if (flags & 0x0002) != 0 {
        push_rar5_vint(&mut payload, data.len() as u64);
    }
    payload.extend_from_slice(body);

    let mut framed = Vec::new();
    push_rar5_vint(&mut framed, payload.len() as u64);
    framed.extend_from_slice(&payload);
    let crc = crc32fast::hash(&framed);

    let mut block = Vec::with_capacity(4 + framed.len() + data.len());
    block.extend_from_slice(&crc.to_le_bytes());
    block.extend_from_slice(&framed);
    block.extend_from_slice(data);
    block
}

fn build_stored_rar5_fixture(
    files: &[(String, Vec<u8>)],
    out_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut out = b"Rar!\x1A\x07\x01\x00".to_vec();
    out.extend_from_slice(&build_rar5_block(1, 0, &[0x00], &[]));
    for (name, data) in files {
        let mut body = Vec::new();
        push_rar5_vint(&mut body, 0x0004);
        push_rar5_vint(&mut body, data.len() as u64);
        push_rar5_vint(&mut body, 0x20);
        body.extend_from_slice(&crc32fast::hash(data).to_le_bytes());
        push_rar5_vint(&mut body, 0);
        push_rar5_vint(&mut body, 0);
        push_rar5_vint(&mut body, name.len() as u64);
        body.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&build_rar5_block(2, 0x0002, &body, data));
    }
    out.extend_from_slice(&build_rar5_block(5, 0, &[0x00], &[]));
    fs::write(out_path, out)?;
    Ok(())
}

fn lzh_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= u16::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

fn build_stored_lzh_fixture(
    files: &[(String, Vec<u8>)],
    out_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    for (name, data) in files {
        let name_bytes = name.as_bytes();
        let mut hdr = Vec::new();
        hdr.extend_from_slice(b"-lh0-");
        hdr.extend_from_slice(&(data.len() as u32).to_le_bytes());
        hdr.extend_from_slice(&(data.len() as u32).to_le_bytes());
        hdr.extend_from_slice(&0x5821_0000u32.to_le_bytes());
        hdr.push(0x20);
        hdr.push(0x00);
        hdr.push(name_bytes.len() as u8);
        hdr.extend_from_slice(name_bytes);
        hdr.extend_from_slice(&lzh_crc16(data).to_le_bytes());

        let sum: u8 = hdr.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        out.push(hdr.len() as u8);
        out.push(sum);
        out.extend_from_slice(&hdr);
        out.extend_from_slice(data);
    }
    out.push(0);
    fs::write(out_path, out)?;
    Ok(())
}

fn append_speedup_section(md: &mut String, rows: &[BenchRow], opponent: &str) {
    let mut speedups = Vec::new();
    for r in rows.iter().filter(|x| x.tool == "MetaPouch") {
        if let Some(op) = rows
            .iter()
            .find(|x| x.tool == opponent && x.corpus == r.corpus && x.scenario == r.scenario)
        {
            let c_ratio = if op.comp_mbs > 0.0 && r.comp_mbs > 0.0 {
                format!("{:.2}×", r.comp_mbs / op.comp_mbs)
            } else {
                "-".to_owned()
            };
            let e_ratio = if op.ext_mbs > 0.0 {
                format!("{:.2}×", r.ext_mbs / op.ext_mbs)
            } else {
                "-".to_owned()
            };
            speedups.push(format!(
                "- `{}` **{}**: Compress **{}**, Extract **{}** vs {opponent}",
                r.corpus, r.scenario, c_ratio, e_ratio
            ));
        }
    }
    if !speedups.is_empty() {
        md.push_str(&format!(
            "\n## Head-to-Head Speedup (`MetaPouch / {opponent}`)\n\n"
        ));
        for s in speedups {
            md.push_str(&s);
            md.push('\n');
        }
    }
}

fn pass_str(ok: bool) -> &'static str {
    if ok { "PASS" } else { "FAIL" }
}

fn clean_dir(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if path.exists() {
        fs::remove_dir_all(path)?;
    }
    fs::create_dir_all(path)?;
    Ok(())
}

fn build_manifest(root: &Path) -> Result<ManifestSummary, Box<dyn std::error::Error>> {
    let mut map = BTreeMap::new();
    let mut total = 0u64;
    for dent in WalkDir::new(root).sort_by_file_name() {
        let dent = dent?;
        if !dent.file_type().is_file() {
            continue;
        }
        let rel = dent
            .path()
            .strip_prefix(root)?
            .to_string_lossy()
            .replace('\\', "/");
        let (sz, digest) = sha256_file(dent.path())?;
        total += sz;
        map.insert(rel, digest);
    }
    let count = map.len();
    Ok((total, count, map))
}

fn verify_tree(extracted_root: &Path, expected: &BTreeMap<String, String>) -> bool {
    let mut found = BTreeMap::new();
    for dent in WalkDir::new(extracted_root)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !dent.file_type().is_file() {
            continue;
        }
        let rel = match dent.path().strip_prefix(extracted_root) {
            Ok(p) => p.to_string_lossy().replace('\\', "/"),
            Err(_) => return false,
        };
        // Strip leading corpus directory name only when needed (keeps root-level ISO/RAR/LZH intact).
        let key = if expected.contains_key(&rel) {
            rel
        } else if let Some((_, rest)) = rel.split_once('/') {
            rest.to_owned()
        } else {
            rel
        };
        if let Ok((_, digest)) = sha256_file(dent.path()) {
            found.insert(key, digest);
        } else {
            return false;
        }
    }
    if found.len() != expected.len() {
        return false;
    }
    expected.iter().all(|(k, v)| found.get(k) == Some(v))
}

fn sha256_file(path: &Path) -> Result<(u64, String), Box<dyn std::error::Error>> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        h.update(&buf[..n]);
    }
    let digest = h.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok((total, hex))
}

/// Simple deterministic xorshift64 PRNG (zero extra dependency).
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn fill_random(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let v = self.next_u64().to_le_bytes();
            chunk.copy_from_slice(&v[..chunk.len()]);
        }
    }
}

fn gen_text_payload(rng: &mut Rng, size: usize) -> Vec<u8> {
    let templates = [
        "{\"ts\":\"2026-12-27T10:45:00Z\",\"level\":\"INFO\",\"module\":\"chamber.ctrl\",\"pressure_mtorr\":14.28,\"temp_c\":321.5,\"msg\":\"stabilized recipe step\"}\n",
        "fn process_frame(ctx: &mut RenderCtx, meshlet_id: u32, lod: u8) -> Result<(), EngineError> { ctx.submit_draw(meshlet_id, lod) }\n",
        "2026-12-27 10:45:01.123 [WARN] scheduler::worker-04 latency=4.12ms queue_depth=17 target=archive_zstd\n",
        "{\"entry\":\"assets/meshes/knight_lod0.nmesh\",\"codec\":\"zstd\",\"aligned_4k\":true,\"checksum\":\"blake3\"}\n",
    ];
    let mut out = Vec::with_capacity(size + 256);
    while out.len() < size {
        let idx = (rng.next_u64() as usize) % templates.len();
        out.extend_from_slice(templates[idx].as_bytes());
        if (rng.next_u64() & 0xF) == 0 {
            out.extend_from_slice(format!("seq={:08x}\n", rng.next_u64() as u32).as_bytes());
        }
    }
    out.truncate(size);
    out
}

fn gen_large_text(root: &Path) -> Result<Corpus, Box<dyn std::error::Error>> {
    let dir = root.join("large_text");
    clean_dir(&dir)?;
    let mut rng = Rng(0xDEAD_BEEF_CAFE_0001);
    for i in 0..3 {
        let mut f = File::create(dir.join(format!("telemetry_dump_{i}.jsonl")))?;
        f.write_all(&gen_text_payload(&mut rng, 40 * 1024 * 1024))?;
    }
    let (raw_bytes, file_count, manifest) = build_manifest(&dir)?;
    Ok(Corpus {
        name: "large_text",
        dir,
        raw_bytes,
        file_count,
        manifest,
    })
}

fn gen_many_small(root: &Path) -> Result<Corpus, Box<dyn std::error::Error>> {
    let dir = root.join("many_small");
    clean_dir(&dir)?;
    let mut rng = Rng(0xBEEF_CAFE_1234_5678);
    for d in 0..50 {
        let sub = dir.join(format!("pkg_{d:02}")).join("src");
        fs::create_dir_all(&sub)?;
        for f_idx in 0..100 {
            let sz = 2048 + ((rng.next_u64() as usize) % 14_336);
            let mut f = File::create(sub.join(format!("module_{f_idx:03}.rs")))?;
            f.write_all(&gen_text_payload(&mut rng, sz))?;
        }
    }
    let (raw_bytes, file_count, manifest) = build_manifest(&dir)?;
    Ok(Corpus {
        name: "many_small",
        dir,
        raw_bytes,
        file_count,
        manifest,
    })
}

fn gen_mixed_media(root: &Path) -> Result<Corpus, Box<dyn std::error::Error>> {
    let dir = root.join("mixed_media");
    clean_dir(&dir)?;
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    fs::create_dir_all(dir.join("assets"))?;
    fs::create_dir_all(dir.join("logs"))?;
    for i in 0..5 {
        let mut f = File::create(dir.join("logs").join(format!("app_{i}.log")))?;
        f.write_all(&gen_text_payload(&mut rng, 10 * 1024 * 1024))?;
    }
    for i in 0..5 {
        let mut buf = vec![0u8; 10 * 1024 * 1024];
        rng.fill_random(&mut buf);
        let ext = if i % 2 == 0 { "ktx2" } else { "png" };
        let mut f = File::create(dir.join("assets").join(format!("texture_{i}.{ext}")))?;
        f.write_all(&buf)?;
    }
    let (raw_bytes, file_count, manifest) = build_manifest(&dir)?;
    Ok(Corpus {
        name: "mixed_media",
        dir,
        raw_bytes,
        file_count,
        manifest,
    })
}
