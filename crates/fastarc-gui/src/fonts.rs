//! Cross-platform Korean/CJK system font loader for `egui`.

use std::fs;

use egui::{FontData, FontDefinitions, FontFamily};

/// Install the first available OS CJK font as fallback for proportional & monospace text.
/// Returns the loaded font path when successful, or `None` if no system CJK font was found.
pub fn install_cjk_fallback_fonts(ctx: &egui::Context) -> Option<&'static str> {
    let candidates: &[&str] = &[
        // Windows
        r"C:\Windows\Fonts\malgun.ttf",
        r"C:\Windows\Fonts\gulim.ttc",
        // macOS
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
        // Linux
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
    ];

    let mut fonts = FontDefinitions::default();
    for &path in candidates {
        if let Ok(bytes) = fs::read(path) {
            fonts.font_data.insert(
                "cjk_fallback".to_owned(),
                FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .push("cjk_fallback".to_owned());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push("cjk_fallback".to_owned());
            ctx.set_fonts(fonts);
            return Some(path);
        }
    }
    None
}
