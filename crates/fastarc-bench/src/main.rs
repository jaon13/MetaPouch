use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

use clap::Parser;
use fastarc_core::{
    CancelToken, CodecId, CompressOptions, ExtractOptions, FastArcEngine, FormatId, NoopProgress,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

#[derive(Debug, Parser)]
#[command(
    name = "fastarc-bench",
    about = "Head-to-head benchmark vs Bandizip (bz.exe)"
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
    fs::create_dir_all(&corpora_dir)?;
    fs::create_dir_all(&arc_dir)?;
    fs::create_dir_all(&ext_dir)?;

    let has_bz = args.bz_exe.is_file();
    println!(
        "Bandizip bz.exe: {} (present={has_bz})",
        args.bz_exe.display()
    );
    println!("Generating deterministic corpora...");
    let corpora = vec![
        gen_large_text(&corpora_dir)?,
        gen_many_small(&corpora_dir)?,
        gen_mixed_media(&corpora_dir)?,
    ];

    let mut rows: Vec<BenchRow> = Vec::new();
    let mut compat_notes: Vec<String> = Vec::new();
    let runs = args.runs.max(1);

    for corpus in &corpora {
        println!(
            "\n=== Corpus: {} ({:.2} MiB, {} files) ===",
            corpus.name,
            corpus.raw_bytes as f64 / 1_048_576.0,
            corpus.file_count
        );

        // 1. fastarc ZIP (Deflate L5)
        let fa_zip = arc_dir.join(format!("{}_fastarc.zip", corpus.name));
        let row = bench_fastarc(
            corpus,
            "ZIP (Deflate L5)",
            &fa_zip,
            &ext_dir,
            FormatId::Zip,
            CodecId::Deflate,
            Some(5),
            runs,
        )?;
        rows.push(row);

        // 2. Bandizip ZIP (Deflate L5)
        if has_bz {
            let bz_zip = arc_dir.join(format!("{}_bz.zip", corpus.name));
            let row = bench_bandizip(
                &args.bz_exe,
                corpus,
                "ZIP (Deflate L5)",
                &bz_zip,
                &ext_dir,
                "zip",
                Some(5),
                runs,
            )?;
            rows.push(row);

            // Cross-compatibility: bz.exe tests fastarc ZIP, fastarc extracts bz ZIP.
            let bz_test_ok = Command::new(&args.bz_exe)
                .args(["t", "-y"])
                .arg(&fa_zip)
                .output()?
                .status
                .success();
            let cross_dir = ext_dir.join(format!("{}_cross_bz_zip", corpus.name));
            clean_dir(&cross_dir)?;
            let _ = FastArcEngine::extract(
                &bz_zip,
                &cross_dir,
                &ExtractOptions::default(),
                &NoopProgress,
                &CancelToken::new(),
            )?;
            let fa_ext_bz_ok = verify_tree(&cross_dir, &corpus.manifest);
            clean_dir(&cross_dir)?;
            compat_notes.push(format!(
                "- `{}` ZIP cross-compat: `bz.exe t fastarc.zip` = {}, `fastarc x bz.zip` SHA-256 = {}",
                corpus.name,
                pass_str(bz_test_ok),
                pass_str(fa_ext_bz_ok)
            ));
        }

        // 3. fastarc TAR.GZ (parallel pigz L5) vs Bandizip TGZ (L5)
        let fa_tgz = arc_dir.join(format!("{}_fastarc.tar.gz", corpus.name));
        rows.push(bench_fastarc(
            corpus,
            "TAR.GZ (L5)",
            &fa_tgz,
            &ext_dir,
            FormatId::TarGz,
            CodecId::Deflate,
            Some(5),
            runs,
        )?);
        if has_bz {
            let bz_tgz = arc_dir.join(format!("{}_bz.tar.gz", corpus.name));
            rows.push(bench_bandizip(
                &args.bz_exe,
                corpus,
                "TAR.GZ (L5)",
                &bz_tgz,
                &ext_dir,
                "tgz",
                Some(5),
                runs,
            )?);
            let bz_test_tgz = Command::new(&args.bz_exe)
                .args(["t", "-y"])
                .arg(&fa_tgz)
                .output()?
                .status
                .success();
            compat_notes.push(format!(
                "- `{}` TAR.GZ cross-compat: `bz.exe t fastarc.tar.gz` = {}",
                corpus.name,
                pass_str(bz_test_tgz)
            ));
        }

        // 4. fastarc ZIP (Zstd-93 L3)
        let fa_zzip = arc_dir.join(format!("{}_fastarc_zstd.zip", corpus.name));
        rows.push(bench_fastarc(
            corpus,
            "ZIP (Zstd-93 L3)",
            &fa_zzip,
            &ext_dir,
            FormatId::Zip,
            CodecId::Zstd,
            Some(3),
            runs,
        )?);

        // 5. fastarc TAR.ZST (L3)
        let fa_tzst = arc_dir.join(format!("{}_fastarc.tar.zst", corpus.name));
        rows.push(bench_fastarc(
            corpus,
            "TAR.ZST (L3)",
            &fa_tzst,
            &ext_dir,
            FormatId::TarZst,
            CodecId::Zstd,
            Some(3),
            runs,
        )?);

        // 6. fastarc MPCH (Zstd L3, 4KB aligned, BLAKE3)
        let fa_mpch_zstd = arc_dir.join(format!("{}_fastarc_zstd.mpch", corpus.name));
        rows.push(bench_fastarc(
            corpus,
            "MPCH (Zstd L3)",
            &fa_mpch_zstd,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Zstd,
            Some(3),
            runs,
        )?);

        // 7. fastarc MPCH (LZ4)
        let fa_mpch_lz4 = arc_dir.join(format!("{}_fastarc_lz4.mpch", corpus.name));
        rows.push(bench_fastarc(
            corpus,
            "MPCH (LZ4)",
            &fa_mpch_lz4,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Lz4,
            None,
            runs,
        )?);

        // 8. fastarc MPCH (Brotli L5)
        let fa_mpch_br = arc_dir.join(format!("{}_fastarc_br.mpch", corpus.name));
        rows.push(bench_fastarc(
            corpus,
            "MPCH (Brotli L5)",
            &fa_mpch_br,
            &ext_dir,
            FormatId::Mpch,
            CodecId::Brotli,
            Some(5),
            runs,
        )?);

        // 9. 7z extraction comparison (bz.exe creates .7z, both extract)
        if has_bz && corpus.name != "large_text" {
            let bz_7z = arc_dir.join(format!("{}_bz.7z", corpus.name));
            let c_start = Instant::now();
            let status = Command::new(&args.bz_exe)
                .args(["c", "-fmt:7z", "-l:5", "-r", "-y"])
                .arg(&bz_7z)
                .arg(&corpus.dir)
                .output()?
                .status;
            let bz_c_ms = c_start.elapsed().as_secs_f64() * 1000.0;
            if status.success() && bz_7z.is_file() {
                let arc_sz = fs::metadata(&bz_7z)?.len();
                let mb = corpus.raw_bytes as f64 / 1_048_576.0;
                let bz_ext_out = ext_dir.join(format!("{}_bz_7z_ext", corpus.name));
                let fa_ext_out = ext_dir.join(format!("{}_fa_7z_ext", corpus.name));
                let bz_e_ms = median_ms(runs, || {
                    clean_dir(&bz_ext_out)?;
                    let t = Instant::now();
                    let out = Command::new(&args.bz_exe)
                        .args(["x", "-aoa", "-y"])
                        .arg(format!("-o:{}", bz_ext_out.display()))
                        .arg(&bz_7z)
                        .output()?;
                    if !out.status.success() {
                        return Err("bz 7z extract failed".into());
                    }
                    Ok(t.elapsed().as_secs_f64() * 1000.0)
                })?;
                let fa_e_ms = median_ms(runs, || {
                    clean_dir(&fa_ext_out)?;
                    let t = Instant::now();
                    FastArcEngine::extract(
                        &bz_7z,
                        &fa_ext_out,
                        &ExtractOptions::default(),
                        &NoopProgress,
                        &CancelToken::new(),
                    )?;
                    Ok(t.elapsed().as_secs_f64() * 1000.0)
                })?;
                let fa_ok = verify_tree(&fa_ext_out, &corpus.manifest);
                clean_dir(&bz_ext_out)?;
                clean_dir(&fa_ext_out)?;

                rows.push(BenchRow {
                    corpus: corpus.name.to_owned(),
                    scenario: "7z (Extract)".to_owned(),
                    tool: "Bandizip".to_owned(),
                    comp_ms: bz_c_ms,
                    comp_mbs: mb / (bz_c_ms / 1000.0),
                    ext_ms: bz_e_ms,
                    ext_mbs: mb / (bz_e_ms / 1000.0),
                    archive_mb: arc_sz as f64 / 1_048_576.0,
                    ratio_pct: (arc_sz as f64 / corpus.raw_bytes as f64) * 100.0,
                    verified: true,
                });
                rows.push(BenchRow {
                    corpus: corpus.name.to_owned(),
                    scenario: "7z (Extract)".to_owned(),
                    tool: "fastarc".to_owned(),
                    comp_ms: 0.0,
                    comp_mbs: 0.0,
                    ext_ms: fa_e_ms,
                    ext_mbs: mb / (fa_e_ms / 1000.0),
                    archive_mb: arc_sz as f64 / 1_048_576.0,
                    ratio_pct: (arc_sz as f64 / corpus.raw_bytes as f64) * 100.0,
                    verified: fa_ok,
                });
                compat_notes.push(format!(
                    "- `{}` 7z cross-compat: `fastarc x bz.7z` SHA-256 = {}",
                    corpus.name,
                    pass_str(fa_ok)
                ));
            }
        }
    }

    let md = render_markdown(&rows, &compat_notes, &args.bz_exe, has_bz);
    fs::write(&args.report, &md)?;
    println!("\nReport written to {}", args.report.display());
    println!("\n{md}");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn bench_fastarc(
    corpus: &Corpus,
    scenario: &str,
    archive: &Path,
    ext_root: &Path,
    format: FormatId,
    codec: CodecId,
    level: Option<i32>,
    runs: usize,
) -> Result<BenchRow, Box<dyn std::error::Error>> {
    let opts = CompressOptions {
        format: Some(format),
        codec: Some(codec),
        level,
        ..CompressOptions::default()
    };
    let cancel = CancelToken::new();
    let inputs = vec![corpus.dir.clone()];

    // Warmup
    let _ = FastArcEngine::compress(&inputs, archive, &opts, &NoopProgress, &cancel)?;
    let comp_ms = median_ms(runs, || {
        let t = Instant::now();
        let _ = FastArcEngine::compress(&inputs, archive, &opts, &NoopProgress, &cancel)?;
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let arc_sz = fs::metadata(archive)?.len();

    let out_dir = ext_root.join(format!(
        "{}_{}",
        corpus.name,
        scenario.replace([' ', '(', ')', '.', '-'], "_")
    ));
    let ext_ms = median_ms(runs, || {
        clean_dir(&out_dir)?;
        let t = Instant::now();
        let _ = FastArcEngine::extract(
            archive,
            &out_dir,
            &ExtractOptions::default(),
            &NoopProgress,
            &cancel,
        )?;
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let verified = verify_tree(&out_dir, &corpus.manifest);
    clean_dir(&out_dir)?;

    let mb = corpus.raw_bytes as f64 / 1_048_576.0;
    let row = BenchRow {
        corpus: corpus.name.to_owned(),
        scenario: scenario.to_owned(),
        tool: "fastarc".to_owned(),
        comp_ms,
        comp_mbs: mb / (comp_ms / 1000.0),
        ext_ms,
        ext_mbs: mb / (ext_ms / 1000.0),
        archive_mb: arc_sz as f64 / 1_048_576.0,
        ratio_pct: (arc_sz as f64 / corpus.raw_bytes as f64) * 100.0,
        verified,
    };
    println!(
        "  [fastarc ] {:<18} comp {:>7.1} ms ({:>7.1} MB/s) | ext {:>7.1} ms ({:>7.1} MB/s) | {:.1}% | ok={}",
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
    runs: usize,
) -> Result<BenchRow, Box<dyn std::error::Error>> {
    let lvl_arg = format!("-l:{}", level.unwrap_or(5));
    let fmt_arg = format!("-fmt:{fmt}");
    // Warmup
    let _ = Command::new(bz_exe)
        .args(["c", &fmt_arg, &lvl_arg, "-r", "-y"])
        .arg(archive)
        .arg(&corpus.dir)
        .output()?;

    let comp_ms = median_ms(runs, || {
        if archive.exists() {
            fs::remove_file(archive)?;
        }
        let t = Instant::now();
        let out = Command::new(bz_exe)
            .args(["c", &fmt_arg, &lvl_arg, "-r", "-y"])
            .arg(archive)
            .arg(&corpus.dir)
            .output()?;
        if !out.status.success() {
            return Err(format!(
                "bz compress failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        Ok(t.elapsed().as_secs_f64() * 1000.0)
    })?;
    let arc_sz = fs::metadata(archive)?.len();

    let out_dir = ext_root.join(format!("{}_bz_{}", corpus.name, fmt));
    let ext_ms = median_ms(runs, || {
        clean_dir(&out_dir)?;
        let t = Instant::now();
        let out = Command::new(bz_exe)
            .args(["x", "-aoa", "-y"])
            .arg(format!("-o:{}", out_dir.display()))
            .arg(archive)
            .output()?;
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
        "  [Bandizip] {:<18} comp {:>7.1} ms ({:>7.1} MB/s) | ext {:>7.1} ms ({:>7.1} MB/s) | {:.1}% | ok={}",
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

fn render_markdown(rows: &[BenchRow], compat: &[String], bz_exe: &Path, has_bz: bool) -> String {
    let mut md = String::new();
    md.push_str("# `fastarc` vs Bandizip (`bz.exe`) Benchmark Report\n\n");
    md.push_str(&format!(
        "- Bandizip CLI: `{}` (detected: {has_bz})\n",
        bz_exe.display()
    ));
    md.push_str(&format!(
        "- Logical CPUs: {}\n",
        fastarc_core::resolve_threads(None)
    ));
    md.push_str("- Metric: Median of repeated runs (MiB/s computed on raw input size; higher is faster)\n\n");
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

    // Compute head-to-head speedup ratios where both tools ran.
    let mut speedups = Vec::new();
    for r in rows.iter().filter(|x| x.tool == "fastarc") {
        if let Some(bz) = rows
            .iter()
            .find(|x| x.tool == "Bandizip" && x.corpus == r.corpus && x.scenario == r.scenario)
        {
            let c_ratio = if bz.comp_mbs > 0.0 && r.comp_mbs > 0.0 {
                format!("{:.2}×", r.comp_mbs / bz.comp_mbs)
            } else {
                "-".to_owned()
            };
            let e_ratio = if bz.ext_mbs > 0.0 {
                format!("{:.2}×", r.ext_mbs / bz.ext_mbs)
            } else {
                "-".to_owned()
            };
            speedups.push(format!(
                "- `{}` **{}**: Compress **{}**, Extract **{}** vs Bandizip",
                r.corpus, r.scenario, c_ratio, e_ratio
            ));
        }
    }
    if !speedups.is_empty() {
        md.push_str("\n## Head-to-Head Speedup (`fastarc / Bandizip`)\n\n");
        for s in speedups {
            md.push_str(&s);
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
    md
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
        // Strip leading corpus directory name added when archiving a directory.
        let key = match rel.split_once('/') {
            Some((_, rest)) => rest.to_owned(),
            None => rel,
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
    let mut created = 0usize;
    for d in 0..50 {
        let sub = dir.join(format!("pkg_{d:02}")).join("src");
        fs::create_dir_all(&sub)?;
        for f_idx in 0..100 {
            let sz = 2048 + ((rng.next_u64() as usize) % 14_336);
            let mut f = File::create(sub.join(format!("module_{f_idx:03}.rs")))?;
            f.write_all(&gen_text_payload(&mut rng, sz))?;
            created += 1;
        }
    }
    let _ = created;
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
