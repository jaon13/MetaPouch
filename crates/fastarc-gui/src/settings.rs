//! Persistent user preferences and Metapy mood palette definitions for MetaPouch.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::LanguagePref;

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
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let saved_version = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|v| v.get("schema_version").and_then(serde_json::Value::as_u64))
            .unwrap_or(0);
        let mut settings = serde_json::from_str::<Self>(&raw).unwrap_or_default();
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
}
