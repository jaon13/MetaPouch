# Microsoft Store Submission Kit — Meta-Pouch

This guide contains everything needed to submit **Meta-Pouch** (`dist\Meta-Pouch_<version>_x64.msix`) to **Microsoft Partner Center**.

---

## 1. Reserved Partner Center Identity

- **Free Individual Developer Onboarding**: [https://storedeveloper.microsoft.com](https://storedeveloper.microsoft.com)
- **Apps and Games Dashboard**: [https://partner.microsoft.com/dashboard/apps-and-games/overview](https://partner.microsoft.com/dashboard/apps-and-games/overview)

| Field | Value |
| --- | --- |
| **Reserved Product Name (`DisplayName`)** | `Meta-Pouch` |
| **`Package/Identity/Name`** | `D4E04E6D.Meta-Pouch` |
| **`Package/Identity/Publisher`** | `CN=3696A6FC-A199-4193-AA3D-8544CCBA5AD6` |
| **`Package/Properties/PublisherDisplayName`** | `김제언` |
| **`Package Family Name (PFN)`** | `D4E04E6D.Meta-Pouch_m6pc7dyzapvx6` |
| **`Package SID`** | `S-1-15-2-3663183518-2262353406-1264732917-512592258-2890205527-1067293775-483188249` |
| **`Store ID`** | `9N3NNPJR0C6P` |
| **Store Deep Link** *(라이브 후 활성)* | `ms-windows-store://pdp/?productid=9N3NNPJR0C6P` |
| **Web Store URL** *(라이브 후 활성)* | `https://apps.microsoft.com/detail/9N3NNPJR0C6P` |

Rebuild the Store-ready MSIX (no self-signing needed — Microsoft Store signs it automatically upon certification):

```powershell
powershell -ExecutionPolicy Bypass -File packaging/msix/build_msix.ps1
```

---

## 2. Supported Languages & Automatic OS Detection

**Meta-Pouch** detects the Windows user UI language automatically on first launch (`GetUserDefaultLocaleName` / `GetUserDefaultUILanguage`), bundles unified **SIL OFL-1.1** fonts (**Pretendard**, **Pretendard JP**, **Noto Sans SC**, **JetBrains Mono**), and allows manual switching inside **Modules → Language**.

| Locale | Language | Native Selector Label | Bundled Primary Font (OFL 1.1) |
| --- | --- | --- | --- |
| `ko-KR` | Korean | `한국어` | `Pretendard-Medium.ttf` + `JetBrainsMono-Regular.ttf` |
| `en-US` | English | `English` | `Pretendard-Medium.ttf` + `JetBrainsMono-Regular.ttf` |
| `zh-CN` | Simplified Chinese | `中文` | `NotoSansSC-Medium.ttf` + `JetBrainsMono-Regular.ttf` |
| `ja-JP` | Japanese | `日本語` | `PretendardJP-Medium.ttf` + `JetBrainsMono-Regular.ttf` |
| `es-ES` | Spanish | `Español` | `Pretendard-Medium.ttf` + `JetBrainsMono-Regular.ttf` |

### Localized Short Descriptions

- **`ko-KR`**: 매타피(Metapy)와 함께하는 초고속 순수 Rust 멀티코어 압축·암호화 유틸리티
- **`en-US`**: Fast pure-Rust multi-core archive compression & encryption utility with the Metapy glass-jelly assistant.
- **`zh-CN`**: 配备 Metapy 玻璃果冻助手的高速纯 Rust 多核压缩与加密工具。
- **`ja-JP`**: Metapy ガラスゼリーアシスタント搭載の高速・純 Rust マルチコア圧縮・暗号化ユーティリティ。
- **`es-ES`**: Utilidad rápida de compresión y cifrado multinúcleo en Rust puro con el asistente Metapy.

---

## 3. Auto-Updates & Remote Direct-Sponsor Feed

- **App Binary Auto-Updates (MSIX)**: When distributed through Microsoft Store, Windows automatically downloads and installs new MSIX releases uploaded to Partner Center. When `feed/metapouch_feed.json` reports a newer `latest_version`, **Meta-Pouch** also shows a subtle `↑ v<ver>` badge that opens the Store product page (`ms-windows-store://pdp/?productid=9N3NNPJR0C6P`) for packaged builds or GitHub Releases for standalone builds.
- **Dynamic Direct-Sponsor Copy (`feed/metapouch_feed.json`)**: When **"Auto-check updates & sponsor slot"** is ON (default), the app fetches a static HTTPS JSON manifest (`64 KiB` max, 6-hour local cache) over WinHTTP with zero ad SDKs, zero cookies, and zero tracking. Sponsor appearances obey a persistent **1-hour cooldown**, auto-dismiss within **15 seconds** (13.5s), and appear **only inside the main Meta-Pouch window** (never inside the Windows Explorer overlay). Users can dismiss instantly via `×`, right-click, `Esc`, or any action button, and toggling the setting OFF in **Modules** disables both remote fetching and sponsor card display.
- **Public Hosting**: `feed/metapouch_feed.json`, `PRIVACY.md`, and `LICENSE-COMMERCIAL.md` are publicly hosted at [`https://github.com/jaon13/MetaPouch-Public`](https://github.com/jaon13/MetaPouch-Public) (`https://raw.githubusercontent.com/jaon13/MetaPouch-Public/main/feed/metapouch_feed.json`), while the application source code stays in the private repository. You can override the feed URL at runtime with `METAPOUCH_FEED_URL` (HTTPS only) or update `DEFAULT_FEED_URL` in `crates/fastarc-gui/src/feed.rs` before releasing.

---

## 4. Optional CLI Publishing (`msstore` CLI)

```powershell
winget install Microsoft.StoreDeveloperCLI
msstore init
msstore publish dist\Meta-Pouch_0.1.0.0_x64.msix --appId 9N3NNPJR0C6P
```

---

## 5. Store Listing Copy

### 한국어 (`ko-KR`)

- **앱 이름**: Meta-Pouch
- **카테고리**: 유틸리티 및 도구 (Utilities & Tools)
- **키워드**: `압축`, `ZIP`, `7Z`, `Zstd`, `암호화`, `AES-256`, `휴지통`, `탐색기`, `매타피`, `Meta-Pouch`
- **상세 설명**:
  Meta-Pouch는 멀티코어 병렬 처리와 강력한 현대 암호화를 갖춘 순수 Rust 압축 워크벤치입니다.

  주요 기능:
  • 초고속 `.mpch` 전용 포맷 (4KB 정렬, 병렬 Zstd/LZ4/Brotli, BLAKE3 무결성 검증, 빠른 미리보기)
  • 폭넓은 포맷 지원: ZIP(WinZip AES-256), 7Z(솔리드·AES-256), TAR(.gz/.bz2/.xz/.zst/.lz4/.br/.sz/.lz), RAR, CAB, ISO, LZH, AR/DEB
  • 강력한 암호화: Argon2id + AES-256-GCM / XChaCha20-Poly1305 및 키파일 지원
  • 5개 언어 자동 감지 지원: 한국어, English, 中文, 日本語, Español
  • 매타피(Metapy) 3D 젤리 GUI & Windows 탐색기 미니 오버레이 (압축 파일·다중 선택 시에만 자동 표시, 우클릭 즉시 숨김, 확인 후 휴지통 안전 이동)
  • 로컬 우선 동작 (외부 광고 SDK·텔레메트리·개인정보 수집 없음; 선택적 읽기 전용 업데이트/스폰서 JSON은 설정에서 ON/OFF 가능)
  • 전면 무료 라이선스: 개인·학생·비영리 단체는 물론 **모든 기업(중소·중견·대기업 포함) 및 정부·공공기관**까지 무료
  • 운영 모델: 추적 없는 매타피 직접 스폰서·광고(메인 창 내부 전용, 1시간 쿨다운, 회당 15초 이내 자동 퇴장, 모듈 설정에서 OFF 시 원격 조회 및 표시 중단)
  • 스폰서·광고 및 피드백 문의: https://github.com/jaon13/MetaPouch-Public/issues

### English (`en-US`)

- **App Name**: Meta-Pouch
- **Category**: Utilities & Tools
- **Keywords**: `archive`, `zip`, `7z`, `zstd`, `compression`, `encryption`, `aes-256`, `blake3`, `rust`, `meta-pouch`
- **Description**:
  Meta-Pouch is a fast, local-first, pure-Rust multi-core compression and encryption workbench.

  Key features:
  • Native `.mpch` container with 4KB alignment, parallel Zstd/LZ4/Brotli blocks, BLAKE3 verification, and fast zero-extract preview
  • Broad format support: ZIP (WinZip AES-256), 7Z (solid + AES-256), TAR (.gz/.bz2/.xz/.zst/.lz4/.br/.sz/.lz), RAR, CAB, ISO, LZH, AR/DEB
  • Strong modern encryption: Argon2id + AES-256-GCM / XChaCha20-Poly1305 with optional keyfile support
  • Auto-detected 5 languages: English, 한국어, 中文, 日本語, Español
  • Interactive Metapy 3D glass-jelly GUI & Windows Explorer overlay assistant (shows only on archives or multi-select, instant right-click dismiss, safe confirmation + Recycle Bin move)
  • Local-first & private (zero third-party ad SDKs, zero telemetry, zero file uploads; optional read-only update/sponsor JSON toggleable in Modules)
  • Completely free for everyone: personal, student, non-profit, **all businesses (SMBs to large enterprises)**, and **government/public institutions**
  • Funded by brief, tracking-free direct Metapy sponsorships (main window only, 1-hour cooldown, ≤15s auto-exit; turning the Modules toggle OFF disables both remote feed fetching and sponsor cards)
  • Sponsorship & feedback inquiries: https://github.com/jaon13/MetaPouch-Public/issues

---

## 6. Certification & Compliance Checklist

- **Privacy Policy URL**: `https://github.com/jaon13/MetaPouch-Public/blob/main/PRIVACY.md`
- **`Contains ads` (광고 포함 여부)**: Must select **`Yes` (`예`)** in Partner Center submission (direct tracking-free sponsor slot is shown inside the main window).
- **IARC Age Rating**: Utility app — no violence, no gambling, no user-generated content, no location sharing, no purchases (Everyone / 전체이용가).
- **Restricted Capability Justification (`runFullTrust`)**:
  > Meta-Pouch is a Win32 desktop file compression and encryption utility built in Rust (`metapouch-gui.exe` + `metapouch.exe` CLI). It requires `runFullTrust` to read/write user-selected archive files on disk, show a non-activating Windows Explorer floating action overlay (`SetWinEventHook` / `IShellWindows` / `WH_MOUSE_LL` right-click dismissal), move user-confirmed items to the Windows Recycle Bin (`SHFileOperationW` with `FOF_ALLOWUNDO`), host a system tray icon (`Shell_NotifyIconW`), and optionally fetch a read-only static HTTPS JSON file (`feed/metapouch_feed.json`) for version check and direct-sponsor text (no user data or tracking sent).
- **Included Store Assets** (auto-generated into `Assets\` by `build_msix.ps1`):
  - `StoreLogo.png` (50×50), `StoreLogo.scale-200.png` (100×100)
  - `Square44x44Logo.png` (44×44), `scale-200`, and unplated target sizes `16/24/32/48/256`
  - `Square150x150Logo.png` (150×150), `scale-200` (300×300)
  - `Wide310x150Logo.png` (310×150), `scale-200` (620×300)
  - `Square310x310Logo.png` (310×310)
  - `MpchFileLogo.png` (256×256)
