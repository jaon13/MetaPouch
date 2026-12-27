# Microsoft Store Submission Kit — MetaPouch

This guide contains everything needed to submit **MetaPouch** (`dist\MetaPouch_<version>_x64.msix`) to **Microsoft Partner Center**.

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

## 2. Optional CLI Publishing (`msstore` CLI)

```powershell
winget install Microsoft.StoreDeveloperCLI
msstore init
msstore publish dist\MetaPouch_0.1.0.0_x64.msix --appId <YOUR_STORE_APP_ID>
```

---

## 3. Store Listing Copy

### 한국어 (Korean)

- **앱 이름**: MetaPouch
- **짧은 설명**: 매타피(Metapy)와 함께하는 초고속 순수 Rust 멀티코어 압축·암호화 유틸리티
- **카테고리**: 유틸리티 및 도구 (Utilities & Tools)
- **키워드**: `압축`, `ZIP`, `7Z`, `Zstd`, `암호화`, `AES-256`, `휴지통`, `탐색기`, `매타피`, `MetaPouch`
- **상세 설명**:
  MetaPouch는 멀티코어 병렬 처리와 강력한 현대 암호화를 갖춘 순수 Rust 압축 워크벤치입니다.

  주요 기능:
  • 초고속 `.mpch` 전용 포맷 (4KB 정렬, 병렬 Zstd/LZ4/Brotli, BLAKE3 무결성 검증, 빠른 미리보기)
  • 폭넓은 포맷 지원: ZIP(WinZip AES-256), 7Z(솔리드·AES-256), TAR(.gz/.bz2/.xz/.zst/.lz4/.br/.sz/.lz), RAR, CAB, ISO, LZH, AR/DEB
  • 강력한 암호화: Argon2id + AES-256-GCM / XChaCha20-Poly1305 및 키파일 지원
  • 매타피(Metapy) 3D 젤리 GUI & Windows 탐색기 미니 오버레이 (압축 파일·다중 선택 시에만 자동 표시, 우클릭 즉시 숨김, 확인 후 휴지통 안전 이동)
  • 100% 오프라인 동작 (외부 광고 SDK·텔레메트리·개인정보 수집 없음)
  • 라이선스: 개인·학생·비영리·소규모(10인 미만 & 연매출 10억 원 미만) 무료 / 기업·공공기관 업무용은 별도 상용 라이선스 필요
  • 기업 라이선스 및 오프라인 제휴·스폰서 광고 문의: https://github.com/jaon13/MetaPouch/issues

### English

- **App Name**: MetaPouch
- **Short Description**: Fast pure-Rust multi-core archive compression & encryption utility with the Metapy glass-jelly assistant.
- **Category**: Utilities & Tools
- **Keywords**: `archive`, `zip`, `7z`, `zstd`, `compression`, `encryption`, `aes-256`, `blake3`, `rust`, `metapouch`
- **Description**:
  MetaPouch is a fast, offline-first, pure-Rust multi-core compression and encryption workbench.

  Key features:
  • Native `.mpch` container with 4KB alignment, parallel Zstd/LZ4/Brotli blocks, BLAKE3 verification, and fast zero-extract preview
  • Broad format support: ZIP (WinZip AES-256), 7Z (solid + AES-256), TAR (.gz/.bz2/.xz/.zst/.lz4/.br/.sz/.lz), RAR, CAB, ISO, LZH, AR/DEB
  • Strong modern encryption: Argon2id + AES-256-GCM / XChaCha20-Poly1305 with optional keyfile support
  • Interactive Metapy 3D glass-jelly GUI & Windows Explorer overlay assistant (shows only on archives or multi-select, instant right-click dismiss, safe confirmation + Recycle Bin move)
  • 100% local & private (zero third-party ad SDKs, zero telemetry, zero cloud uploads)
  • Licensing: Free for personal, student, non-profit, and small business (<10 employees & <$1M annual revenue) use; commercial license required for larger businesses and public institutions
  • Business licensing & offline direct sponsorship inquiries: https://github.com/jaon13/MetaPouch/issues

---

## 4. Certification & Compliance Checklist

- **Privacy Policy URL**: `https://github.com/jaon13/MetaPouch/blob/main/PRIVACY.md`
  *(Note: For public Store submission, make sure the repository or a dedicated GitHub Pages URL is publicly reachable.)*
- **IARC Age Rating**: Utility app — no violence, no gambling, no user-generated content, no location sharing, no purchases (Everyone / 전체이용가).
- **Restricted Capability Justification (`runFullTrust`)**:
  > MetaPouch is a Win32 desktop file compression and encryption utility built in Rust (`metapouch-gui.exe` + `metapouch.exe` CLI). It requires `runFullTrust` to read/write user-selected archive files on disk, show a non-activating Windows Explorer floating action overlay (`SetWinEventHook` / `IShellWindows` / `WH_MOUSE_LL` right-click dismissal), move user-confirmed items to the Windows Recycle Bin (`SHFileOperationW` with `FOF_ALLOWUNDO`), and host a system tray icon (`Shell_NotifyIconW`). It makes no network calls and collects zero personal data.
- **Included Store Assets** (auto-generated into `Assets\` by `build_msix.ps1`):
  - `StoreLogo.png` (50×50), `StoreLogo.scale-200.png` (100×100)
  - `Square44x44Logo.png` (44×44), `scale-200`, and unplated target sizes `16/24/32/48/256`
  - `Square150x150Logo.png` (150×150), `scale-200` (300×300)
  - `Wide310x150Logo.png` (310×150), `scale-200` (620×300)
  - `Square310x310Logo.png` (310×310)
  - `MpchFileLogo.png` (256×256)
- **Additional Store Screenshots to Upload in Partner Center** (capture at 1366×768 or 1920×1080):
  1. Main window (Blush/Aurora theme viewing a `.mpch` or `.zip` archive)
  2. Explorer floating Metapy overlay (archive radial menu + summary pill)
  3. Compress / encryption drawer view
