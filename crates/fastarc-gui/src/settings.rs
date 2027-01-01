//! Persistent user preferences and Metapy mood palette definitions for MetaPouch.

use std::path::{Path, PathBuf};

use fastarc_core::{CleanExcludePreset, CodecId, CompressOptions, FormatId};
use serde::{Deserialize, Serialize};

use crate::i18n::LanguagePref;
use crate::image_diet::ImageDietOptions;

/// Pre-configured format used by the Explorer overlay Quick Compress button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum QuickCompressFormat {
    #[default]
    Mpch,
    Zip,
    SevenZ,
}

impl QuickCompressFormat {
    pub const ALL: &'static [Self] = &[Self::Mpch, Self::Zip, Self::SevenZ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mpch => "MPCH",
            Self::Zip => "ZIP",
            Self::SevenZ => "7Z",
        }
    }

    #[must_use]
    pub const fn format_id(self) -> FormatId {
        match self {
            Self::Mpch => FormatId::Mpch,
            Self::Zip => FormatId::Zip,
            Self::SevenZ => FormatId::SevenZ,
        }
    }

    #[must_use]
    pub const fn codec_id(self) -> CodecId {
        match self {
            Self::Mpch => CodecId::Zstd,
            Self::Zip => CodecId::Deflate,
            Self::SevenZ => CodecId::Xz,
        }
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Mpch => "mpch",
            Self::Zip => "zip",
            Self::SevenZ => "7z",
        }
    }
}

/// Pre-configured compression strength used by Quick Compress and the overlay options sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum QuickCompressLevel {
    Store,
    Fast,
    #[default]
    Normal,
    Max,
}

impl QuickCompressLevel {
    pub const ALL: &'static [Self] = &[Self::Store, Self::Fast, Self::Normal, Self::Max];

    #[must_use]
    pub const fn label(self, s: &crate::i18n::Strings) -> &'static str {
        match self {
            Self::Store => s.lvl_store,
            Self::Fast => s.lvl_fast,
            Self::Normal => s.lvl_normal,
            Self::Max => s.lvl_max,
        }
    }

    #[must_use]
    pub const fn resolved_codec(self, fmt: QuickCompressFormat) -> CodecId {
        match self {
            Self::Store => CodecId::Store,
            Self::Fast | Self::Normal | Self::Max => fmt.codec_id(),
        }
    }

    #[must_use]
    pub const fn codec_level(self, fmt: QuickCompressFormat) -> i32 {
        match (self, fmt) {
            (Self::Store, _) => 0,
            (Self::Fast, QuickCompressFormat::Mpch) => 1,
            (Self::Fast, QuickCompressFormat::Zip) => 3,
            (Self::Fast, QuickCompressFormat::SevenZ) => 2,
            (Self::Normal, QuickCompressFormat::Mpch) => 9,
            (Self::Normal, QuickCompressFormat::Zip) => 6,
            (Self::Normal, QuickCompressFormat::SevenZ) => 5,
            (Self::Max, QuickCompressFormat::Mpch) => 16,
            (Self::Max, QuickCompressFormat::Zip) => 9,
            (Self::Max, QuickCompressFormat::SevenZ) => 7,
        }
    }

    #[must_use]
    pub const fn chunk_size(self) -> usize {
        match self {
            Self::Store | Self::Fast => 2 * 1024 * 1024,
            Self::Normal => 4 * 1024 * 1024,
            Self::Max => 8 * 1024 * 1024,
        }
    }
}

/// Persisted preset used by the Explorer overlay Quick Compress button and mini options sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickCompressConfig {
    pub format: QuickCompressFormat,
    pub level: QuickCompressLevel,
    pub skip_incompressible: bool,
    pub align_4k: bool,
}

impl Default for QuickCompressConfig {
    fn default() -> Self {
        Self {
            format: QuickCompressFormat::Mpch,
            level: QuickCompressLevel::Normal,
            skip_incompressible: true,
            align_4k: false,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Split a user-entered exclude pattern string on commas, semicolons, or whitespace.
#[must_use]
pub fn parse_custom_excludes(raw: &str) -> Vec<String> {
    raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Quick exclude-rule presets for common developer and photography workflows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExcludeProfile {
    Rust,
    Node,
    Unity,
    Photo,
}

impl ExcludeProfile {
    pub const ALL: &'static [Self] = &[Self::Rust, Self::Node, Self::Unity, Self::Photo];

    #[must_use]
    pub const fn patterns(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["target/", "*.rlib", "*.pdb"],
            Self::Node => &["node_modules/", ".next/", "dist/", "*.log"],
            Self::Unity => &["Library/", "Temp/", "Logs/", "Obj/", "Builds/"],
            Self::Photo => &["*.xmp", "*.lrprev", "*.thm", "Thumbs.db", ".DS_Store"],
        }
    }

    #[must_use]
    pub const fn label(self, s: &crate::i18n::Strings) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Node => "Node",
            Self::Unity => "Unity",
            Self::Photo => s.exclude_profile_photo,
        }
    }

    /// Returns `true` when every glob pattern in this profile is already present in `raw`.
    #[must_use]
    pub fn is_active_in(self, raw: &str) -> bool {
        let existing = parse_custom_excludes(raw);
        self.patterns()
            .iter()
            .all(|pat| existing.iter().any(|e| e == pat))
    }

    /// Toggle this profile's patterns inside a comma-separated `custom_excludes` string.
    #[must_use]
    pub fn toggle_in(self, raw: &str) -> String {
        let mut items = parse_custom_excludes(raw);
        if self.is_active_in(raw) {
            let pats = self.patterns();
            items.retain(|item| !pats.iter().any(|p| p == item));
        } else {
            for &pat in self.patterns() {
                if !items.iter().any(|existing| existing == pat) {
                    items.push(pat.to_owned());
                }
            }
        }
        items.join(", ")
    }
}

impl QuickCompressConfig {
    #[must_use]
    pub fn to_compress_options(
        self,
        threads: Option<usize>,
        clean_preset: CleanExcludePreset,
        respect_gitignore: bool,
        custom_excludes: Vec<String>,
    ) -> CompressOptions {
        let format = self.format.format_id();
        CompressOptions {
            format: Some(format),
            codec: Some(self.level.resolved_codec(self.format)),
            level: Some(self.level.codec_level(self.format)),
            threads,
            chunk_size: self.level.chunk_size(),
            align_4k: format == FormatId::Mpch && self.align_4k,
            skip_incompressible: self.skip_incompressible,
            clean_preset,
            respect_gitignore,
            custom_excludes,
            ..CompressOptions::default()
        }
    }

    #[must_use]
    pub fn summary_badge(self, s: &crate::i18n::Strings) -> String {
        format!("{} · {}", self.format.label(), self.level.label(s))
    }
}

/// Default cooldown between brief Metapy sponsor appearances (1 hour).
pub const DEFAULT_AD_COOLDOWN_SECS: u64 = 3600;
/// Maximum duration of each brief Metapy sponsor appearance (<= 15 seconds).
pub const AD_SHOW_DURATION_SECS: f32 = 13.5;

/// Selectable liquid-jelly color moods for the Metapy mascot and UI accents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum JellyMood {
    #[default]
    Blush,
    Azure,
    Peach,
    Aurora,
}

impl JellyMood {
    /// Human-readable display label for mood chips and tooltips.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Blush => "Blush",
            Self::Azure => "Azure",
            Self::Peach => "Peach",
            Self::Aurora => "Aurora",
        }
    }

    /// All supported moods in selector display order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::Blush, Self::Azure, Self::Peach, Self::Aurora]
    }

    /// Four linear-ish RGB anchor colors `(c1, c2, c3, c4)` driving the Metapy jelly shader.
    #[must_use]
    pub const fn shader_colors(self) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
        match self {
            Self::Blush => (
                [0.97, 0.45, 0.64],
                [0.99, 0.64, 0.78],
                [1.00, 0.85, 0.90],
                [0.99, 0.72, 0.62],
            ),
            Self::Azure => (
                [0.33, 0.56, 1.00],
                [0.56, 0.49, 1.00],
                [0.76, 0.53, 0.99],
                [0.40, 0.90, 0.92],
            ),
            Self::Peach => (
                [0.92, 0.53, 0.36],
                [0.96, 0.61, 0.57],
                [0.99, 0.87, 0.72],
                [0.82, 0.50, 0.54],
            ),
            Self::Aurora => (
                [0.50, 0.24, 0.94],
                [0.14, 0.83, 0.94],
                [0.96, 0.45, 0.71],
                [0.40, 0.42, 0.96],
            ),
        }
    }
}

/// Persisted MetaPouch desktop GUI settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetaPouchSettings {
    pub schema_version: u32,
    pub mood: JellyMood,
    pub dark_mode: bool,
    pub assistant_enabled: bool,
    pub normal_file_popup: bool,
    pub mpch_file_assoc: bool,
    pub dup_check: bool,
    pub metapy_pocket: bool,
    pub clean_compress: bool,
    pub img_tools: bool,
    pub mcp_ai_enabled: bool,
    pub language: LanguagePref,
    pub online_feed_enabled: bool,
    pub last_ad_shown_unix_secs: u64,
    pub start_with_windows: bool,
    pub quick_compress: QuickCompressConfig,
    pub smart_extract: bool,
    pub trash_after_extract: bool,
    pub clean_preset: CleanExcludePreset,
    #[serde(default = "default_true")]
    pub respect_gitignore: bool,
    #[serde(default)]
    pub custom_excludes: String,
    pub image_diet: ImageDietOptions,
}

impl Default for MetaPouchSettings {
    fn default() -> Self {
        Self {
            schema_version: 2,
            mood: JellyMood::Blush,
            dark_mode: true,
            assistant_enabled: true,
            normal_file_popup: false,
            mpch_file_assoc: true,
            dup_check: true,
            metapy_pocket: true,
            clean_compress: true,
            img_tools: true,
            mcp_ai_enabled: false,
            language: LanguagePref::Auto,
            online_feed_enabled: true,
            last_ad_shown_unix_secs: 0,
            start_with_windows: false,
            quick_compress: QuickCompressConfig::default(),
            smart_extract: true,
            trash_after_extract: false,
            clean_preset: CleanExcludePreset::OsJunk,
            respect_gitignore: true,
            custom_excludes: String::new(),
            image_diet: ImageDietOptions::default(),
        }
    }
}

impl MetaPouchSettings {
    /// Returns `true` when enough time has passed since the last sponsor appearance.
    #[must_use]
    pub const fn is_ad_cooldown_ready(&self, now_unix_secs: u64, cooldown_secs: u64) -> bool {
        self.last_ad_shown_unix_secs == 0
            || now_unix_secs.saturating_sub(self.last_ad_shown_unix_secs) >= cooldown_secs
    }

    /// Platform-standard settings file path:
    /// - Windows: `%APPDATA%/MetaPouch/settings.json`
    /// - Unix: `$XDG_CONFIG_HOME/metapouch/settings.json` or `~/.config/metapouch/settings.json`
    #[must_use]
    pub fn config_path() -> Option<PathBuf> {
        #[cfg(windows)]
        {
            std::env::var_os("APPDATA")
                .map(|dir| PathBuf::from(dir).join("MetaPouch").join("settings.json"))
        }
        #[cfg(not(windows))]
        {
            if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
                && !xdg.is_empty()
            {
                return Some(PathBuf::from(xdg).join("metapouch").join("settings.json"));
            }
            std::env::var_os("HOME").map(|home| {
                PathBuf::from(home)
                    .join(".config")
                    .join("metapouch")
                    .join("settings.json")
            })
        }
    }

    /// Load settings from [`Self::config_path`], returning defaults on missing or invalid data.
    #[must_use]
    pub fn load() -> Self {
        match Self::config_path() {
            Some(path) => Self::load_from(&path),
            None => Self::default(),
        }
    }

    /// Persist settings to [`Self::config_path`], logging any IO/serialization failure without panicking.
    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Err(err) = self.save_to(&path) {
            eprintln!(
                "MetaPouch: failed to save settings to {}: {err}",
                path.display()
            );
        }
    }

    fn load_from(path: &Path) -> Self {
        let Ok(raw_full) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let raw = raw_full.strip_prefix('\u{FEFF}').unwrap_or(&raw_full);
        let saved_version = serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .and_then(|v| v.get("schema_version").and_then(serde_json::Value::as_u64))
            .unwrap_or(0);
        let mut settings = serde_json::from_str::<Self>(raw).unwrap_or_default();
        if saved_version < 2 {
            // Migrate legacy default where `normal_file_popup` was unintentionally ON.
            settings.normal_file_popup = false;
            settings.mpch_file_assoc = true;
            settings.schema_version = 2;
        }
        settings
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("settings.json");
        let tmp_path = path.with_file_name(format!("{file_name}.tmp"));
        if let Err(err) = std::fs::write(&tmp_path, json) {
            if let Err(rm_err) = std::fs::remove_file(&tmp_path)
                && rm_err.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!(
                    "MetaPouch: failed to clean up temp settings file {}: {rm_err}",
                    tmp_path.display()
                );
            }
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&tmp_path, path) {
            if let Err(rm_err) = std::fs::remove_file(&tmp_path)
                && rm_err.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!(
                    "MetaPouch: failed to clean up temp settings file {}: {rm_err}",
                    tmp_path.display()
                );
            }
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mood_metadata_matches_spec() {
        assert_eq!(JellyMood::all().len(), 4);
        assert_eq!(JellyMood::default(), JellyMood::Blush);
        assert_eq!(JellyMood::Blush.label(), "Blush");
        assert_eq!(JellyMood::Azure.label(), "Azure");
        assert_eq!(JellyMood::Peach.label(), "Peach");
        assert_eq!(JellyMood::Aurora.label(), "Aurora");
    }

    #[test]
    fn settings_roundtrip_and_partial_fallback() {
        let unique = format!(
            "metapouch_settings_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        let path = dir.join("settings.json");

        let custom = MetaPouchSettings {
            schema_version: 2,
            mood: JellyMood::Azure,
            dark_mode: false,
            assistant_enabled: true,
            normal_file_popup: true,
            mpch_file_assoc: false,
            dup_check: true,
            metapy_pocket: false,
            clean_compress: true,
            img_tools: false,
            mcp_ai_enabled: true,
            language: LanguagePref::Ja,
            online_feed_enabled: false,
            last_ad_shown_unix_secs: 1_700_000_000,
            start_with_windows: true,
            quick_compress: QuickCompressConfig {
                format: QuickCompressFormat::Zip,
                level: QuickCompressLevel::Max,
                skip_incompressible: false,
                align_4k: false,
            },
            smart_extract: false,
            trash_after_extract: true,
            clean_preset: CleanExcludePreset::DevClean,
            respect_gitignore: false,
            custom_excludes: "*.log, secret/**".to_owned(),
            image_diet: ImageDietOptions {
                format: crate::image_diet::ImageDietFormat::WebP,
                quality: 90,
                max_dim: crate::image_diet::ImageMaxDim::Px1280,
                strip_exif: true,
                overwrite_original: true,
                keep_original_if_larger: false,
            },
        };
        let save_res = custom.save_to(&path);
        assert!(save_res.is_ok());

        let loaded = MetaPouchSettings::load_from(&path);
        assert_eq!(loaded, custom);

        // Legacy settings without schema_version migrate `normal_file_popup` to false
        assert!(std::fs::write(&path, r#"{"mood":"Blush","normal_file_popup":true}"#).is_ok());
        let migrated = MetaPouchSettings::load_from(&path);
        assert_eq!(migrated.schema_version, 2);
        assert!(!migrated.normal_file_popup);
        assert!(migrated.mpch_file_assoc);
        assert!(migrated.smart_extract);
        assert!(!migrated.trash_after_extract);
        assert_eq!(migrated.clean_preset, CleanExcludePreset::OsJunk);
        assert!(migrated.respect_gitignore);
        assert!(migrated.custom_excludes.is_empty());
        assert_eq!(migrated.image_diet, ImageDietOptions::default());

        // Partial JSON keeps defaults for unspecified fields
        assert!(std::fs::write(&path, r#"{"mood":"Aurora"}"#).is_ok());
        let partial = MetaPouchSettings::load_from(&path);
        assert_eq!(partial.mood, JellyMood::Aurora);
        assert!(partial.dark_mode);
        assert!(!partial.normal_file_popup);
        assert!(partial.metapy_pocket);
        assert!(!partial.mcp_ai_enabled);
        assert_eq!(partial.language, LanguagePref::Auto);
        assert!(partial.online_feed_enabled);
        assert_eq!(partial.last_ad_shown_unix_secs, 0);
        assert!(partial.smart_extract);
        assert!(!partial.trash_after_extract);
        assert_eq!(partial.clean_preset, CleanExcludePreset::OsJunk);
        assert!(partial.respect_gitignore);
        assert!(partial.custom_excludes.is_empty());
        assert_eq!(partial.image_diet, ImageDietOptions::default());

        // Corrupt JSON falls back cleanly to Default
        assert!(std::fs::write(&path, "{not valid json").is_ok());
        let corrupt = MetaPouchSettings::load_from(&path);
        assert_eq!(corrupt, MetaPouchSettings::default());

        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }

    #[test]
    fn ad_cooldown_respects_elapsed_seconds_and_clock_skew() {
        let mut s = MetaPouchSettings::default();
        assert!(s.is_ad_cooldown_ready(1_000, DEFAULT_AD_COOLDOWN_SECS));
        s.last_ad_shown_unix_secs = 1_000;
        assert!(!s.is_ad_cooldown_ready(900, DEFAULT_AD_COOLDOWN_SECS));
        assert!(!s.is_ad_cooldown_ready(1_000 + 3_599, DEFAULT_AD_COOLDOWN_SECS));
        assert!(s.is_ad_cooldown_ready(1_000 + 3_600, DEFAULT_AD_COOLDOWN_SECS));
        assert!(s.is_ad_cooldown_ready(1_000 + 7_200, DEFAULT_AD_COOLDOWN_SECS));
    }

    #[test]
    fn quick_compress_config_defaults_and_options() {
        let cfg = QuickCompressConfig::default();
        assert_eq!(cfg.format, QuickCompressFormat::Mpch);
        assert_eq!(cfg.level, QuickCompressLevel::Normal);
        assert!(cfg.skip_incompressible);
        assert!(!cfg.align_4k);

        let opts = cfg.to_compress_options(None, CleanExcludePreset::OsJunk, true, Vec::new());
        assert_eq!(opts.format, Some(FormatId::Mpch));
        assert_eq!(opts.codec, Some(CodecId::Zstd));
        assert_eq!(opts.level, Some(9));
        assert_eq!(opts.chunk_size, 4 * 1024 * 1024);
        assert!(!opts.align_4k);
        assert!(opts.skip_incompressible);
        assert_eq!(opts.clean_preset, CleanExcludePreset::OsJunk);
        assert!(opts.respect_gitignore);
        assert!(opts.custom_excludes.is_empty());

        let store_cfg = QuickCompressConfig {
            format: QuickCompressFormat::Zip,
            level: QuickCompressLevel::Store,
            skip_incompressible: false,
            align_4k: true,
        };
        let excludes = parse_custom_excludes("*.log, secret/**;  *.tmp\nbuild/");
        assert_eq!(excludes, vec!["*.log", "secret/**", "*.tmp", "build/"]);
        let store_opts = store_cfg.to_compress_options(
            Some(4),
            CleanExcludePreset::DevClean,
            false,
            excludes.clone(),
        );
        assert_eq!(store_opts.format, Some(FormatId::Zip));
        assert_eq!(store_opts.codec, Some(CodecId::Store));
        assert_eq!(store_opts.level, Some(0));
        assert_eq!(store_opts.threads, Some(4));
        assert!(!store_opts.align_4k);
        assert_eq!(store_opts.clean_preset, CleanExcludePreset::DevClean);
        assert!(!store_opts.respect_gitignore);
        assert_eq!(store_opts.custom_excludes, excludes);

        let partial: QuickCompressConfig =
            serde_json::from_str(r#"{"format":"Zip"}"#).unwrap_or_default();
        assert_eq!(partial.format, QuickCompressFormat::Zip);
        assert_eq!(partial.level, QuickCompressLevel::Normal);
        assert!(partial.skip_incompressible);
        assert!(!partial.align_4k);
    }

    #[test]
    fn load_from_strips_optional_utf8_bom() {
        let unique = format!(
            "metapouch_bom_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let path = dir.join("settings.json");

        let json_with_bom = "\u{FEFF}{\"schema_version\":2,\"mood\":\"Peach\",\"dark_mode\":false,\"custom_excludes\":\"*.tmp\"}";
        assert!(std::fs::write(&path, json_with_bom).is_ok());
        let loaded = MetaPouchSettings::load_from(&path);
        assert_eq!(loaded.mood, JellyMood::Peach);
        assert!(!loaded.dark_mode);
        assert_eq!(loaded.custom_excludes, "*.tmp");
        assert_eq!(loaded.schema_version, 2);

        let legacy_bom = "\u{FEFF}{\"mood\":\"Azure\",\"normal_file_popup\":true}";
        assert!(std::fs::write(&path, legacy_bom).is_ok());
        let migrated = MetaPouchSettings::load_from(&path);
        assert_eq!(migrated.mood, JellyMood::Azure);
        assert_eq!(migrated.schema_version, 2);
        assert!(!migrated.normal_file_popup);

        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }

    #[test]
    fn exclude_profile_toggles_cleanly() {
        let mut raw = String::new();
        assert!(!ExcludeProfile::Rust.is_active_in(&raw));
        raw = ExcludeProfile::Rust.toggle_in(&raw);
        assert!(ExcludeProfile::Rust.is_active_in(&raw));
        assert!(raw.contains("target/"));

        raw = ExcludeProfile::Photo.toggle_in(&raw);
        assert!(ExcludeProfile::Rust.is_active_in(&raw));
        assert!(ExcludeProfile::Photo.is_active_in(&raw));

        raw = ExcludeProfile::Rust.toggle_in(&raw);
        assert!(!ExcludeProfile::Rust.is_active_in(&raw));
        assert!(ExcludeProfile::Photo.is_active_in(&raw));

        raw = ExcludeProfile::Unity.toggle_in(&raw);
        assert!(ExcludeProfile::Unity.is_active_in(&raw));
        raw = ExcludeProfile::Node.toggle_in(&raw);
        assert!(ExcludeProfile::Node.is_active_in(&raw));
    }
}
