//! Pure-Rust procedural generator for the Metapy mascot app/tray icon and the
//! `.mpch` archive file icon (multi-size `.ico` and `.png` outputs, zero external assets).

use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::{Compression, write::ZlibEncoder};

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const ICON_VERSION: &str = "v1";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const ICO_SIZES: &[u32] = &[16, 32, 48, 64, 256];
const LINUX_ICON_SIZES: &[u32] = &[16, 32, 48, 64, 128, 256, 512];

/// Return the 64×64 RGBA window icon data for `ViewportBuilder::with_icon`.
#[must_use]
pub fn app_window_icon() -> egui::IconData {
    let size = 64u32;
    egui::IconData {
        rgba: render_app_icon_rgba(size),
        width: size,
        height: size,
    }
}

/// Platform-standard icon storage directory:
/// - Windows: `%LOCALAPPDATA%\MetaPouch\icons`
/// - Unix: `$XDG_DATA_HOME/metapouch/icons` or `~/.local/share/metapouch/icons`
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn icons_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("MetaPouch").join("icons"))
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join("metapouch").join("icons"));
        }
        std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| {
            PathBuf::from(h)
                .join(".local")
                .join("share")
                .join("metapouch")
                .join("icons")
        })
    }
}

/// Ensure multi-resolution `metapouch_app.ico` and `mpch_file.ico` exist on disk
/// and return `(app_ico_path, mpch_ico_path)`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn ensure_icon_files() -> Option<(PathBuf, PathBuf)> {
    let dir = icons_dir()?;
    let app_ico = dir.join("metapouch_app.ico");
    let mpch_ico = dir.join("mpch_file.ico");
    let ver_file = dir.join(".icon_ver");

    let up_to_date = app_ico.is_file()
        && mpch_ico.is_file()
        && std::fs::read_to_string(&ver_file)
            .ok()
            .is_some_and(|v| v.trim() == ICON_VERSION);
    if up_to_date {
        return Some((app_ico, mpch_ico));
    }

    std::fs::create_dir_all(&dir).ok()?;

    let app_frames: Vec<(u32, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&s| (s, render_app_icon_rgba(s)))
        .collect();
    let mpch_frames: Vec<(u32, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&s| (s, render_mpch_icon_rgba(s)))
        .collect();

    write_atomic(&app_ico, &encode_ico(&app_frames)).ok()?;
    write_atomic(&mpch_ico, &encode_ico(&mpch_frames)).ok()?;
    write_atomic(&ver_file, ICON_VERSION.as_bytes()).ok()?;

    Some((app_ico, mpch_ico))
}

/// Export PNG previews of both icons for visual inspection.
pub fn export_icon_previews(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let app_256 = render_app_icon_rgba(256);
    let app_32 = render_app_icon_rgba(32);
    let mpch_256 = render_mpch_icon_rgba(256);
    write_atomic(
        &dir.join("metapouch_app_256.png"),
        &encode_png_rgba(256, 256, &app_256),
    )?;
    write_atomic(
        &dir.join("metapouch_app_32.png"),
        &encode_png_rgba(32, 32, &app_32),
    )?;
    write_atomic(
        &dir.join("mpch_file_256.png"),
        &encode_png_rgba(256, 256, &mpch_256),
    )?;
    Ok(())
}

/// Export all Microsoft Store / MSIX visual tile and file-association PNG assets into `dir`.
pub fn export_store_assets(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let square_assets: &[(&str, u32)] = &[
        ("StoreLogo.png", 50),
        ("StoreLogo.scale-200.png", 100),
        ("Square44x44Logo.png", 44),
        ("Square44x44Logo.scale-200.png", 88),
        ("Square44x44Logo.targetsize-16_altform-unplated.png", 16),
        ("Square44x44Logo.targetsize-24_altform-unplated.png", 24),
        ("Square44x44Logo.targetsize-32_altform-unplated.png", 32),
        ("Square44x44Logo.targetsize-48_altform-unplated.png", 48),
        ("Square44x44Logo.targetsize-256_altform-unplated.png", 256),
        ("Square150x150Logo.png", 150),
        ("Square150x150Logo.scale-200.png", 300),
        ("Square310x310Logo.png", 310),
    ];
    for &(file_name, size) in square_assets {
        let rgba = render_app_icon_rgba(size);
        write_atomic(&dir.join(file_name), &encode_png_rgba(size, size, &rgba))?;
    }

    let wide_310 = render_wide_tile_rgba(310, 150);
    write_atomic(
        &dir.join("Wide310x150Logo.png"),
        &encode_png_rgba(310, 150, &wide_310),
    )?;
    let wide_620 = render_wide_tile_rgba(620, 300);
    write_atomic(
        &dir.join("Wide310x150Logo.scale-200.png"),
        &encode_png_rgba(620, 300, &wide_620),
    )?;

    let mpch_256 = render_mpch_icon_rgba(256);
    write_atomic(
        &dir.join("MpchFileLogo.png"),
        &encode_png_rgba(256, 256, &mpch_256),
    )?;
    Ok(())
}

/// Render the 256×256 PNG icon pair `(app_png_256, mpch_png_256)` for Linux desktop integration.
#[must_use]
pub fn render_linux_icon_pair_png_256() -> (Vec<u8>, Vec<u8>) {
    let app_rgba = render_app_icon_rgba(256);
    let mpch_rgba = render_mpch_icon_rgba(256);
    (
        encode_png_rgba(256, 256, &app_rgba),
        encode_png_rgba(256, 256, &mpch_rgba),
    )
}

/// Export all 14 freedesktop hicolor app and `.mpch` MIME icon PNGs into `dir`.
pub fn export_linux_icons(dir: &Path) -> std::io::Result<()> {
    for &size in LINUX_ICON_SIZES {
        let size_dir = format!("{size}x{size}");
        let apps_dir = dir.join("hicolor").join(&size_dir).join("apps");
        let mime_dir = dir.join("hicolor").join(&size_dir).join("mimetypes");
        std::fs::create_dir_all(&apps_dir)?;
        std::fs::create_dir_all(&mime_dir)?;

        let (app_png, mpch_png) = if size == 256 {
            render_linux_icon_pair_png_256()
        } else {
            let app_rgba = render_app_icon_rgba(size);
            let mpch_rgba = render_mpch_icon_rgba(size);
            (
                encode_png_rgba(size, size, &app_rgba),
                encode_png_rgba(size, size, &mpch_rgba),
            )
        };
        write_atomic(&apps_dir.join("io.github.jaon13.MetaPouch.png"), &app_png)?;
        write_atomic(&mime_dir.join("application-x-metapouch.png"), &mpch_png)?;
    }
    Ok(())
}

/// Render a sleek Neural Dark aurora wide tile (`310×150` / `620×300`) with the glowing
/// Blush Metapy mascot centered on a rich `#0B0D1D` backdrop.
#[must_use]
pub fn render_wide_tile_rgba(width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0u8; w * h * 4];
    let aspect = width as f32 / height.max(1) as f32;

    for y in 0..h {
        for x in 0..w {
            let fx = (x as f32 + 0.5) / width as f32;
            let fy = (y as f32 + 0.5) / height as f32;

            // Rich dark-glass backdrop with soft pink-violet aurora wash
            let mut bg = lerp3([0.043, 0.051, 0.114], [0.075, 0.055, 0.145], fy);
            let dx_c = (fx - 0.5) * aspect;
            let dy_c = fy - 0.52;
            let dist_c = (dx_c * dx_c + dy_c * dy_c).sqrt();
            let halo = smoothstep(0.95, 0.0, dist_c);
            bg = lerp3(bg, [0.95, 0.36, 0.62], halo * 0.24);
            let dist_r = (((fx - 0.78) * aspect).powi(2) + (fy - 0.22).powi(2)).sqrt();
            bg = lerp3(bg, [0.46, 0.34, 0.94], smoothstep(0.85, 0.0, dist_r) * 0.18);

            // Subtle top/bottom luminous border lines
            let edge = fx.min(1.0 - fx).min(fy).min(1.0 - fy);
            if edge < 0.012 {
                let bcol = lerp3([0.97, 0.42, 0.68], [0.55, 0.36, 0.96], fx);
                bg = lerp3(bg, bcol, 0.35);
            }

            // Centered Metapy mascot sized generously to fit vertically with breathing room
            let px = (fx - 0.5) * aspect / 0.43;
            let py = -((fy - 0.50) / 0.43) + 0.02;
            let m = sample_metapy_character(px, py, false);
            let col = if m[3] > 0.001 {
                lerp3(bg, [m[0], m[1], m[2]], m[3])
            } else {
                bg
            };

            let idx = (y * w + x) * 4;
            out[idx] = (col[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 1] = (col[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 2] = (col[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 3] = 255;
        }
    }
    out
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("icon.bin");
    let tmp = path.with_file_name(format!("{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _rm = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Render the adorable Blush liquid-jelly Metapy character icon at `size×size` RGBA
/// using 2×2 supersampling for crisp edges across 16px tray and 256px app views.
#[must_use]
pub fn render_app_icon_rgba(size: u32) -> Vec<u8> {
    let w = size as usize;
    let mut out = vec![0u8; w * w * 4];
    let small_boost = if size <= 24 { 1.12 } else { 1.0 };
    let scale = 1.02 / small_boost;

    for y in 0..w {
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for sy in 0..2 {
                for sx in 0..2 {
                    let fx = (x as f32 + (sx as f32 + 0.5) * 0.5) / size as f32;
                    let fy = (y as f32 + (sy as f32 + 0.5) * 0.5) / size as f32;
                    // Centered, slightly shifted down so top nub fits nicely inside icon box
                    let px = (fx * 2.0 - 1.0) * scale;
                    let py = -((fy * 2.0 - 1.0) * scale) + 0.02;
                    let s = sample_metapy_character(px, py, size <= 24);
                    acc[0] += s[0] * s[3];
                    acc[1] += s[1] * s[3];
                    acc[2] += s[2] * s[3];
                    acc[3] += s[3];
                }
            }
            let a = (acc[3] * 0.25).clamp(0.0, 1.0);
            let idx = (y * w + x) * 4;
            if a > 0.001 {
                out[idx] = ((acc[0] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 1] = ((acc[1] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 2] = ((acc[2] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 3] = (a * 255.0).round() as u8;
            }
        }
    }
    out
}

/// Render the sleek dark-glass `.mpch` archive pouch file icon containing Metapy
/// and a vibrant pink-peach `MPCH` badge ribbon.
#[must_use]
pub fn render_mpch_icon_rgba(size: u32) -> Vec<u8> {
    let w = size as usize;
    let mut out = vec![0u8; w * w * 4];
    let show_text = size >= 32;

    for y in 0..w {
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for sy in 0..2 {
                for sx in 0..2 {
                    let fx = (x as f32 + (sx as f32 + 0.5) * 0.5) / size as f32;
                    let fy = (y as f32 + (sy as f32 + 0.5) * 0.5) / size as f32;
                    let s = sample_mpch_document(fx, fy, show_text, size);
                    acc[0] += s[0] * s[3];
                    acc[1] += s[1] * s[3];
                    acc[2] += s[2] * s[3];
                    acc[3] += s[3];
                }
            }
            let a = (acc[3] * 0.25).clamp(0.0, 1.0);
            let idx = (y * w + x) * 4;
            if a > 0.001 {
                out[idx] = ((acc[0] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 1] = ((acc[1] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 2] = ((acc[2] / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 3] = (a * 255.0).round() as u8;
            }
        }
    }
    out
}

fn sample_mpch_document(fx: f32, fy: f32, show_text: bool, size: u32) -> [f32; 4] {
    let mut dst = [0.0f32; 4];

    // Normalized document box centered inside [0, 1] with subtle soft shadow below
    let cx = fx - 0.50;
    let cy = fy - 0.50;

    let doc_hw = 0.365;
    let doc_hh = 0.435;
    let corner = 0.095;
    let d_doc = sd_round_box(cx, cy, doc_hw, doc_hh, corner);

    // Subtle soft drop shadow beneath the card (cleanly faded to zero before icon corners)
    let d_shadow = sd_round_box(cx, cy - 0.025, doc_hw + 0.015, doc_hh, corner + 0.01);
    if d_shadow > 0.0 && d_shadow < 0.075 && d_doc > 0.0 {
        let fade = 1.0 - d_shadow / 0.075;
        let sa = (-d_shadow * 22.0).exp() * 0.36 * fade;
        dst = blend_over(dst, [0.04, 0.04, 0.10, sa]);
    }

    if d_doc <= 0.015 {
        let mask = smoothstep(0.012, -0.008, d_doc);
        // Dark-glass slate gradient background (#171A36 -> #0C0E22)
        let grad_t = ((fy - 0.08) / 0.84).clamp(0.0, 1.0);
        let mut bg = lerp3([0.11, 0.13, 0.28], [0.05, 0.06, 0.15], grad_t);

        // Soft pink ambient aura behind Metapy inside the card
        let aura_d = ((fx - 0.50).powi(2) + (fy - 0.39).powi(2)).sqrt();
        let aura = smoothstep(0.38, 0.0, aura_d) * 0.32;
        bg = lerp3(bg, [0.97, 0.46, 0.66], aura);

        // Folded top-right dog-ear highlight accent
        let fold_d = (fx - 0.68) + (0.25 - fy);
        if fold_d > 0.0 {
            let fold_edge = smoothstep(0.018, 0.0, fold_d);
            bg = lerp3(bg, [0.22, 0.24, 0.44], 0.45);
            bg = lerp3(bg, [0.98, 0.68, 0.80], fold_edge * 0.42);
        }

        // Crisp luminous pink-to-violet border along document edge
        let border_w = if size <= 24 { 0.052 } else { 0.028 };
        let border_band = smoothstep(-border_w - 0.01, -border_w + 0.004, d_doc);
        let bcol = lerp3([0.97, 0.42, 0.68], [0.55, 0.36, 0.96], fx * 0.7 + fy * 0.3);
        let mut col = lerp3(bg, bcol, border_band * 0.92);

        // Mini Metapy mascot inside upper-center of the pouch
        let mx = (fx - 0.50) / 0.275;
        let my = -((fy - 0.405) / 0.275);
        let m_sample = sample_metapy_character(mx, my, size <= 32);
        if m_sample[3] > 0.001 {
            col = lerp3(col, [m_sample[0], m_sample[1], m_sample[2]], m_sample[3]);
        }

        // Bottom vibrant pink-peach MPCH ribbon pill
        let rib_y = 0.755;
        let rib_hw = 0.295;
        let rib_hh = if show_text { 0.115 } else { 0.095 };
        let d_rib = sd_round_box(fx - 0.50, fy - rib_y, rib_hw, rib_hh, 0.052);
        if d_rib <= 0.008 {
            let rm = smoothstep(0.008, -0.006, d_rib);
            let r_t = ((fx - 0.20) / 0.60).clamp(0.0, 1.0);
            let r_col = lerp3([0.91, 0.30, 0.54], [0.98, 0.58, 0.52], r_t);
            col = lerp3(col, r_col, rm);

            if show_text {
                let text_alpha = sample_mpch_text(fx, fy, rib_y);
                if text_alpha > 0.001 {
                    col = lerp3(col, [1.0, 1.0, 1.0], text_alpha * rm);
                }
            }
        }

        dst = blend_over(dst, [col[0], col[1], col[2], mask]);
    }

    dst
}

fn sample_metapy_character(px: f32, py: f32, tiny: bool) -> [f32; 4] {
    let d = metapy_sdf(px, py);
    let aa = if tiny { 0.055 } else { 0.018 };
    let mask = smoothstep(aa, -aa * 0.5, d);
    if mask <= 0.001 {
        return [0.0; 4];
    }

    // Blush mood anchors matching `JellyMood::Blush`
    let c1 = [0.97f32, 0.45, 0.64];
    let c2 = [0.99f32, 0.64, 0.78];
    let c3 = [1.00f32, 0.85, 0.90];
    let c4 = [0.99f32, 0.72, 0.62];

    let r_norm = (px * px + (py + 0.02).powi(2)).sqrt();
    let nz = (1.0 - (r_norm * 1.18).clamp(0.0, 0.96).powi(2))
        .max(0.02)
        .sqrt();

    // Smooth liquid-jelly interior gradient + subtle warm swirl
    let swirl = (0.5 + 0.5 * (px * 2.8 + py * 2.2).sin()) * 0.5
        + (0.5 + 0.5 * (py * 3.1 - px * 1.9).cos()) * 0.5;
    let mut col = lerp3(c1, c2, smoothstep(0.18, 0.85, swirl));
    col = lerp3(col, c3, smoothstep(-0.35, 0.62, py) * 0.56);
    col = lerp3(col, c4, smoothstep(0.15, -0.55, px) * 0.28);

    // Inner bright belly glow + bottom caustic
    let inner_glow = smoothstep(0.0, -0.56, d);
    col = lerp3(col, lerp3(c3, [1.0, 1.0, 1.0], 0.72), inner_glow * 0.42);
    let caustic = smoothstep(-0.08, -0.46, py) * smoothstep(0.0, -0.18, d) * 0.24;
    col = [
        (col[0] + (c3[0] * 0.28 + 0.72) * caustic).min(1.0),
        (col[1] + (c3[1] * 0.28 + 0.72) * caustic).min(1.0),
        (col[2] + (c3[2] * 0.28 + 0.72) * caustic).min(1.0),
    ];

    // Fresnel pearl rim + crisp subtle dark-rose contour for light/dark taskbar legibility
    let fresnel = (1.0 - nz.clamp(0.0, 1.0)).powf(2.0);
    let rim_glow = lerp3(c4, [1.0, 1.0, 1.0], 0.75);
    col = [
        (col[0] + rim_glow[0] * fresnel * 0.48).min(1.0),
        (col[1] + rim_glow[1] * fresnel * 0.48).min(1.0),
        (col[2] + rim_glow[2] * fresnel * 0.48).min(1.0),
    ];
    let edge_line = smoothstep(-0.075, -0.005, d);
    col = lerp3(
        col,
        [0.76, 0.26, 0.48],
        edge_line * (if tiny { 0.72 } else { 0.46 }),
    );

    // Top-left glossy dewdrop specular highlight
    let sx = (px + 0.26) * 1.35;
    let sy = (py - 0.19) * 2.2;
    let spec_blob = (-(sx * sx + sy * sy) * 26.0).exp() * 0.56;
    let dx = px + 0.13;
    let dy = py - 0.33;
    let spec_tiny = (-(dx * dx + dy * dy) * 240.0).exp() * 0.65;
    let spec = (spec_blob + spec_tiny).min(0.95);
    col = lerp3(col, [1.0, 1.0, 1.0], spec);

    // Cute rosy cheeks, dark-plum eyes, catchlights, and dainty smile
    let face_y = -0.07;
    let sep = 0.245;
    let blush_w = 0.115;
    let blush_h = 0.068;
    for side in [-1.0f32, 1.0] {
        let bx = (px - side * (sep + 0.13)) / blush_w;
        let by = (py - (face_y - 0.095)) / blush_h;
        let br = (bx * bx + by * by).sqrt();
        let ba = smoothstep(1.0, 0.15, br) * 0.42;
        col = lerp3(col, [1.0, 0.42, 0.62], ba);
    }

    let ink = [0.20f32, 0.09, 0.24];
    let eye_rx = if tiny { 0.092 } else { 0.074 };
    let eye_ry = if tiny { 0.110 } else { 0.090 };
    for side in [-1.0f32, 1.0] {
        let ex = px - side * sep;
        let ey = py - face_y;
        let ed = ((ex / eye_rx).powi(2) + (ey / eye_ry).powi(2)).sqrt();
        let ea = smoothstep(1.05, 0.72, ed);
        col = lerp3(col, ink, ea);

        // Crisp white catchlight dot inside upper-left of each eye
        let cx = ex + eye_rx * 0.28;
        let cy = ey - eye_ry * 0.28;
        let cr = (cx * cx + cy * cy).sqrt();
        let ca = smoothstep(0.032, 0.012, cr);
        col = lerp3(col, [1.0, 1.0, 1.0], ca * 0.96);
    }

    // Dainty curved smile arc beneath the eyes
    let arc_cx = 0.0;
    let arc_cy = face_y - 0.072;
    let arc_r = 0.068;
    let dx_m = px - arc_cx;
    let dy_m = py - arc_cy;
    if dy_m < 0.01 {
        let dist_m = (dx_m * dx_m + dy_m * dy_m).sqrt();
        let thick = if tiny { 0.026 } else { 0.019 };
        let ma = smoothstep(thick, thick * 0.25, (dist_m - arc_r).abs())
            * smoothstep(0.015, -0.02, dy_m);
        col = lerp3(col, ink, ma * 0.92);
    }

    [
        col[0].clamp(0.0, 1.0),
        col[1].clamp(0.0, 1.0),
        col[2].clamp(0.0, 1.0),
        mask,
    ]
}

/// Exact plump mochi-jelly SDF matching `metapy_jelly.rs` & HTML prototype.
fn metapy_sdf(px: f32, py: f32) -> f32 {
    let body_x = px / (1.08 + smoothstep(0.15, -0.55, py) * 0.14);
    let body_y = (py + 0.06) * 1.16;
    let body_d = (body_x * body_x + body_y * body_y).sqrt() - 0.60;
    let floor_cut = -(py + 0.51);
    let k_max = 0.16;
    let h_max = (0.5 - 0.5 * (body_d - floor_cut) / k_max).clamp(0.0, 1.0);
    let base_d = lerp(body_d, floor_cut, h_max) + k_max * h_max * (1.0 - h_max);

    let tip_x = px * 1.35;
    let tip_y = (py - 0.44) * 1.05;
    let tip_d = (tip_x * tip_x + tip_y * tip_y).sqrt() - 0.19;
    let k_min = 0.22;
    let h_min = (0.5 + 0.5 * (tip_d - base_d) / k_min).clamp(0.0, 1.0);
    lerp(tip_d, base_d, h_min) - k_min * h_min * (1.0 - h_min)
}

/// Minimal crisp 5×7 bitmap glyph sampler for `"MPCH"` centered on the `.mpch` ribbon.
fn sample_mpch_text(fx: f32, fy: f32, rib_y: f32) -> f32 {
    const GLYPHS: &[[u8; 7]] = &[
        // M
        [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        // P
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        // C
        [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        // H
        [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
    ];
    let cell_w = 0.0175;
    let cell_h = 0.0185;
    let glyph_stride = 6.2 * cell_w;
    let total_w = 3.0 * glyph_stride + 5.0 * cell_w;
    let start_x = 0.50 - total_w * 0.5;
    let start_y = rib_y - 3.5 * cell_h;

    let rx = fx - start_x;
    let ry = fy - start_y;
    if rx < 0.0 || ry < 0.0 || ry >= 7.0 * cell_h {
        return 0.0;
    }
    let gi = (rx / glyph_stride).floor() as usize;
    if gi >= GLYPHS.len() {
        return 0.0;
    }
    let gx = rx - gi as f32 * glyph_stride;
    if gx >= 5.0 * cell_w {
        return 0.0;
    }
    let col_i = (gx / cell_w).floor() as u8;
    let row_i = (ry / cell_h).floor() as usize;
    if col_i >= 5 || row_i >= 7 {
        return 0.0;
    }
    let bit = (GLYPHS[gi][row_i] >> (4 - col_i)) & 1;
    if bit == 1 { 1.0 } else { 0.0 }
}

fn sd_round_box(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let denom = if (e1 - e0).abs() < 1e-6 {
        1e-6
    } else {
        e1 - e0
    };
    let t = ((x - e0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn blend_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3].clamp(0.0, 1.0);
    let da = dst[3].clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return [0.0; 4];
    }
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a,
        out_a,
    ]
}

/// Encode RGBA pixels into a valid standard 8-bit PNG byte buffer.
#[must_use]
pub fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 2 + 128);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    write_png_chunk(&mut out, b"IHDR", &ihdr);

    let stride = width as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    for row in 0..height as usize {
        raw.push(0); // filter type 0 (None)
        let start = row * stride;
        let end = start + stride;
        raw.extend_from_slice(&rgba[start..end]);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    let _wr = enc.write_all(&raw);
    let compressed = enc.finish().unwrap_or_default();
    write_png_chunk(&mut out, b"IDAT", &compressed);
    write_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(tag);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32fast::hash(&crc_buf).to_be_bytes());
}

/// Encode multiple square RGBA icon frames into a Windows multi-resolution `.ico` file.
/// Uses 32-bit BGRA DIB entries for `<= 64px` (maximum Win32 `LoadImageW` / tray compatibility)
/// and PNG compression for `256px` (Vista+ standard).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn encode_ico(frames: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let count = frames.len() as u16;
    let header_len = 6 + frames.len() * 16;
    let payloads: Vec<Vec<u8>> = frames
        .iter()
        .map(|(size, rgba)| {
            if *size >= 256 {
                encode_png_rgba(*size, *size, rgba)
            } else {
                encode_dib_bgra(*size, rgba)
            }
        })
        .collect();

    let total_bytes: usize = header_len + payloads.iter().map(Vec::len).sum::<usize>();
    let mut out = Vec::with_capacity(total_bytes);

    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&count.to_le_bytes());

    // ICONDIRENTRY table
    let mut offset = header_len as u32;
    for ((size, _), payload) in frames.iter().zip(&payloads) {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim); // width
        out.push(dim); // height
        out.push(0); // color count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // color planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset = offset.saturating_add(payload.len() as u32);
    }

    for payload in payloads {
        out.extend_from_slice(&payload);
    }
    out
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn encode_dib_bgra(size: u32, rgba: &[u8]) -> Vec<u8> {
    let w = size as usize;
    let mask_stride = w.div_ceil(32) * 4;
    let mut out = Vec::with_capacity(40 + w * w * 4 + mask_stride * w);

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    out.extend_from_slice(&((w * w * 4 + mask_stride * w) as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // Bottom-up BGRA XOR bitmap
    for y in (0..w).rev() {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            out.push(rgba[idx + 2]); // B
            out.push(rgba[idx + 1]); // G
            out.push(rgba[idx]); // R
            out.push(rgba[idx + 3]); // A
        }
    }
    // 1-bpp AND mask (all zero — alpha channel handles transparency)
    out.resize(out.len() + mask_stride * w, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_and_mpch_icons_produce_valid_png_and_ico() {
        let app_16 = render_app_icon_rgba(16);
        let app_32 = render_app_icon_rgba(32);
        let app_256 = render_app_icon_rgba(256);
        let mpch_32 = render_mpch_icon_rgba(32);
        assert_eq!(app_16.len(), 16 * 16 * 4);
        assert_eq!(app_256.len(), 256 * 256 * 4);

        // Verify both transparent corners and opaque body exist
        assert_eq!(app_32[3], 0);
        assert!(app_32.as_chunks::<4>().0.iter().any(|px| px[3] > 240));
        assert_eq!(mpch_32[3], 0);
        assert!(mpch_32.as_chunks::<4>().0.iter().any(|px| px[3] > 240));

        let png = encode_png_rgba(32, 32, &app_32);
        assert_eq!(
            &png[0..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );

        let ico = encode_ico(&[
            (16, app_16),
            (32, app_32),
            (48, render_app_icon_rgba(48)),
            (64, render_app_icon_rgba(64)),
            (256, app_256),
        ]);
        assert_eq!(&ico[0..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 5);
    }

    #[test]
    fn export_store_assets_writes_all_required_msix_pngs() {
        let wide = render_wide_tile_rgba(310, 150);
        assert_eq!(wide.len(), 310 * 150 * 4);
        assert_eq!(wide[3], 255);

        let unique = format!(
            "metapouch_store_assets_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        assert!(export_store_assets(&dir).is_ok());

        for name in [
            "StoreLogo.png",
            "StoreLogo.scale-200.png",
            "Square44x44Logo.png",
            "Square44x44Logo.targetsize-16_altform-unplated.png",
            "Square44x44Logo.targetsize-256_altform-unplated.png",
            "Square150x150Logo.png",
            "Square150x150Logo.scale-200.png",
            "Wide310x150Logo.png",
            "Wide310x150Logo.scale-200.png",
            "Square310x310Logo.png",
            "MpchFileLogo.png",
        ] {
            let bytes = std::fs::read(dir.join(name));
            assert!(bytes.is_ok(), "missing store asset {name}");
            let b = bytes.unwrap_or_default();
            assert_eq!(&b[0..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        }

        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }

    #[test]
    fn export_linux_icons_writes_all_14_valid_hicolor_pngs() {
        let unique = format!(
            "metapouch_linux_icons_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        assert!(export_linux_icons(&dir).is_ok());

        let mut count = 0usize;
        for &size in LINUX_ICON_SIZES {
            let size_dir = format!("{size}x{size}");
            for rel in [
                format!("hicolor/{size_dir}/apps/io.github.jaon13.MetaPouch.png"),
                format!("hicolor/{size_dir}/mimetypes/application-x-metapouch.png"),
            ] {
                let bytes = std::fs::read(dir.join(&rel));
                assert!(bytes.is_ok(), "missing linux icon {rel}");
                let b = bytes.unwrap_or_default();
                assert!(b.len() > 8, "truncated linux icon {rel}");
                assert_eq!(&b[0..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
                count += 1;
            }
        }
        assert_eq!(count, 14);
        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }
}
