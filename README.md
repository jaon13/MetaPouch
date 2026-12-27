# MetaPouch

크로스 플랫폼 순수 Rust 멀티코어 압축·암호화 엔진 및 데스크톱 워크벤치입니다.
(**Pure-Rust, zero-unsafe, multi-core compression & encryption engine with the Metapy glass-jelly GUI.**)

> Build outputs in `target/release/` (or `target/debug/`):
> - `metapouch.exe` — CLI & MCP server (`crates/fastarc-cli`)
> - `metapouch-gui.exe` — **매타피(Metapy)** OpenGL 3.3 Core GUI (`crates/fastarc-gui`)

---

## Key Features

- **`.mpch` Container** — 4KB-aligned parallel block format with BLAKE3 integrity verification, fast random-access preview, and optional Argon2id KDF + **AES-256-GCM** or **XChaCha20-Poly1305** AEAD encryption (password + optional keyfile).
- **WinZip AES-256 AE-2 `.zip`** — Multi-core ZIP with Store, Deflate, BZip2, LZMA, Zstd-93, XZ-95 codecs and WinZip AES-256 encryption.
- **Universal Format Support**
  - Containers: `ZIP`, `TAR` & `.tar.{gz,bz2,xz,zst,lz4,br,sz,lz}`, `7z` (extract / test), `.mpch`
  - Single streams: `.zst` (including **Seekable Zstd** & dictionary training), `.gz` (parallel), `.lz4`, `.br`, `.sz`, `.lz`, `.xz`, `.bz2`
- **매타피 (Metapy) GUI** (`metapouch-gui.exe`) — `eframe` / `egui` + OpenGL 3.3 Core SDF glass-jelly companion with spring-damper physics, 4 moods (`Blush | Azure | Peach | Aurora`), virtual archive grid, hex viewer, quick-jump, and live throughput telemetry.
- **Windows Explorer Overlay Assistant** — Desktop drag-and-drop overlay assistant workflow integrated with MetaPouch settings and shared MCP inbox (`%APPDATA%\MetaPouch\inbox.json`).
- **Built-in `metapouch mcp` Server** — Pure-Rust stdio JSON-RPC 2.0 MCP server (`metapouch mcp` / `metapouch mcp-config`) exposing MetaPouch inspect, list, zero-extract preview, extract, compress, verify, and inbox tools for AI agents.

## Workspace Layout

| Crate | Binary / Role |
|---|---|
| `crates/fastarc-core` | Core engine (`FastArcEngine`), codecs, pure-Rust crypto, `.mpch`/ZIP/TAR/7z/stream formats |
| `crates/fastarc-cli` | `metapouch` CLI (`a`, `x`, `l`, `t`, `dict-train`, `info`, `mcp` / `mcp-config`) |
| `crates/fastarc-gui` | `metapouch-gui` — **매타피(Metapy)** OpenGL 3.3 Core GUI |
| `crates/fastarc-bench` | Head-to-head benchmark runner vs Bandizip (`bz.exe`) |

자세한 성능 비교 결과는 [BENCHMARK_REPORT.md](BENCHMARK_REPORT.md)를 참고하세요.

## CLI Usage

```bash
# Compress directory into a 4KB-aligned .mpch archive (Zstd L3)
metapouch a backup.mpch ./src -c zstd -l 3

# Encrypt .mpch with Argon2id + AES-256-GCM (or XChaCha20-Poly1305) + keyfile
metapouch a secret.mpch ./docs -p "strong-passphrase" --keyfile secret.key --cipher xchacha20-poly1305

# Create a WinZip AES-256 encrypted .zip
metapouch a share.zip ./files -p "strong-passphrase"

# Extract (optional selective entry filter & decryption credentials)
metapouch x backup.mpch -o ./out --only src/main.rs
metapouch x secret.mpch -o ./out -p "strong-passphrase" --keyfile secret.key

# List entries (text or JSON) and inspect archive metadata
metapouch l backup.mpch --json
metapouch info backup.mpch

# Test archive integrity without writing to disk
metapouch t backup.mpch

# Train a Zstd dictionary from sample files
metapouch dict-train samples.dict ./samples --max-size 112640

# Run built-in stdio MCP server or print mcpServers JSON config
metapouch mcp
metapouch mcp-config
```

## GUI Usage

```bash
# Launch MetaPouch GUI (optionally pass an archive path to open)
metapouch-gui.exe
metapouch-gui.exe backup.mpch

# Showcase demo mode & headless self-test
metapouch-gui.exe --demo
metapouch-gui.exe --self-test
```

## Build, Test & Checks

```bash
# Release build (produces target/release/metapouch.exe & target/release/metapouch-gui.exe)
cargo build --release --workspace

# Format, lint, tests, and dependency policy checks
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check licenses advisories
```

## Benchmark Highlights

From [BENCHMARK_REPORT.md](BENCHMARK_REPORT.md) (median, 12 logical CPUs, vs Bandizip `bz.exe`):

- `large_text` **ZIP (Deflate L5)**: **1.13×** faster compress, **3.40×** faster extract
- `many_small` **ZIP (Deflate L5)**: **3.98×** faster compress, **1.18×** faster extract
- `mixed_media` **ZIP (Deflate L5)**: **4.25×** faster compress, **1.81×** faster extract
- `mixed_media` **TAR.GZ (L5)**: **5.07×** faster compress, **1.14×** faster extract

## Microsoft Store (MSIX) Packaging

```powershell
# Build Store-ready MSIX (outputs dist/MetaPouch_<ver>_x64.msix + .sha256)
powershell -ExecutionPolicy Bypass -File packaging/msix/build_msix.ps1

# Optional: build with your reserved Microsoft Partner Center identity
powershell -ExecutionPolicy Bypass -File packaging/msix/build_msix.ps1 `
  -PackageName "<Package/Identity/Name>" `
  -Publisher "CN=<Reserved-GUID>" `
  -PublisherDisplayName "<PublisherDisplayName>"
```

- Store listing, `runFullTrust` certification notes, and submission steps: [packaging/msix/STORE_LISTING.md](packaging/msix/STORE_LISTING.md)
- Privacy policy: [PRIVACY.md](PRIVACY.md)

## License

Proprietary Commercial Software (`Copyright (c) 2026 김제언. All rights reserved.`).

- **Free** for personal/home, student, non-profit, and small business (< 10 employees and < $1M / 10억 KRW annual revenue) use.
- **Commercial / Enterprise License required** for larger corporations, enterprises, and public institutions.
- See [LICENSE-COMMERCIAL.md](LICENSE-COMMERCIAL.md) for full terms and [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt) for open-source attributions.
