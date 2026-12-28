//! Cross-platform bundled unified SIL OFL-1.1 font loader for `egui`
//! (**Pretendard** + **Pretendard JP** + **Noto Sans SC** + **JetBrains Mono**)
//! with OS system font fallbacks.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use egui::{FontData, FontDefinitions, FontFamily};

use crate::i18n::UiLanguage;

fn bundled_candidates(file_name: &str) -> Vec<PathBuf> {
    let mut paths = Vec::with_capacity(9);
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        // MSIX / portable release layout (`<app>\Fonts\*.ttf`).
        paths.push(dir.join("Fonts").join(file_name));
        if let Some(parent) = dir.parent() {
            // Linux package layout (`.deb`, AppImage, Flatpak `/app`, Snap `$SNAP`).
            paths.push(
                parent
                    .join("share")
                    .join("metapouch")
                    .join("fonts")
                    .join(file_name),
            );
            // Cargo dev/release layout (`target\<profile>\` -> `assets\fonts\`).
            paths.push(parent.join("assets").join("fonts").join(file_name));
            if let Some(root) = parent.parent() {
                paths.push(root.join("assets").join("fonts").join(file_name));
            }
        }
    }
    paths.push(PathBuf::from("assets").join("fonts").join(file_name));
    paths.push(PathBuf::from("/usr/share/metapouch/fonts").join(file_name));
    paths.push(PathBuf::from("/app/share/metapouch/fonts").join(file_name));
    if let Some(snap) = std::env::var_os("SNAP").filter(|s| !s.is_empty()) {
        paths.push(
            PathBuf::from(snap)
                .join("share")
                .join("metapouch")
                .join("fonts")
                .join(file_name),
        );
    }
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        paths.push(
            PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts")
                .join(file_name),
        );
    }
    paths
}

fn load_bundled_or_system(bundled_name: &str, system_fallbacks: &[&str]) -> Option<Arc<FontData>> {
    for path in bundled_candidates(bundled_name) {
        if let Ok(bytes) = fs::read(&path) {
            return Some(Arc::new(FontData::from_owned(bytes)));
        }
    }
    for &path in system_fallbacks {
        if let Ok(bytes) = fs::read(path) {
            return Some(Arc::new(FontData::from_owned(bytes)));
        }
    }
    None
}

fn primary_font_key_for_language(lang: UiLanguage) -> &'static str {
    match lang {
        UiLanguage::Ko | UiLanguage::En | UiLanguage::Es => "pretendard",
        UiLanguage::Ja => "pretendard_jp",
        UiLanguage::Zh => "noto_sc",
    }
}

fn load_font_slot(key: &str) -> Option<Arc<FontData>> {
    match key {
        "pretendard" => {
            static SLOT: OnceLock<Option<Arc<FontData>>> = OnceLock::new();
            SLOT.get_or_init(|| {
                load_bundled_or_system(
                    "Pretendard-Medium.ttf",
                    &[
                        r"C:\Windows\Fonts\malgun.ttf",
                        r"C:\Windows\Fonts\gulim.ttc",
                        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                        "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
                        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
                        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    ],
                )
            })
            .clone()
        }
        "pretendard_jp" => {
            static SLOT: OnceLock<Option<Arc<FontData>>> = OnceLock::new();
            SLOT.get_or_init(|| {
                load_bundled_or_system(
                    "PretendardJP-Medium.ttf",
                    &[
                        r"C:\Windows\Fonts\YuGothR.ttc",
                        r"C:\Windows\Fonts\meiryo.ttc",
                        r"C:\Windows\Fonts\msgothic.ttc",
                        "/System/Library/Fonts/Hiragino Sans GB.ttc",
                        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
                    ],
                )
            })
            .clone()
        }
        "noto_sc" => {
            static SLOT: OnceLock<Option<Arc<FontData>>> = OnceLock::new();
            SLOT.get_or_init(|| {
                load_bundled_or_system(
                    "NotoSansSC-Medium.ttf",
                    &[
                        r"C:\Windows\Fonts\msyh.ttc",
                        r"C:\Windows\Fonts\simsun.ttc",
                        "/System/Library/Fonts/PingFang.ttc",
                        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
                    ],
                )
            })
            .clone()
        }
        "jetbrains_mono" => {
            static SLOT: OnceLock<Option<Arc<FontData>>> = OnceLock::new();
            SLOT.get_or_init(|| load_bundled_or_system("JetBrainsMono-Regular.ttf", &[]))
                .clone()
        }
        _ => None,
    }
}

/// Install the unified OFL-1.1 fonts lazily for `lang` (loading ONLY the active
/// language's primary font plus JetBrains Mono to keep tray RAM footprint low).
///
/// - **Proportional**: Pretendard (Ko/En/Es), Pretendard JP (Ja), Noto Sans SC (Zh).
/// - **Monospace**: JetBrains Mono first, followed by the active language font.
///
/// Returns the number of custom font faces successfully attached.
pub fn install_fonts_for_language(ctx: &egui::Context, lang: UiLanguage) -> usize {
    let mut fonts = FontDefinitions::default();
    let primary_key = primary_font_key_for_language(lang);

    let mut loaded_count = 0usize;
    let prop_family = fonts.families.entry(FontFamily::Proportional).or_default();
    if let Some(data) = load_font_slot(primary_key) {
        fonts.font_data.insert(primary_key.to_owned(), data);
        prop_family.insert(0, primary_key.to_owned());
        loaded_count += 1;
    }

    let mono_family = fonts.families.entry(FontFamily::Monospace).or_default();
    let mut mono_insert_idx = 0usize;
    if let Some(jb) = load_font_slot("jetbrains_mono") {
        fonts.font_data.insert("jetbrains_mono".to_owned(), jb);
        mono_family.insert(mono_insert_idx, "jetbrains_mono".to_owned());
        mono_insert_idx += 1;
        loaded_count += 1;
    }
    if fonts.font_data.contains_key(primary_key) {
        mono_family.insert(mono_insert_idx, primary_key.to_owned());
    }

    if loaded_count > 0 {
        ctx.set_fonts(fonts);
    }
    loaded_count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_candidates_include_linux_package_paths() {
        let candidates = bundled_candidates("Pretendard-Medium.ttf");
        assert!(candidates.contains(&PathBuf::from(
            "/usr/share/metapouch/fonts/Pretendard-Medium.ttf"
        )));
        assert!(candidates.contains(&PathBuf::from(
            "/app/share/metapouch/fonts/Pretendard-Medium.ttf"
        )));
    }

    #[test]
    fn primary_font_key_maps_all_five_languages() {
        assert_eq!(primary_font_key_for_language(UiLanguage::Ko), "pretendard");
        assert_eq!(primary_font_key_for_language(UiLanguage::En), "pretendard");
        assert_eq!(primary_font_key_for_language(UiLanguage::Es), "pretendard");
        assert_eq!(
            primary_font_key_for_language(UiLanguage::Ja),
            "pretendard_jp"
        );
        assert_eq!(primary_font_key_for_language(UiLanguage::Zh), "noto_sc");
    }
}
