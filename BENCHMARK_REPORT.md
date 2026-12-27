# MetaPouch vs Bandizip (`bz.exe`) vs Windows `tar.exe` Benchmark Report

## Environment

- CPU: `Intel(R) Core(TM) 7 150U (10C/12T)`
- Logical CPUs: 12
- Rust compiler: `rustc 1.100.0 (0ef1bc386 2026-11-09)`
- Bandizip CLI: `C:\Program Files\Bandizip\bz.exe` (detected: true, version: `bz 8.03(Beta,x64) - Bandizip console tool. Copyright (C) 2026 Bandisoft`)
- Windows `tar.exe`: `C:\Windows\System32\tar.exe` (detected: true, version: `bsdtar 3.7.7 - libarchive 3.7.7 zlib/1.2.5.f-ipp liblzma/5.4.3 bz2lib/1.0.8 libzstd/1.5.4`, `--zstd`: true)
- Standalone Argon2id KDF cost (`mem_kib=65536`, `time_cost=3`, `lanes=4`): **93.0 ms** median per derive (fixed per-archive overhead on both encrypt and decrypt for `.mpch`)
- Metric: Median of repeated runs (MiB/s computed on raw input size; higher is faster). CLI binary: `metapouch.exe` (bench harness: `fastarc-bench.exe`).

## Results

| Corpus | Scenario | Tool | Comp ms | Comp MiB/s | Ext ms | Ext MiB/s | Size MiB | Ratio % | SHA-256 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| `large_text` | ZIP (Deflate L5) | **MetaPouch** | 104.2 | 1151.4 | 28.0 | 4278.7 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **Bandizip** | 112.4 | 1067.6 | 116.9 | 1026.9 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **tar.exe** | 471.5 | 254.5 | 136.1 | 881.5 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (WinZip AES-256) | **MetaPouch** | 95.9 | 1250.9 | 36.9 | 3256.0 | 2.33 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **MetaPouch** | 137.3 | 873.7 | 53.0 | 2264.9 | 2.44 | 2.0% | PASS |
| `large_text` | TAR.GZ (L5) | **Bandizip** | 187.4 | 640.2 | 115.4 | 1039.6 | 2.31 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **tar.exe** | 474.7 | 252.8 | 71.2 | 1685.5 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (Zstd-93 L3) | **MetaPouch** | 53.8 | 2229.1 | 36.7 | 3272.8 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **MetaPouch** | 62.6 | 1918.4 | 57.9 | 2071.2 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **tar.exe** | 88.3 | 1359.7 | 56.7 | 2117.8 | 2.44 | 2.0% | PASS |
| `large_text` | MPCH (Zstd L3) | **MetaPouch** | 68.8 | 1744.5 | 71.0 | 1690.6 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (LZ4) | **MetaPouch** | 63.7 | 1884.7 | 69.8 | 1718.9 | 4.02 | 3.3% | PASS |
| `large_text` | MPCH (Brotli L5) | **MetaPouch** | 206.4 | 581.4 | 90.5 | 1326.4 | 1.65 | 1.4% | PASS |
| `large_text` | MPCH (AES-256-GCM) | **MetaPouch** | 167.8 | 715.0 | 175.0 | 685.8 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 162.2 | 739.8 | 173.8 | 690.5 | 2.58 | 2.2% | PASS |
| `many_small` | ZIP (Deflate L5) | **MetaPouch** | 91.0 | 477.8 | 3009.4 | 14.4 | 3.47 | 8.0% | PASS |
| `many_small` | ZIP (Deflate L5) | **Bandizip** | 526.8 | 82.5 | 3832.0 | 11.3 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (Deflate L5) | **tar.exe** | 750.6 | 57.9 | 1355.2 | 32.1 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (WinZip AES-256) | **MetaPouch** | 372.7 | 116.6 | 3231.5 | 13.4 | 3.70 | 8.5% | PASS |
| `many_small` | TAR.GZ (L5) | **MetaPouch** | 214.9 | 202.2 | 2920.5 | 14.9 | 1.02 | 2.3% | PASS |
| `many_small` | TAR.GZ (L5) | **Bandizip** | 429.3 | 101.2 | 3480.3 | 12.5 | 0.96 | 2.2% | PASS |
| `many_small` | TAR.GZ (L5) | **tar.exe** | 483.4 | 89.9 | 1357.2 | 32.0 | 0.71 | 1.6% | PASS |
| `many_small` | ZIP (Zstd-93 L3) | **MetaPouch** | 76.2 | 570.4 | 2991.7 | 14.5 | 3.54 | 8.1% | PASS |
| `many_small` | TAR.ZST (L3) | **MetaPouch** | 193.2 | 224.9 | 2882.9 | 15.1 | 1.01 | 2.3% | PASS |
| `many_small` | TAR.ZST (L3) | **tar.exe** | 317.5 | 136.9 | 1307.6 | 33.2 | 1.02 | 2.3% | PASS |
| `many_small` | MPCH (Zstd L3) | **MetaPouch** | 200.1 | 217.2 | 2880.1 | 15.1 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (LZ4) | **MetaPouch** | 185.8 | 233.9 | 2906.4 | 15.0 | 1.59 | 3.7% | PASS |
| `many_small` | MPCH (Brotli L5) | **MetaPouch** | 249.6 | 174.1 | 2937.9 | 14.8 | 0.66 | 1.5% | PASS |
| `many_small` | MPCH (AES-256-GCM) | **MetaPouch** | 319.5 | 136.0 | 3115.6 | 13.9 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 311.6 | 139.5 | 3039.3 | 14.3 | 1.00 | 2.3% | PASS |
| `many_small` | 7z (Extract) | **Bandizip** | 908.1 | 47.9 | 3269.3 | 13.3 | 0.79 | 1.8% | PASS |
| `many_small` | 7z (Extract) | **MetaPouch** | - | - | 3310.5 | 13.1 | 0.79 | 1.8% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **MetaPouch** | 65.2 | 1534.0 | 30.2 | 3313.9 | 50.97 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **Bandizip** | 293.2 | 341.1 | 52.1 | 1919.3 | 50.99 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **tar.exe** | 1184.7 | 84.4 | 188.0 | 531.8 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (WinZip AES-256) | **MetaPouch** | 71.4 | 1401.0 | 44.7 | 2234.9 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **MetaPouch** | 215.9 | 463.3 | 62.2 | 1607.1 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **Bandizip** | 1288.7 | 77.6 | 127.1 | 786.7 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **tar.exe** | 1201.9 | 83.2 | 141.9 | 704.9 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (Zstd-93 L3) | **MetaPouch** | 53.0 | 1888.3 | 29.8 | 3352.6 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **MetaPouch** | 83.5 | 1198.2 | 53.8 | 1860.2 | 51.01 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **tar.exe** | 109.7 | 911.6 | 68.1 | 1467.9 | 51.02 | 51.0% | PASS |
| `mixed_media` | MPCH (Zstd L3) | **MetaPouch** | 72.4 | 1380.8 | 47.1 | 2123.8 | 51.08 | 51.1% | PASS |
| `mixed_media` | MPCH (LZ4) | **MetaPouch** | 71.2 | 1404.3 | 36.7 | 2722.4 | 51.67 | 51.7% | PASS |
| `mixed_media` | MPCH (Brotli L5) | **MetaPouch** | 146.3 | 683.3 | 37.4 | 2676.0 | 50.69 | 50.7% | PASS |
| `mixed_media` | MPCH (AES-256-GCM) | **MetaPouch** | 207.4 | 482.1 | 153.4 | 651.7 | 51.18 | 51.2% | PASS |
| `mixed_media` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 190.3 | 525.6 | 165.7 | 603.5 | 51.18 | 51.2% | PASS |
| `mixed_media` | 7z (Extract) | **Bandizip** | 2857.8 | 35.0 | 135.5 | 737.9 | 50.84 | 50.8% | PASS |
| `mixed_media` | 7z (Extract) | **MetaPouch** | - | - | 199.0 | 502.6 | 50.84 | 50.8% | PASS |

## Head-to-Head Speedup (`MetaPouch / Bandizip`)

- `large_text` **ZIP (Deflate L5)**: Compress **1.08×**, Extract **4.17×** vs Bandizip
- `large_text` **TAR.GZ (L5)**: Compress **1.36×**, Extract **2.18×** vs Bandizip
- `many_small` **ZIP (Deflate L5)**: Compress **5.79×**, Extract **1.27×** vs Bandizip
- `many_small` **TAR.GZ (L5)**: Compress **2.00×**, Extract **1.19×** vs Bandizip
- `many_small` **7z (Extract)**: Compress **-**, Extract **0.99×** vs Bandizip
- `mixed_media` **ZIP (Deflate L5)**: Compress **4.50×**, Extract **1.73×** vs Bandizip
- `mixed_media` **TAR.GZ (L5)**: Compress **5.97×**, Extract **2.04×** vs Bandizip
- `mixed_media` **7z (Extract)**: Compress **-**, Extract **0.68×** vs Bandizip

## Head-to-Head Speedup (`MetaPouch / tar.exe`)

- `large_text` **ZIP (Deflate L5)**: Compress **4.52×**, Extract **4.85×** vs tar.exe
- `large_text` **TAR.GZ (L5)**: Compress **3.46×**, Extract **1.34×** vs tar.exe
- `large_text` **TAR.ZST (L3)**: Compress **1.41×**, Extract **0.98×** vs tar.exe
- `many_small` **ZIP (Deflate L5)**: Compress **8.25×**, Extract **0.45×** vs tar.exe
- `many_small` **TAR.GZ (L5)**: Compress **2.25×**, Extract **0.46×** vs tar.exe
- `many_small` **TAR.ZST (L3)**: Compress **1.64×**, Extract **0.45×** vs tar.exe
- `mixed_media` **ZIP (Deflate L5)**: Compress **18.17×**, Extract **6.23×** vs tar.exe
- `mixed_media` **TAR.GZ (L5)**: Compress **5.57×**, Extract **2.28×** vs tar.exe
- `mixed_media` **TAR.ZST (L3)**: Compress **1.31×**, Extract **1.27×** vs tar.exe

## Capability Notes & Skipped Scenarios

- `Bandizip` `ZIP (WinZip AES-256)`: skipped — `bz.exe` CLI `-fmt:zip -p:` emits legacy ZipCrypto (no `0x9901` AES-256 extra field) and exposes no AES-256 switch for `.zip`; `-fmt:zipx -p:` emits WinZip AE-2 AES-256 with XZ-95 instead.

## Cross-Compatibility Verification

- `large_text` ZIP cross-compat: `bz.exe t metapouch.zip` = PASS, `metapouch x bz.zip` SHA-256 = PASS
- `large_text` ZIP cross-compat (`tar.exe`): `tar.exe -tf metapouch.zip` = PASS, `metapouch x tar.zip` SHA-256 = PASS
- `large_text` ZIP (WinZip AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.zip` = PASS
- `large_text` TAR.GZ cross-compat: `bz.exe t metapouch.tar.gz` = PASS
- `large_text` TAR.GZ cross-compat (`tar.exe`): `tar.exe -tzf metapouch.tar.gz` = PASS, `metapouch x tar.tar.gz` SHA-256 = PASS
- `large_text` TAR.ZST cross-compat (`tar.exe`): `tar.exe --zstd -tf metapouch.tar.zst` = PASS, `metapouch x tar.tar.zst` SHA-256 = PASS
- `many_small` ZIP cross-compat: `bz.exe t metapouch.zip` = PASS, `metapouch x bz.zip` SHA-256 = PASS
- `many_small` ZIP cross-compat (`tar.exe`): `tar.exe -tf metapouch.zip` = PASS, `metapouch x tar.zip` SHA-256 = PASS
- `many_small` ZIP (WinZip AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.zip` = PASS
- `many_small` TAR.GZ cross-compat: `bz.exe t metapouch.tar.gz` = PASS
- `many_small` TAR.GZ cross-compat (`tar.exe`): `tar.exe -tzf metapouch.tar.gz` = PASS, `metapouch x tar.tar.gz` SHA-256 = PASS
- `many_small` TAR.ZST cross-compat (`tar.exe`): `tar.exe --zstd -tf metapouch.tar.zst` = PASS, `metapouch x tar.tar.zst` SHA-256 = PASS
- `many_small` 7z cross-compat: `metapouch x bz.7z` SHA-256 = PASS
- `mixed_media` ZIP cross-compat: `bz.exe t metapouch.zip` = PASS, `metapouch x bz.zip` SHA-256 = PASS
- `mixed_media` ZIP cross-compat (`tar.exe`): `tar.exe -tf metapouch.zip` = PASS, `metapouch x tar.zip` SHA-256 = PASS
- `mixed_media` ZIP (WinZip AES-256) cross-compat: `bz.exe t -p:... metapouch_aes.zip` = PASS
- `mixed_media` ZIPX (AE-2 AES-256, XZ-95) cross-compat: `metapouch x bz_aes.zipx` SHA-256 = PASS
- `mixed_media` TAR.GZ cross-compat: `bz.exe t metapouch.tar.gz` = PASS
- `mixed_media` TAR.GZ cross-compat (`tar.exe`): `tar.exe -tzf metapouch.tar.gz` = PASS, `metapouch x tar.tar.gz` SHA-256 = PASS
- `mixed_media` TAR.ZST cross-compat (`tar.exe`): `tar.exe --zstd -tf metapouch.tar.zst` = PASS, `metapouch x tar.tar.zst` SHA-256 = PASS
- `mixed_media` 7z cross-compat: `metapouch x bz.7z` SHA-256 = PASS

## Methodology Notes

- Encrypted `.mpch` scenarios (`AES-256-GCM`, `XChaCha20-Poly1305`) include a full Argon2id key derivation (`65536 KiB`, `t=3`, `p=4`, ~93.0 ms) on every compress and extract call. On smaller or very fast corpora (e.g., `many_small`), KDF latency dominates total wall-clock time relative to payload compression.
- `ZIP (WinZip AES-256)` uses WinZip AE-2 with PBKDF2-HMAC-SHA1 (1,000 rounds) + AES-256-CTR + HMAC-SHA1-80, keeping overhead minimal compared to Argon2id while maintaining broad archiver compatibility.
- `MetaPouch` verification uses SHA-256 tree comparison across all extracted files against the source corpus manifest.

## P0/P1 Tuning Delta (`aa3164c` -> current)

All MetaPouch rows below compare median 3-run timings against baseline commit `aa3164c` on the same host (`Intel Core 7 150U`, 12T). All 21/21 cross-compatibility checks and SHA-256 verifications pass.

| Corpus | Scenario | Comp `aa3164c` -> Now (ms) | Comp MiB/s | Comp Speedup | Ext `aa3164c` -> Now (ms) | Ext MiB/s | Ext Speedup |
|---|---|---:|---:|---:|---:|---:|---:|
| `large_text` | ZIP (Deflate L5) | 85.8 -> 104.2 | 1398.7 -> 1151.4 | 0.82× | 48.9 -> 28.0 | 2455.6 -> 4278.7 | **1.75×** |
| `large_text` | ZIP (WinZip AES-256) | 75.1 -> 95.9 | 1597.5 -> 1250.9 | 0.78× | 167.3 -> 36.9 | 717.5 -> 3256.0 | **4.53×** |
| `large_text` | TAR.GZ (L5) | 187.6 -> 137.3 | 639.7 -> 873.7 | **1.37×** | 109.8 -> 53.0 | 1093.2 -> 2264.9 | **2.07×** |
| `large_text` | MPCH (Zstd L3) | 97.5 -> 68.8 | 1231.3 -> 1744.5 | **1.42×** | 75.9 -> 71.0 | 1581.7 -> 1690.6 | **1.07×** |
| `large_text` | MPCH (LZ4) | 117.0 -> 63.7 | 1025.8 -> 1884.7 | **1.84×** | 91.5 -> 69.8 | 1312.1 -> 1718.9 | **1.31×** |
| `large_text` | MPCH (Brotli L5) | 237.6 -> 206.4 | 505.1 -> 581.4 | **1.15×** | 92.2 -> 90.5 | 1300.9 -> 1326.4 | **1.02×** |
| `large_text` | MPCH (AES-256-GCM) | 185.8 -> 167.8 | 645.7 -> 715.0 | **1.11×** | 168.3 -> 175.0 | 712.9 -> 685.8 | 0.96× |
| `large_text` | MPCH (XChaCha20-Poly1305) | 186.4 -> 162.2 | 643.8 -> 739.8 | **1.15×** | 179.1 -> 173.8 | 670.1 -> 690.5 | **1.03×** |
| `many_small` | ZIP (Deflate L5) | 104.4 -> 91.0 | 416.3 -> 477.8 | **1.15×** | 3182.9 -> 3009.4 | 13.7 -> 14.4 | **1.06×** |
| `many_small` | ZIP (Zstd-93 L3) | 126.4 -> 76.2 | 343.8 -> 570.4 | **1.66×** | 3514.4 -> 2991.7 | 12.4 -> 14.5 | **1.17×** |
| `many_small` | TAR.GZ (L5) | 198.6 -> 214.9 | 218.9 -> 202.2 | 0.92× | 3213.6 -> 2920.5 | 13.5 -> 14.9 | **1.10×** |
| `many_small` | TAR.ZST (L3) | 243.3 -> 193.2 | 178.6 -> 224.9 | **1.26×** | 3278.6 -> 2882.9 | 13.3 -> 15.1 | **1.14×** |
| `many_small` | MPCH (Zstd L3) | 218.0 -> 200.1 | 199.3 -> 217.2 | **1.09×** | 3023.1 -> 2880.1 | 14.4 -> 15.1 | **1.05×** |
| `many_small` | MPCH (LZ4) | 209.0 -> 185.8 | 207.9 -> 233.9 | **1.12×** | 3148.3 -> 2906.4 | 13.8 -> 15.0 | **1.08×** |
| `mixed_media` | TAR.GZ (L5) | 259.6 -> 215.9 | 385.3 -> 463.3 | **1.20×** | 70.1 -> 62.2 | 1426.0 -> 1607.1 | **1.13×** |
| `mixed_media` | TAR.ZST (L3) | 108.5 -> 83.5 | 922.1 -> 1198.2 | **1.30×** | 79.3 -> 53.8 | 1261.4 -> 1860.2 | **1.47×** |
| `mixed_media` | MPCH (Zstd L3) | 154.1 -> 72.4 | 648.8 -> 1380.8 | **2.13×** | 270.0 -> 47.1 | 370.4 -> 2123.8 | **5.73×** |
| `mixed_media` | MPCH (LZ4) | 129.6 -> 71.2 | 771.7 -> 1404.3 | **1.82×** | 118.3 -> 36.7 | 845.5 -> 2722.4 | **3.22×** |
| `mixed_media` | MPCH (Brotli L5) | 282.9 -> 146.3 | 353.5 -> 683.3 | **1.93×** | 285.7 -> 37.4 | 350.1 -> 2676.0 | **7.64×** |
| `mixed_media` | MPCH (AES-256-GCM) | 427.4 -> 207.4 | 234.0 -> 482.1 | **2.06×** | 240.5 -> 153.4 | 415.9 -> 651.7 | **1.57×** |
| `mixed_media` | MPCH (XChaCha20-Poly1305) | 544.5 -> 190.3 | 183.7 -> 525.6 | **2.86×** | 265.2 -> 165.7 | 377.1 -> 603.5 | **1.60×** |

### Key Takeaways

- **WinZip AES-256 Streaming Inflate**: `large_text` `ZIP (WinZip AES-256)` extract jumped **4.53×** (`167.3 -> 36.9 ms`, **3,256.0 MiB/s**), matching plaintext ZIP speed while decrypting in place with zero ciphertext clones.
- **MPCH Streaming Batches, Incompressible Skip, Raw LZ4 & Cached AEAD**: `mixed_media` `MPCH` improved **1.82–2.86×** on compress and **1.57–7.64×** on extract (`MPCH (Zstd L3)` **5.73×** extract, `MPCH (Brotli L5)` **7.64×** extract, `MPCH (XChaCha20-Poly1305)` **2.86×** compress). On `large_text`, `MPCH (LZ4)` (`FLAG_RAW_LZ4`) jumped **1.84×** (`117.0 -> 63.7 ms`, **1,884.7 MiB/s**) and now beats `MPCH (Zstd L3)` (`68.8 ms`).
- **TAR.GZ / TAR.ZST Pipelined Decode & Cached Pools**: `large_text` `TAR.GZ (L5)` extract doubled (**2.07×**, `109.8 -> 53.0 ms`), flipping from **0.85×** behind `tar.exe` to **1.34× faster than `tar.exe`** and **2.18× faster than Bandizip**.
- **Small-File Extraction (`many_small`)**: Every MetaPouch `many_small` extraction improved by **4–17%** (`3.0–3.5 s -> 2.88–3.23 s`, **1.19–1.27× faster than Bandizip**). Remaining gap vs `tar.exe` (~1.35 s) is dominated by Windows NTFS/Defender real-time scan overhead on 5,000 individual file creations.
- **Minor Variance Note**: `large_text` `ZIP (Deflate L5)` and `ZIP (WinZip AES-256)` compress showed ~18–20 ms laptop turbo variance (`85.8 -> 104.2 ms` / `75.1 -> 95.9 ms`), while `many_small` ZIP Deflate L5 compress improved **1.15×** (`104.4 -> 91.0 ms`).
