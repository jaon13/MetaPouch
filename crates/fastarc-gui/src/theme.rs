//! Luminous Aurora Glass AI theme (`Neural` Dark & `Luminous` Light)
//! with soft indigo/cyan/magenta gradients, unified codec signature colors,
//! and sleek aurora border framing.

use egui::{Color32, CornerRadius, Mesh, Painter, Pos2, Rect, Stroke, Visuals, epaint::Vertex};
use fastarc_core::CodecId;

use crate::settings::JellyMood;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeVariant {
    #[default]
    Dark,
    Light,
}

impl ThemeVariant {
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Neural",
            Self::Light => "Luminous",
        }
    }
}

/// Color palette for the Neural AI Aurora Glass UI.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct CleanroomPalette {
    pub variant: ThemeVariant,
    pub window_bg: Color32,
    pub surface_bg: Color32,
    pub card_bg: Color32,
    pub input_bg: Color32,
    pub border: Color32,
    pub grid_line: Color32,
    pub header_bg: Color32,
    pub header_border: Color32,
    pub row_bg: Color32,
    pub row_stripe: Color32,
    pub row_hover: Color32,
    pub row_selected: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub header_text: Color32,
    pub accent: Color32,
    pub accent_secondary: Color32,
    pub accent_aurora: Color32,
    pub accent_text: Color32,
    pub info: Color32,
    pub info_bg: Color32,
    pub success: Color32,
    pub success_bg: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub neutral_badge_bg: Color32,
    pub scroll_track: Color32,
    pub scroll_thumb: Color32,
    pub overlay_backdrop: Color32,
    pub viewport_bg_top: Color32,
    pub viewport_bg_bottom: Color32,
    pub holo_grid: Color32,
}

impl CleanroomPalette {
    #[must_use]
    pub const fn for_variant(variant: ThemeVariant) -> Self {
        match variant {
            ThemeVariant::Dark => Self::DARK,
            ThemeVariant::Light => Self::LIGHT,
        }
    }

    pub const DARK: Self = Self {
        variant: ThemeVariant::Dark,
        window_bg: Color32::from_rgb(0x07, 0x07, 0x12),
        surface_bg: Color32::from_rgb(0x0E, 0x0F, 0x1F),
        card_bg: Color32::from_rgb(0x15, 0x17, 0x2E),
        input_bg: Color32::from_rgb(0x0A, 0x0B, 0x18),
        border: Color32::from_rgb(0x26, 0x2A, 0x4D),
        grid_line: Color32::from_rgb(0x1B, 0x1E, 0x38),
        header_bg: Color32::from_rgb(0x0B, 0x0C, 0x1B),
        header_border: Color32::from_rgb(0x2E, 0x34, 0x60),
        row_bg: Color32::from_rgb(0x0C, 0x0D, 0x1B),
        row_stripe: Color32::from_rgb(0x10, 0x12, 0x24),
        row_hover: Color32::from_rgb(0x1B, 0x1F, 0x3B),
        row_selected: Color32::from_rgb(0x23, 0x25, 0x52),
        text_primary: Color32::from_rgb(0xF0, 0xF2, 0xFF),
        text_muted: Color32::from_rgb(0x96, 0x9C, 0xC2),
        header_text: Color32::from_rgb(0xC7, 0xCD, 0xF4),
        accent: Color32::from_rgb(0x81, 0x8C, 0xF8), // Neural Indigo
        accent_secondary: Color32::from_rgb(0x22, 0xD3, 0xEE), // Synapse Cyan
        accent_aurora: Color32::from_rgb(0xF4, 0x72, 0xB6), // Plasma Magenta
        accent_text: Color32::from_rgb(0x08, 0x09, 0x14),
        info: Color32::from_rgb(0x38, 0xBD, 0xF8),
        info_bg: Color32::from_rgb(0x14, 0x22, 0x42),
        success: Color32::from_rgb(0x34, 0xD3, 0x99),
        success_bg: Color32::from_rgb(0x0E, 0x2B, 0x24),
        warning: Color32::from_rgb(0xFB, 0xBF, 0x24),
        warning_bg: Color32::from_rgb(0x32, 0x24, 0x10),
        danger: Color32::from_rgb(0xFB, 0x71, 0x85),
        danger_bg: Color32::from_rgb(0x36, 0x15, 0x25),
        neutral_badge_bg: Color32::from_rgb(0x1E, 0x22, 0x40),
        scroll_track: Color32::from_rgb(0x09, 0x0A, 0x16),
        scroll_thumb: Color32::from_rgb(0x3B, 0x40, 0x70),
        overlay_backdrop: Color32::from_rgba_premultiplied(0x06, 0x06, 0x12, 0xCC),
        viewport_bg_top: Color32::from_rgb(0x06, 0x06, 0x12),
        viewport_bg_bottom: Color32::from_rgb(0x12, 0x10, 0x2C),
        holo_grid: Color32::from_rgba_premultiplied(0x1A, 0x1D, 0x38, 0x38),
    };

    pub const LIGHT: Self = Self {
        variant: ThemeVariant::Light,
        window_bg: Color32::from_rgb(0xF3, 0xF4, 0xFB),
        surface_bg: Color32::from_rgb(0xFA, 0xF9, 0xFF),
        card_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        input_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        border: Color32::from_rgb(0xBD, 0xC3, 0xE0),
        grid_line: Color32::from_rgb(0xE0, 0xE2, 0xF2),
        header_bg: Color32::from_rgb(0xEC, 0xEE, 0xF9),
        header_border: Color32::from_rgb(0xC8, 0xCC, 0xE8),
        row_bg: Color32::from_rgb(0xFA, 0xF9, 0xFF),
        row_stripe: Color32::from_rgb(0xF1, 0xF2, 0xFA),
        row_hover: Color32::from_rgb(0xE4, 0xE7, 0xF8),
        row_selected: Color32::from_rgb(0xE0, 0xE4, 0xFF),
        text_primary: Color32::from_rgb(0x13, 0x14, 0x2B),
        text_muted: Color32::from_rgb(0x43, 0x48, 0x6B),
        header_text: Color32::from_rgb(0x28, 0x2C, 0x52),
        accent: Color32::from_rgb(0x63, 0x66, 0xF1),
        accent_secondary: Color32::from_rgb(0x0E, 0xA5, 0xE9),
        accent_aurora: Color32::from_rgb(0xEC, 0x48, 0x99),
        accent_text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        info: Color32::from_rgb(0x02, 0x84, 0xC7),
        info_bg: Color32::from_rgb(0xE0, 0xF2, 0xFE),
        success: Color32::from_rgb(0x05, 0x96, 0x69),
        success_bg: Color32::from_rgb(0xD1, 0xFA, 0xE5),
        warning: Color32::from_rgb(0xD9, 0x77, 0x06),
        warning_bg: Color32::from_rgb(0xFE, 0xF3, 0xC7),
        danger: Color32::from_rgb(0xE1, 0x1D, 0x48),
        danger_bg: Color32::from_rgb(0xFF, 0xE4, 0xE6),
        neutral_badge_bg: Color32::from_rgb(0xE2, 0xE5, 0xF5),
        scroll_track: Color32::from_rgb(0xEB, 0xED, 0xF7),
        scroll_thumb: Color32::from_rgb(0xA3, 0xA9, 0xCC),
        overlay_backdrop: Color32::from_rgba_premultiplied(0x0C, 0x0D, 0x22, 0x8C),
        viewport_bg_top: Color32::from_rgb(0x09, 0x09, 0x1A),
        viewport_bg_bottom: Color32::from_rgb(0x1B, 0x16, 0x3D),
        holo_grid: Color32::from_rgba_premultiplied(0x28, 0x2C, 0x5A, 0x42),
    };
}

/// Unified luminous codec signature colors harmonized with the Neural Aurora palette.
#[must_use]
pub const fn codec_energy_color(codec: CodecId) -> Color32 {
    match codec {
        CodecId::Zstd => Color32::from_rgb(0x22, 0xD3, 0xEE),
        CodecId::Deflate => Color32::from_rgb(0x81, 0x8C, 0xF8),
        CodecId::Lz4 | CodecId::Snappy => Color32::from_rgb(0xFB, 0xBF, 0x24),
        CodecId::Brotli => Color32::from_rgb(0xF4, 0x72, 0xB6),
        CodecId::Bzip2 => Color32::from_rgb(0xFB, 0x71, 0x85),
        CodecId::Xz | CodecId::Lzma | CodecId::Lzip => Color32::from_rgb(0xA7, 0x8B, 0xFA),
        CodecId::Store => Color32::from_rgb(0x74, 0x7A, 0x9C),
    }
}

/// Interpolate smoothly between two colors (`t` in `0.0..=1.0`).
#[must_use]
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let k = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * k).round() as u8 };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// Mood-driven accent triad `(primary, secondary, ring)` matching the 4 Metapy shader moods.
#[must_use]
pub const fn mood_accent(mood: JellyMood) -> (Color32, Color32, Color32) {
    match mood {
        JellyMood::Blush => (
            Color32::from_rgb(0xF7, 0x73, 0xA3),
            Color32::from_rgb(0xFC, 0xA3, 0xC7),
            Color32::from_rgb(0xFF, 0xD9, 0xE6),
        ),
        JellyMood::Azure => (
            Color32::from_rgb(0x54, 0x8F, 0xFF),
            Color32::from_rgb(0x8F, 0x7D, 0xFF),
            Color32::from_rgb(0x66, 0xE6, 0xEB),
        ),
        JellyMood::Peach => (
            Color32::from_rgb(0xEB, 0x87, 0x5C),
            Color32::from_rgb(0xF5, 0x9C, 0x91),
            Color32::from_rgb(0xFC, 0xDD, 0xB8),
        ),
        JellyMood::Aurora => (
            Color32::from_rgb(0x80, 0x3D, 0xF0),
            Color32::from_rgb(0x24, 0xD4, 0xF0),
            Color32::from_rgb(0xF5, 0x73, 0xB5),
        ),
    }
}

/// Paint a smooth horizontal gradient pill (useful for primary CTA buttons and progress bars).
pub fn paint_gradient_pill(
    painter: &Painter,
    rect: Rect,
    c_left: Color32,
    c_right: Color32,
    rounding: f32,
) {
    let w = rect.width();
    let h = rect.height();
    if w <= 0.5 || h <= 0.5 {
        return;
    }

    let r = rounding.clamp(0.0, h.min(w) * 0.5);
    let cols: usize = 24;
    let mut mesh = Mesh::default();
    let uv = egui::epaint::WHITE_UV;

    for i in 0..=cols {
        let t = i as f32 / cols as f32;
        let x = rect.left() + w * t;
        let dx_left = (rect.left() + r) - x;
        let dx_right = x - (rect.right() - r);
        let dx = dx_left.max(dx_right).max(0.0);
        let y_inset = if r > 0.0 && dx > 0.0 {
            let chord = (r * r - dx * dx).max(0.0).sqrt();
            (r - chord).clamp(0.0, h * 0.5)
        } else {
            0.0
        };
        let col = lerp_color(c_left, c_right, t);
        mesh.vertices.push(Vertex {
            pos: Pos2::new(x, rect.top() + y_inset),
            uv,
            color: col,
        });
        mesh.vertices.push(Vertex {
            pos: Pos2::new(x, rect.bottom() - y_inset),
            uv,
            color: col,
        });
    }

    for i in 0..cols as u32 {
        let base = i * 2;
        mesh.indices.extend_from_slice(&[base, base + 2, base + 1]);
        mesh.indices
            .extend_from_slice(&[base + 1, base + 2, base + 3]);
    }

    painter.add(egui::Shape::mesh(mesh));
}

/// Apply the Aurora Glass AI visuals and softer rounded modern spacing tokens.
pub fn apply_cleanroom_visuals(ctx: &egui::Context, variant: ThemeVariant) {
    let p = CleanroomPalette::for_variant(variant);
    let mut visuals = match variant {
        ThemeVariant::Dark => Visuals::dark(),
        ThemeVariant::Light => Visuals::light(),
    };

    visuals.panel_fill = p.surface_bg;
    visuals.window_fill = p.card_bg;
    visuals.extreme_bg_color = match variant {
        ThemeVariant::Dark => p.input_bg,
        ThemeVariant::Light => Color32::from_rgb(0xF5, 0xF6, 0xFC),
    };
    visuals.faint_bg_color = p.row_stripe;
    visuals.override_text_color = Some(p.text_primary);
    visuals.selection.bg_fill = p.row_selected;
    visuals.selection.stroke = Stroke::new(1.2_f32, p.accent);
    visuals.window_stroke = Stroke::new(1.0_f32, p.border);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);

    visuals.widgets.noninteractive.bg_fill = p.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    let (inactive_bg, inactive_border, hovered_bg, active_bg) = match variant {
        ThemeVariant::Dark => (
            Color32::from_rgb(0x23, 0x27, 0x4A),
            Color32::from_rgb(0x54, 0x5C, 0x96),
            Color32::from_rgb(0x2D, 0x32, 0x60),
            Color32::from_rgb(0x37, 0x3E, 0x76),
        ),
        ThemeVariant::Light => (
            Color32::from_rgb(0xE2, 0xE6, 0xF6),
            Color32::from_rgb(0x7B, 0x83, 0xAD),
            Color32::from_rgb(0xD4, 0xDB, 0xF5),
            Color32::from_rgb(0xC2, 0xCC, 0xF0),
        ),
    };

    visuals.widgets.inactive.bg_fill = inactive_bg;
    visuals.widgets.inactive.weak_bg_fill = p.neutral_badge_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.25_f32, inactive_border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.6_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = hovered_bg;
    visuals.widgets.hovered.weak_bg_fill = hovered_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.4_f32, p.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.8_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = active_bg;
    visuals.widgets.active.weak_bg_fill = active_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.4_f32, p.accent_secondary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.8_f32, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = egui::Margin::same(14);
    ctx.set_style(style);
}
