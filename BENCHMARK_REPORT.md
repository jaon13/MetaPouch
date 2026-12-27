# MetaPouch vs Bandizip (`bz.exe`) vs Windows `tar.exe` Benchmark Report

## Environment

- CPU: `Intel(R) Core(TM) 7 150U (10C/12T)`
- Logical CPUs: 12
- Rust compiler: `rustc 1.100.0 (0ef1bc386 2026-11-09)`
- Bandizip CLI: `C:\Program Files\Bandizip\bz.exe` (detected: true, version: `bz 8.03(Beta,x64) - Bandizip console tool. Copyright (C) 2026 Bandisoft`)
- Windows `tar.exe`: `C:\Windows\System32\tar.exe` (detected: true, version: `bsdtar 3.7.7 - libarchive 3.7.7 zlib/1.2.5.f-ipp liblzma/5.4.3 bz2lib/1.0.8 libzstd/1.5.4`, `--zstd`: true)
- Standalone Argon2id KDF cost (`mem_kib=65536`, `time_cost=3`, `lanes=4`): **89.6 ms** median per derive (fixed per-archive overhead on both encrypt and decrypt for `.mpch`)
- Metric: Median of repeated runs (MiB/s computed on raw input size; higher is faster). CLI binary: `metapouch.exe` (bench harness: `fastarc-bench.exe`).

## Results

| Corpus | Scenario | Tool | Comp ms | Comp MiB/s | Ext ms | Ext MiB/s | Size MiB | Ratio % | SHA-256 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| `large_text` | ZIP (Deflate L5) | **MetaPouch** | 107.8 | 1112.7 | 30.2 | 3971.6 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **Bandizip** | 107.0 | 1122.0 | 105.6 | 1136.7 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **tar.exe** | 483.9 | 248.0 | 128.7 | 932.3 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (WinZip AES-256) | **MetaPouch** | 100.2 | 1197.3 | 30.7 | 3914.7 | 2.33 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **MetaPouch** | 131.7 | 911.2 | 56.2 | 2134.3 | 2.44 | 2.0% | PASS |
| `large_text` | TAR.GZ (L5) | **Bandizip** | 201.8 | 594.6 | 113.6 | 1056.1 | 2.31 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **tar.exe** | 481.2 | 249.4 | 75.5 | 1589.4 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (Zstd-93 L3) | **MetaPouch** | 65.3 | 1838.7 | 36.6 | 3278.4 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **MetaPouch** | 60.4 | 1985.7 | 63.0 | 1904.8 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **tar.exe** | 91.6 | 1310.1 | 56.3 | 2133.2 | 2.44 | 2.0% | PASS |
| `large_text` | MPCH (Zstd L3) | **MetaPouch** | 71.3 | 1684.0 | 78.6 | 1525.8 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (LZ4) | **MetaPouch** | 72.4 | 1658.2 | 83.0 | 1445.3 | 4.02 | 3.3% | PASS |
| `large_text` | MPCH (Brotli L5) | **MetaPouch** | 224.5 | 534.4 | 95.3 | 1259.8 | 1.65 | 1.4% | PASS |
| `large_text` | MPCH (AES-256-GCM) | **MetaPouch** | 213.0 | 563.4 | 203.4 | 589.9 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 167.7 | 715.6 | 187.4 | 640.4 | 2.58 | 2.2% | PASS |
| `large_text` | 7z (LZMA2 L5) | **MetaPouch** | 1831.3 | 65.5 | 196.5 | 610.7 | 2.02 | 1.7% | PASS |
| `large_text` | 7z (LZMA2 L5) | **Bandizip** | 975.3 | 123.0 | 145.5 | 825.0 | 2.00 | 1.7% | PASS |
| `large_text` | 7z (AES-256 L5) | **MetaPouch** | 3396.4 | 35.3 | 216.6 | 553.9 | 2.02 | 1.7% | PASS |
| `large_text` | 7z (AES-256 L5) | **Bandizip** | 1250.1 | 96.0 | 174.0 | 689.8 | 2.00 | 1.7% | PASS |
| `large_text` | CAB (MSZIP) | **MetaPouch** | 466.7 | 257.1 | 246.7 | 486.5 | 1.66 | 1.4% | PASS |
| `large_text` | CAB (MSZIP) | **Bandizip** | - | - | 186.6 | 643.2 | 1.66 | 1.4% | PASS |
| `large_text` | CAB (MSZIP) | **tar.exe** | - | - | 119.2 | 1007.1 | 1.66 | 1.4% | PASS |
| `large_text` | AR (GNU) | **MetaPouch** | 118.1 | 1016.2 | 143.8 | 834.2 | 120.00 | 100.0% | PASS |
| `large_text` | ISO (9660+Joliet) | **MetaPouch** | - | - | 89.1 | 1346.7 | 128.00 | 106.7% | PASS |
| `large_text` | ISO (9660+Joliet) | **Bandizip** | - | - | 205.6 | 583.7 | 128.00 | 106.7% | PASS |
| `large_text` | ISO (9660+Joliet) | **tar.exe** | - | - | 114.7 | 1045.8 | 128.00 | 106.7% | PASS |
| `large_text` | RAR5 (Stored) | **MetaPouch** | - | - | 210.8 | 569.4 | 120.00 | 100.0% | PASS |
| `large_text` | RAR5 (Stored) | **Bandizip** | - | - | 213.0 | 563.4 | 120.00 | 100.0% | PASS |
| `large_text` | RAR5 (Stored) | **tar.exe** | - | - | 162.0 | 740.5 | 120.00 | 100.0% | PASS |
| `large_text` | LZH (-lh0-) | **MetaPouch** | - | - | 352.0 | 340.9 | 120.00 | 100.0% | PASS |
| `large_text` | LZH (-lh0-) | **Bandizip** | - | - | 374.0 | 320.8 | 120.00 | 100.0% | PASS |
| `large_text` | LZH (-lh0-) | **tar.exe** | - | - | 305.4 | 392.9 | 120.00 | 100.0% | PASS |
| `many_small` | ZIP (Deflate L5) | **MetaPouch** | 133.3 | 326.1 | 3726.3 | 11.7 | 3.47 | 8.0% | PASS |
| `many_small` | ZIP (Deflate L5) | **Bandizip** | 469.4 | 92.6 | 4488.6 | 9.7 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (Deflate L5) | **tar.exe** | 978.2 | 44.4 | 1746.5 | 24.9 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (WinZip AES-256) | **MetaPouch** | 427.9 | 101.6 | 3860.5 | 11.3 | 3.70 | 8.5% | PASS |
| `many_small` | TAR.GZ (L5) | **MetaPouch** | 234.5 | 185.3 | 3225.9 | 13.5 | 1.02 | 2.3% | PASS |
| `many_small` | TAR.GZ (L5) | **Bandizip** | 854.9 | 50.8 | 4826.6 | 9.0 | 0.96 | 2.2% | PASS |
| `many_small` | TAR.GZ (L5) | **tar.exe** | 589.0 | 73.8 | 2499.0 | 17.4 | 0.71 | 1.6% | PASS |
| `many_small` | ZIP (Zstd-93 L3) | **MetaPouch** | 103.5 | 420.1 | 3307.1 | 13.1 | 3.54 | 8.1% | PASS |
| `many_small` | TAR.ZST (L3) | **MetaPouch** | 367.2 | 118.4 | 3556.4 | 12.2 | 1.01 | 2.3% | PASS |
| `many_small` | TAR.ZST (L3) | **tar.exe** | 707.4 | 61.4 | 1576.1 | 27.6 | 1.02 | 2.3% | PASS |
| `many_small` | MPCH (Zstd L3) | **MetaPouch** | 355.2 | 122.4 | 3545.6 | 12.3 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (LZ4) | **MetaPouch** | 358.0 | 121.4 | 4091.3 | 10.6 | 1.59 | 3.7% | PASS |
| `many_small` | MPCH (Brotli L5) | **MetaPouch** | 349.7 | 124.3 | 4245.1 | 10.2 | 0.66 | 1.5% | PASS |
| `many_small` | MPCH (AES-256-GCM) | **MetaPouch** | 896.4 | 48.5 | 7350.4 | 5.9 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 1307.3 | 33.2 | 6196.4 | 7.0 | 1.00 | 2.3% | PASS |
| `many_small` | 7z (LZMA2 L5) | **MetaPouch** | 10516.3 | 4.1 | 19060.0 | 2.3 | 2.80 | 6.4% | PASS |
| `many_small` | 7z (LZMA2 L5) | **Bandizip** | 1161.6 | 37.4 | 3843.5 | 11.3 | 0.79 | 1.8% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **MetaPouch** | 108.4 | 922.1 | 41.7 | 2399.2 | 50.97 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **Bandizip** | 461.2 | 216.8 | 73.8 | 1355.3 | 50.99 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **tar.exe** | 1470.7 | 68.0 | 219.2 | 456.3 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (WinZip AES-256) | **MetaPouch** | 116.1 | 861.5 | 50.1 | 1995.8 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **MetaPouch** | 252.5 | 396.1 | 72.3 | 1383.1 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **Bandizip** | 1536.9 | 65.1 | 170.3 | 587.2 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **tar.exe** | 1488.3 | 67.2 | 181.9 | 549.8 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (Zstd-93 L3) | **MetaPouch** | 57.7 | 1734.4 | 38.0 | 2633.5 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **MetaPouch** | 91.9 | 1087.8 | 72.0 | 1389.3 | 51.01 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **tar.exe** | 162.1 | 617.0 | 92.2 | 1084.2 | 51.02 | 51.0% | PASS |
| `mixed_media` | MPCH (Zstd L3) | **MetaPouch** | 94.6 | 1056.9 | 53.9 | 1856.0 | 51.08 | 51.1% | PASS |
| `mixed_media` | MPCH (LZ4) | **MetaPouch** | 90.5 | 1104.9 | 73.3 | 1364.2 | 51.67 | 51.7% | PASS |
| `mixed_media` | MPCH (Brotli L5) | **MetaPouch** | 241.5 | 414.1 | 90.9 | 1100.1 | 50.69 | 50.7% | PASS |
| `mixed_media` | MPCH (AES-256-GCM) | **MetaPouch** | 672.4 | 148.7 | 263.2 | 379.9 | 51.18 | 51.2% | PASS |
| `mixed_media` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 302.1 | 331.0 | 264.8 | 377.6 | 51.18 | 51.2% | PASS |
| `mixed_media` | 7z (LZMA2 L5) | **MetaPouch** | 31511.4 | 3.2 | 393.8 | 253.9 | 50.85 | 50.8% | PASS |
| `mixed_media` | 7z (LZMA2 L5) | **Bandizip** | 5751.8 | 17.4 | 572.2 | 174.8 | 50.84 | 50.8% | PASS |
| `mixed_media` | 7z (AES-256 L5) | **MetaPouch** | 32968.9 | 3.0 | 469.7 | 212.9 | 50.85 | 50.8% | PASS |
| `mixed_media` | 7z (AES-256 L5) | **Bandizip** | 8700.3 | 11.5 | 730.9 | 136.8 | 50.84 | 50.8% | PASS |
| `mixed_media` | CAB (MSZIP) | **MetaPouch** | 2152.0 | 46.5 | 1419.2 | 70.5 | 50.72 | 50.7% | PASS |
| `mixed_media` | CAB (MSZIP) | **Bandizip** | - | - | 279.6 | 357.7 | 50.72 | 50.7% | PASS |
| `mixed_media` | CAB (MSZIP) | **tar.exe** | - | - | 355.6 | 281.2 | 50.72 | 50.7% | PASS |

## Head-to-Head Speedup (`MetaPouch / Bandizip`)

- `large_text` **ZIP (Deflate L5)**: Compress **0.99×**, Extract **3.49×** vs Bandizip
- `large_text` **TAR.GZ (L5)**: Compress **1.53×**, Extract **2.02×** vs Bandizip
- `large_text` **7z (LZMA2 L5)**: Compress **0.53×**, Extract **0.74×** vs Bandizip
- `large_text` **7z (AES-256 L5)**: Compress **0.37×**, Extract **0.80×** vs Bandizip
- `large_text` **CAB (MSZIP)**: Compress **-**, Extract **0.76×** vs Bandizip
- `large_text` **ISO (9660+Joliet)**: Compress **-**, Extract **2.31×** vs Bandizip
- `large_text` **RAR5 (Stored)**: Compress **-**, Extract **1.01×** vs Bandizip
- `large_text` **LZH (-lh0-)**: Compress **-**, Extract **1.06×** vs Bandizip
- `many_small` **ZIP (Deflate L5)**: Compress **3.52×**, Extract **1.20×** vs Bandizip
- `many_small` **TAR.GZ (L5)**: Compress **3.65×**, Extract **1.50×** vs Bandizip
- `many_small` **7z (LZMA2 L5)**: Compress **0.11×**, Extract **0.20×** vs Bandizip
- `mixed_media` **ZIP (Deflate L5)**: Compress **4.25×**, Extract **1.77×** vs Bandizip
- `mixed_media` **TAR.GZ (L5)**: Compress **6.09×**, Extract **2.36×** vs Bandizip
- `mixed_media` **7z (LZMA2 L5)**: Compress **0.18×**, Extract **1.45×** vs Bandizip
- `mixed_media` **7z (AES-256 L5)**: Compress **0.26×**, Extract **1.56×** vs Bandizip
- `mixed_media` **CAB (MSZIP)**: Compress **-**, Extract **0.20×** vs Bandizip

## Head-to-Head Speedup (`MetaPouch / tar.exe`)

- `large_text` **ZIP (Deflate L5)**: Compress **4.49×**, Extract **4.26×** vs tar.exe
- `large_text` **TAR.GZ (L5)**: Compress **3.65×**, Extract **1.34×** vs tar.exe
- `large_text` **TAR.ZST (L3)**: Compress **1.52×**, Extract **0.89×** vs tar.exe
- `large_text` **CAB (MSZIP)**: Compress **-**, Extract **0.48×** vs tar.exe
- `large_text` **ISO (9660+Joliet)**: Compress **-**, Extract **1.29×** vs tar.exe
- `large_text` **RAR5 (Stored)**: Compress **-**, Extract **0.77×** vs tar.exe
- `large_text` **LZH (-lh0-)**: Compress **-**, Extract **0.87×** vs tar.exe
- `many_small` **ZIP (Deflate L5)**: Compress **7.34×**, Extract **0.47×** vs tar.exe
- `many_small` **TAR.GZ (L5)**: Compress **2.51×**, Extract **0.77×** vs tar.exe
- `many_small` **TAR.ZST (L3)**: Compress **1.93×**, Extract **0.44×** vs tar.exe
- `mixed_media` **ZIP (Deflate L5)**: Compress **13.56×**, Extract **5.26×** vs tar.exe
- `mixed_media` **TAR.GZ (L5)**: Compress **5.89×**, Extract **2.52×** vs tar.exe
- `mixed_media` **TAR.ZST (L3)**: Compress **1.76×**, Extract **1.28×** vs tar.exe
- `mixed_media` **CAB (MSZIP)**: Compress **-**, Extract **0.25×** vs tar.exe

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
- `large_text` AR (GNU) cross-compat (`tar.exe`): `tar.exe -tf metapouch.ar` = PASS (lists all 3 members; note `bsdtar` maps GNU `//` table to `.` on `-xf`)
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

- Encrypted `.mpch` scenarios (`AES-256-GCM`, `XChaCha20-Poly1305`) include a full Argon2id key derivation (`65536 KiB`, `t=3`, `p=4`, ~89.6 ms) on every compress and extract call. On smaller or very fast corpora (e.g., `many_small`), KDF latency dominates total wall-clock time relative to payload compression.
- `ZIP (WinZip AES-256)` uses WinZip AE-2 with PBKDF2-HMAC-SHA1 (1,000 rounds) + AES-256-CTR + HMAC-SHA1-80, keeping overhead minimal compared to Argon2id while maintaining broad archiver compatibility.
- `MetaPouch` verification uses SHA-256 tree comparison across all extracted files against the source corpus manifest.
- `ISO (9660+Joliet)`, `RAR5 (Stored)`, and `LZH (-lh0-)` measure extraction throughput on deterministic 120 MiB fixtures generated from `large_text` (RAR write is proprietary; ISO and LZH are extract-only in MetaPouch).
- `AR (GNU)` is a flat-filename container (Unix `ar` spec uses `/` as the GNU name-table terminator); tested on `large_text` (3 flat files) only, and MetaPouch rejects duplicate basenames when archiving subdirectories. The `large_text` `AR (GNU)` row above was re-measured via `metapouch.exe` CLI (3-run median, including process startup) after fixing flat-basename handling.
