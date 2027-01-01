#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod app_log;
mod assistant;
mod components;
mod feed;
mod fonts;
mod i18n;
mod icon_gen;
mod image_diet;
mod settings;
mod theme;
mod worker;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use app::FastArcApp;
use components::metapy_jelly::{MetapyPhysics, MetapyVisualState};
use fastarc_core::{CancelToken, CodecId, CompressOptions, FastArcEngine, FormatId, NoopProgress};
use settings::{JellyMood, MetaPouchSettings};
use theme::{CleanroomPalette, ThemeVariant, mood_accent};

fn main() -> ExitCode {
    app_log::install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--self-test") {
        return run_self_test();
    }
    app_log::log_line(
        "INFO",
        &format!(
            "MetaPouch GUI v{} starting (argc={})",
            env!("CARGO_PKG_VERSION"),
            args.len()
        ),
    );
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("metapouch-gui {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    if args.iter().any(|a| a == "--probe-explorer") {
        let probes = assistant::AssistantHandle::probe_explorer_selections();
        for (label, paths) in probes {
            println!("{label}: {} selected", paths.len());
            for p in paths {
                println!("  -> {}", p.display());
            }
        }
        return ExitCode::SUCCESS;
    }

    if args.iter().any(|a| a == "--register-mpch") {
        return match assistant::register_mpch_association() {
            Ok(()) => {
                println!("registered .mpch association and icons");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("register-mpch failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if args.iter().any(|a| a == "--unregister-mpch") {
        return match assistant::unregister_mpch_association() {
            Ok(()) => {
                println!("unregistered .mpch association");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("unregister-mpch failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if args.iter().any(|a| a == "--enable-autostart") {
        return match assistant::set_autostart(true) {
            Ok(()) => {
                println!("enabled autostart in tray");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("enable-autostart failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if args.iter().any(|a| a == "--disable-autostart") {
        return match assistant::set_autostart(false) {
            Ok(()) => {
                println!("disabled autostart");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("disable-autostart failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if let Some(pos) = args.iter().position(|a| a == "--export-icon-previews")
        && let Some(dir) = args.get(pos + 1)
    {
        return match icon_gen::export_icon_previews(std::path::Path::new(dir)) {
            Ok(()) => {
                println!("exported icon previews to {dir}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("export-icon-previews failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if let Some(pos) = args.iter().position(|a| a == "--export-store-assets")
        && let Some(dir) = args.get(pos + 1)
    {
        return match icon_gen::export_store_assets(std::path::Path::new(dir)) {
            Ok(()) => {
                println!("exported Microsoft Store assets to {dir}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("export-store-assets failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if let Some(pos) = args.iter().position(|a| a == "--export-linux-icons")
        && let Some(dir) = args.get(pos + 1)
    {
        return match icon_gen::export_linux_icons(std::path::Path::new(dir)) {
            Ok(()) => {
                println!("exported Linux hicolor icons to {dir}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("export-linux-icons failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let demo_mode = args.iter().any(|a| a == "--demo");
    let tray_mode = args.iter().any(|a| a == "--tray" || a == "--assistant");
    let test_overlay = args.iter().any(|a| a == "--test-overlay");
    let test_overlay_ad = args.iter().any(|a| a == "--test-overlay-ad");
    let test_overlay_compress = args.iter().any(|a| a == "--test-overlay-compress");
    let test_overlay_image = args.iter().any(|a| a == "--test-overlay-image");
    let test_diff = args.iter().any(|a| a == "--test-diff");
    let test_loupe = args.iter().any(|a| a == "--test-loupe");
    let any_overlay_test =
        test_overlay || test_overlay_ad || test_overlay_compress || test_overlay_image;
    let skip_single_instance = any_overlay_test || test_diff || test_loupe;
    let cli_lang = args
        .iter()
        .position(|a| a == "--lang")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|code| i18n::UiLanguage::try_from_cli(code));
    let cli_theme = args
        .iter()
        .position(|a| a == "--theme")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|val| match val.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(ThemeVariant::Dark),
            "light" => Some(ThemeVariant::Light),
            _ => None,
        });
    let initial_ctx_cmd = parse_context_command(&args);
    let initial_archive = if test_diff || test_loupe {
        None
    } else if demo_mode || any_overlay_test {
        build_demo_archive()
    } else if initial_ctx_cmd.is_some() {
        None
    } else {
        args.iter()
            .enumerate()
            .find(|(idx, a)| {
                !a.starts_with("--")
                    && !(*idx > 0
                        && matches!(
                            args[*idx - 1].as_str(),
                            "--lang"
                                | "--theme"
                                | "--export-icon-previews"
                                | "--export-store-assets"
                                | "--export-linux-icons"
                                | "--ctx-extract-folder"
                                | "--ctx-extract-here"
                                | "--ctx-compress-mpch"
                                | "--ctx-compress-zip"
                                | "--ctx-pocket-in"
                                | "--ctx-pocket-out-copy"
                                | "--ctx-pocket-out-move"
                                | "--ctx-pocket-compress"
                        ))
            })
            .map(|(_, a)| PathBuf::from(a))
            .filter(|p| p.exists())
    };
    let overlay_sample = any_overlay_test.then(|| {
        initial_archive
            .clone()
            .unwrap_or_else(|| PathBuf::from("sample_archive.zip"))
    });

    // Prevent duplicate processes: forward open path or context command to the existing instance.
    let _instance_guard = if skip_single_instance {
        None
    } else {
        match assistant::acquire_single_instance(
            initial_archive.as_deref(),
            initial_ctx_cmd.as_ref(),
            tray_mode,
        ) {
            Some(guard) => Some(guard),
            None => return ExitCode::SUCCESS,
        }
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Meta-Pouch")
            .with_decorations(false)
            .with_resizable(true)
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([840.0, 560.0])
            .with_icon(std::sync::Arc::new(icon_gen::app_window_icon()))
            .with_drag_and_drop(true),
        ..Default::default()
    };

    let res = eframe::run_native(
        "Meta-Pouch",
        native_options,
        Box::new(move |cc| {
            let mut app = FastArcApp::new(
                cc,
                initial_archive,
                initial_ctx_cmd,
                demo_mode,
                tray_mode || any_overlay_test,
                cli_lang,
                cli_theme,
            );
            if test_loupe {
                if let Some(sample) = build_demo_loupe_image() {
                    app.show_test_loupe(sample);
                }
            } else if test_diff {
                if let Some((arc_a, arc_b)) = build_demo_diff_archives() {
                    app.show_test_diff(arc_a, arc_b);
                }
            } else if let Some(sample) = overlay_sample {
                if test_overlay_image {
                    let samples = build_demo_image_samples();
                    app.show_test_overlay_image(samples);
                } else if test_overlay_compress {
                    let samples = build_demo_compress_samples();
                    app.show_test_overlay_compress(samples);
                } else if test_overlay_ad {
                    app.show_test_overlay_ad(sample);
                } else {
                    app.show_test_overlay(sample);
                }
            }
            Ok(Box::new(app))
        }),
    );
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("metapouch-gui launch error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Create two deterministic sample files in temp storage for `--test-overlay-compress`.
fn build_demo_compress_samples() -> Vec<PathBuf> {
    let root = std::env::temp_dir().join("metapouch_demo_compress");
    if let Err(err) = fs::create_dir_all(&root) {
        eprintln!("MetaPouch: failed to create demo compress dir: {err}");
    }
    let report = root.join("sample_report.txt");
    let data = root.join("sample_data.json");
    if let Err(err) = fs::write(
        &report,
        "Meta-Pouch compression sample report.\n".repeat(120),
    ) {
        eprintln!("MetaPouch: failed to write demo report: {err}");
    }
    if let Err(err) = fs::write(&data, "{\"ok\":true,\"item\":\"sample\"}\n".repeat(120)) {
        eprintln!("MetaPouch: failed to write demo data: {err}");
    }
    vec![report, data]
}

/// Inject a well-formed APP1 `Exif\0\0` little-endian TIFF IFD0 segment containing
/// Make (`0x010F`), Model (`0x0110`), DateTime (`0x0132`), and GPSInfo (`0x8825`).
fn inject_jpeg_app1_exif(jpeg: &[u8]) -> Vec<u8> {
    if jpeg.len() < 2 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return jpeg.to_vec();
    }
    let make = b"MetaCam\0";
    let model = b"Pouch-X1\0";
    let datetime = b"2026:12:28 13:00:00\0";

    let mut tiff = Vec::with_capacity(128);
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&0x002Au16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    // IFD0 entry count = 4
    tiff.extend_from_slice(&4u16.to_le_bytes());

    let data_start: u32 = 8 + 2 + 4 * 12 + 4;
    let make_off = data_start;
    let model_off = make_off + make.len() as u32;
    let dt_off = model_off + model.len() as u32;
    let gps_off = dt_off + datetime.len() as u32;

    let push_entry = |buf: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, val: u32| {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&field_type.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&val.to_le_bytes());
    };
    push_entry(&mut tiff, 0x010F, 2, make.len() as u32, make_off);
    push_entry(&mut tiff, 0x0110, 2, model.len() as u32, model_off);
    push_entry(&mut tiff, 0x0132, 2, datetime.len() as u32, dt_off);
    push_entry(&mut tiff, 0x8825, 4, 1, gps_off);
    // Next IFD offset = 0
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(make);
    tiff.extend_from_slice(model);
    tiff.extend_from_slice(datetime);
    // Minimal 0-entry GPS IFD
    tiff.extend_from_slice(&0u16.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());

    let seg_len = u16::try_from(2 + 6 + tiff.len()).unwrap_or(u16::MAX);
    let mut out = Vec::with_capacity(jpeg.len() + 4 + 6 + tiff.len());
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn encode_rgb_jpeg_with_exif(img: &image::RgbImage, quality: u8) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut raw, quality);
    enc.encode_image(img).ok()?;
    Some(inject_jpeg_app1_exif(&raw))
}

/// Create two deterministic sample PNG/JPEG images in temp storage for `--test-overlay-image`.
/// The JPEG includes synthetic EXIF GPS, Camera Make/Model, and DateTime tags so the
/// Pouch-Pull privacy audit badge shows `GPS 1 · 카메라 1`.
fn build_demo_image_samples() -> Vec<PathBuf> {
    let root = std::env::temp_dir().join("metapouch_demo_images");
    if let Err(err) = fs::create_dir_all(&root) {
        eprintln!("MetaPouch: failed to create demo image dir: {err}");
    }
    let png_path = root.join("sample_photo.png");
    let jpg_path = root.join("sample_banner.jpg");
    let img = image::RgbImage::from_fn(256, 160, |x, y| {
        image::Rgb([(x % 256) as u8, ((y * 2) % 256) as u8, 210])
    });
    if let Err(err) = img.save(&png_path) {
        eprintln!("MetaPouch: failed to write demo png: {err}");
    }
    if let Some(jpeg_exif) = encode_rgb_jpeg_with_exif(&img, 92) {
        if let Err(err) = fs::write(&jpg_path, jpeg_exif) {
            eprintln!("MetaPouch: failed to write demo jpg: {err}");
        }
    } else if let Err(err) = img.save(&jpg_path) {
        eprintln!("MetaPouch: failed to write fallback demo jpg: {err}");
    }
    vec![png_path, jpg_path]
}

/// Create a detailed colorful synthetic JPEG carrying EXIF GPS + Camera + DateTime tags
/// for `--test-loupe`.
fn build_demo_loupe_image() -> Option<PathBuf> {
    let root = std::env::temp_dir().join("metapouch_demo_loupe");
    fs::create_dir_all(&root).ok()?;
    let jpg_path = root.join("metapy_sunset_exif.jpg");
    let w = 960_u32;
    let h = 600_u32;
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let fx = x as f32 / w as f32;
        let fy = y as f32 / h as f32;
        // Sunset sky gradient + rolling hills + sun disc + crisp geometric grid detail
        let dx = fx - 0.72;
        let dy = (fy - 0.30) * (h as f32 / w as f32);
        let dist = (dx * dx + dy * dy).sqrt();
        let hill_a = 0.62 + (fx * 9.0).sin() * 0.06 + (fx * 21.0).cos() * 0.02;
        let hill_b = 0.74 + (fx * 6.5 + 1.1).sin() * 0.07;

        let (mut r, mut g, mut b) = if fy > hill_b {
            (28.0 + fx * 30.0, 32.0 + fy * 45.0, 74.0 + (1.0 - fx) * 40.0)
        } else if fy > hill_a {
            (
                76.0 + (1.0 - fy) * 80.0,
                56.0 + (fx * 12.0).sin().abs() * 32.0,
                116.0 + fx * 58.0,
            )
        } else {
            let sky_r = 250.0 - fy * 65.0;
            let sky_g = 112.0 + fy * 95.0;
            let sky_b = 165.0 + (1.0 - fy) * 70.0;
            (sky_r, sky_g, sky_b)
        };

        if dist < 0.095 {
            let t = (1.0 - dist / 0.095).powf(0.55);
            r = r + (255.0 - r) * t;
            g = g + (236.0 - g) * t;
            b = b + (168.0 - b) * t;
        }
        // Subtle crisp checker accents near bottom corners to show JPEG compression clearly
        if (x / 12 + y / 12).is_multiple_of(2) && fy > hill_b + 0.06 {
            r = (r + 18.0).min(255.0);
            g = (g + 24.0).min(255.0);
            b = (b + 36.0).min(255.0);
        }
        // High-frequency horizontal detail line across the horizon
        if (y == 372 || y == 373) && x % 4 < 2 {
            r = 255.0;
            g = 220.0;
            b = 190.0;
        }
        image::Rgb([r as u8, g as u8, b as u8])
    });
    let bytes = encode_rgb_jpeg_with_exif(&img, 96)?;
    fs::write(&jpg_path, bytes).ok()?;
    Some(jpg_path)
}

/// Create two deterministic `.mpch` archives containing added, removed, modified, and
/// unchanged entries for `--test-diff`.
fn build_demo_diff_archives() -> Option<(PathBuf, PathBuf)> {
    let root_a = std::env::temp_dir().join("metapouch_diff_src_a");
    let root_b = std::env::temp_dir().join("metapouch_diff_src_b");
    if let Err(err) = fs::remove_dir_all(&root_a)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("MetaPouch: failed to clear demo diff dir A: {err}");
    }
    if let Err(err) = fs::remove_dir_all(&root_b)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("MetaPouch: failed to clear demo diff dir B: {err}");
    }
    fs::create_dir_all(root_a.join("src")).ok()?;
    fs::create_dir_all(root_b.join("src")).ok()?;
    fs::create_dir_all(root_a.join("assets")).ok()?;
    fs::create_dir_all(root_b.join("assets")).ok()?;

    // Unchanged entries
    fs::write(
        root_a.join("src/common.rs"),
        "pub const VERSION: &str = \"1.0\";\n".repeat(40),
    )
    .ok()?;
    fs::write(
        root_b.join("src/common.rs"),
        "pub const VERSION: &str = \"1.0\";\n".repeat(40),
    )
    .ok()?;
    fs::write(root_a.join("README.md"), "# Meta-Pouch Sample\n".repeat(30)).ok()?;
    fs::write(root_b.join("README.md"), "# Meta-Pouch Sample\n".repeat(30)).ok()?;

    // Modified entries
    fs::write(
        root_a.join("src/engine.rs"),
        "pub fn compress_v1() {}\n".repeat(50),
    )
    .ok()?;
    fs::write(
        root_b.join("src/engine.rs"),
        "pub fn compress_v2_smart_extract() { /* faster */ }\n".repeat(65),
    )
    .ok()?;
    fs::write(
        root_a.join("assets/config.json"),
        concat!(
            "{\n",
            "  \"app\": \"Meta-Pouch\",\n",
            "  \"version\": \"1.0.0\",\n",
            "  \"preset\": \"none\",\n",
            "  \"respect_gitignore\": false,\n",
            "  \"smart_extract\": false,\n",
            "  \"threads\": 4\n",
            "}\n"
        ),
    )
    .ok()?;
    fs::write(
        root_b.join("assets/config.json"),
        concat!(
            "{\n",
            "  \"app\": \"Meta-Pouch\",\n",
            "  \"version\": \"2.0.0\",\n",
            "  \"preset\": \"dev_clean\",\n",
            "  \"respect_gitignore\": true,\n",
            "  \"custom_excludes\": [\"*.log\", \"secret/**\"],\n",
            "  \"smart_extract\": true,\n",
            "  \"threads\": 4\n",
            "}\n"
        ),
    )
    .ok()?;

    // Removed entry (only in A)
    fs::write(
        root_a.join("src/legacy_helper.rs"),
        "// deprecated helper\n".repeat(45),
    )
    .ok()?;
    fs::write(
        root_a.join("assets/old_banner.txt"),
        "legacy v1 banner\n".repeat(25),
    )
    .ok()?;

    // Added entries (only in B)
    fs::write(
        root_b.join("src/archive_diff.rs"),
        "pub fn diff_archives() {}\n".repeat(60),
    )
    .ok()?;
    fs::write(
        root_b.join("src/image_diet.rs"),
        "pub fn optimize_images() {}\n".repeat(55),
    )
    .ok()?;
    fs::write(
        root_b.join("assets/metapy_badge.txt"),
        "fresh v2 badge\n".repeat(35),
    )
    .ok()?;

    let arc_a = std::env::temp_dir().join("metapouch_diff_v1.mpch");
    let arc_b = std::env::temp_dir().join("metapouch_diff_v2.mpch");
    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        &[
            root_a.join("README.md"),
            root_a.join("src"),
            root_a.join("assets"),
        ],
        &arc_a,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .ok()?;
    FastArcEngine::compress(
        &[
            root_b.join("README.md"),
            root_b.join("src"),
            root_b.join("assets"),
        ],
        &arc_b,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .ok()?;
    Some((arc_a, arc_b))
}

/// Create a deterministic showcase `.mpch` archive in temp storage containing Korean logs,
/// Rust source, and binary telemetry samples.
fn build_demo_archive() -> Option<PathBuf> {
    let root = std::env::temp_dir().join("metapouch_demo_src");
    let arc = std::env::temp_dir().join("metapouch_demo.mpch");
    fs::create_dir_all(root.join("logs")).ok()?;
    fs::create_dir_all(root.join("engine")).ok()?;

    fs::write(
        root.join("logs/한글_텔레메트리.jsonl"),
        "{\"ts\":\"2026-12-27T12:10:00Z\",\"engine\":\"MetaPouch\",\"mode\":\"METAPY_JELLY\",\"mb_s\":2991.5}\n"
            .repeat(800),
    )
    .ok()?;
    fs::write(
        root.join("engine/renderer_core.rs"),
        "pub fn render_metapy_jelly() { /* Metapy SDF shader 60fps */ }\n".repeat(400),
    )
    .ok()?;
    fs::write(root.join("engine/physics_world.bin"), vec![0x42u8; 180_000]).ok()?;
    for i in 0..10 {
        fs::write(
            root.join(format!("logs/shard_{i:02}.log")),
            format!("[INFO] pouch shard {i} verified blake3 OK\n").repeat(220 * (i + 1)),
        )
        .ok()?;
    }

    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        align_4k: true,
        ..CompressOptions::default()
    };
    FastArcEngine::compress(&[root], &arc, &opts, &NoopProgress, &CancelToken::new()).ok()?;
    Some(arc)
}

fn parse_context_command(args: &[String]) -> Option<assistant::ContextCommand> {
    use assistant::ContextCommand;
    let flag_path = |flag: &str| -> Option<PathBuf> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|pos| args.get(pos + 1))
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(p) = flag_path("--ctx-extract-folder") {
        return Some(ContextCommand::ExtractFolder(p));
    }
    if let Some(p) = flag_path("--ctx-extract-here") {
        return Some(ContextCommand::ExtractHere(p));
    }
    if let Some(p) = flag_path("--ctx-compress-mpch") {
        return Some(ContextCommand::CompressMpch(p));
    }
    if let Some(p) = flag_path("--ctx-compress-zip") {
        return Some(ContextCommand::CompressZip(p));
    }
    if let Some(p) = flag_path("--ctx-pocket-in") {
        return Some(ContextCommand::PocketIn(p));
    }
    if let Some(p) = flag_path("--ctx-pocket-out-copy") {
        return Some(ContextCommand::PocketOutCopy(p));
    }
    if let Some(p) = flag_path("--ctx-pocket-out-move") {
        return Some(ContextCommand::PocketOutMove(p));
    }
    if let Some(p) = flag_path("--ctx-pocket-compress") {
        return Some(ContextCommand::PocketCompress(p));
    }
    if args.iter().any(|a| a == "--ctx-pocket-clear") {
        return Some(ContextCommand::PocketClear);
    }
    None
}

/// Headless sanity check verifying palettes, all 4 Metapy moods, spring-damper physics,
/// settings defaults, and throughput chart peak tracking.
fn run_self_test() -> ExitCode {
    let dark = CleanroomPalette::for_variant(ThemeVariant::Dark);
    let light = CleanroomPalette::for_variant(ThemeVariant::Light);
    if dark.window_bg == light.window_bg {
        eprintln!("self-test failed: Dark/Light palettes must differ");
        return ExitCode::FAILURE;
    }

    let moods = JellyMood::all();
    if moods.len() != 4 {
        eprintln!("self-test failed: expected 4 Metapy moods");
        return ExitCode::FAILURE;
    }
    for &mood in moods {
        let (c1, c2, c3, c4) = mood.shader_colors();
        let (pa, pb, ring) = mood_accent(mood);
        if c1 == c2 && c2 == c3 && c3 == c4 {
            eprintln!("self-test failed: mood {:?} shader colors are flat", mood);
            return ExitCode::FAILURE;
        }
        if pa == pb && pb == ring {
            eprintln!("self-test failed: mood {:?} accent colors are flat", mood);
            return ExitCode::FAILURE;
        }
    }

    let mut phys = MetapyPhysics::new(JellyMood::Blush);
    phys.poke();
    phys.trigger_wrong_password();
    phys.step(
        0.016,
        MetapyVisualState::Idle,
        JellyMood::Blush,
        (0.2, -0.1),
    );
    if phys.wrong_tint() <= 0.0 || !phys.time_s().is_finite() {
        eprintln!("self-test failed: MetapyPhysics did not respond to poke/wrong_password");
        return ExitCode::FAILURE;
    }

    let defaults = MetaPouchSettings::default();
    if defaults.mood != JellyMood::Blush || defaults.mcp_ai_enabled {
        eprintln!("self-test failed: unexpected MetaPouchSettings defaults");
        return ExitCode::FAILURE;
    }

    let mut chart = components::throughput_chart::ThroughputChart::new();
    chart.push(1200.0);
    chart.push(2991.5);
    if (chart.peak() - 2991.5).abs() > 1e-6 {
        eprintln!("self-test failed: chart peak mismatch");
        return ExitCode::FAILURE;
    }

    println!("metapouch-gui self-test PASS (Metapy Jelly OK, Moods OK, Settings OK, Chart OK)");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use components::virtual_grid::{
        CategoryFilter, SortColumn, SortState, format_bytes, rebuild_view_indices,
    };
    use fastarc_core::EntryMeta;

    #[test]
    fn cleanroom_palette_and_metapy_moods_work() {
        let dark = CleanroomPalette::for_variant(ThemeVariant::Dark);
        let light = CleanroomPalette::for_variant(ThemeVariant::Light);
        assert_eq!(dark.accent, egui::Color32::from_rgb(0x81, 0x8C, 0xF8));
        assert_eq!(light.window_bg, egui::Color32::from_rgb(0xF3, 0xF4, 0xFB));

        assert_eq!(JellyMood::all().len(), 4);
        assert_ne!(
            mood_accent(JellyMood::Blush).0,
            mood_accent(JellyMood::Azure).0
        );
        assert_ne!(
            mood_accent(JellyMood::Peach).0,
            mood_accent(JellyMood::Aurora).0
        );
    }

    #[test]
    fn metapy_physics_and_settings_defaults() {
        let defaults = MetaPouchSettings::default();
        assert_eq!(defaults.mood, JellyMood::Blush);
        assert!(!defaults.mcp_ai_enabled);
        assert!(defaults.dup_check);

        let mut phys = MetapyPhysics::new(JellyMood::Azure);
        phys.poke();
        phys.step(0.016, MetapyVisualState::Idle, JellyMood::Azure, (0.3, 0.2));
        assert!(phys.time_s() > 0.0);
        phys.trigger_wrong_password();
        assert!(phys.wrong_tint() > 0.0);
    }

    #[test]
    fn virtual_grid_filter_and_sort_work() {
        let entries = vec![
            EntryMeta {
                path: "b.txt".to_owned(),
                is_dir: false,
                uncompressed_size: 100,
                compressed_size: 50,
                codec: CodecId::Zstd,
                modified_unix_secs: None,
                unix_mode: None,
                checksum_hex: None,
                encrypted: false,
            },
            EntryMeta {
                path: "a.bin".to_owned(),
                is_dir: false,
                uncompressed_size: 4096,
                compressed_size: 2048,
                codec: CodecId::Lz4,
                modified_unix_secs: None,
                unix_mode: None,
                checksum_hex: None,
                encrypted: false,
            },
        ];
        let view = rebuild_view_indices(&entries, "", CategoryFilter::All, SortState::default());
        assert_eq!(view, vec![1, 0]);
        let files_only =
            rebuild_view_indices(&entries, "", CategoryFilter::Files, SortState::default());
        assert_eq!(files_only, vec![1, 0]);
        let by_sz = rebuild_view_indices(
            &entries,
            "",
            CategoryFilter::All,
            SortState {
                column: SortColumn::RawSize,
                ascending: false,
            },
        );
        assert_eq!(by_sz, vec![1, 0]);
        assert_eq!(format_bytes(2048), "2.0 KiB");
    }
}
