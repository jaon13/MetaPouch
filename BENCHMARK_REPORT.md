# MetaPouch vs Bandizip (`bz.exe`) vs Windows `tar.exe` Benchmark Report

## Environment

- CPU: `Intel(R) Core(TM) 7 150U (10C/12T)`
- Logical CPUs: 12
- Rust compiler: `rustc 1.100.0 (0ef1bc386 2026-11-09)`
- Bandizip CLI: `C:\Program Files\Bandizip\bz.exe` (detected: true, version: `bz 8.03(Beta,x64) - Bandizip console tool. Copyright (C) 2026 Bandisoft`)
- Windows `tar.exe`: `C:\Windows\System32\tar.exe` (detected: true, version: `bsdtar 3.7.7 - libarchive 3.7.7 zlib/1.2.5.f-ipp liblzma/5.4.3 bz2lib/1.0.8 libzstd/1.5.4`, `--zstd`: true)
- Standalone Argon2id KDF cost (`mem_kib=65536`, `time_cost=3`, `lanes=4`): **117.3 ms** median per derive (fixed per-archive overhead on both encrypt and decrypt for `.mpch`)
- Metric: Median of repeated runs (MiB/s computed on raw input size; higher is faster). CLI binary: `metapouch.exe` (bench harness: `fastarc-bench.exe`).

## Results

| Corpus | Scenario | Tool | Comp ms | Comp MiB/s | Ext ms | Ext MiB/s | Size MiB | Ratio % | SHA-256 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| `large_text` | ZIP (Deflate L5) | **MetaPouch** | 85.8 | 1398.7 | 48.9 | 2455.6 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **Bandizip** | 116.9 | 1026.3 | 173.9 | 690.1 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **tar.exe** | 627.3 | 191.3 | 148.6 | 807.3 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (WinZip AES-256) | **MetaPouch** | 75.1 | 1597.5 | 167.3 | 717.5 | 2.33 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **MetaPouch** | 187.6 | 639.7 | 109.8 | 1093.2 | 2.44 | 2.0% | PASS |
| `large_text` | TAR.GZ (L5) | **Bandizip** | 273.9 | 438.2 | 163.2 | 735.3 | 2.31 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **tar.exe** | 1094.4 | 109.6 | 93.8 | 1279.0 | 1.65 | 1.4% | PASS |
| `large_text` | ZIP (Zstd-93 L3) | **MetaPouch** | 55.6 | 2157.3 | 34.3 | 3497.1 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **MetaPouch** | 67.6 | 1776.4 | 50.4 | 2379.0 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **tar.exe** | 79.1 | 1516.6 | 59.1 | 2029.4 | 2.44 | 2.0% | PASS |
| `large_text` | MPCH (Zstd L3) | **MetaPouch** | 97.5 | 1231.3 | 75.9 | 1581.7 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (LZ4) | **MetaPouch** | 117.0 | 1025.8 | 91.5 | 1312.1 | 4.02 | 3.3% | PASS |
| `large_text` | MPCH (Brotli L5) | **MetaPouch** | 237.6 | 505.1 | 92.2 | 1300.9 | 1.65 | 1.4% | PASS |
| `large_text` | MPCH (AES-256-GCM) | **MetaPouch** | 185.8 | 645.7 | 168.3 | 712.9 | 2.58 | 2.2% | PASS |
| `large_text` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 186.4 | 643.8 | 179.1 | 670.1 | 2.58 | 2.2% | PASS |
| `many_small` | ZIP (Deflate L5) | **MetaPouch** | 104.4 | 416.3 | 3182.9 | 13.7 | 3.47 | 8.0% | PASS |
| `many_small` | ZIP (Deflate L5) | **Bandizip** | 585.4 | 74.2 | 4307.5 | 10.1 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (Deflate L5) | **tar.exe** | 1084.0 | 40.1 | 2055.0 | 21.1 | 3.53 | 8.1% | PASS |
| `many_small` | ZIP (WinZip AES-256) | **MetaPouch** | 387.2 | 112.2 | 3473.8 | 12.5 | 3.70 | 8.5% | PASS |
| `many_small` | TAR.GZ (L5) | **MetaPouch** | 198.6 | 218.9 | 3213.6 | 13.5 | 1.02 | 2.3% | PASS |
| `many_small` | TAR.GZ (L5) | **Bandizip** | 503.6 | 86.3 | 3671.3 | 11.8 | 0.96 | 2.2% | PASS |
| `many_small` | TAR.GZ (L5) | **tar.exe** | 760.0 | 57.2 | 2063.1 | 21.1 | 0.71 | 1.6% | PASS |
| `many_small` | ZIP (Zstd-93 L3) | **MetaPouch** | 126.4 | 343.8 | 3514.4 | 12.4 | 3.54 | 8.1% | PASS |
| `many_small` | TAR.ZST (L3) | **MetaPouch** | 243.3 | 178.6 | 3278.6 | 13.3 | 1.01 | 2.3% | PASS |
| `many_small` | TAR.ZST (L3) | **tar.exe** | 770.1 | 56.4 | 2597.5 | 16.7 | 1.02 | 2.4% | PASS |
| `many_small` | MPCH (Zstd L3) | **MetaPouch** | 218.0 | 199.3 | 3023.1 | 14.4 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (LZ4) | **MetaPouch** | 209.0 | 207.9 | 3148.3 | 13.8 | 1.59 | 3.7% | PASS |
| `many_small` | MPCH (Brotli L5) | **MetaPouch** | 283.1 | 153.5 | 3179.4 | 13.7 | 0.66 | 1.5% | PASS |
| `many_small` | MPCH (AES-256-GCM) | **MetaPouch** | 356.9 | 121.8 | 3241.6 | 13.4 | 1.00 | 2.3% | PASS |
| `many_small` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 325.7 | 133.4 | 3239.5 | 13.4 | 1.00 | 2.3% | PASS |
| `many_small` | 7z (Extract) | **Bandizip** | 958.8 | 45.3 | 3346.5 | 13.0 | 0.79 | 1.8% | PASS |
| `many_small` | 7z (Extract) | **MetaPouch** | - | - | 3269.5 | 13.3 | 0.79 | 1.8% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **MetaPouch** | 60.7 | 1647.2 | 33.5 | 2986.1 | 50.97 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **Bandizip** | 292.8 | 341.5 | 66.1 | 1513.7 | 50.99 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **tar.exe** | 1252.9 | 79.8 | 198.4 | 503.9 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (WinZip AES-256) | **MetaPouch** | 61.7 | 1620.4 | 47.9 | 2087.7 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **MetaPouch** | 259.6 | 385.3 | 70.1 | 1426.0 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **Bandizip** | 1273.1 | 78.6 | 126.2 | 792.2 | 50.98 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **tar.exe** | 1467.9 | 68.1 | 334.2 | 299.2 | 50.75 | 50.8% | PASS |
| `mixed_media` | ZIP (Zstd-93 L3) | **MetaPouch** | 61.1 | 1637.6 | 32.9 | 3035.8 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **MetaPouch** | 108.5 | 922.1 | 79.3 | 1261.4 | 51.01 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **tar.exe** | 116.3 | 859.7 | 85.7 | 1166.9 | 51.02 | 51.0% | PASS |
| `mixed_media` | MPCH (Zstd L3) | **MetaPouch** | 154.1 | 648.8 | 270.0 | 370.4 | 51.08 | 51.1% | PASS |
| `mixed_media` | MPCH (LZ4) | **MetaPouch** | 129.6 | 771.7 | 118.3 | 845.5 | 51.67 | 51.7% | PASS |
| `mixed_media` | MPCH (Brotli L5) | **MetaPouch** | 282.9 | 353.5 | 285.7 | 350.1 | 50.69 | 50.7% | PASS |
| `mixed_media` | MPCH (AES-256-GCM) | **MetaPouch** | 427.4 | 234.0 | 240.5 | 415.9 | 51.18 | 51.2% | PASS |
| `mixed_media` | MPCH (XChaCha20-Poly1305) | **MetaPouch** | 544.5 | 183.7 | 265.2 | 377.1 | 51.18 | 51.2% | PASS |
| `mixed_media` | 7z (Extract) | **Bandizip** | 4065.9 | 24.6 | 220.7 | 453.1 | 50.84 | 50.8% | PASS |
| `mixed_media` | 7z (Extract) | **MetaPouch** | - | - | 315.8 | 316.7 | 50.84 | 50.8% | PASS |

## Head-to-Head Speedup (`MetaPouch / Bandizip`)

- `large_text` **ZIP (Deflate L5)**: Compress **1.36×**, Extract **3.56×** vs Bandizip
- `large_text` **TAR.GZ (L5)**: Compress **1.46×**, Extract **1.49×** vs Bandizip
- `many_small` **ZIP (Deflate L5)**: Compress **5.61×**, Extract **1.35×** vs Bandizip
- `many_small` **TAR.GZ (L5)**: Compress **2.54×**, Extract **1.14×** vs Bandizip
- `many_small` **7z (Extract)**: Compress **-**, Extract **1.02×** vs Bandizip
- `mixed_media` **ZIP (Deflate L5)**: Compress **4.82×**, Extract **1.97×** vs Bandizip
- `mixed_media` **TAR.GZ (L5)**: Compress **4.90×**, Extract **1.80×** vs Bandizip
- `mixed_media` **7z (Extract)**: Compress **-**, Extract **0.70×** vs Bandizip

## Head-to-Head Speedup (`MetaPouch / tar.exe`)

- `large_text` **ZIP (Deflate L5)**: Compress **7.31×**, Extract **3.04×** vs tar.exe
- `large_text` **TAR.GZ (L5)**: Compress **5.83×**, Extract **0.85×** vs tar.exe
- `large_text` **TAR.ZST (L3)**: Compress **1.17×**, Extract **1.17×** vs tar.exe
- `many_small` **ZIP (Deflate L5)**: Compress **10.38×**, Extract **0.65×** vs tar.exe
- `many_small` **TAR.GZ (L5)**: Compress **3.83×**, Extract **0.64×** vs tar.exe
- `many_small` **TAR.ZST (L3)**: Compress **3.17×**, Extract **0.79×** vs tar.exe
- `mixed_media` **ZIP (Deflate L5)**: Compress **20.64×**, Extract **5.93×** vs tar.exe
- `mixed_media` **TAR.GZ (L5)**: Compress **5.66×**, Extract **4.77×** vs tar.exe
- `mixed_media` **TAR.ZST (L3)**: Compress **1.07×**, Extract **1.08×** vs tar.exe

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

- Encrypted `.mpch` scenarios (`AES-256-GCM`, `XChaCha20-Poly1305`) include a full Argon2id key derivation (`65536 KiB`, `t=3`, `p=4`, ~117.3 ms) on every compress and extract call. On smaller or very fast corpora (e.g., `many_small`), KDF latency dominates total wall-clock time relative to payload compression.
- `ZIP (WinZip AES-256)` uses WinZip AE-2 with PBKDF2-HMAC-SHA1 (1,000 rounds) + AES-256-CTR + HMAC-SHA1-80, keeping overhead minimal compared to Argon2id while maintaining broad archiver compatibility.
- `MetaPouch` verification uses SHA-256 tree comparison across all extracted files against the source corpus manifest.

## Bottleneck & Improvement Roadmap

### Where Multi-Core & SIMD Are Already Active

- **`zip_format.rs` (`compress_zip` / `extract_zip`)**: Parallel Rayon entry compression & extraction, lock-free `PositionalRead` (`seek_read` / `read_at`), `DirCache::precreate_parents`, single-handle `write_file_with_mtime`, `is_likely_incompressible` skip heuristic, and streaming `zlib-rs` SIMD / Zstd inflate for unencrypted files `>= 1 MiB`. This drives MetaPouch's **4.82–5.61× vs Bandizip** and **7.31–20.64× vs `tar.exe`** ZIP compress wins.
- **`deflate_mt.rs` + `zstd_codec.rs`**: SIMD `libdeflater` for small/medium DEFLATE and concatenated parallel `pigz`-style `.gz` members (`compress_gzip_stream`), plus native `zstdmt` multithreading (`large_text` `TAR.ZST L3`: **1,776.4 MiB/s**, beating `tar.exe` **1.17×**).
- **`mpch.rs`**: Parallel Rayon compression, BLAKE3 block hashing, and AEAD encryption/decryption across independent 2 MiB blocks, solid bundling below `SOLID_FILE_THRESHOLD` (`512 KiB`), and 4 KiB-aligned lock-free positional reads.

### Prioritized Bottlenecks (Data-Backed)

1. **`mpch.rs` Missing Incompressible Skip, Unbounded RAM Buffering & Sequential Multi-Span Extract** *(P0 — High Impact)*
   - **Evidence**: On `mixed_media` (5 × 10 MiB logs + 5 × 10 MiB random `.ktx2`/`.png`), `MPCH (Zstd L3)` compresses at **154.1 ms (648.8 MiB/s)** and extracts at **270.0 ms (370.4 MiB/s)** — **2.5× slower compress / 8.2× slower extract** than `ZIP (Zstd-93 L3)` (**61.1 ms / 32.9 ms**). `MPCH (LZ4)` (`117.0 ms`) also trails `MPCH (Zstd L3)` (`97.5 ms`) on `large_text`.
   - **Code root causes**:
     - `crates/fastarc-core/src/format/mpch.rs` (`compress_mpch`): never checks `is_likely_incompressible`, so all 50 MiB of textures are compressed and discarded as `Store` (and `extract_mpch` still hashes/allocates full blocks).
     - `compress_mpch` reads the entire corpus into `raw_blocks: Vec<RawBlockJob>` (plus `chunk.to_vec()` duplicate copies on large files) before Rayon starts — zero read/compress overlap and unbounded RAM on multi-GiB inputs.
     - `extract_mpch` processes `multi_span_entries` sequentially one file at a time, buffering every decompressed 2 MiB chunk into `Vec<Vec<u8>>` before writing a single byte; `align_padding` also allocates `vec![0u8; pad]` on the heap instead of slicing a static `[0u8; 4096]`.
     - `crates/fastarc-core/src/codec/lz4_codec.rs`: uses `lz4_flex::frame::FrameEncoder` even for `.mpch` blocks, adding redundant frame headers and XXH32 checksums on top of `.mpch`'s own BLAKE3 digest.
   - **Fix & expected impact**: Carry `skip_incompressible` into `compress_mpch` (check per-file before chunking), switch to a bounded streaming producer→Rayon→ordered-writer pipeline (with a reusable static `[0u8; 4096]` pad slice), stream multi-span extraction with an ordered ring buffer, and add a raw-block LZ4 variant for `.mpch` blocks. Expected: **`mixed_media` MPCH Zstd compress ~2.2–2.5× faster (~65 ms)** and **bounded RAM + >2× faster `mixed_media` extract**, plus **LZ4 beating Zstd on `large_text`**.

2. **Small-File NTFS Extraction Contention & Per-File Allocation Overhead (`many_small`)** *(P0 — High Impact on Windows)*
   - **Evidence**: On `many_small` (5,000 files, 43.46 MiB), MetaPouch dominates compress (**5.61× vs Bandizip, 10.38× vs `tar.exe`** on ZIP), yet single-threaded `tar.exe` **beats** 12-thread MetaPouch on extract: `ZIP (Deflate L5)` **2,055.0 ms vs 3,182.9 ms (0.65×)**, `TAR.GZ (L5)` **2,063.1 ms vs 3,213.6 ms (0.64×)**, `TAR.ZST (L3)` **2,597.5 ms vs 3,278.6 ms (0.79×)**.
   - **Code root causes**:
     - `crates/fastarc-core/src/format/zip_format.rs` (`extract_zip`) & `mpch.rs` (`extract_mpch`): 12 concurrent Rayon threads contend on NTFS MFT/directory metadata locks and Windows Defender real-time scan hooks when calling `File::create` + `set_handle_mtime` across 5,000 tiny files.
     - `crates/fastarc-core/src/format/tar_format.rs` (`extract_tar`): allocates a **256 KiB `BufWriter`** per 2–16 KiB file (~1.25 GiB heap churn across 5,000 entries) and acquires `DirCache`'s `Mutex<HashSet<PathBuf>>` on every entry.
   - **Fix & expected impact**: Cap concurrent file-creation workers (or use a 2–4 writer pool fed by parallel decode) when entry count is high and average size is small; size `BufWriter` dynamically (`entry_size.min(256 * 1024)` or write directly without `BufWriter` when `< 64 KiB`); use a local (lock-free) `HashSet<PathBuf>` in single-threaded `extract_tar`. Expected: **close the 1.5× NTFS gap vs `tar.exe` (`~2.0 s` target, ~35% faster small-file extraction)**.

3. **Encrypted ZIP Full-Buffer Extract & Per-Block Crypto Schedule Rebuild** *(P1 — Medium-High Impact)*
   - **Evidence**: On `large_text`, `ZIP (WinZip AES-256)` compresses at **75.1 ms (1,597.5 MiB/s)** yet extracts at **167.3 ms (717.5 MiB/s)** — **3.4× slower** than plaintext ZIP (**48.9 ms, 2,455.6 MiB/s**). On `mixed_media`, `MPCH (AES-256-GCM)` (**427.4 ms**) and `MPCH (XChaCha20-Poly1305)` (**544.5 ms**) add **156–273 ms** above plaintext (`154.1 ms`) + Argon2id (`117.3 ms`).
   - **Code root causes**:
     - `crates/fastarc-core/src/format/zip_format.rs` (`extract_entry_to_file`): bypasses the streaming inflate path whenever `(entry.flags & FLAG_ENCRYPTED) != 0`, forcing full-file `Vec` allocations (`raw_payload` + `decrypted` + `raw` = ~3× entry size per thread) for 40 MiB entries.
     - `crates/fastarc-core/src/crypto.rs` (`decrypt_winzip_aes`, `encrypt_mpch_aead`, `decrypt_mpch_aead`): `decrypt_winzip_aes` clones ciphertext via `ciphertext.to_vec()` instead of decrypting an owned `Vec<u8>` in place; `encrypt_mpch_aead` / `decrypt_mpch_aead` call `Aes256Gcm::new_from_slice` / `XChaCha20Poly1305::new_from_slice` on **every 2 MiB block** instead of reusing the initialized cipher inside `MpchKeys`.
     - Note: `many_small` `ZIP (WinZip AES-256)` compress (**387.2 ms vs 104.4 ms**, +283 ms ≈ 56 µs/file) is inherent to WinZip AE-2's per-file random-salt PBKDF2-HMAC-SHA1 (1,000 rounds).
   - **Fix & expected impact**: Decrypt WinZip AES payloads in place on an owned buffer and stream-inflate into a 512 KiB buffer (matching unencrypted ZIP); cache initialized `Aes256Gcm` / `XChaCha20Poly1305` cipher structs inside `MpchCryptoContext`. Expected: **`large_text` AES-256 ZIP extract ~2× faster** and **`mixed_media` encrypted MPCH overhead cut by ~100–200 ms**.

4. **`deflate_mt.rs` / `tar_format.rs` Allocation Churn, Pool Rebuilding & Single-Thread Gzip Inflate** *(P1 — Medium Impact)*
   - **Evidence**: On `large_text` `TAR.GZ (L5)`, MetaPouch extracts at **109.8 ms (1,093.2 MiB/s)** vs `tar.exe` **93.8 ms (1,279.0 MiB/s, 0.85×)**, and compresses to **2.44 MiB (2.0%)** vs `tar.exe` **1.65 MiB (1.4%)**. On `mixed_media`, `7z (Extract)` via `sevenz-rust2` is **315.8 ms (316.7 MiB/s)** vs Bandizip **220.7 ms (453.1 MiB/s, 0.70×)**.
   - **Code root causes**:
     - `crates/fastarc-core/src/codec/deflate_mt.rs`: `compress_raw_deflate_parallel` uses `flate2::Compress` (zlib-rs) instead of `libdeflater`; `compress_gzip_stream` spawns a new `rayon::ThreadPoolBuilder` per call, allocates a fresh `libdeflater::Compressor::new` (multi-MiB hash table) and `vec![0u8; 2 MiB]` per member, and runs synchronous read→compress→write batches with zero I/O overlap.
     - `deflate_mt.rs` (`open_gzip_decoder`): uses single-threaded `flate2::read::MultiGzDecoder` (missing fast `libdeflater` inflate or parallel member decode for concatenated gzip streams).
     - `crates/fastarc-core/src/format/tar_format.rs` (`ChannelWriter::write`): calls `buf.to_vec()` on every `tar::Builder` write (thousands of tiny allocations for 512-byte headers on `many_small`).
     - `zip_format.rs`, `mpch.rs`, and `deflate_mt.rs` each construct a fresh `rayon::ThreadPoolBuilder` per operation instead of reusing a global/cached pool; `sevenz_format.rs` is single-threaded inside `sevenz-rust2`.
   - **Fix & expected impact**: Reuse a shared `OnceLock<ThreadPool>` (when `threads` matches default), thread-local `libdeflater::{Compressor, Decompressor}`, coalesce `ChannelWriter` writes into 256 KiB slabs, and double-buffer `compress_gzip_stream` batches (overlap read/compress/write). Expected: **`TAR.GZ` compress +15–30%**, **`TAR.GZ` extract ~1.2–1.5× faster (passing `tar.exe`)**, and lower tail latency across repeated calls.
