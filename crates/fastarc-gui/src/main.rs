#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod assistant;
mod components;
mod feed;
mod fonts;
mod i18n;
mod icon_gen;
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--self-test") {
        return run_self_test();
    }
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
    let any_overlay_test = test_overlay || test_overlay_ad || test_overlay_compress;
    let cli_lang = args
        .iter()
        .position(|a| a == "--lang")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|code| i18n::UiLanguage::try_from_cli(code));
    let initial_ctx_cmd = parse_context_command(&args);
    let initial_archive = if demo_mode || any_overlay_test {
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
    let _instance_guard = if any_overlay_test {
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
            );
            if let Some(sample) = overlay_sample {
                if test_overlay_compress {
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
