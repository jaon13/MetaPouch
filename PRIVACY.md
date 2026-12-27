# Privacy Policy — MetaPouch

_Last updated: 2026-12-27_

## 한국어

**MetaPouch**는 100% 로컬 오프라인으로 동작하는 파일 압축·암호화 유틸리티입니다.

1. **개인정보 수집 없음**: MetaPouch는 사용자 계정, 이름, 이메일, 위치, 사용 기록, 텔레메트리, 충돌 리포트 등 어떠한 개인정보도 수집하거나 외부 서버로 전송하지 않습니다.
2. **네트워크 전송 없음**: 압축, 해제, 암호화(AES-256-GCM / XChaCha20-Poly1305 / WinZip AES-256 / 7z AES-256), 무결성 검증(BLAKE3 / CRC32), 탐색기 매타피 어시스턴트 기능은 모두 사용자 PC 내부에서만 실행됩니다.
3. **로컬 파일 저장**: 사용자 설정(`settings.json`), 생성된 앱/파일 아이콘(`.ico`), 사용자가 직접 실행한 선택적 로컬 AI Inbox(`inbox.json`, 기본 비활성화)만 사용자 로컬 앱 데이터 폴더에 저장됩니다.
4. **비밀번호 및 키파일 처리**: 입력된 비밀번호는 메모리에서 Argon2id 키 파생에만 사용되며 디스크에 저장되지 않고 사용 직후 `zeroize`로 덮어쓰기 됩니다.
5. **문의 (기업 라이선스 · 오프라인 제휴/광고)**: Meta-Pouch는 외부 광고 SDK나 추적 코드를 포함하지 않으며, 오프라인 직접 스폰서십 및 라이선스 문의는 [GitHub Issues](https://github.com/jaon13/MetaPouch/issues)를 통해 접수합니다.

---

## English

**MetaPouch** is a 100% local, offline-first file compression and encryption utility.

1. **No Personal Data Collected**: MetaPouch does not collect, store on external servers, sell, or share any personal information, telemetry, analytics, or crash reports.
2. **No Network Transmission**: All compression, extraction, encryption (AES-256-GCM / XChaCha20-Poly1305 / WinZip AES-256 / 7z AES-256), integrity verification (BLAKE3 / CRC32), and Explorer overlay assistant operations run strictly on your local device.
3. **Local Storage Only**: Only user preferences (`settings.json`), generated app/file icons (`.ico`), and the optional user-triggered local MCP inbox (`inbox.json`, disabled by default) are written to your local user profile directory.
4. **Passwords & Keyfiles**: Passphrases are used strictly in memory for Argon2id key derivation, never persisted to disk, and cleared via `zeroize` immediately after use.
5. **Contact (Licensing & Direct Sponsorship)**: Meta-Pouch includes zero third-party ad SDKs or tracking. For enterprise licensing or offline direct sponsorship inquiries, please visit [GitHub Issues](https://github.com/jaon13/MetaPouch/issues).
