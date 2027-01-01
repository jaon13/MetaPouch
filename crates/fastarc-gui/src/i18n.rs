//! 5-language UI localization (`한국어`, `English`, `中文`, `日本語`, `Español`)
//! with automatic OS locale detection and concise copy sized for `Meta-Pouch`.

use serde::{Deserialize, Serialize};

/// Active display language used across the main window, Explorer overlay, tray, and dialogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiLanguage {
    Ko,
    #[default]
    En,
    Zh,
    Ja,
    Es,
}

impl UiLanguage {
    #[cfg(test)]
    pub const ALL: &'static [Self] = &[Self::Ko, Self::En, Self::Zh, Self::Ja, Self::Es];

    /// Compact chip label for tight popover buttons.
    #[must_use]
    pub const fn chip_label(self) -> &'static str {
        match self {
            Self::Ko => "한국어",
            Self::En => "EN",
            Self::Zh => "中文",
            Self::Ja => "日本語",
            Self::Es => "ES",
        }
    }

    /// Encode as a `u8` for lock-free atomic sharing with the Win32 tray thread.
    #[must_use]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Ko => 0,
            Self::En => 1,
            Self::Zh => 2,
            Self::Ja => 3,
            Self::Es => 4,
        }
    }

    /// Decode from a `u8` produced by [`Self::to_u8`].
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Ko,
            2 => Self::Zh,
            3 => Self::Ja,
            4 => Self::Es,
            _ => Self::En,
        }
    }

    /// Parse a locale tag (e.g. `ko-KR`, `zh_CN.UTF-8`, `ja-JP`, `es-MX`), defaulting to English.
    #[must_use]
    pub fn from_tag(tag: &str) -> Self {
        let lower = tag.trim().to_ascii_lowercase();
        let primary = lower
            .split(['-', '_', '.'])
            .next()
            .unwrap_or(lower.as_str());
        match primary {
            "ko" | "kor" => Self::Ko,
            "zh" | "zho" | "chi" => Self::Zh,
            "ja" | "jpn" => Self::Ja,
            "es" | "spa" => Self::Es,
            _ => Self::En,
        }
    }

    /// Strictly parse a CLI `--lang <code>` value, returning `None` if unrecognized.
    #[must_use]
    pub fn try_from_cli(arg: &str) -> Option<Self> {
        let lower = arg.trim().to_ascii_lowercase();
        match lower.as_str() {
            "ko" | "ko-kr" | "kr" => Some(Self::Ko),
            "en" | "en-us" | "en-gb" => Some(Self::En),
            "zh" | "zh-cn" | "zh-hans" | "zh-tw" | "cn" => Some(Self::Zh),
            "ja" | "ja-jp" | "jp" => Some(Self::Ja),
            "es" | "es-es" | "es-mx" | "es-419" => Some(Self::Es),
            _ => None,
        }
    }

    /// Detect the current operating system user UI language automatically.
    #[must_use]
    pub fn detect_os() -> Self {
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::Globalization::{
                GetUserDefaultLocaleName, GetUserDefaultUILanguage,
            };
            let mut buf = [0u16; 85];
            // SAFETY: `buf` is a writable 85-UTF16-unit stack buffer matching Windows LOCALE_NAME_MAX_LENGTH.
            let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
            if len > 1 {
                let slice_len = (len as usize).saturating_sub(1).min(buf.len());
                let tag = String::from_utf16_lossy(&buf[..slice_len]);
                return Self::from_tag(&tag);
            }
            // SAFETY: `GetUserDefaultUILanguage` takes no arguments and has no preconditions.
            let primary_lang = unsafe { GetUserDefaultUILanguage() } & 0x03FF;
            match primary_lang {
                0x12 => Self::Ko,
                0x04 => Self::Zh,
                0x11 => Self::Ja,
                0x0A => Self::Es,
                _ => Self::En,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
                if let Ok(val) = std::env::var(key)
                    && !val.is_empty()
                    && val != "C"
                    && val != "POSIX"
                {
                    return Self::from_tag(&val);
                }
            }
            Self::En
        }
    }
}

/// Persisted user language preference (`Auto` follows the OS language on launch).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LanguagePref {
    #[default]
    Auto,
    Ko,
    En,
    Zh,
    Ja,
    Es,
}

impl LanguagePref {
    /// Resolve `Auto` via [`UiLanguage::detect_os`] or return the pinned language.
    #[must_use]
    pub fn resolve(self) -> UiLanguage {
        match self {
            Self::Auto => UiLanguage::detect_os(),
            Self::Ko => UiLanguage::Ko,
            Self::En => UiLanguage::En,
            Self::Zh => UiLanguage::Zh,
            Self::Ja => UiLanguage::Ja,
            Self::Es => UiLanguage::Es,
        }
    }
}

/// Static localized string bundle for one [`UiLanguage`].
pub struct Strings {
    // Top bar & window chrome
    pub archive_default_title: &'static str,
    pub new_archive_title: &'static str,
    pub locked_pill: &'static str,
    pub unlocked_pill: &'static str,
    pub btn_close_tooltip: &'static str,
    pub btn_restore_tooltip: &'static str,
    pub btn_max_tooltip: &'static str,
    pub btn_min_tooltip: &'static str,
    pub btn_modules: &'static str,
    pub btn_new_compress: &'static str,
    pub btn_open: &'static str,
    pub tab_verify: &'static str,
    pub tab_extract: &'static str,
    pub tab_compress: &'static str,
    pub tab_diff: &'static str,

    // Modules popover
    pub modules_title: &'static str,
    pub opt_assistant: &'static str,
    pub opt_normal_popup: &'static str,
    pub opt_mpch_assoc: &'static str,
    pub assoc_registered: &'static str,
    pub assoc_removed: &'static str,
    pub assoc_failed: &'static str,
    pub opt_autostart: &'static str,
    pub autostart_enabled: &'static str,
    pub autostart_disabled: &'static str,
    pub autostart_failed: &'static str,
    pub opt_dup_check: &'static str,
    pub opt_pocket: &'static str,
    pub opt_clean_compress: &'static str,
    pub opt_respect_gitignore: &'static str,
    pub custom_excludes_label: &'static str,
    pub custom_excludes_hint: &'static str,
    pub exclude_profile_label: &'static str,
    pub exclude_profile_photo: &'static str,
    pub opt_smart_extract: &'static str,
    pub opt_trash_after_extract: &'static str,
    pub clean_preset_label: &'static str,
    pub clean_none: &'static str,
    pub clean_os_junk: &'static str,
    pub clean_dev_clean: &'static str,
    pub clean_os_short: &'static str,
    pub clean_dev_short: &'static str,
    pub opt_img_tools: &'static str,
    pub opt_mcp_ai: &'static str,
    pub opt_online_feed: &'static str,
    pub lang_section_label: &'static str,
    pub lang_auto_label: &'static str,
    pub btn_check_update: &'static str,
    pub btn_checking_update: &'static str,
    pub update_up_to_date: &'static str,
    pub update_check_failed: &'static str,
    pub btn_sponsor_inquiry: &'static str,
    pub sponsor_link_copied: &'static str,
    pub btn_quit_app: &'static str,

    // Hero headlines & states
    pub headline_loading_archive: &'static str,
    pub headline_drop_files: &'static str,
    pub headline_inspecting: &'static str,
    pub headline_locked: &'static str,
    pub headline_check_password: &'static str,
    pub headline_verifying_unlock: &'static str,
    pub headline_unlock_first: &'static str,
    pub headline_extracting: &'static str,
    pub headline_verifying: &'static str,
    pub headline_compressing_enc: &'static str,
    pub headline_compressing: &'static str,
    pub headline_stopping: &'static str,
    pub headline_error: &'static str,
    pub headline_no_archive: &'static str,
    pub headline_header_only_locked: &'static str,
    pub job_extract: &'static str,
    pub job_verify: &'static str,
    pub job_compress: &'static str,
    pub job_encrypt_compress: &'static str,
    pub job_quick_compress: &'static str,

    // Startup toasts & errors
    pub toast_font_missing: &'static str,
    pub toast_demo_hint: &'static str,
    pub toast_tray_started: &'static str,
    pub toast_select_archive_first: &'static str,
    pub toast_no_selected_items: &'static str,
    pub toast_add_compress_items: &'static str,
    pub toast_need_zip_pw: &'static str,
    pub toast_need_7z_pw: &'static str,
    pub toast_need_pw_or_key: &'static str,
    pub toast_need_pw_preview: &'static str,
    pub toast_path_copied: &'static str,
    pub toast_wait_active_job: &'static str,
    pub toast_assistant_on: &'static str,
    pub toast_assistant_off: &'static str,
    pub toast_wrong_pw: &'static str,
    pub toast_input_pw_or_key: &'static str,
    pub toast_ad_link_copied: &'static str,
    pub toast_ad_link_opened: &'static str,

    // Unlock capsule & encryption drawer
    pub pw_placeholder: &'static str,
    pub enc_pw_placeholder: &'static str,
    pub btn_show: &'static str,
    pub btn_hide: &'static str,
    pub btn_add_keyfile: &'static str,
    pub btn_unlock_open: &'static str,
    pub enc_on: &'static str,
    pub enc_off: &'static str,
    pub enc_none: &'static str,
    pub pw_empty: &'static str,
    pub pw_weak: &'static str,
    pub pw_fair: &'static str,
    pub pw_strong: &'static str,
    pub pw_very_strong: &'static str,
    pub locked_panel_title: &'static str,
    pub locked_panel_desc: &'static str,

    // Contents & virtual grid
    pub search_hint: &'static str,
    pub cat_all: &'static str,
    pub cat_files: &'static str,
    pub cat_dirs: &'static str,
    pub cat_large: &'static str,
    pub grid_col_path: &'static str,
    pub grid_col_raw: &'static str,
    pub grid_col_comp: &'static str,
    pub grid_col_ratio: &'static str,
    pub grid_col_codec: &'static str,
    pub grid_col_hash: &'static str,
    pub ctx_preview: &'static str,
    pub ctx_extract_single: &'static str,
    pub ctx_copy_path: &'static str,
    pub preview_title: &'static str,
    pub inspector_hint: &'static str,
    pub inspector_loading: &'static str,
    pub inspector_empty: &'static str,
    pub inspector_binary: &'static str,

    // Compress queue
    pub btn_add_files: &'static str,
    pub btn_add_folder: &'static str,
    pub btn_clear: &'static str,
    pub compress_drop_title: &'static str,
    pub compress_drop_desc: &'static str,
    pub folder_word: &'static str,
    pub dialog_pick_sample_dir: &'static str,

    // Action capsule & drop overlay
    pub target_folder: &'static str,
    pub target_here: &'static str,
    pub btn_stop: &'static str,
    pub verify_desc: &'static str,
    pub verify_ok: &'static str,
    pub verify_fail: &'static str,
    pub btn_run_verify: &'static str,
    pub btn_start_compress: &'static str,
    pub btn_start_encrypt: &'static str,
    pub drop_overlay_label: &'static str,

    // Quick jump (Ctrl+K)
    pub qj_hint: &'static str,
    pub qj_commands: &'static str,
    pub qj_entries: &'static str,
    pub qj_cmd_open: &'static str,
    pub qj_cmd_create: &'static str,
    pub qj_cmd_extract_all: &'static str,
    pub qj_cmd_extract_sel: &'static str,
    pub qj_cmd_verify: &'static str,
    pub qj_cmd_train_dict: &'static str,
    pub qj_cmd_toggle_theme: &'static str,

    // Compress settings bar
    pub compress_level_label: &'static str,
    pub lvl_store: &'static str,
    pub lvl_fast: &'static str,
    pub lvl_normal: &'static str,
    pub lvl_max: &'static str,
    pub opt_align_4k: &'static str,
    pub opt_skip_incomp: &'static str,
    pub opt_threads: &'static str,
    pub threads_auto: &'static str,

    // Interactive Metapy quips
    pub quip_pokes: [&'static str; 5],
    pub quip_pet: &'static str,
    pub quip_mood_jump: &'static str,
    pub quip_drop_ready: &'static str,

    // Metapy ad props (built-in offline fallback)
    pub ad_close_tooltip: &'static str,
    pub ad_panel_tooltip: &'static str,
    pub ad_stages: [(&'static str, &'static str, &'static str); 3],
    pub idle_ad: (&'static str, &'static str, &'static str),

    // Overlay radial labels & tray menu
    pub ov_extract_folder: &'static str,
    pub ov_extract_here: &'static str,
    pub ov_preview: &'static str,
    pub ov_verify: &'static str,
    pub ov_archive_diff: &'static str,
    pub ov_image_diet: &'static str,
    pub quick_compress_section: &'static str,
    pub ov_quick_compress: &'static str,
    pub ov_compress_options: &'static str,
    pub ov_sheet_save_default: &'static str,
    pub ov_sheet_start: &'static str,
    pub ov_sheet_advanced: &'static str,
    pub toast_quick_preset_saved: &'static str,
    pub ov_encrypt: &'static str,
    pub ov_pocket: &'static str,
    pub ov_pocket_badge_tip: &'static str,
    pub ov_pocket_copy: &'static str,
    pub ov_pocket_move: &'static str,
    pub ov_pocket_clear: &'static str,
    pub pocket_popover_title: &'static str,
    pub pocket_copy_to_folder: &'static str,
    pub pocket_move_to_folder: &'static str,
    pub pocket_compress_all: &'static str,
    pub pocket_clear_all: &'static str,
    pub pocket_empty: &'static str,
    pub ov_send_ai: &'static str,
    pub ov_delete: &'static str,
    pub ov_prev: &'static str,
    pub ov_more: &'static str,
    pub diff_title: &'static str,
    pub diff_open_pair: &'static str,
    pub diff_back: &'static str,
    pub diff_added: &'static str,
    pub diff_removed: &'static str,
    pub diff_modified: &'static str,
    pub diff_unchanged: &'static str,
    pub diff_empty: &'static str,
    pub diff_loading: &'static str,
    pub diff_extract_changed: &'static str,
    pub diff_text_hint: &'static str,
    pub diff_text_loading: &'static str,
    pub diff_text_binary: &'static str,
    pub diff_text_empty: &'static str,
    pub diff_text_truncated: &'static str,
    pub diff_patch_btn: &'static str,
    pub diff_search_hint: &'static str,
    pub diff_hunk_prev_tip: &'static str,
    pub diff_hunk_next_tip: &'static str,
    pub diff_copy_btn: &'static str,
    pub diff_copy_toast: &'static str,
    pub job_patch_export: &'static str,
    pub headline_patch_export: &'static str,
    pub headline_diffing: &'static str,
    pub img_diet_title: &'static str,
    pub loupe_compare_btn: &'static str,
    pub loupe_title: &'static str,
    pub loupe_before: &'static str,
    pub loupe_after: &'static str,
    pub loupe_loading: &'static str,
    pub loupe_quality: &'static str,
    pub loupe_close: &'static str,
    pub img_fmt_auto: &'static str,
    pub img_dim_orig: &'static str,
    pub img_strip_exif: &'static str,
    pub img_keep_original: &'static str,
    pub img_start: &'static str,
    pub img_overwrite: &'static str,
    pub headline_img_diet: &'static str,
    pub job_img_diet: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_tooltip: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_open: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_toggle: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_quit: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub mpch_file_type_name: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub mpch_open_verb: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_open: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_extract_folder: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_extract_here: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_compress_mpch: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_compress_zip: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_pocket_in: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_pocket_out_copy: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_pocket_out_move: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_pocket_compress: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_pocket_clear: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub ctx_open_app: &'static str,
}

const KO: Strings = Strings {
    archive_default_title: "아카이브",
    new_archive_title: "새 압축파일 만들기",
    locked_pill: "잠김",
    unlocked_pill: "잠금 해제됨",
    btn_close_tooltip: "창 닫기 (열린 내용 비우고 트레이 유지 · 완전 종료는 트레이 우클릭)",
    btn_restore_tooltip: "이전 크기로",
    btn_max_tooltip: "최대화",
    btn_min_tooltip: "최소화",
    btn_modules: "모듈",
    btn_new_compress: "새 압축",
    btn_open: "열기",
    tab_verify: "검사",
    tab_extract: "해제",
    tab_compress: "압축",
    tab_diff: "비교",

    modules_title: "모듈 설정",
    opt_assistant: "매타피 도우미 반응",
    opt_normal_popup: "단일 일반 파일/폴더도 팝업 (기본 OFF)",
    opt_mpch_assoc: ".mpch 아이콘·파일 연결",
    assoc_registered: ".mpch 아이콘과 연결을 등록했어요.",
    assoc_removed: ".mpch 파일 연결을 해제했어요.",
    assoc_failed: "연결 변경 실패",
    opt_autostart: "Windows 시작 시 트레이 자동 실행",
    autostart_enabled: "시작 시 트레이 자동 실행을 켰습니다.",
    autostart_disabled: "시작 시 트레이 자동 실행을 껐습니다.",
    autostart_failed: "자동 실행 설정 실패",
    opt_dup_check: "BLAKE3 중복 파일 검사",
    opt_pocket: "매타피 포켓 빠른 보관",
    opt_clean_compress: "깔끔 압축 (OS 찌꺼기 제외)",
    opt_respect_gitignore: ".gitignore 적용",
    custom_excludes_label: "제외 패턴",
    custom_excludes_hint: "*.log, secret/**",
    exclude_profile_label: "프로필",
    exclude_profile_photo: "사진",
    opt_smart_extract: "스마트 풀기 (단일 루트 자동 감지)",
    opt_trash_after_extract: "해제 후 원본 휴지통 이동",
    clean_preset_label: "클린 제외",
    clean_none: "없음",
    clean_os_junk: "OS 찌꺼기",
    clean_dev_clean: "개발자 클린",
    clean_os_short: "OS",
    clean_dev_short: "개발",
    opt_img_tools: "이미지 최적화 도구",
    opt_mcp_ai: "MCP / 외부 AI 연동 (기본 OFF)",
    opt_online_feed: "업데이트 · 스폰서 자동 갱신",
    lang_section_label: "언어 (Language)",
    lang_auto_label: "자동",
    btn_check_update: "업데이트 확인",
    btn_checking_update: "확인 중...",
    update_up_to_date: "최신 버전을 사용 중이에요.",
    update_check_failed: "업데이트 서버에 연결할 수 없어요. 오프라인 모드로 유지합니다.",
    btn_sponsor_inquiry: "광고 · 스폰서 문의",
    sponsor_link_copied: "광고 · 스폰서 문의 링크를 복사했어요.",
    btn_quit_app: "Meta-Pouch 완전 종료",

    headline_loading_archive: "아카이브를 불러오는 중...",
    headline_drop_files: "압축할 파일을 담아주세요",
    headline_inspecting: "아카이브를 살펴보는 중...",
    headline_locked: "잠겨 있어요 — 비밀번호가 필요해요",
    headline_check_password: "비밀번호를 다시 확인해 주세요",
    headline_verifying_unlock: "잠금을 확인하는 중...",
    headline_unlock_first: "먼저 잠금을 해제해 주세요",
    headline_extracting: "압축을 풀고 있어요...",
    headline_verifying: "무결성을 검사하는 중...",
    headline_compressing_enc: "안전하게 암호화 압축 중...",
    headline_compressing: "압축을 진행하고 있어요...",
    headline_stopping: "중지하는 중...",
    headline_error: "작업 중 오류가 발생했어요",
    headline_no_archive: "아카이브 없음",
    headline_header_only_locked: "헤더 정보만 로드됨 (잠김)",
    job_extract: "해제",
    job_verify: "무결성 검사",
    job_compress: "압축",
    job_encrypt_compress: "암호화 압축",
    job_quick_compress: "빠른 압축",

    toast_font_missing: "시스템 CJK 폰트를 찾지 못해 기본 폰트로 표시합니다.",
    toast_demo_hint: "매타피를 클릭하거나 파일을 끌어다 놓아 Meta-Pouch를 체험해 보세요.",
    toast_tray_started: "트레이 모드로 시작됐어요. 탐색기에서 파일을 선택해 보세요.",
    toast_select_archive_first: "먼저 압축 파일을 열어주세요.",
    toast_no_selected_items: "선택된 항목이 없습니다.",
    toast_add_compress_items: "압축할 파일이나 폴더를 추가해 주세요.",
    toast_need_zip_pw: "WinZip AES-256 압축에는 비밀번호가 필요합니다.",
    toast_need_7z_pw: "7z AES-256 압축에는 비밀번호가 필요합니다.",
    toast_need_pw_or_key: "암호화를 켜려면 비밀번호 또는 키파일을 입력해 주세요.",
    toast_need_pw_preview: "이 파일 미리보기에 비밀번호가 필요해요.",
    toast_path_copied: "경로를 복사했어요.",
    toast_wait_active_job: "진행 중인 작업이 끝난 뒤 시도해 주세요.",
    toast_assistant_on: "매타피 어시스턴트가 켜졌어요.",
    toast_assistant_off: "매타피 어시스턴트가 꺼졌어요.",
    toast_wrong_pw: "비밀번호 또는 키파일이 맞지 않아요.",
    toast_input_pw_or_key: "비밀번호 또는 키파일을 입력해 주세요.",
    toast_ad_link_copied: "광고 · 제휴 문의 링크를 복사했어요.",
    toast_ad_link_opened: "문의 링크를 열고 클립보드에 복사했어요.",

    pw_placeholder: "비밀번호 입력...",
    enc_pw_placeholder: "암호화 비밀번호 입력...",
    btn_show: "보기",
    btn_hide: "숨김",
    btn_add_keyfile: "+ 키파일",
    btn_unlock_open: "열기",
    enc_on: "암호화 ON",
    enc_off: "암호화 OFF",
    enc_none: "암호화 없음",
    pw_empty: "미입력",
    pw_weak: "약함",
    pw_fair: "보통",
    pw_strong: "강함",
    pw_very_strong: "매우 강함",
    locked_panel_title: "암호화된 아카이브입니다",
    locked_panel_desc: "왼쪽에서 비밀번호 또는 키파일을 입력해 잠금을 해제하세요.",

    search_hint: "파일 검색... (Ctrl+K)",
    cat_all: "전체",
    cat_files: "파일",
    cat_dirs: "폴더",
    cat_large: "> 1 MiB",
    grid_col_path: "PATH",
    grid_col_raw: "RAW SIZE",
    grid_col_comp: "COMP SIZE",
    grid_col_ratio: "RATIO",
    grid_col_codec: "CODEC",
    grid_col_hash: "HASH",
    ctx_preview: "미리보기 (Hex / Text)",
    ctx_extract_single: "이 항목만 압축 해제",
    ctx_copy_path: "경로 복사",
    preview_title: "미리보기",
    inspector_hint: "엔트리를 클릭하면 압축 해제 없이\nHex / 텍스트 내용을 미리 봅니다.",
    inspector_loading: "미리보기 로딩 중...",
    inspector_empty: "(빈 파일)",
    inspector_binary: "바이너리 데이터입니다. Hex 탭을 확인하세요.",

    btn_add_files: "+ 파일",
    btn_add_folder: "+ 폴더",
    btn_clear: "비우기",
    compress_drop_title: "파일이나 폴더를 여기에 끌어다 놓으세요",
    compress_drop_desc: "두 개의 일반 파일을 넣으면 BLAKE3로 동일 여부를 바로 알려드려요.",
    folder_word: "폴더",
    dialog_pick_sample_dir: "샘플 폴더 선택",

    target_folder: "폴더에 풀기",
    target_here: "여기에 풀기",
    btn_stop: "중지",
    verify_desc: "BLAKE3 / CRC32 전체 블록 검사",
    verify_ok: "무결성 정상",
    verify_fail: "오류 발견",
    btn_run_verify: "무결성 검사",
    btn_start_compress: "압축 시작",
    btn_start_encrypt: "암호화 압축",
    drop_overlay_label: "여기에 놓아 열기 또는 새 압축하기",

    qj_hint: "명령 또는 파일 경로 검색... (Esc 닫기)",
    qj_commands: "COMMANDS",
    qj_entries: "ENTRIES",
    qj_cmd_open: "압축 파일 열기 (Open Archive)",
    qj_cmd_create: "새 압축 만들기 (Create Archive)",
    qj_cmd_extract_all: "전체 압축 해제 (Extract All)",
    qj_cmd_extract_sel: "선택 항목 해제 (Extract Selected)",
    qj_cmd_verify: "무결성 검증 (Test Integrity)",
    qj_cmd_train_dict: "Zstd 사전 학습 (Train Dictionary)",
    qj_cmd_toggle_theme: "다크/라이트 전환 (Toggle Theme)",

    compress_level_label: "압축 강도",
    lvl_store: "저장",
    lvl_fast: "빠름",
    lvl_normal: "표준",
    lvl_max: "최대",
    opt_align_4k: "4KB 정렬 (.mpch)",
    opt_skip_incomp: "비압축 스킵",
    opt_threads: "스레드",
    threads_auto: "자동",

    quip_pokes: [
        "말랑~!",
        "어, 간지러워!",
        "포켓 챙길까요?",
        "또 찔렀네?",
        "콩콩! 기분 좋다~",
    ],
    quip_pet: "쓰담쓰담 기분 좋아요~",
    quip_mood_jump: "변신 완료! 어때요?",
    quip_drop_ready: "여기에 쏙 넣어주세요!",

    ad_close_tooltip: "말풍선 · 판넬 숨기기",
    ad_panel_tooltip: "클릭하면 광고 · 제휴 문의 링크를 열고 복사해요",
    ad_stages: [
        (
            "저기요~! 여기 광고 달아보실래요?",
            "광고 문의",
            "AD · SPONSOR",
        ),
        ("추적 없는 100% 클린 자리예요!", "제휴 환영", "CLEAN SLOT"),
        (
            "전 기업 무료! 스폰서·제휴 문의 환영!",
            "스폰서 문의",
            "AD · SPONSOR",
        ),
    ],
    idle_ad: (
        "전 기업 무료! 광고·스폰서 문의 환영해요!",
        "광고 문의",
        "AD · SPONSOR",
    ),

    ov_extract_folder: "폴더에 풀기",
    ov_extract_here: "여기에 풀기",
    ov_preview: "미리보기",
    ov_verify: "파일 무결성 검사",
    ov_archive_diff: "압축 비교",
    ov_image_diet: "이미지 다이어트",
    quick_compress_section: "빠른 압축 기본 설정",
    ov_quick_compress: "빠른 압축",
    ov_compress_options: "압축 옵션",
    ov_sheet_save_default: "기본 저장",
    ov_sheet_start: "압축 시작",
    ov_sheet_advanced: "상세·암호",
    toast_quick_preset_saved: "빠른 압축 기본 설정을 저장했어요.",
    ov_encrypt: "암호화 압축",
    ov_pocket: "매타피 포켓",
    ov_pocket_badge_tip: "포켓 아웃 메뉴 열기 (우클릭: 메인 창에서 보기)",
    ov_pocket_copy: "꺼내기",
    ov_pocket_move: "이동",
    ov_pocket_clear: "비우기",
    pocket_popover_title: "매타피 포켓",
    pocket_copy_to_folder: "폴더로 꺼내기 (복사)",
    pocket_move_to_folder: "폴더로 이동",
    pocket_compress_all: "한 번에 압축 (.mpch)",
    pocket_clear_all: "비우기",
    pocket_empty: "포켓이 비어 있습니다. 먼저 파일을 포켓에 담아주세요.",
    ov_send_ai: "AI 보내기",
    ov_delete: "휴지통으로 삭제",
    ov_prev: "이전",
    ov_more: "더보기",
    diff_title: "압축 비교",
    diff_open_pair: "다른 두 파일 비교",
    diff_back: "돌아가기",
    diff_added: "추가",
    diff_removed: "삭제",
    diff_modified: "변경",
    diff_unchanged: "동일",
    diff_empty: "조건에 맞는 항목이 없어요.",
    diff_loading: "두 아카이브를 비교하는 중...",
    diff_extract_changed: "변경·추가만 풀기",
    diff_text_hint: "항목을 클릭하면 텍스트 줄 비교를 바로 확인해요.",
    diff_text_loading: "줄 비교를 불러오는 중...",
    diff_text_binary: "바이너리 파일이라 줄 비교를 생략했어요.",
    diff_text_empty: "변경된 줄이 없어요 (내용 동일).",
    diff_text_truncated: "일부만 표시됨",
    diff_patch_btn: "패치 .mpch",
    diff_search_hint: "경로 검색... (/)",
    diff_hunk_prev_tip: "이전 변경 블록",
    diff_hunk_next_tip: "다음 변경 블록",
    diff_copy_btn: "복사",
    diff_copy_toast: "Unified diff를 클립보드에 복사했어요.",
    job_patch_export: "패치 생성",
    headline_patch_export: "델타 패치(.mpch) 생성 중...",
    headline_diffing: "아카이브 비교 중...",
    img_diet_title: "이미지 다이어트",
    loupe_compare_btn: "전/후 비교",
    loupe_title: "전/후 비교 루페",
    loupe_before: "원본",
    loupe_after: "최적화",
    loupe_loading: "미리보기 생성 중...",
    loupe_quality: "화질",
    loupe_close: "닫기",
    img_fmt_auto: "자동",
    img_dim_orig: "원본",
    img_strip_exif: "EXIF 제거",
    img_keep_original: "커지면 유지",
    img_start: "다이어트 시작",
    img_overwrite: "원본 교체",
    headline_img_diet: "이미지 다이어트 중...",
    job_img_diet: "이미지 다이어트",
    tray_tooltip: "Meta-Pouch — 매타피 어시스턴트 (우클릭: 메뉴/종료)",
    tray_open: "메인 창 열기",
    tray_toggle: "어시스턴트 ON/OFF",
    tray_quit: "Meta-Pouch 완전 종료",
    mpch_file_type_name: "Meta-Pouch 압축 파일",
    mpch_open_verb: "Meta-Pouch로 열기",
    ctx_open: "Meta-Pouch로 열기",
    ctx_extract_folder: "폴더에 압축 풀기",
    ctx_extract_here: "여기에 압축 풀기",
    ctx_compress_mpch: "Zstd 압축 (.mpch)",
    ctx_compress_zip: "ZIP 압축 (.zip)",
    ctx_pocket_in: "매타피 포켓에 담기",
    ctx_pocket_out_copy: "포켓 꺼내기 (복사)",
    ctx_pocket_out_move: "포켓 꺼내기 (이동)",
    ctx_pocket_compress: "포켓 한 번에 압축 (.mpch)",
    ctx_pocket_clear: "포켓 비우기",
    ctx_open_app: "Meta-Pouch 열기",
};

const EN: Strings = Strings {
    archive_default_title: "Archive",
    new_archive_title: "New Archive",
    locked_pill: "Locked",
    unlocked_pill: "Unlocked",
    btn_close_tooltip: "Close to tray (clears active view; right-click tray to quit)",
    btn_restore_tooltip: "Restore",
    btn_max_tooltip: "Maximize",
    btn_min_tooltip: "Minimize",
    btn_modules: "Modules",
    btn_new_compress: "New",
    btn_open: "Open",
    tab_verify: "Verify",
    tab_extract: "Extract",
    tab_compress: "Compress",
    tab_diff: "Diff",

    modules_title: "Modules & Settings",
    opt_assistant: "Metapy Explorer assistant",
    opt_normal_popup: "Popup on single normal file (default OFF)",
    opt_mpch_assoc: ".mpch icon & file association",
    assoc_registered: "Registered .mpch icon and association.",
    assoc_removed: "Removed .mpch file association.",
    assoc_failed: "Association failed",
    opt_autostart: "Start in tray at login",
    autostart_enabled: "Auto-start in tray enabled.",
    autostart_disabled: "Auto-start in tray disabled.",
    autostart_failed: "Auto-start failed",
    opt_dup_check: "BLAKE3 duplicate check",
    opt_pocket: "Metapy Pocket quick stash",
    opt_clean_compress: "Clean compress (skip OS junk)",
    opt_respect_gitignore: "Respect .gitignore",
    custom_excludes_label: "Exclude globs",
    custom_excludes_hint: "*.log, secret/**",
    exclude_profile_label: "Profiles",
    exclude_profile_photo: "Photo",
    opt_smart_extract: "Smart extract (auto root folder)",
    opt_trash_after_extract: "Move archive to Recycle Bin after extract",
    clean_preset_label: "Clean filter",
    clean_none: "None",
    clean_os_junk: "OS Junk",
    clean_dev_clean: "Dev Clean",
    clean_os_short: "OS",
    clean_dev_short: "Dev",
    opt_img_tools: "Image optimizer tools",
    opt_mcp_ai: "MCP / AI bridge (default OFF)",
    opt_online_feed: "Auto-check updates & sponsor slot",
    lang_section_label: "Language",
    lang_auto_label: "Auto",
    btn_check_update: "Check Updates",
    btn_checking_update: "Checking...",
    update_up_to_date: "You're on the latest version.",
    update_check_failed: "Could not reach update feed; staying offline.",
    btn_sponsor_inquiry: "Sponsor & Ad Inquiry",
    sponsor_link_copied: "Copied sponsor inquiry link.",
    btn_quit_app: "Quit Meta-Pouch",

    headline_loading_archive: "Loading archive...",
    headline_drop_files: "Drop files to compress",
    headline_inspecting: "Inspecting archive...",
    headline_locked: "Locked — password required",
    headline_check_password: "Please check your password",
    headline_verifying_unlock: "Verifying credentials...",
    headline_unlock_first: "Unlock the archive first",
    headline_extracting: "Extracting files...",
    headline_verifying: "Verifying integrity...",
    headline_compressing_enc: "Encrypting & compressing...",
    headline_compressing: "Compressing files...",
    headline_stopping: "Stopping...",
    headline_error: "An error occurred",
    headline_no_archive: "No archive",
    headline_header_only_locked: "Header loaded only (locked)",
    job_extract: "Extract",
    job_verify: "Verify",
    job_compress: "Compress",
    job_encrypt_compress: "Encrypted Compress",
    job_quick_compress: "Quick Compress",

    toast_font_missing: "No system CJK font found; using default font.",
    toast_demo_hint: "Click Metapy or drop files to try Meta-Pouch.",
    toast_tray_started: "Started in tray mode. Select files in Explorer.",
    toast_select_archive_first: "Open an archive first.",
    toast_no_selected_items: "No items selected.",
    toast_add_compress_items: "Add files or folders to compress.",
    toast_need_zip_pw: "Password required for WinZip AES-256.",
    toast_need_7z_pw: "Password required for 7z AES-256.",
    toast_need_pw_or_key: "Enter a password or pick a keyfile.",
    toast_need_pw_preview: "Password required to preview this entry.",
    toast_path_copied: "Path copied.",
    toast_wait_active_job: "Wait for the current task to finish.",
    toast_assistant_on: "Metapy assistant enabled.",
    toast_assistant_off: "Metapy assistant disabled.",
    toast_wrong_pw: "Wrong password or keyfile.",
    toast_input_pw_or_key: "Enter a password or keyfile.",
    toast_ad_link_copied: "Sponsor inquiry link copied.",
    toast_ad_link_opened: "Opened and copied sponsor inquiry link.",

    pw_placeholder: "Enter password...",
    enc_pw_placeholder: "Encryption password...",
    btn_show: "Show",
    btn_hide: "Hide",
    btn_add_keyfile: "+ Keyfile",
    btn_unlock_open: "Unlock",
    enc_on: "Encrypt ON",
    enc_off: "Encrypt OFF",
    enc_none: "Unencrypted",
    pw_empty: "Empty",
    pw_weak: "Weak",
    pw_fair: "Fair",
    pw_strong: "Strong",
    pw_very_strong: "Very Strong",
    locked_panel_title: "Encrypted Archive",
    locked_panel_desc: "Enter your password or keyfile on the left to unlock.",

    search_hint: "Search files... (Ctrl+K)",
    cat_all: "All",
    cat_files: "Files",
    cat_dirs: "Dirs",
    cat_large: "> 1 MiB",
    grid_col_path: "PATH",
    grid_col_raw: "RAW SIZE",
    grid_col_comp: "COMP SIZE",
    grid_col_ratio: "RATIO",
    grid_col_codec: "CODEC",
    grid_col_hash: "HASH",
    ctx_preview: "Preview (Hex / Text)",
    ctx_extract_single: "Extract this entry",
    ctx_copy_path: "Copy path",
    preview_title: "Preview",
    inspector_hint: "Click an entry to inspect Hex / Text\nwithout extracting.",
    inspector_loading: "Loading preview...",
    inspector_empty: "(empty file)",
    inspector_binary: "Binary data. Switch to the Hex tab.",

    btn_add_files: "+ Files",
    btn_add_folder: "+ Folder",
    btn_clear: "Clear",
    compress_drop_title: "Drag & drop files or folders here",
    compress_drop_desc: "Drop two files to instantly compare with BLAKE3.",
    folder_word: "Folder",
    dialog_pick_sample_dir: "Select sample folder",

    target_folder: "To Folder",
    target_here: "Here",
    btn_stop: "Stop",
    verify_desc: "Full BLAKE3 / CRC32 block check",
    verify_ok: "Integrity OK",
    verify_fail: "Error Found",
    btn_run_verify: "Verify",
    btn_start_compress: "Compress",
    btn_start_encrypt: "Encrypt & Zip",
    drop_overlay_label: "Drop to open archive or compress",

    qj_hint: "Search commands or entry paths... (Esc)",
    qj_commands: "COMMANDS",
    qj_entries: "ENTRIES",
    qj_cmd_open: "Open Archive",
    qj_cmd_create: "Create Archive",
    qj_cmd_extract_all: "Extract All",
    qj_cmd_extract_sel: "Extract Selected",
    qj_cmd_verify: "Test Integrity",
    qj_cmd_train_dict: "Train Zstd Dictionary",
    qj_cmd_toggle_theme: "Toggle Theme",

    compress_level_label: "Level",
    lvl_store: "Store",
    lvl_fast: "Fast",
    lvl_normal: "Normal",
    lvl_max: "Max",
    opt_align_4k: "4KB align (.mpch)",
    opt_skip_incomp: "Skip incomp.",
    opt_threads: "Threads",
    threads_auto: "Auto",

    quip_pokes: [
        "Squish~!",
        "Hey, that tickles!",
        "Need a pocket?",
        "Poke me again?",
        "Boing! Feels nice~",
    ],
    quip_pet: "Aww, nice pets~",
    quip_mood_jump: "New look! Like it?",
    quip_drop_ready: "Drop it right here!",

    ad_close_tooltip: "Hide bubble & signboard",
    ad_panel_tooltip: "Click to open & copy sponsor inquiry link",
    ad_stages: [
        (
            "Hey! Want to feature your brand here?",
            "Sponsor",
            "AD · SLOT",
        ),
        (
            "100% tracking-free clean placement!",
            "Partner",
            "CLEAN SLOT",
        ),
        (
            "Free for all! Sponsors & partners welcome!",
            "Sponsor",
            "AD · SPONSOR",
        ),
    ],
    idle_ad: (
        "Free for all! Sponsor inquiries welcome!",
        "Sponsor",
        "AD · SLOT",
    ),

    ov_extract_folder: "Extract to folder",
    ov_extract_here: "Extract here",
    ov_preview: "Preview",
    ov_verify: "Verify integrity",
    ov_archive_diff: "Compare Archives",
    ov_image_diet: "Image Diet",
    quick_compress_section: "Quick Compress Default",
    ov_quick_compress: "Quick Compress",
    ov_compress_options: "Compress Options",
    ov_sheet_save_default: "Save",
    ov_sheet_start: "Compress",
    ov_sheet_advanced: "More / Enc",
    toast_quick_preset_saved: "Saved Quick Compress default preset.",
    ov_encrypt: "Encrypt & compress",
    ov_pocket: "Metapy Pocket",
    ov_pocket_badge_tip: "Toggle Pocket Out bar (Right-click: view in main)",
    ov_pocket_copy: "Copy out",
    ov_pocket_move: "Move out",
    ov_pocket_clear: "Clear",
    pocket_popover_title: "Metapy Pocket",
    pocket_copy_to_folder: "Copy out to folder",
    pocket_move_to_folder: "Move out to folder",
    pocket_compress_all: "Compress all (.mpch)",
    pocket_clear_all: "Clear",
    pocket_empty: "Pocket is empty. Add files to Pocket first.",
    ov_send_ai: "Send to AI",
    ov_delete: "Move to Recycle Bin",
    ov_prev: "Prev",
    ov_more: "More",
    diff_title: "Archive Diff",
    diff_open_pair: "Compare pair...",
    diff_back: "Back",
    diff_added: "Added",
    diff_removed: "Removed",
    diff_modified: "Modified",
    diff_unchanged: "Same",
    diff_empty: "No matching entries.",
    diff_loading: "Comparing two archives...",
    diff_extract_changed: "Extract Changed",
    diff_text_hint: "Click an entry to inspect its inline line diff.",
    diff_text_loading: "Loading line diff...",
    diff_text_binary: "Binary file — line diff skipped.",
    diff_text_empty: "No text differences (identical).",
    diff_text_truncated: "truncated",
    diff_patch_btn: "Patch .mpch",
    diff_search_hint: "Search path... (/)",
    diff_hunk_prev_tip: "Previous hunk",
    diff_hunk_next_tip: "Next hunk",
    diff_copy_btn: "Copy",
    diff_copy_toast: "Copied unified diff to clipboard.",
    job_patch_export: "Export Patch",
    headline_patch_export: "Exporting delta patch...",
    headline_diffing: "Comparing archives...",
    img_diet_title: "Image Diet",
    loupe_compare_btn: "Compare",
    loupe_title: "Before / After Loupe",
    loupe_before: "Before",
    loupe_after: "After",
    loupe_loading: "Rendering preview...",
    loupe_quality: "Quality",
    loupe_close: "Close",
    img_fmt_auto: "Auto",
    img_dim_orig: "Orig",
    img_strip_exif: "Strip EXIF",
    img_keep_original: "Keep Orig",
    img_start: "Optimize",
    img_overwrite: "Overwrite",
    headline_img_diet: "Optimizing images...",
    job_img_diet: "Image Diet",
    tray_tooltip: "Meta-Pouch — Metapy Assistant (Right-click for menu)",
    tray_open: "Open Meta-Pouch",
    tray_toggle: "Assistant ON/OFF",
    tray_quit: "Quit Meta-Pouch",
    mpch_file_type_name: "Meta-Pouch Archive",
    mpch_open_verb: "Open with Meta-Pouch",
    ctx_open: "Open with Meta-Pouch",
    ctx_extract_folder: "Extract to folder",
    ctx_extract_here: "Extract here",
    ctx_compress_mpch: "Compress (.mpch)",
    ctx_compress_zip: "Compress (.zip)",
    ctx_pocket_in: "Add to Metapy Pocket",
    ctx_pocket_out_copy: "Pocket Out (copy)",
    ctx_pocket_out_move: "Pocket Out (move)",
    ctx_pocket_compress: "Compress Pocket (.mpch)",
    ctx_pocket_clear: "Clear Pocket",
    ctx_open_app: "Open Meta-Pouch",
};

const ZH: Strings = Strings {
    archive_default_title: "压缩包",
    new_archive_title: "新建压缩包",
    locked_pill: "已加密",
    unlocked_pill: "已解锁",
    btn_close_tooltip: "关闭到托盘 (清空当前视图；右键托盘可退出)",
    btn_restore_tooltip: "还原",
    btn_max_tooltip: "最大化",
    btn_min_tooltip: "最小化",
    btn_modules: "模块",
    btn_new_compress: "新建",
    btn_open: "打开",
    tab_verify: "校验",
    tab_extract: "解压",
    tab_compress: "压缩",
    tab_diff: "对比",

    modules_title: "模块与设置",
    opt_assistant: "Metapy 资源管理器助手",
    opt_normal_popup: "单个普通文件也弹出 (默认关)",
    opt_mpch_assoc: ".mpch 图标与文件关联",
    assoc_registered: "已注册 .mpch 图标与文件关联。",
    assoc_removed: "已移除 .mpch 文件关联。",
    assoc_failed: "关联修改失败",
    opt_autostart: "开机自动启动到托盘",
    autostart_enabled: "已开启开机自启动。",
    autostart_disabled: "已关闭开机自启动。",
    autostart_failed: "自启动设置失败",
    opt_dup_check: "BLAKE3 重复文件检测",
    opt_pocket: "Metapy 口袋快捷暂存",
    opt_clean_compress: "纯净压缩 (排除系统垃圾)",
    opt_respect_gitignore: "遵循 .gitignore",
    custom_excludes_label: "自定义排除",
    custom_excludes_hint: "*.log, secret/**",
    exclude_profile_label: "预设",
    exclude_profile_photo: "照片",
    opt_smart_extract: "智能解压 (自动识别根目录)",
    opt_trash_after_extract: "解压后移至回收站",
    clean_preset_label: "排除预设",
    clean_none: "无",
    clean_os_junk: "系统垃圾",
    clean_dev_clean: "开发清理",
    clean_os_short: "系统",
    clean_dev_short: "开发",
    opt_img_tools: "图片优化工具",
    opt_mcp_ai: "MCP / AI 联动 (默认关)",
    opt_online_feed: "自动检查更新与赞助位",
    lang_section_label: "语言 (Language)",
    lang_auto_label: "自动",
    btn_check_update: "检查更新",
    btn_checking_update: "检查中...",
    update_up_to_date: "当前已是最新版本。",
    update_check_failed: "无法连接更新源，保持离线模式。",
    btn_sponsor_inquiry: "广告与赞助咨询",
    sponsor_link_copied: "已复制广告与赞助咨询链接。",
    btn_quit_app: "完全退出 Meta-Pouch",

    headline_loading_archive: "正在加载压缩包...",
    headline_drop_files: "拖入要压缩的文件",
    headline_inspecting: "正在解析压缩包...",
    headline_locked: "已加密 — 请输入密码",
    headline_check_password: "请检查密码是否正确",
    headline_verifying_unlock: "正在验证密码...",
    headline_unlock_first: "请先解锁压缩包",
    headline_extracting: "正在解压文件...",
    headline_verifying: "正在校验完整性...",
    headline_compressing_enc: "正在加密压缩...",
    headline_compressing: "正在压缩文件...",
    headline_stopping: "正在停止...",
    headline_error: "操作出错",
    headline_no_archive: "无压缩包",
    headline_header_only_locked: "仅加载文件头 (已锁定)",
    job_extract: "解压",
    job_verify: "校验",
    job_compress: "压缩",
    job_encrypt_compress: "加密压缩",
    job_quick_compress: "快速压缩",

    toast_font_missing: "未找到系统中文字体，使用默认字体。",
    toast_demo_hint: "点击 Metapy 或拖入文件体验 Meta-Pouch。",
    toast_tray_started: "已在托盘模式启动，请在资源管理器中选择文件。",
    toast_select_archive_first: "请先打开压缩包。",
    toast_no_selected_items: "未选择任何项目。",
    toast_add_compress_items: "请添加要压缩的文件或文件夹。",
    toast_need_zip_pw: "WinZip AES-256 加密需要密码。",
    toast_need_7z_pw: "7z AES-256 加密需要密码。",
    toast_need_pw_or_key: "请输入密码或选择密钥文件。",
    toast_need_pw_preview: "预览此文件需要密码。",
    toast_path_copied: "已复制路径。",
    toast_wait_active_job: "请等待当前任务完成。",
    toast_assistant_on: "已开启 Metapy 助手。",
    toast_assistant_off: "已关闭 Metapy 助手。",
    toast_wrong_pw: "密码或密钥文件不正确。",
    toast_input_pw_or_key: "请输入密码或密钥文件。",
    toast_ad_link_copied: "已复制广告/合作咨询链接。",
    toast_ad_link_opened: "已打开并复制咨询链接。",

    pw_placeholder: "输入密码...",
    enc_pw_placeholder: "加密密码...",
    btn_show: "显示",
    btn_hide: "隐藏",
    btn_add_keyfile: "+ 密钥",
    btn_unlock_open: "解锁",
    enc_on: "加密 开",
    enc_off: "加密 关",
    enc_none: "未加密",
    pw_empty: "未输入",
    pw_weak: "弱",
    pw_fair: "中",
    pw_strong: "强",
    pw_very_strong: "非常强",
    locked_panel_title: "已加密的压缩包",
    locked_panel_desc: "请在左侧输入密码或密钥文件以解锁。",

    search_hint: "搜索文件... (Ctrl+K)",
    cat_all: "全部",
    cat_files: "文件",
    cat_dirs: "目录",
    cat_large: "> 1 MiB",
    grid_col_path: "路径",
    grid_col_raw: "原始大小",
    grid_col_comp: "压缩后",
    grid_col_ratio: "压缩率",
    grid_col_codec: "算法",
    grid_col_hash: "校验",
    ctx_preview: "预览 (Hex / 文本)",
    ctx_extract_single: "仅解压此项",
    ctx_copy_path: "复制路径",
    preview_title: "预览",
    inspector_hint: "点击条目即可免解压预览\nHex / 文本内容。",
    inspector_loading: "正在加载预览...",
    inspector_empty: "(空文件)",
    inspector_binary: "二进制数据，请切换至 Hex 标签。",

    btn_add_files: "+ 文件",
    btn_add_folder: "+ 文件夹",
    btn_clear: "清空",
    compress_drop_title: "将文件或文件夹拖到此处",
    compress_drop_desc: "放入两个文件即可用 BLAKE3 立即比对是否相同。",
    folder_word: "文件夹",
    dialog_pick_sample_dir: "选择样本文件夹",

    target_folder: "解压到文件夹",
    target_here: "解压到当前",
    btn_stop: "停止",
    verify_desc: "BLAKE3 / CRC32 全块完整性校验",
    verify_ok: "校验通过",
    verify_fail: "发现错误",
    btn_run_verify: "开始校验",
    btn_start_compress: "开始压缩",
    btn_start_encrypt: "加密压缩",
    drop_overlay_label: "松开即可打开或创建压缩包",

    qj_hint: "搜索命令或文件路径... (Esc)",
    qj_commands: "命令",
    qj_entries: "条目",
    qj_cmd_open: "打开压缩包",
    qj_cmd_create: "新建压缩包",
    qj_cmd_extract_all: "全部解压",
    qj_cmd_extract_sel: "解压选中项",
    qj_cmd_verify: "完整性校验",
    qj_cmd_train_dict: "训练 Zstd 字典",
    qj_cmd_toggle_theme: "切换深浅主题",

    compress_level_label: "压缩级别",
    lvl_store: "仅存储",
    lvl_fast: "快速",
    lvl_normal: "标准",
    lvl_max: "最大",
    opt_align_4k: "4KB 对齐 (.mpch)",
    opt_skip_incomp: "跳过不可压缩",
    opt_threads: "线程",
    threads_auto: "自动",

    quip_pokes: [
        "软乎乎~!",
        "哎呀，好痒!",
        "要放进口袋吗?",
        "又戳我啦?",
        "蹦蹦! 真开心~",
    ],
    quip_pet: "摸头好舒服呀~",
    quip_mood_jump: "换装完成! 好看吗?",
    quip_drop_ready: "拖到这里交给我吧!",

    ad_close_tooltip: "隐藏气泡与展板",
    ad_panel_tooltip: "点击打开并复制合作咨询链接",
    ad_stages: [
        ("嗨~ 想在这里展示您的品牌吗？", "广告招商", "AD · SPONSOR"),
        ("无追踪 100% 纯净展示位！", "欢迎合作", "CLEAN SLOT"),
        (
            "企业全免费！欢迎赞助与合作咨询！",
            "赞助合作",
            "AD · SPONSOR",
        ),
    ],
    idle_ad: (
        "企业全免费！广告与赞助合作欢迎联系！",
        "广告招商",
        "AD · SPONSOR",
    ),

    ov_extract_folder: "解压到文件夹",
    ov_extract_here: "解压到当前",
    ov_preview: "预览",
    ov_verify: "完整性校验",
    ov_archive_diff: "压缩对比",
    ov_image_diet: "图片瘦身",
    quick_compress_section: "快速压缩默认设置",
    ov_quick_compress: "快速压缩",
    ov_compress_options: "压缩选项",
    ov_sheet_save_default: "存为默认",
    ov_sheet_start: "开始压缩",
    ov_sheet_advanced: "详细·加密",
    toast_quick_preset_saved: "已保存快速压缩默认设置。",
    ov_encrypt: "加密压缩",
    ov_pocket: "Metapy 口袋",
    ov_pocket_badge_tip: "打开取出菜单 (右键: 在主窗口查看)",
    ov_pocket_copy: "复制取出",
    ov_pocket_move: "移出",
    ov_pocket_clear: "清空",
    pocket_popover_title: "Metapy 口袋",
    pocket_copy_to_folder: "复制取出到文件夹",
    pocket_move_to_folder: "移动到文件夹",
    pocket_compress_all: "全部压缩 (.mpch)",
    pocket_clear_all: "清空",
    pocket_empty: "口袋为空，请先将文件加入口袋。",
    ov_send_ai: "发送给 AI",
    ov_delete: "移到回收站",
    ov_prev: "上一页",
    ov_more: "更多",
    diff_title: "压缩包对比",
    diff_open_pair: "对比另一对",
    diff_back: "返回",
    diff_added: "新增",
    diff_removed: "删除",
    diff_modified: "修改",
    diff_unchanged: "相同",
    diff_empty: "无匹配条目。",
    diff_loading: "正在对比两个压缩包...",
    diff_extract_changed: "仅解压变更项",
    diff_text_hint: "点击条目即可查看行级文本对比。",
    diff_text_loading: "正在加载行级对比...",
    diff_text_binary: "二进制文件，已跳过文本对比。",
    diff_text_empty: "无文本差异 (内容相同)。",
    diff_text_truncated: "已截断",
    diff_patch_btn: "补丁 .mpch",
    diff_search_hint: "搜索路径... (/)",
    diff_hunk_prev_tip: "上一处变更",
    diff_hunk_next_tip: "下一处变更",
    diff_copy_btn: "复制",
    diff_copy_toast: "已复制 unified diff 到剪贴板。",
    job_patch_export: "导出补丁",
    headline_patch_export: "正在生成增量补丁...",
    headline_diffing: "正在对比压缩包...",
    img_diet_title: "图片瘦身",
    loupe_compare_btn: "对比预览",
    loupe_title: "前后对比放大镜",
    loupe_before: "原图",
    loupe_after: "优化后",
    loupe_loading: "正在生成预览...",
    loupe_quality: "画质",
    loupe_close: "关闭",
    img_fmt_auto: "自动",
    img_dim_orig: "原图",
    img_strip_exif: "移除EXIF",
    img_keep_original: "变大保留",
    img_start: "开始瘦身",
    img_overwrite: "覆盖原图",
    headline_img_diet: "正在瘦身图片...",
    job_img_diet: "图片瘦身",
    tray_tooltip: "Meta-Pouch — Metapy 助手 (右键打开菜单)",
    tray_open: "打开 Meta-Pouch",
    tray_toggle: "助手 开/关",
    tray_quit: "完全退出 Meta-Pouch",
    mpch_file_type_name: "Meta-Pouch 压缩文件",
    mpch_open_verb: "使用 Meta-Pouch 打开",
    ctx_open: "使用 Meta-Pouch 打开",
    ctx_extract_folder: "解压到文件夹",
    ctx_extract_here: "解压到当前",
    ctx_compress_mpch: "Zstd 压缩 (.mpch)",
    ctx_compress_zip: "ZIP 压缩 (.zip)",
    ctx_pocket_in: "加入 Metapy 口袋",
    ctx_pocket_out_copy: "从口袋取出 (复制)",
    ctx_pocket_out_move: "从口袋取出 (移动)",
    ctx_pocket_compress: "压缩口袋文件 (.mpch)",
    ctx_pocket_clear: "清空口袋",
    ctx_open_app: "打开 Meta-Pouch",
};

const JA: Strings = Strings {
    archive_default_title: "アーカイブ",
    new_archive_title: "新規アーカイブ",
    locked_pill: "ロック中",
    unlocked_pill: "解除済み",
    btn_close_tooltip: "トレイへ格納 (内容はクリア・終了はトレイ右クリック)",
    btn_restore_tooltip: "元のサイズ",
    btn_max_tooltip: "最大化",
    btn_min_tooltip: "最小化",
    btn_modules: "設定",
    btn_new_compress: "新規",
    btn_open: "開く",
    tab_verify: "検証",
    tab_extract: "展開",
    tab_compress: "圧縮",
    tab_diff: "比較",

    modules_title: "モジュール設定",
    opt_assistant: "Metapy エクスプローラー連携",
    opt_normal_popup: "通常ファイル単体でも表示 (既定OFF)",
    opt_mpch_assoc: ".mpch アイコン・関連付け",
    assoc_registered: ".mpch アイコンと関連付けを登録しました。",
    assoc_removed: ".mpch の関連付けを解除しました。",
    assoc_failed: "関連付けに失敗しました",
    opt_autostart: "ログイン時にトレイで自動起動",
    autostart_enabled: "自動起動を有効にしました。",
    autostart_disabled: "自動起動を無効にしました。",
    autostart_failed: "自動起動の設定に失敗",
    opt_dup_check: "BLAKE3 重複ファイル検査",
    opt_pocket: "Metapy ポケット一時保管",
    opt_clean_compress: "クリーン圧縮 (不要ファイル除外)",
    opt_respect_gitignore: ".gitignore を適用",
    custom_excludes_label: "除外パターン",
    custom_excludes_hint: "*.log, secret/**",
    exclude_profile_label: "プリセット",
    exclude_profile_photo: "写真",
    opt_smart_extract: "スマート展開 (ルート自動判定)",
    opt_trash_after_extract: "展開後に元ファイルをごみ箱へ",
    clean_preset_label: "除外プリセット",
    clean_none: "なし",
    clean_os_junk: "OS不要",
    clean_dev_clean: "開発クリーン",
    clean_os_short: "OS",
    clean_dev_short: "開発",
    opt_img_tools: "画像最適化ツール",
    opt_mcp_ai: "MCP / AI 連携 (既定OFF)",
    opt_online_feed: "更新・スポンサー自動取得",
    lang_section_label: "言語 (Language)",
    lang_auto_label: "自動",
    btn_check_update: "更新確認",
    btn_checking_update: "確認中...",
    update_up_to_date: "最新バージョンです。",
    update_check_failed: "更新サーバーに接続できません。オフラインで続行します。",
    btn_sponsor_inquiry: "広告・協賛のお問い合わせ",
    sponsor_link_copied: "広告・協賛リンクをコピーしました。",
    btn_quit_app: "Meta-Pouch を完全終了",

    headline_loading_archive: "アーカイブを読込中...",
    headline_drop_files: "圧縮するファイルを追加",
    headline_inspecting: "アーカイブを確認中...",
    headline_locked: "ロック中 — パスワードが必要です",
    headline_check_password: "パスワードを確認してください",
    headline_verifying_unlock: "認証を確認中...",
    headline_unlock_first: "先にロックを解除してください",
    headline_extracting: "展開しています...",
    headline_verifying: "整合性を検証中...",
    headline_compressing_enc: "暗号化圧縮しています...",
    headline_compressing: "圧縮しています...",
    headline_stopping: "停止中...",
    headline_error: "エラーが発生しました",
    headline_no_archive: "アーカイブなし",
    headline_header_only_locked: "ヘッダーのみ読込済み (ロック中)",
    job_extract: "展開",
    job_verify: "整合性検証",
    job_compress: "圧縮",
    job_encrypt_compress: "暗号化圧縮",
    job_quick_compress: "クイック圧縮",

    toast_font_missing: "日本語フォントが見つからず既定フォントを使用します。",
    toast_demo_hint: "Metapyをクリック、またはファイルをドロップして体験できます。",
    toast_tray_started: "トレイモードで起動しました。",
    toast_select_archive_first: "先にアーカイブを開いてください。",
    toast_no_selected_items: "項目が選択されていません。",
    toast_add_compress_items: "圧縮するファイルやフォルダを追加してください。",
    toast_need_zip_pw: "WinZip AES-256 にはパスワードが必要です。",
    toast_need_7z_pw: "7z AES-256 にはパスワードが必要です。",
    toast_need_pw_or_key: "パスワードまたはキーファイルを入力してください。",
    toast_need_pw_preview: "プレビューにはパスワードが必要です。",
    toast_path_copied: "パスをコピーしました。",
    toast_wait_active_job: "現在の処理が終わるまでお待ちください。",
    toast_assistant_on: "Metapy アシスタントを有効にしました。",
    toast_assistant_off: "Metapy アシスタントを無効にしました。",
    toast_wrong_pw: "パスワードまたはキーファイルが一致しません。",
    toast_input_pw_or_key: "パスワードまたはキーファイルを入力してください。",
    toast_ad_link_copied: "広告・提携リンクをコピーしました。",
    toast_ad_link_opened: "お問い合わせリンクを開きコピーしました。",

    pw_placeholder: "パスワード...",
    enc_pw_placeholder: "暗号化パスワード...",
    btn_show: "表示",
    btn_hide: "隠す",
    btn_add_keyfile: "+ キー",
    btn_unlock_open: "解除",
    enc_on: "暗号化 ON",
    enc_off: "暗号化 OFF",
    enc_none: "暗号化なし",
    pw_empty: "未入力",
    pw_weak: "弱い",
    pw_fair: "普通",
    pw_strong: "強い",
    pw_very_strong: "とても強い",
    locked_panel_title: "暗号化アーカイブ",
    locked_panel_desc: "左側にパスワードまたはキーファイルを入力してください。",

    search_hint: "ファイルを検索... (Ctrl+K)",
    cat_all: "すべて",
    cat_files: "ファイル",
    cat_dirs: "フォルダ",
    cat_large: "> 1 MiB",
    grid_col_path: "パス",
    grid_col_raw: "元サイズ",
    grid_col_comp: "圧縮後",
    grid_col_ratio: "比率",
    grid_col_codec: "方式",
    grid_col_hash: "検証",
    ctx_preview: "プレビュー (Hex / テキスト)",
    ctx_extract_single: "この項目のみ展開",
    ctx_copy_path: "パスをコピー",
    preview_title: "プレビュー",
    inspector_hint: "項目をクリックすると展開せずに\nHex / テキストを表示します。",
    inspector_loading: "プレビュー読込中...",
    inspector_empty: "(空ファイル)",
    inspector_binary: "バイナリデータです。Hexタブをご確認ください。",

    btn_add_files: "+ ファイル",
    btn_add_folder: "+ フォルダ",
    btn_clear: "クリア",
    compress_drop_title: "ここにファイル・フォルダをドロップ",
    compress_drop_desc: "2つのファイルでBLAKE3一致チェックを実行します。",
    folder_word: "フォルダ",
    dialog_pick_sample_dir: "サンプルフォルダを選択",

    target_folder: "フォルダに展開",
    target_here: "ここに展開",
    btn_stop: "停止",
    verify_desc: "BLAKE3 / CRC32 全ブロック検証",
    verify_ok: "正常",
    verify_fail: "エラー検出",
    btn_run_verify: "検証開始",
    btn_start_compress: "圧縮開始",
    btn_start_encrypt: "暗号化圧縮",
    drop_overlay_label: "ドロップして開く / 新規圧縮",

    qj_hint: "コマンドやパスを検索... (Esc)",
    qj_commands: "コマンド",
    qj_entries: "項目",
    qj_cmd_open: "アーカイブを開く",
    qj_cmd_create: "新規アーカイブ作成",
    qj_cmd_extract_all: "すべて展開",
    qj_cmd_extract_sel: "選択項目を展開",
    qj_cmd_verify: "整合性検証",
    qj_cmd_train_dict: "Zstd 辞書学習",
    qj_cmd_toggle_theme: "テーマ切替",

    compress_level_label: "圧縮レベル",
    lvl_store: "無圧縮",
    lvl_fast: "高速",
    lvl_normal: "標準",
    lvl_max: "最大",
    opt_align_4k: "4KB 整列 (.mpch)",
    opt_skip_incomp: "非圧縮スキップ",
    opt_threads: "スレッド",
    threads_auto: "自動",

    quip_pokes: [
        "ぷにっ〜!",
        "くすぐったいよ!",
        "ポケット使う?",
        "またつついた?",
        "ぴょん! ごきげん〜",
    ],
    quip_pet: "なでなで気持ちいい〜",
    quip_mood_jump: "変身完了! どう?",
    quip_drop_ready: "ここにドロップしてね!",

    ad_close_tooltip: "吹き出し・パネルを隠す",
    ad_panel_tooltip: "クリックしてお問い合わせリンクを開きコピー",
    ad_stages: [
        (
            "ねえねえ！ここに広告出しませんか？",
            "広告募集中",
            "AD · SPONSOR",
        ),
        ("追跡なしのクリーンな枠ですよ！", "提携歓迎", "CLEAN SLOT"),
        (
            "法人も完全無料！協賛・提携相談受付中！",
            "協賛相談",
            "AD · SPONSOR",
        ),
    ],
    idle_ad: (
        "法人も完全無料！広告・協賛のお問い合わせ受付中！",
        "広告募集中",
        "AD · SPONSOR",
    ),

    ov_extract_folder: "フォルダに展開",
    ov_extract_here: "ここに展開",
    ov_preview: "プレビュー",
    ov_verify: "整合性検証",
    ov_archive_diff: "アーカイブ比較",
    ov_image_diet: "画像ダイエット",
    quick_compress_section: "クイック圧縮の既定設定",
    ov_quick_compress: "クイック圧縮",
    ov_compress_options: "圧縮オプション",
    ov_sheet_save_default: "既定保存",
    ov_sheet_start: "圧縮開始",
    ov_sheet_advanced: "詳細・暗号",
    toast_quick_preset_saved: "クイック圧縮の既定設定を保存しました。",
    ov_encrypt: "暗号化圧縮",
    ov_pocket: "Metapy ポケット",
    ov_pocket_badge_tip: "取出バーを表示 (右クリック: メイン画面で表示)",
    ov_pocket_copy: "コピー取出",
    ov_pocket_move: "移動取出",
    ov_pocket_clear: "空にする",
    pocket_popover_title: "Metapy ポケット",
    pocket_copy_to_folder: "フォルダへコピー取出",
    pocket_move_to_folder: "フォルダへ移動",
    pocket_compress_all: "まとめて圧縮 (.mpch)",
    pocket_clear_all: "空にする",
    pocket_empty: "ポケットは空です。先にファイルを追加してください。",
    ov_send_ai: "AIへ送信",
    ov_delete: "ごみ箱へ移動",
    ov_prev: "前へ",
    ov_more: "もっと見る",
    diff_title: "アーカイブ比較",
    diff_open_pair: "別ペアを比較",
    diff_back: "戻る",
    diff_added: "追加",
    diff_removed: "削除",
    diff_modified: "変更",
    diff_unchanged: "同一",
    diff_empty: "該当する項目がありません。",
    diff_loading: "アーカイブを比較中...",
    diff_extract_changed: "変更・追加のみ展開",
    diff_text_hint: "項目をクリックすると行差分を表示します。",
    diff_text_loading: "行差分を読込中...",
    diff_text_binary: "バイナリのため差分表示を省略しました。",
    diff_text_empty: "テキスト差分はありません (同一)。",
    diff_text_truncated: "一部のみ表示",
    diff_patch_btn: "パッチ .mpch",
    diff_search_hint: "パス検索... (/)",
    diff_hunk_prev_tip: "前の変更箇所",
    diff_hunk_next_tip: "次の変更箇所",
    diff_copy_btn: "コピー",
    diff_copy_toast: "Unified diff をクリップボードにコピーしました。",
    job_patch_export: "パッチ作成",
    headline_patch_export: "差分パッチ(.mpch)を作成中...",
    headline_diffing: "アーカイブを比較中...",
    img_diet_title: "画像ダイエット",
    loupe_compare_btn: "前後比較",
    loupe_title: "前後比較ルーペ",
    loupe_before: "元画像",
    loupe_after: "最適化",
    loupe_loading: "プレビュー生成中...",
    loupe_quality: "画質",
    loupe_close: "閉じる",
    img_fmt_auto: "自動",
    img_dim_orig: "元サイズ",
    img_strip_exif: "EXIF削除",
    img_keep_original: "増えたら維持",
    img_start: "最適化開始",
    img_overwrite: "上書き",
    headline_img_diet: "画像を最適化中...",
    job_img_diet: "画像ダイエット",
    tray_tooltip: "Meta-Pouch — Metapy アシスタント (右クリックでメニュー)",
    tray_open: "Meta-Pouch を開く",
    tray_toggle: "アシスタント ON/OFF",
    tray_quit: "Meta-Pouch を終了",
    mpch_file_type_name: "Meta-Pouch アーカイブ",
    mpch_open_verb: "Meta-Pouch で開く",
    ctx_open: "Meta-Pouch で開く",
    ctx_extract_folder: "フォルダに展開",
    ctx_extract_here: "ここに展開",
    ctx_compress_mpch: "Zstd 圧縮 (.mpch)",
    ctx_compress_zip: "ZIP 圧縮 (.zip)",
    ctx_pocket_in: "Metapy ポケットへ追加",
    ctx_pocket_out_copy: "ポケットから取出 (コピー)",
    ctx_pocket_out_move: "ポケットから取出 (移動)",
    ctx_pocket_compress: "ポケットを圧縮 (.mpch)",
    ctx_pocket_clear: "ポケットを空にする",
    ctx_open_app: "Meta-Pouch を開く",
};

const ES: Strings = Strings {
    archive_default_title: "Archivo",
    new_archive_title: "Nuevo archivo",
    locked_pill: "Bloqueado",
    unlocked_pill: "Abierto",
    btn_close_tooltip: "Cerrar a bandeja (limpia la vista; clic derecho para salir)",
    btn_restore_tooltip: "Restaurar",
    btn_max_tooltip: "Maximizar",
    btn_min_tooltip: "Minimizar",
    btn_modules: "Módulos",
    btn_new_compress: "Nuevo",
    btn_open: "Abrir",
    tab_verify: "Verificar",
    tab_extract: "Extraer",
    tab_compress: "Comprimir",
    tab_diff: "Diff",

    modules_title: "Módulos y ajustes",
    opt_assistant: "Asistente Metapy en Explorador",
    opt_normal_popup: "Mostrar en archivo normal (OFF)",
    opt_mpch_assoc: "Icono y asociación .mpch",
    assoc_registered: "Asociación e icono .mpch registrados.",
    assoc_removed: "Asociación .mpch eliminada.",
    assoc_failed: "Error al asociar",
    opt_autostart: "Iniciar en bandeja al arrancar",
    autostart_enabled: "Inicio automático activado.",
    autostart_disabled: "Inicio automático desactivado.",
    autostart_failed: "Error de inicio automático",
    opt_dup_check: "Detección de duplicados BLAKE3",
    opt_pocket: "Bolsillo rápido Metapy",
    opt_clean_compress: "Compresión limpia (sin basura OS)",
    opt_respect_gitignore: "Usar .gitignore",
    custom_excludes_label: "Excluir globs",
    custom_excludes_hint: "*.log, secret/**",
    exclude_profile_label: "Perfiles",
    exclude_profile_photo: "Foto",
    opt_smart_extract: "Extracción inteligente (raíz auto)",
    opt_trash_after_extract: "Mover a Papelera tras extraer",
    clean_preset_label: "Filtro limpio",
    clean_none: "Ninguno",
    clean_os_junk: "Basura OS",
    clean_dev_clean: "Dev limpio",
    clean_os_short: "OS",
    clean_dev_short: "Dev",
    opt_img_tools: "Herramientas de imagen",
    opt_mcp_ai: "Puente MCP / IA (OFF)",
    opt_online_feed: "Auto-actualizar y patrocinios",
    lang_section_label: "Idioma (Language)",
    lang_auto_label: "Auto",
    btn_check_update: "Buscar act.",
    btn_checking_update: "Buscando...",
    update_up_to_date: "Ya tienes la última versión.",
    update_check_failed: "Sin conexión; modo sin línea activo.",
    btn_sponsor_inquiry: "Consultas de patrocinio",
    sponsor_link_copied: "Enlace de patrocinio copiado.",
    btn_quit_app: "Salir de Meta-Pouch",

    headline_loading_archive: "Cargando archivo...",
    headline_drop_files: "Suelta archivos para comprimir",
    headline_inspecting: "Analizando archivo...",
    headline_locked: "Bloqueado — requiere contraseña",
    headline_check_password: "Revisa tu contraseña",
    headline_verifying_unlock: "Verificando credenciales...",
    headline_unlock_first: "Desbloquea el archivo primero",
    headline_extracting: "Extrayendo archivos...",
    headline_verifying: "Verificando integridad...",
    headline_compressing_enc: "Cifrando y comprimiendo...",
    headline_compressing: "Comprimiendo archivos...",
    headline_stopping: "Deteniendo...",
    headline_error: "Ocurrió un error",
    headline_no_archive: "Sin archivo",
    headline_header_only_locked: "Solo cabecera cargada (bloqueado)",
    job_extract: "Extracción",
    job_verify: "Verificación",
    job_compress: "Compresión",
    job_encrypt_compress: "Cifrado",
    job_quick_compress: "Rápido",

    toast_font_missing: "Sin fuente CJK del sistema; usando fuente base.",
    toast_demo_hint: "Haz clic en Metapy o suelta archivos en Meta-Pouch.",
    toast_tray_started: "Iniciado en la bandeja del sistema.",
    toast_select_archive_first: "Abre un archivo primero.",
    toast_no_selected_items: "No hay elementos seleccionados.",
    toast_add_compress_items: "Añade archivos o carpetas.",
    toast_need_zip_pw: "WinZip AES-256 requiere contraseña.",
    toast_need_7z_pw: "7z AES-256 requiere contraseña.",
    toast_need_pw_or_key: "Ingresa contraseña o archivo clave.",
    toast_need_pw_preview: "Se requiere contraseña para previsualizar.",
    toast_path_copied: "Ruta copiada.",
    toast_wait_active_job: "Espera a que termine la tarea actual.",
    toast_assistant_on: "Asistente Metapy activado.",
    toast_assistant_off: "Asistente Metapy desactivado.",
    toast_wrong_pw: "Contraseña o clave incorrecta.",
    toast_input_pw_or_key: "Ingresa contraseña o clave.",
    toast_ad_link_copied: "Enlace de patrocinio copiado.",
    toast_ad_link_opened: "Enlace abierto y copiado.",

    pw_placeholder: "Contraseña...",
    enc_pw_placeholder: "Contraseña de cifrado...",
    btn_show: "Ver",
    btn_hide: "Ocultar",
    btn_add_keyfile: "+ Clave",
    btn_unlock_open: "Abrir",
    enc_on: "Cifrado ON",
    enc_off: "Cifrado OFF",
    enc_none: "Sin cifrar",
    pw_empty: "Vacía",
    pw_weak: "Débil",
    pw_fair: "Media",
    pw_strong: "Fuerte",
    pw_very_strong: "Muy fuerte",
    locked_panel_title: "Archivo cifrado",
    locked_panel_desc: "Introduce contraseña o clave a la izquierda.",

    search_hint: "Buscar archivos... (Ctrl+K)",
    cat_all: "Todo",
    cat_files: "Arch.",
    cat_dirs: "Carp.",
    cat_large: "> 1 MiB",
    grid_col_path: "RUTA",
    grid_col_raw: "ORIGINAL",
    grid_col_comp: "COMPR.",
    grid_col_ratio: "RATIO",
    grid_col_codec: "CÓDEC",
    grid_col_hash: "HASH",
    ctx_preview: "Vista previa (Hex / Texto)",
    ctx_extract_single: "Extraer solo este",
    ctx_copy_path: "Copiar ruta",
    preview_title: "Vista previa",
    inspector_hint: "Haz clic en un elemento para ver\nHex / Texto sin extraer.",
    inspector_loading: "Cargando vista previa...",
    inspector_empty: "(archivo vacío)",
    inspector_binary: "Datos binarios. Cambia a la pestaña Hex.",

    btn_add_files: "+ Arch.",
    btn_add_folder: "+ Carp.",
    btn_clear: "Limpiar",
    compress_drop_title: "Arrastra y suelta archivos aquí",
    compress_drop_desc: "Suelta 2 archivos para comparar con BLAKE3.",
    folder_word: "Carpeta",
    dialog_pick_sample_dir: "Elegir carpeta de muestra",

    target_folder: "En carpeta",
    target_here: "Aquí",
    btn_stop: "Parar",
    verify_desc: "Verificación completa BLAKE3 / CRC32",
    verify_ok: "Integridad OK",
    verify_fail: "Error hallado",
    btn_run_verify: "Verificar",
    btn_start_compress: "Comprimir",
    btn_start_encrypt: "Cifrar",
    drop_overlay_label: "Suelta para abrir o comprimir",

    qj_hint: "Buscar comandos o rutas... (Esc)",
    qj_commands: "COMANDOS",
    qj_entries: "ENTRADAS",
    qj_cmd_open: "Abrir archivo",
    qj_cmd_create: "Crear archivo",
    qj_cmd_extract_all: "Extraer todo",
    qj_cmd_extract_sel: "Extraer selección",
    qj_cmd_verify: "Verificar integridad",
    qj_cmd_train_dict: "Entrenar dicc. Zstd",
    qj_cmd_toggle_theme: "Cambiar tema",

    compress_level_label: "Nivel",
    lvl_store: "Guardar",
    lvl_fast: "Rápido",
    lvl_normal: "Normal",
    lvl_max: "Máx.",
    opt_align_4k: "Alinear 4KB (.mpch)",
    opt_skip_incomp: "Saltar no compr.",
    opt_threads: "Hilos",
    threads_auto: "Auto",

    quip_pokes: [
        "¡Blandito~!",
        "¡Oye, qué cosquillas!",
        "¿Usamos el bolsillo?",
        "¿Otra vez me tocas?",
        "¡Boing! Qué gusto~",
    ],
    quip_pet: "¡Qué mimos tan ricos~!",
    quip_mood_jump: "¡Nuevo look! ¿Te gusta?",
    quip_drop_ready: "¡Suéltalo aquí mismo!",

    ad_close_tooltip: "Ocultar globo y cartel",
    ad_panel_tooltip: "Clic para abrir y copiar enlace de contacto",
    ad_stages: [
        ("¡Hola! ¿Tu marca aquí?", "Anúnciate", "AD · SLOT"),
        ("¡Espacio limpio 100% sin rastreo!", "Socio", "CLEAN SLOT"),
        (
            "¡Gratis para todos! Patrocinios bienvenidos",
            "Patrocinio",
            "AD · SPONSOR",
        ),
    ],
    idle_ad: (
        "¡Gratis para todos! Patrocinios bienvenidos",
        "Anúnciate",
        "AD · SLOT",
    ),

    ov_extract_folder: "Extraer en carpeta",
    ov_extract_here: "Extraer aquí",
    ov_preview: "Vista previa",
    ov_verify: "Verificar integridad",
    ov_archive_diff: "Comparar",
    ov_image_diet: "Dieta imagen",
    quick_compress_section: "Ajuste de compresión rápida",
    ov_quick_compress: "Compresión rápida",
    ov_compress_options: "Opciones comp.",
    ov_sheet_save_default: "Guardar",
    ov_sheet_start: "Comprimir",
    ov_sheet_advanced: "Más / Cifrar",
    toast_quick_preset_saved: "Ajuste rápido guardado.",
    ov_encrypt: "Cifrar y comprimir",
    ov_pocket: "Bolsillo Metapy",
    ov_pocket_badge_tip: "Abrir barra de extracción (clic der.: ver en app)",
    ov_pocket_copy: "Copiar",
    ov_pocket_move: "Mover",
    ov_pocket_clear: "Vaciar",
    pocket_popover_title: "Bolsillo Metapy",
    pocket_copy_to_folder: "Copiar a carpeta",
    pocket_move_to_folder: "Mover a carpeta",
    pocket_compress_all: "Comprimir todo (.mpch)",
    pocket_clear_all: "Vaciar",
    pocket_empty: "El bolsillo está vacío. Añade archivos primero.",
    ov_send_ai: "Enviar a IA",
    ov_delete: "Mover a Papelera",
    ov_prev: "Ant.",
    ov_more: "Más",
    diff_title: "Comparar archivos",
    diff_open_pair: "Otro par...",
    diff_back: "Volver",
    diff_added: "Añadido",
    diff_removed: "Eliminado",
    diff_modified: "Modificado",
    diff_unchanged: "Igual",
    diff_empty: "Sin elementos coincidentes.",
    diff_loading: "Comparando archivos...",
    diff_extract_changed: "Extraer cambios",
    diff_text_hint: "Haz clic en un elemento para ver su diff de líneas.",
    diff_text_loading: "Cargando diff de líneas...",
    diff_text_binary: "Archivo binario — diff omitido.",
    diff_text_empty: "Sin diferencias de texto (idéntico).",
    diff_text_truncated: "truncado",
    diff_patch_btn: "Parche .mpch",
    diff_search_hint: "Buscar ruta... (/)",
    diff_hunk_prev_tip: "Bloque anterior",
    diff_hunk_next_tip: "Siguiente bloque",
    diff_copy_btn: "Copiar",
    diff_copy_toast: "Unified diff copiado al portapapeles.",
    job_patch_export: "Exportar parche",
    headline_patch_export: "Exportando parche delta...",
    headline_diffing: "Comparando archivos...",
    img_diet_title: "Dieta imagen",
    loupe_compare_btn: "Comparar",
    loupe_title: "Lupa Antes / Después",
    loupe_before: "Antes",
    loupe_after: "Después",
    loupe_loading: "Generando vista...",
    loupe_quality: "Calidad",
    loupe_close: "Cerrar",
    img_fmt_auto: "Auto",
    img_dim_orig: "Orig.",
    img_strip_exif: "Quitar EXIF",
    img_keep_original: "Mantener",
    img_start: "Optimizar",
    img_overwrite: "Sobrescr.",
    headline_img_diet: "Optimizando imágenes...",
    job_img_diet: "Dieta imagen",
    tray_tooltip: "Meta-Pouch — Asistente Metapy (clic derecho)",
    tray_open: "Abrir Meta-Pouch",
    tray_toggle: "Asistente ON/OFF",
    tray_quit: "Salir de Meta-Pouch",
    mpch_file_type_name: "Archivo Meta-Pouch",
    mpch_open_verb: "Abrir con Meta-Pouch",
    ctx_open: "Abrir con Meta-Pouch",
    ctx_extract_folder: "Extraer en carpeta",
    ctx_extract_here: "Extraer aquí",
    ctx_compress_mpch: "Comprimir (.mpch)",
    ctx_compress_zip: "Comprimir (.zip)",
    ctx_pocket_in: "Guardar en Bolsillo Metapy",
    ctx_pocket_out_copy: "Sacar del Bolsillo (copiar)",
    ctx_pocket_out_move: "Sacar del Bolsillo (mover)",
    ctx_pocket_compress: "Comprimir Bolsillo (.mpch)",
    ctx_pocket_clear: "Vaciar Bolsillo",
    ctx_open_app: "Abrir Meta-Pouch",
};

/// Return the static localized string table for `lang`.
#[must_use]
pub const fn tr(lang: UiLanguage) -> &'static Strings {
    match lang {
        UiLanguage::Ko => &KO,
        UiLanguage::En => &EN,
        UiLanguage::Zh => &ZH,
        UiLanguage::Ja => &JA,
        UiLanguage::Es => &ES,
    }
}

#[must_use]
pub fn fmt_opened_headline(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("열기 완료 · {count}개 항목"),
        UiLanguage::En => format!("Opened · {count} items"),
        UiLanguage::Zh => format!("已打开 · {count} 项"),
        UiLanguage::Ja => format!("読込完了 · {count}件"),
        UiLanguage::Es => format!("Abierto · {count} elem."),
    }
}

#[must_use]
pub fn fmt_opened_toast(lang: UiLanguage, name: &str, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("{name} 불러오기 완료 ({count}개 항목)"),
        UiLanguage::En => format!("Loaded {name} ({count} items)"),
        UiLanguage::Zh => format!("已加载 {name} ({count} 项)"),
        UiLanguage::Ja => format!("{name} を開きました ({count}件)"),
        UiLanguage::Es => format!("{name} cargado ({count} elem.)"),
    }
}

#[must_use]
pub fn fmt_items_ready(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("{count}개 항목이 준비됐어요"),
        UiLanguage::En => format!("{count} items ready"),
        UiLanguage::Zh => format!("已就绪 {count} 项"),
        UiLanguage::Ja => format!("{count}件の準備完了"),
        UiLanguage::Es => format!("{count} elementos listos"),
    }
}

#[must_use]
pub fn fmt_count_short(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("{count}개"),
        UiLanguage::Zh => format!("{count} 项"),
        UiLanguage::Ja => format!("{count}件"),
        UiLanguage::En | UiLanguage::Es => format!("{count}"),
    }
}

#[must_use]
pub fn fmt_archive_stats(
    lang: UiLanguage,
    count: usize,
    raw: &str,
    comp: &str,
    ratio: f64,
) -> String {
    match lang {
        UiLanguage::Ko => format!("{count}개 항목 · {raw} -> {comp} ({ratio:.1}%)"),
        UiLanguage::En => format!("{count} items · {raw} -> {comp} ({ratio:.1}%)"),
        UiLanguage::Zh => format!("{count} 项 · {raw} -> {comp} ({ratio:.1}%)"),
        UiLanguage::Ja => format!("{count}件 · {raw} -> {comp} ({ratio:.1}%)"),
        UiLanguage::Es => format!("{count} elem. · {raw} -> {comp} ({ratio:.1}%)"),
    }
}

#[must_use]
pub fn fmt_compress_stats(lang: UiLanguage, count: usize, raw: &str) -> String {
    match lang {
        UiLanguage::Ko => format!("{count}개 항목 · 원본 {raw}"),
        UiLanguage::En => format!("{count} items · Raw {raw}"),
        UiLanguage::Zh => format!("{count} 项 · 原始 {raw}"),
        UiLanguage::Ja => format!("{count}件 · 元サイズ {raw}"),
        UiLanguage::Es => format!("{count} elem. · Orig. {raw}"),
    }
}

#[must_use]
pub fn fmt_finished_headline(lang: UiLanguage, label: &str, mb_s: f64) -> String {
    match lang {
        UiLanguage::Ko | UiLanguage::Ja => format!("{label} 완료 · {mb_s:.0} MiB/s"),
        UiLanguage::Zh => format!("{label} 完成 · {mb_s:.0} MiB/s"),
        UiLanguage::En => format!("{label} done · {mb_s:.0} MiB/s"),
        UiLanguage::Es => format!("{label} listo · {mb_s:.0} MiB/s"),
    }
}

#[must_use]
pub fn fmt_finished_toast(lang: UiLanguage, label: &str, mb_s: f64, ms: f64, ratio: f64) -> String {
    let ratio_str = if ratio > 100.0 {
        match lang {
            UiLanguage::Ko => "원본 유지".to_owned(),
            UiLanguage::En => "stored".to_owned(),
            UiLanguage::Zh => "原样存储".to_owned(),
            UiLanguage::Ja => "無圧縮".to_owned(),
            UiLanguage::Es => "sin compresión".to_owned(),
        }
    } else {
        format!("{ratio:.1}%")
    };
    match lang {
        UiLanguage::Ko => format!("{label} 완료 — {mb_s:.1} MiB/s ({ms:.0} ms, {ratio_str})"),
        UiLanguage::En => format!("{label} done — {mb_s:.1} MiB/s ({ms:.0} ms, {ratio_str})"),
        UiLanguage::Zh => format!("{label} 完成 — {mb_s:.1} MiB/s ({ms:.0} ms, {ratio_str})"),
        UiLanguage::Ja => format!("{label} 完了 — {mb_s:.1} MiB/s ({ms:.0} ms, {ratio_str})"),
        UiLanguage::Es => format!("{label} listo — {mb_s:.1} MiB/s ({ms:.0} ms, {ratio_str})"),
    }
}

#[must_use]
pub fn fmt_pocket_added(lang: UiLanguage, added: usize, total: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("매타피 포켓에 {added}개 추가 (총 {total}개)"),
        UiLanguage::En => format!("Added {added} to Pocket ({total} total)"),
        UiLanguage::Zh => format!("已加入口袋 {added} 项 (共 {total} 项)"),
        UiLanguage::Ja => format!("ポケットに {added}件追加 (計 {total}件)"),
        UiLanguage::Es => format!("+{added} al Bolsillo ({total} total)"),
    }
}

#[must_use]
pub fn fmt_pocket_badge(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("포켓 {count}"),
        UiLanguage::En => format!("Pocket {count}"),
        UiLanguage::Zh => format!("口袋 {count}"),
        UiLanguage::Ja => format!("ポケット {count}"),
        UiLanguage::Es => format!("Bolsillo {count}"),
    }
}

#[must_use]
pub fn fmt_pocket_out_done(lang: UiLanguage, count: usize, moved: bool) -> String {
    match (lang, moved) {
        (UiLanguage::Ko, false) => format!("포켓에서 {count}개 복사 완료"),
        (UiLanguage::Ko, true) => format!("포켓에서 {count}개 이동 완료"),
        (UiLanguage::En, false) => format!("Copied {count} items out of Pocket"),
        (UiLanguage::En, true) => format!("Moved {count} items out of Pocket"),
        (UiLanguage::Zh, false) => format!("已从口袋复制 {count} 项"),
        (UiLanguage::Zh, true) => format!("已从口袋移出 {count} 项"),
        (UiLanguage::Ja, false) => format!("ポケットから {count}件コピー完了"),
        (UiLanguage::Ja, true) => format!("ポケットから {count}件移動完了"),
        (UiLanguage::Es, false) => format!("{count} elem. copiados del Bolsillo"),
        (UiLanguage::Es, true) => format!("{count} elem. movidos del Bolsillo"),
    }
}

#[must_use]
pub fn fmt_encrypt_ready(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("{count}개 항목 암호화 압축 준비"),
        UiLanguage::En => format!("Ready to encrypt {count} items"),
        UiLanguage::Zh => format!("准备加密压缩 {count} 项"),
        UiLanguage::Ja => format!("{count}件の暗号化圧縮を準備中"),
        UiLanguage::Es => format!("Listo para cifrar {count} elem."),
    }
}

#[must_use]
pub fn fmt_ai_inbox_sent(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("AI inbox에 {count}개 경로를 전달했어요."),
        UiLanguage::En => format!("Sent {count} paths to AI inbox."),
        UiLanguage::Zh => format!("已发送 {count} 个路径至 AI 收件箱。"),
        UiLanguage::Ja => format!("AI inbox へ {count}件のパスを送信しました。"),
        UiLanguage::Es => format!("{count} rutas enviadas al buzón IA."),
    }
}

#[must_use]
pub fn fmt_ai_inbox_err(lang: UiLanguage, err: &str) -> String {
    match lang {
        UiLanguage::Ko => format!("AI inbox 저장 실패: {err}"),
        UiLanguage::En => format!("AI inbox error: {err}"),
        UiLanguage::Zh => format!("AI 收件箱保存失败: {err}"),
        UiLanguage::Ja => format!("AI inbox 保存失敗: {err}"),
        UiLanguage::Es => format!("Error en buzón IA: {err}"),
    }
}

#[must_use]
pub fn fmt_delete_confirm(lang: UiLanguage, count: usize, list: &str) -> (String, String) {
    match lang {
        UiLanguage::Ko => (
            "Meta-Pouch 휴지통 이동 확인".to_owned(),
            format!(
                "선택한 {count}개 항목을 휴지통으로 이동할까요?\n\n{list}\n\n(Windows 휴지통에서 언제든 복원할 수 있어요.)"
            ),
        ),
        UiLanguage::En => (
            "Meta-Pouch Recycle Bin".to_owned(),
            format!(
                "Move {count} selected item(s) to the Recycle Bin?\n\n{list}\n\n(You can restore them anytime from the Recycle Bin.)"
            ),
        ),
        UiLanguage::Zh => (
            "Meta-Pouch 移至回收站".to_owned(),
            format!("确定将所选 {count} 项移至回收站吗？\n\n{list}\n\n(可随时从回收站恢复。)"),
        ),
        UiLanguage::Ja => (
            "Meta-Pouch ごみ箱への移動".to_owned(),
            format!(
                "選択した {count}件をごみ箱へ移動しますか？\n\n{list}\n\n(ごみ箱からいつでも復元できます。)"
            ),
        ),
        UiLanguage::Es => (
            "Meta-Pouch Papelera".to_owned(),
            format!(
                "¿Mover {count} elemento(s) a la Papelera?\n\n{list}\n\n(Puedes restaurarlos cuando quieras.)"
            ),
        ),
    }
}

#[must_use]
pub fn fmt_moved_to_trash(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("{count}개 항목을 휴지통으로 이동했어요."),
        UiLanguage::En => format!("Moved {count} item(s) to the Recycle Bin."),
        UiLanguage::Zh => format!("已将 {count} 项移至回收站。"),
        UiLanguage::Ja => format!("{count}件をごみ箱へ移動しました。"),
        UiLanguage::Es => format!("{count} elemento(s) movidos a la Papelera."),
    }
}

#[must_use]
pub fn fmt_update_badge(lang: UiLanguage, ver: &str) -> String {
    match lang {
        UiLanguage::Ko | UiLanguage::En | UiLanguage::Zh | UiLanguage::Ja | UiLanguage::Es => {
            format!("↑ v{ver}")
        }
    }
}

#[must_use]
pub fn fmt_selection_summary(
    lang: UiLanguage,
    files: usize,
    dirs: usize,
    bytes_str: Option<&str>,
    dup_identical: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    match lang {
        UiLanguage::Ko => {
            if files > 0 {
                parts.push(format!("파일 {files}개"));
            }
            if dirs > 0 {
                parts.push(format!("폴더 {dirs}개"));
            }
            if let Some(b) = bytes_str {
                parts.push(b.to_owned());
            }
            if dup_identical {
                parts.push("✓ 내용 동일".to_owned());
            }
            if parts.is_empty() {
                "선택 없음".to_owned()
            } else {
                parts.join(" · ")
            }
        }
        UiLanguage::En => {
            if files > 0 {
                parts.push(format!("{files} file{}", if files == 1 { "" } else { "s" }));
            }
            if dirs > 0 {
                parts.push(format!("{dirs} dir{}", if dirs == 1 { "" } else { "s" }));
            }
            if let Some(b) = bytes_str {
                parts.push(b.to_owned());
            }
            if dup_identical {
                parts.push("✓ Identical".to_owned());
            }
            if parts.is_empty() {
                "No selection".to_owned()
            } else {
                parts.join(" · ")
            }
        }
        UiLanguage::Zh => {
            if files > 0 {
                parts.push(format!("{files} 个文件"));
            }
            if dirs > 0 {
                parts.push(format!("{dirs} 个文件夹"));
            }
            if let Some(b) = bytes_str {
                parts.push(b.to_owned());
            }
            if dup_identical {
                parts.push("✓ 内容相同".to_owned());
            }
            if parts.is_empty() {
                "未选择".to_owned()
            } else {
                parts.join(" · ")
            }
        }
        UiLanguage::Ja => {
            if files > 0 {
                parts.push(format!("ファイル {files}件"));
            }
            if dirs > 0 {
                parts.push(format!("フォルダ {dirs}件"));
            }
            if let Some(b) = bytes_str {
                parts.push(b.to_owned());
            }
            if dup_identical {
                parts.push("✓ 内容一致".to_owned());
            }
            if parts.is_empty() {
                "選択なし".to_owned()
            } else {
                parts.join(" · ")
            }
        }
        UiLanguage::Es => {
            if files > 0 {
                parts.push(format!("{files} arch."));
            }
            if dirs > 0 {
                parts.push(format!("{dirs} carp."));
            }
            if let Some(b) = bytes_str {
                parts.push(b.to_owned());
            }
            if dup_identical {
                parts.push("✓ Idénticos".to_owned());
            }
            if parts.is_empty() {
                "Sin selección".to_owned()
            } else {
                parts.join(" · ")
            }
        }
    }
}

#[must_use]
pub const fn fmt_cipher_plain(lang: UiLanguage) -> &'static str {
    tr(lang).enc_none
}

#[must_use]
pub const fn fmt_password_strength(lang: UiLanguage, level: u8) -> &'static str {
    let s = tr(lang);
    match level {
        0 => s.pw_empty,
        1 => s.pw_weak,
        2 => s.pw_fair,
        3 => s.pw_strong,
        _ => s.pw_very_strong,
    }
}

#[must_use]
pub fn fmt_quip_compress_done(lang: UiLanguage, saved_pct: f64) -> String {
    let pct = saved_pct.clamp(0.0, 99.9);
    match lang {
        UiLanguage::Ko => {
            if pct >= 1.0 {
                format!("휴~ {pct:.0}%나 줄였어요!")
            } else {
                "깔끔하게 담았어요!".to_owned()
            }
        }
        UiLanguage::En => {
            if pct >= 1.0 {
                format!("Phew! Saved {pct:.0}%!")
            } else {
                "All packed neatly!".to_owned()
            }
        }
        UiLanguage::Zh => {
            if pct >= 1.0 {
                format!("呼~ 节省了 {pct:.0}%!")
            } else {
                "已经打包好啦!".to_owned()
            }
        }
        UiLanguage::Ja => {
            if pct >= 1.0 {
                format!("ふぅ〜 {pct:.0}% 節約したよ!")
            } else {
                "きれいにまとめたよ!".to_owned()
            }
        }
        UiLanguage::Es => {
            if pct >= 1.0 {
                format!("¡Uf! ¡Ahorré {pct:.0}%!")
            } else {
                "¡Todo bien empacado!".to_owned()
            }
        }
    }
}

#[must_use]
pub const fn clean_preset_label(
    preset: fastarc_core::CleanExcludePreset,
    s: &Strings,
) -> &'static str {
    match preset {
        fastarc_core::CleanExcludePreset::None => s.clean_none,
        fastarc_core::CleanExcludePreset::OsJunk => s.clean_os_junk,
        fastarc_core::CleanExcludePreset::DevClean => s.clean_dev_clean,
    }
}

#[must_use]
pub const fn clean_preset_short(
    preset: fastarc_core::CleanExcludePreset,
    s: &Strings,
) -> &'static str {
    match preset {
        fastarc_core::CleanExcludePreset::None => s.clean_none,
        fastarc_core::CleanExcludePreset::OsJunk => s.clean_os_short,
        fastarc_core::CleanExcludePreset::DevClean => s.clean_dev_short,
    }
}

#[must_use]
pub fn fmt_diff_headline(
    lang: UiLanguage,
    added: usize,
    removed: usize,
    modified: usize,
) -> String {
    match lang {
        UiLanguage::Ko => format!("비교 완료 · +{added} / -{removed} / ~{modified}"),
        UiLanguage::En => format!("Diff done · +{added} / -{removed} / ~{modified}"),
        UiLanguage::Zh => format!("对比完成 · +{added} / -{removed} / ~{modified}"),
        UiLanguage::Ja => format!("比較完了 · +{added} / -{removed} / ~{modified}"),
        UiLanguage::Es => format!("Diff listo · +{added} / -{removed} / ~{modified}"),
    }
}

#[must_use]
pub fn fmt_img_diet_toast(
    lang: UiLanguage,
    succeeded: usize,
    failed: usize,
    saved_str: &str,
    saved_pct: f64,
) -> String {
    let fail_suffix = if failed > 0 {
        format!(" (fail {failed})")
    } else {
        String::new()
    };
    match lang {
        UiLanguage::Ko => {
            format!(
                "이미지 다이어트 완료 · {succeeded}장 · {saved_str} 절약 ({saved_pct:.1}%){fail_suffix}"
            )
        }
        UiLanguage::En => {
            format!(
                "Image Diet done · {succeeded} files · saved {saved_str} ({saved_pct:.1}%){fail_suffix}"
            )
        }
        UiLanguage::Zh => {
            format!(
                "图片瘦身完成 · {succeeded} 张 · 节省 {saved_str} ({saved_pct:.1}%){fail_suffix}"
            )
        }
        UiLanguage::Ja => {
            format!(
                "画像最適化完了 · {succeeded}枚 · {saved_str} 節約 ({saved_pct:.1}%){fail_suffix}"
            )
        }
        UiLanguage::Es => {
            format!(
                "Dieta lista · {succeeded} img · ahorro {saved_str} ({saved_pct:.1}%){fail_suffix}"
            )
        }
    }
}

#[must_use]
pub fn fmt_quip_img_diet_done(lang: UiLanguage, saved_pct: f64) -> String {
    let pct = saved_pct.clamp(0.0, 99.9);
    match lang {
        UiLanguage::Ko => {
            if pct >= 1.0 {
                format!("와! 이미지 {pct:.0}%나 가벼워졌어요!")
            } else {
                "EXIF 싹 지우고 깔끔하게 담았어요!".to_owned()
            }
        }
        UiLanguage::En => {
            if pct >= 1.0 {
                format!("Yay! Images {pct:.0}% lighter!")
            } else {
                "Metadata stripped & crisp!".to_owned()
            }
        }
        UiLanguage::Zh => {
            if pct >= 1.0 {
                format!("哇！图片轻了 {pct:.0}%!")
            } else {
                "EXIF 已清除，焕然一新!".to_owned()
            }
        }
        UiLanguage::Ja => {
            if pct >= 1.0 {
                format!("やった！{pct:.0}% 軽くなったよ!")
            } else {
                "EXIF 削除してスッキリ!".to_owned()
            }
        }
        UiLanguage::Es => {
            if pct >= 1.0 {
                format!("¡Genial! ¡{pct:.0}% más ligeras!")
            } else {
                "¡Metadatos limpios!".to_owned()
            }
        }
    }
}

#[must_use]
pub fn fmt_trash_after_extract(lang: UiLanguage, name: &str) -> String {
    match lang {
        UiLanguage::Ko => format!("해제 후 원본({name})을 휴지통으로 이동했어요."),
        UiLanguage::En => format!("Moved source archive ({name}) to Recycle Bin."),
        UiLanguage::Zh => format!("已将原压缩包({name})移至回收站。"),
        UiLanguage::Ja => format!("展開後に元ファイル({name})をごみ箱へ移動しました。"),
        UiLanguage::Es => format!("Original ({name}) movido a la Papelera."),
    }
}

#[must_use]
pub fn fmt_exif_badge(
    lang: UiLanguage,
    gps_files: usize,
    camera_files: usize,
    datetime_files: usize,
) -> Option<String> {
    if gps_files == 0 && camera_files == 0 && datetime_files == 0 {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    if gps_files > 0 {
        parts.push(format!("GPS {gps_files}"));
    }
    if camera_files > 0 {
        let cam_lbl = match lang {
            UiLanguage::Ko => "카메라",
            UiLanguage::En => "Camera",
            UiLanguage::Zh => "相机",
            UiLanguage::Ja => "カメラ",
            UiLanguage::Es => "Cámara",
        };
        parts.push(format!("{cam_lbl} {camera_files}"));
    }
    if parts.is_empty() && datetime_files > 0 {
        let dt_lbl = match lang {
            UiLanguage::Ko => "일시",
            UiLanguage::En => "Date",
            UiLanguage::Zh => "时间",
            UiLanguage::Ja => "日時",
            UiLanguage::Es => "Fecha",
        };
        parts.push(format!("{dt_lbl} {datetime_files}"));
    }
    Some(parts.join(" · "))
}

#[must_use]
pub fn fmt_exclude_dry_run(
    lang: UiLanguage,
    excluded_files: usize,
    excluded_bytes_str: &str,
) -> String {
    match lang {
        UiLanguage::Ko => format!("제외 예정: {excluded_files}개 · {excluded_bytes_str}"),
        UiLanguage::En => format!("Excluding: {excluded_files} · {excluded_bytes_str}"),
        UiLanguage::Zh => format!("将排除: {excluded_files} 项 · {excluded_bytes_str}"),
        UiLanguage::Ja => format!("除外予定: {excluded_files}件 · {excluded_bytes_str}"),
        UiLanguage::Es => format!("Excluir: {excluded_files} · {excluded_bytes_str}"),
    }
}

#[must_use]
pub fn fmt_patch_exported_toast(
    lang: UiLanguage,
    added: usize,
    modified: usize,
    removed: usize,
    size_str: &str,
) -> String {
    match lang {
        UiLanguage::Ko => {
            format!("패치 .mpch 생성 완료 (+{added} / ~{modified} / -{removed} · {size_str})")
        }
        UiLanguage::En => {
            format!("Patch .mpch exported (+{added} / ~{modified} / -{removed} · {size_str})")
        }
        UiLanguage::Zh => {
            format!("补丁 .mpch 已导出 (+{added} / ~{modified} / -{removed} · {size_str})")
        }
        UiLanguage::Ja => {
            format!("パッチ .mpch を出力 (+{added} / ~{modified} / -{removed} · {size_str})")
        }
        UiLanguage::Es => {
            format!("Parche .mpch exportado (+{added} / ~{modified} / -{removed} · {size_str})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_tag_maps_all_five_locales_and_fallback() {
        assert_eq!(UiLanguage::from_tag("ko-KR"), UiLanguage::Ko);
        assert_eq!(UiLanguage::from_tag("ko_KR.UTF-8"), UiLanguage::Ko);
        assert_eq!(UiLanguage::from_tag("en-US"), UiLanguage::En);
        assert_eq!(UiLanguage::from_tag("zh-CN"), UiLanguage::Zh);
        assert_eq!(UiLanguage::from_tag("zh-TW"), UiLanguage::Zh);
        assert_eq!(UiLanguage::from_tag("ja-JP"), UiLanguage::Ja);
        assert_eq!(UiLanguage::from_tag("es-ES"), UiLanguage::Es);
        assert_eq!(UiLanguage::from_tag("es-MX"), UiLanguage::Es);
        assert_eq!(UiLanguage::from_tag("fr-FR"), UiLanguage::En);
        assert_eq!(UiLanguage::try_from_cli("ja"), Some(UiLanguage::Ja));
        assert_eq!(UiLanguage::try_from_cli("unknown"), None);
    }

    #[test]
    fn roundtrip_u8_and_all_languages_non_empty() {
        for &lang in UiLanguage::ALL {
            assert_eq!(UiLanguage::from_u8(lang.to_u8()), lang);
            let s = tr(lang);
            assert!(!s.btn_modules.is_empty());
            assert!(!s.btn_quit_app.is_empty());
            assert!(s.tray_tooltip.contains("Meta-Pouch"));
            assert!(!s.ad_stages[0].0.is_empty());
            assert!(!s.idle_ad.1.is_empty());
        }
        assert_eq!(LanguagePref::Ko.resolve(), UiLanguage::Ko);
        assert_eq!(LanguagePref::Es.resolve(), UiLanguage::Es);
    }

    #[test]
    fn fmt_finished_toast_formats_normal_and_stored_ratios() {
        let ko_normal = fmt_finished_toast(UiLanguage::Ko, "압축", 120.5, 42.0, 42.3);
        assert!(ko_normal.contains("42.3%"));
        let en_normal = fmt_finished_toast(UiLanguage::En, "Compress", 120.5, 42.0, 42.3);
        assert!(en_normal.contains("42.3%"));

        let cases = [
            (UiLanguage::Ko, "원본 유지"),
            (UiLanguage::En, "stored"),
            (UiLanguage::Zh, "原样存储"),
            (UiLanguage::Ja, "無圧縮"),
            (UiLanguage::Es, "sin compresión"),
        ];
        for (lang, expected) in cases {
            let msg = fmt_finished_toast(lang, "job", 10.0, 5.0, 11315.8);
            assert!(
                msg.contains(expected),
                "expected '{expected}' in '{msg}' for {lang:?}"
            );
            assert!(!msg.contains("11315.8%"));
        }
    }
}
