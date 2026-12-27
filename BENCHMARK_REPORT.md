# MetaPouch vs Bandizip (`bz.exe`) vs Windows `tar.exe` Benchmark Report

## Environment

- CPU: `Intel(R) Core(TM) 7 150U (10C/12T)`
- Logical CPUs: 12
- Rust compiler: `rustc 1.100.0 (0ef1bc386 2026-11-09)`
- Bandizip CLI: `C:\Program Files\Bandizip\bz.exe` (detected: true, version: `bz 8.03(Beta,x64) - Bandizip console tool. Copyright (C) 2026 Bandisoft`)
- Windows `tar.exe`: `C:\Windows\System32\tar.exe` (detected: true, version: `bsdtar 3.7.7 - libarchive 3.7.7 zlib/1.2.5.f-ipp liblzma/5.4.3 bz2lib/1.0.8 libzstd/1.5.4`, `--zstd`: true)
- Standalone Argon2id KDF cost (`mem_kib=65536`, `time_cost=3`, `lanes=4`): **130.2 ms** median per derive (fixed per-archive overhead on both encrypt and decrypt for `.mpch`)
- Metric: Median of repeated runs (MiB/s computed on raw input size; higher is faster). CLI binary: `metapouch.exe` (bench harness: `fastarc-bench.exe`).

## Results

| Corpus | Scenario | Tool | Comp ms | Comp MiB/s | Ext ms | Ext MiB/s | Size MiB | Ratio % | SHA-256 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| `large_text` | ZIP (Deflate L5) | **MetaPouch** | 138.0 | 869.3 | 36.1 | 3319.6 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **Bandizip** | 143.8 | 834.4 | 154.6 | 776.2 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **tar.exe** | 729.4 | 164.5 | 154.6 | 776.1 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (WinZip AES-256) | **MetaPouch** | 124.5 | 964.1 | 36.7 | 3269.3 | 2.33 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **MetaPouch** | 171.7 | 699.0 | 69.3 | 1730.9 | 2.44 | 2.0% | PASS |
| `large_text` | TAR.GZ (L5) | **Bandizip** | 272.0 | 441.2 | 157.2 | 763.5 | 2.31 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **tar.exe** | 639.0 | 187.8 | 108.7 | 1103.9 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (Zstd-93 L3) | **MetaPouch** | 75.5 | 1590.2 | 36.8 | 3263.4 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **MetaPouch** | 74.8 | 1603.3 | 61.3 | 1957.6 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **tar.exe** | 129.9 | 923.6 | 85.1 | 1409.7 | 2.44 | 2.0% | PASS |
| `large_text` | MPCH (Zstd L3) | **MetaPouch** | 84.4 | 1421.1 | 95.5 | 1257.1 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (LZ4) | **MetaPouch** | 78.3 | 1532.1 | 80.1 | 1498.5 | 4.02 | 3.3% | PASS |
| `large_text` | MPCH (Brotli L5) | **MetaPouch** | 253.4 | 473.6 | 103.0 | 1164.7 | 1.65 | 1.4% | PASS |
| `large_text` | MPCH (AES-256-GCM) | **MetaPouch** | 226.2 | 530.4 | 237.4 | 505.4 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 228.0 | 526.3 | 243.3 | 493.2 | 2.58 | 2.2% | PASS |
| `large_text` | 7z (LZMA2 L5) | **MetaPouch** | 1788.7 | 67.1 | 166.5 | 720.5 | 2.02 | 1.7% | PASS |
| `large_text` | 7z (LZMA2 L5) | **Bandizip** | 1411.2 | 85.0 | 191.9 | 625.2 | 2.00 | 1.7% | PASS |
| `large_text` | 7z (AES-256 L5) | **MetaPouch** | 1736.3 | 69.1 | 165.7 | 724.4 | 2.02 | 1.7% | PASS |
| `large_text` | 7z (AES-256 L5) | **Bandizip** | 1379.0 | 87.0 | 187.2 | 640.9 | 2.00 | 1.7% | PASS |
| `large_text` | CAB (MSZIP) | **MetaPouch** | 357.4 | 335.8 | 141.4 | 848.8 | 1.66 | 1.4% | PASS |
| `large_text` | CAB (MSZIP) | **Bandizip** | - | - | 180.7 | 664.3 | 1.66 | 1.4% | PASS |
| `large_text` | CAB (MSZIP) | **tar.exe** | - | - | 105.4 | 1138.2 | 1.66 | 1.4% | PASS |
| `large_text` | AR (GNU) | **MetaPouch** | 82.7 | 1450.2 | 78.7 | 1523.8 | 120.00 | 100.0% | PASS |
| `large_text` | ISO (9660+Joliet) | **MetaPouch** | - | - | 55.9 | 2145.5 | 128.00 | 106.7% | PASS |
| `large_text` | ISO (9660+Joliet) | **Bandizip** | - | - | 131.6 | 912.1 | 128.00 | 106.7% | PASS |
| `large_text` | ISO (9660+Joliet) | **tar.exe** | - | - | 89.6 | 1339.4 | 128.00 | 106.7% | PASS |
| `large_text` | RAR5 (Stored) | **MetaPouch** | - | - | 126.4 | 949.7 | 120.00 | 100.0% | PASS |
| `large_text` | RAR5 (Stored) | **Bandizip** | - | - | 152.5 | 786.9 | 120.00 | 100.0% | PASS |
| `large_text` | RAR5 (Stored) | **tar.exe** | - | - | 126.8 | 946.5 | 120.00 | 100.0% | PASS |
| `large_text` | LZH (-lh0-) | **MetaPouch** | - | - | 313.1 | 383.3 | 120.00 | 100.0% | PASS |
| `large_text` | LZH (-lh0-) | **Bandizip** | - | - | 344.2 | 348.6 | 120.00 | 100.0% | PASS |
| `large_text` | LZH (-lh0-) | **tar.exe** | - | - | 191.1 | 627.9 | 120.00 | 100.0% | PASS |
| `many_small` | ZIP (Deflate L5) | **MetaPouch** | 136.9 | 317.6 | 3922.6 | 11.1 | 3.47 | 8.0% | PASS |
| `many_small` | ZIP (Deflate L5) | **Bandizip** | 2005.1 | 21.7 | 6655.5 | 6.5 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (Deflate L5) | **tar.exe** | 1212.4 | 35.8 | 2520.8 | 17.2 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (WinZip AES-256) | **MetaPouch** | 470.2 | 92.4 | 4215.9 | 10.3 | 3.70 | 8.5% | PASS |
| `many_small` | TAR.GZ (L5) | **MetaPouch** | 273.3 | 159.0 | 3537.7 | 12.3 | 1.02 | 2.3% | PASS |
| `many_small` | TAR.GZ (L5) | **Bandizip** | 556.5 | 78.1 | 3720.5 | 11.7 | 0.96 | 2.2% | PASS |
| `many_small` | TAR.GZ (L5) | **tar.exe** | 696.9 | 62.4 | 2136.0 | 20.3 | 0.71 | 1.6% | PASS |
| `many_small` | ZIP (Zstd-93 L3) | **MetaPouch** | 82.6 | 526.0 | 3391.4 | 12.8 | 3.54 | 8.1% | PASS |
| `many_small` | TAR.ZST (L3) | **MetaPouch** | 1029.6 | 42.2 | 5829.8 | 7.5 | 1.01 | 2.3% | PASS |
| `many_small` | TAR.ZST (L3) | **tar.exe** | 1047.2 | 41.5 | 1774.8 | 24.5 | 1.02 | 2.4% | PASS |
| `many_small` | MPCH (Zstd L3) | **MetaPouch** | 226.2 | 192.1 | 3080.7 | 14.1 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (LZ4) | **MetaPouch** | 565.2 | 76.9 | 4048.7 | 10.7 | 1.59 | 3.7% | PASS |
| `many_small` | MPCH (Brotli L5) | **MetaPouch** | 595.9 | 72.9 | 3766.5 | 11.5 | 0.66 | 1.5% | PASS |
| `many_small` | MPCH (AES-256-GCM) | **MetaPouch** | 764.2 | 56.9 | 4917.4 | 8.8 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 846.6 | 51.3 | 5704.9 | 7.6 | 1.00 | 2.3% | PASS |
| `many_small` | 7z (LZMA2 L5) | **MetaPouch** | 1722.8 | 25.2 | 3673.9 | 11.8 | 0.79 | 1.8% | PASS |
| `many_small` | 7z (LZMA2 L5) | **Bandizip** | 1102.1 | 39.4 | 3442.5 | 12.6 | 0.79 | 1.8% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **MetaPouch** | 67.6 | 1479.6 | 31.6 | 3161.2 | 50.97 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **Bandizip** | 319.9 | 312.6 | 64.5 | 1550.8 | 50.99 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **tar.exe** | 1272.2 | 78.6 | 192.8 | 518.6 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (WinZip AES-256) | **MetaPouch** | 86.3 | 1158.2 | 41.6 | 2405.2 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **MetaPouch** | 252.2 | 396.5 | 57.0 | 1753.3 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **Bandizip** | 1317.3 | 75.9 | 135.9 | 735.6 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **tar.exe** | 1259.9 | 79.4 | 162.2 | 616.3 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (Zstd-93 L3) | **MetaPouch** | 54.3 | 1842.9 | 54.2 | 1845.5 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **MetaPouch** | 96.8 | 1033.5 | 118.9 | 841.0 | 51.01 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **tar.exe** | 130.1 | 768.5 | 78.4 | 1276.2 | 51.02 | 51.0% | PASS |
| `mixed_media` | MPCH (Zstd L3) | **MetaPouch** | 85.7 | 1167.2 | 39.6 | 2523.6 | 51.08 | 51.1% | PASS |
| `mixed_media` | MPCH (LZ4) | **MetaPouch** | 97.0 | 1030.9 | 44.6 | 2240.4 | 51.67 | 51.7% | PASS |
| `mixed_media` | MPCH (Brotli L5) | **MetaPouch** | 144.8 | 690.6 | 63.3 | 1579.7 | 50.69 | 50.7% | PASS |
| `mixed_media` | MPCH (AES-256-GCM) | **MetaPouch** | 231.0 | 433.0 | 201.6 | 496.0 | 51.18 | 51.2% | PASS |
| `mixed_media` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 293.0 | 341.3 | 296.8 | 336.9 | 51.18 | 51.2% | PASS |
| `mixed_media` | 7z (LZMA2 L5) | **MetaPouch** | 915.5 | 109.2 | 112.4 | 889.8 | 50.84 | 50.8% | PASS |
| `mixed_media` | 7z (LZMA2 L5) | **Bandizip** | 3187.8 | 31.4 | 224.8 | 444.9 | 50.84 | 50.8% | PASS |
| `mixed_media` | 7z (AES-256 L5) | **MetaPouch** | 918.2 | 108.9 | 428.1 | 233.6 | 50.84 | 50.8% | PASS |
| `mixed_media` | 7z (AES-256 L5) | **Bandizip** | 3197.9 | 31.3 | 248.1 | 403.1 | 50.84 | 50.8% | PASS |
| `mixed_media` | CAB (MSZIP) | **MetaPouch** | 246.6 | 405.6 | 194.6 | 513.8 | 50.71 | 50.7% | PASS |
| `mixed_media` | CAB (MSZIP) | **Bandizip** | - | - | 127.5 | 784.6 | 50.71 | 50.7% | PASS |
| `mixed_media` | CAB (MSZIP) | **tar.exe** | - | - | 86.3 | 1158.8 | 50.71 | 50.7% | PASS |

## Head-to-Head Speedup (`MetaPouch / Bandizip`)

- `large_text` **ZIP (Deflate L5)**: Compress **1.04×**, Extract **4.28×** vs Bandizip
- `large_text` **TAR.GZ (L5)**: Compress **1.58×**, Extract **2.27×** vs Bandizip
- `large_text` **7z (LZMA2 L5)**: Compress **0.79×**, Extract **1.15×** vs Bandizip
- `large_text` **7z (AES-256 L5)**: Compress **0.79×**, Extract **1.13×** vs Bandizip
- `large_text` **CAB (MSZIP)**: Compress **-**, Extract **1.28×** vs Bandizip
- `large_text` **ISO (9660+Joliet)**: Compress **-**, Extract **2.35×** vs Bandizip
- `large_text` **RAR5 (Stored)**: Compress **-**, Extract **1.21×** vs Bandizip
- `large_text` **LZH (-lh0-)**: Compress **-**, Extract **1.10×** vs Bandizip
- `many_small` **ZIP (Deflate L5)**: Compress **14.65×**, Extract **1.70×** vs Bandizip
- `many_small` **TAR.GZ (L5)**: Compress **2.04×**, Extract **1.05×** vs Bandizip
- `many_small` **7z (LZMA2 L5)**: Compress **0.64×**, Extract **0.94×** vs Bandizip
- `mixed_media` **ZIP (Deflate L5)**: Compress **4.73×**, Extract **2.04×** vs Bandizip
- `mixed_media` **TAR.GZ (L5)**: Compress **5.22×**, Extract **2.38×** vs Bandizip
- `mixed_media` **7z (LZMA2 L5)**: Compress **3.48×**, Extract **2.00×** vs Bandizip
- `mixed_media` **7z (AES-256 L5)**: Compress **3.48×**, Extract **0.58×** vs Bandizip
- `mixed_media` **CAB (MSZIP)**: Compress **-**, Extract **0.65×** vs Bandizip

## Head-to-Head Speedup (`MetaPouch / tar.exe`)

- `large_text` **ZIP (Deflate L5)**: Compress **5.28×**, Extract **4.28×** vs tar.exe
- `large_text` **TAR.GZ (L5)**: Compress **3.72×**, Extract **1.57×** vs tar.exe
- `large_text` **TAR.ZST (L3)**: Compress **1.74×**, Extract **1.39×** vs tar.exe
- `large_text` **CAB (MSZIP)**: Compress **-**, Extract **0.75×** vs tar.exe
- `large_text` **ISO (9660+Joliet)**: Compress **-**, Extract **1.60×** vs tar.exe
- `large_text` **RAR5 (Stored)**: Compress **-**, Extract **1.00×** vs tar.exe
- `large_text` **LZH (-lh0-)**: Compress **-**, Extract **0.61×** vs tar.exe
- `many_small` **ZIP (Deflate L5)**: Compress **8.86×**, Extract **0.64×** vs tar.exe
- `many_small` **TAR.GZ (L5)**: Compress **2.55×**, Extract **0.60×** vs tar.exe
- `many_small` **TAR.ZST (L3)**: Compress **1.02×**, Extract **0.30×** vs tar.exe
- `mixed_media` **ZIP (Deflate L5)**: Compress **18.82×**, Extract **6.10×** vs tar.exe
- `mixed_media` **TAR.GZ (L5)**: Compress **5.00×**, Extract **2.84×** vs tar.exe
- `mixed_media` **TAR.ZST (L3)**: Compress **1.34×**, Extract **0.66×** vs tar.exe
- `mixed_media` **CAB (MSZIP)**: Compress **-**, Extract **0.44×** vs tar.exe

## Capability Notes & Skipped Scenarios

- `Bandizip` `ZIP (WinZip AES-256)`: skipped — `bz.exe` CLI `-fmt:zip -p:` emits legacy ZipCrypto (no `0x9901` AES-256 extra field) and exposes no AES-256 switch for `.zip`; `-fmt:zipx -p:` emits WinZip AE-2 AES-256 with XZ-95 instead.

## Cross-Compatibility Verification

- `large_text` ZIP cross-compat: `bz.exe t metapouch.zip` = PASS, `metapouch x bz.zip` SHA-256 = PASS
- `large_text` ZIP cross-compat (`tar.exe`): `tar.exe -tf metapouch.zip` = PASS, `metapouch x tar.zip` SHA-256 = PASS
- `large_text` ZIP (WinZip AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.zip` = PASS
- `large_text` TAR.GZ cross-compat: `bz.exe t metapouch.tar.gz` = PASS
- `large_text` TAR.GZ cross-compat (`tar.exe`): `tar.exe -tzf metapouch.tar.gz` = PASS, `metapouch x tar.tar.gz` SHA-256 = PASS
- `large_text` TAR.ZST cross-compat (`tar.exe`): `tar.exe --zstd -tf metapouch.tar.zst` = PASS, `metapouch x tar.tar.zst` SHA-256 = PASS
- `large_text` 7z cross-compat: `bz.exe t metapouch.7z` = PASS, `metapouch x bz.7z` SHA-256 = PASS
- `large_text` 7z (AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.7z` = PASS, `metapouch x -p:... bz_aes.7z` SHA-256 = PASS
- `large_text` CAB cross-compat: `bz.exe t metapouch.cab` = PASS
- `large_text` ISO (9660+Joliet) cross-compat: `bz.exe x fixture.iso` SHA-256 = PASS
- `large_text` ISO (9660+Joliet) cross-compat (`tar.exe`): `tar.exe -xf fixture.iso` SHA-256 = PASS
- `large_text` RAR5 (Stored) cross-compat: `bz.exe x fixture.rar` SHA-256 = PASS
- `large_text` RAR5 (Stored) cross-compat (`tar.exe`): `tar.exe -xf fixture.rar` SHA-256 = PASS
- `large_text` LZH (-lh0-) cross-compat: `bz.exe x fixture.lzh` SHA-256 = PASS
- `large_text` LZH (-lh0-) cross-compat (`tar.exe`): `tar.exe -xf fixture.lzh` SHA-256 = PASS
- `many_small` ZIP cross-compat: `bz.exe t metapouch.zip` = PASS, `metapouch x bz.zip` SHA-256 = PASS
- `many_small` ZIP cross-compat (`tar.exe`): `tar.exe -tf metapouch.zip` = PASS, `metapouch x tar.zip` SHA-256 = PASS
- `many_small` ZIP (WinZip AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.zip` = PASS
- `many_small` TAR.GZ cross-compat: `bz.exe t metapouch.tar.gz` = PASS
- `many_small` TAR.GZ cross-compat (`tar.exe`): `tar.exe -tzf metapouch.tar.gz` = PASS, `metapouch x tar.tar.gz` SHA-256 = PASS
- `many_small` TAR.ZST cross-compat (`tar.exe`): `tar.exe --zstd -tf metapouch.tar.zst` = PASS, `metapouch x tar.tar.zst` SHA-256 = PASS
- `many_small` 7z cross-compat: `bz.exe t metapouch.7z` = PASS, `metapouch x bz.7z` SHA-256 = PASS
- `mixed_media` ZIP cross-compat: `bz.exe t metapouch.zip` = PASS, `metapouch x bz.zip` SHA-256 = PASS
- `mixed_media` ZIP cross-compat (`tar.exe`): `tar.exe -tf metapouch.zip` = PASS, `metapouch x tar.zip` SHA-256 = PASS
- `mixed_media` ZIP (WinZip AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.zip` = PASS
- `mixed_media` ZIPX (AE-2 AES-256, XZ-95) cross-compat: `metapouch x bz_aes.zipx` SHA-256 = PASS
- `mixed_media` TAR.GZ cross-compat: `bz.exe t metapouch.tar.gz` = PASS
- `mixed_media` TAR.GZ cross-compat (`tar.exe`): `tar.exe -tzf metapouch.tar.gz` = PASS, `metapouch x tar.tar.gz` SHA-256 = PASS
- `mixed_media` TAR.ZST cross-compat (`tar.exe`): `tar.exe --zstd -tf metapouch.tar.zst` = PASS, `metapouch x tar.tar.zst` SHA-256 = PASS
- `mixed_media` 7z cross-compat: `bz.exe t metapouch.7z` = PASS, `metapouch x bz.7z` SHA-256 = PASS
- `mixed_media` 7z (AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.7z` = PASS, `metapouch x -p:... bz_aes.7z` SHA-256 = PASS
- `mixed_media` CAB cross-compat: `bz.exe t metapouch.cab` = PASS

## Methodology Notes

- Encrypted `.mpch` scenarios (`AES-256-GCM`, `XChaCha20-Poly1305`) include a full Argon2id key derivation (`65536 KiB`, `t=3`, `p=4`, ~130.2 ms) on every compress and extract call. On smaller or very fast corpora (e.g., `many_small`), KDF latency dominates total wall-clock time relative to payload compression.
- `ZIP (WinZip AES-256)` uses WinZip AE-2 with PBKDF2-HMAC-SHA1 (1,000 rounds) + AES-256-CTR + HMAC-SHA1-80, keeping overhead minimal compared to Argon2id while maintaining broad archiver compatibility.
- `MetaPouch` verification uses SHA-256 tree comparison across all extracted files against the source corpus manifest.
- `ISO (9660+Joliet)`, `RAR5 (Stored)`, and `LZH (-lh0-)` measure extraction throughput on deterministic 120 MiB fixtures generated from `large_text` (RAR write is proprietary; ISO and LZH are extract-only in MetaPouch).
- `AR (GNU)` is a flat-filename container (Unix `ar` spec uses `/` as the GNU name-table terminator); tested on `large_text` (3 flat files) only, and MetaPouch rejects duplicate basenames when archiving subdirectories.

## Wave 2 Format Tuning Delta (`e1db879` -> current)

All MetaPouch rows below verified with **SHA-256 = PASS** and **32/32 cross-compat checks = PASS** (`bz.exe` & `tar.exe`). Speedup multiplier is `baseline_ms / current_ms` (>1.00× = faster).

| Corpus | Format / Scenario | Comp `e1db879` | Comp Current | Comp Speedup | Ext `e1db879` | Ext Current | Ext Speedup | Notes |
|---|---|---:|---:|---:|---:|---:|---:|---|
| `large_text` | **7z (LZMA2 L5)** | 1831.3 ms (65.5 MiB/s) | 1788.7 ms (67.1 MiB/s) | **1.02×** | 196.5 ms (610.7 MiB/s) | 166.5 ms (720.5 MiB/s) | **1.18×** | Solid LZMA2 + 256 KiB I/O; Ext now **1.15×** vs Bandizip |
| `large_text` | **7z (AES-256 L5)** | 3396.4 ms (35.3 MiB/s) | 1736.3 ms (69.1 MiB/s) | **1.96×** | 216.6 ms (553.9 MiB/s) | 165.7 ms (724.4 MiB/s) | **1.31×** | Solid AES block + single KDF/block; Ext **1.13×** vs Bandizip |
| `many_small` | **7z (LZMA2 L5)** | 10516.3 ms (4.1 MiB/s) | 1722.8 ms (25.2 MiB/s) | **6.10×** | 19060.0 ms (2.3 MiB/s) | 3673.9 ms (11.8 MiB/s) | **5.19×** | Solid block + lazy FD; ratio improved **6.4% -> 1.8%** (0.79 MiB) |
| `mixed_media` | **7z (LZMA2 L5)** | 31511.4 ms (3.2 MiB/s) | 915.5 ms (109.2 MiB/s) | **34.42×** | 393.8 ms (253.9 MiB/s) | 112.4 ms (889.8 MiB/s) | **3.50×** | COPY skip for incompressible media; **3.48×** Comp / **2.00×** Ext vs Bandizip |
| `mixed_media` | **7z (AES-256 L5)** | 32968.9 ms (3.0 MiB/s) | 918.2 ms (108.9 MiB/s) | **35.91×** | 469.7 ms (212.9 MiB/s) | 428.1 ms (233.6 MiB/s) | **1.10×** | COPY skip + AES-256 solid block; **3.48×** Comp vs Bandizip |
| `large_text` | **CAB (MSZIP)** | 466.7 ms (257.1 MiB/s) | 357.4 ms (335.8 MiB/s) | **1.31×** | 246.7 ms (486.5 MiB/s) | 141.4 ms (848.8 MiB/s) | **1.74×** | Multi-folder CAB + 256 KiB I/O; Ext now **1.28×** vs Bandizip |
| `mixed_media` | **CAB (MSZIP)** | 2152.0 ms (46.5 MiB/s) | 246.6 ms (405.6 MiB/s) | **8.73×** | 1419.2 ms (70.5 MiB/s) | 194.6 ms (513.8 MiB/s) | **7.29×** | Store folder for incompressible media + multi-folder partitioning |
| `large_text` | **ISO (9660+Joliet)** | - | - | - | 89.1 ms (1346.7 MiB/s) | 55.9 ms (2145.5 MiB/s) | **1.59×** | 256 KiB buffered I/O; **2.35×** vs Bandizip, **1.60×** vs `tar.exe` |
| `large_text` | **RAR5 (Stored)** | - | - | - | 210.8 ms (569.4 MiB/s) | 126.4 ms (949.7 MiB/s) | **1.67×** | 256 KiB buffered I/O; **1.21×** vs Bandizip, **1.00×** vs `tar.exe` |
| `large_text` | **LZH (-lh0-)** | - | - | - | 352.0 ms (340.9 MiB/s) | 313.1 ms (383.3 MiB/s) | **1.12×** | 256 KiB buffered I/O; **1.10×** vs Bandizip |
