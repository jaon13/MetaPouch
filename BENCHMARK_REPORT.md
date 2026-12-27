# `fastarc` vs Bandizip (`bz.exe`) Benchmark Report

- Bandizip CLI: `C:\Program Files\Bandizip\bz.exe` (detected: true)
- Logical CPUs: 12
- Metric: Median of repeated runs (MiB/s computed on raw input size; higher is faster)

| Corpus | Scenario | Tool | Comp ms | Comp MiB/s | Ext ms | Ext MiB/s | Size MiB | Ratio % | SHA-256 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| `large_text` | ZIP (Deflate L5) | **fastarc** | 106.3 | 1128.6 | 40.1 | 2991.5 | 2.33 | 1.9% | PASS |
| `large_text` | ZIP (Deflate L5) | **Bandizip** | 120.4 | 996.4 | 136.3 | 880.7 | 2.33 | 1.9% | PASS |
| `large_text` | TAR.GZ (L5) | **fastarc** | 206.4 | 581.5 | 134.1 | 895.1 | 2.44 | 2.0% | PASS |
| `large_text` | TAR.GZ (L5) | **Bandizip** | 279.0 | 430.2 | 180.5 | 664.9 | 2.31 | 1.9% | PASS |
| `large_text` | ZIP (Zstd-93 L3) | **fastarc** | 66.9 | 1792.5 | 42.8 | 2800.6 | 2.42 | 2.0% | PASS |
| `large_text` | TAR.ZST (L3) | **fastarc** | 87.0 | 1379.7 | 78.5 | 1528.0 | 2.42 | 2.0% | PASS |
| `large_text` | FARC (Zstd L3) | **fastarc** | 136.8 | 877.5 | 93.6 | 1281.8 | 2.58 | 2.2% | PASS |
| `large_text` | FARC (LZ4) | **fastarc** | 152.6 | 786.5 | 135.9 | 883.1 | 4.02 | 3.3% | PASS |
| `large_text` | FARC (Brotli L5) | **fastarc** | 268.8 | 446.4 | 106.8 | 1123.5 | 1.65 | 1.4% | PASS |
| `many_small` | ZIP (Deflate L5) | **fastarc** | 149.5 | 290.8 | 4110.9 | 10.6 | 3.47 | 8.0% | PASS |
| `many_small` | ZIP (Deflate L5) | **Bandizip** | 594.7 | 73.1 | 4856.8 | 8.9 | 3.53 | 8.1% | PASS |
| `many_small` | TAR.GZ (L5) | **fastarc** | 362.8 | 119.8 | 3746.2 | 11.6 | 1.02 | 2.3% | PASS |
| `many_small` | TAR.GZ (L5) | **Bandizip** | 600.7 | 72.3 | 3913.0 | 11.1 | 0.96 | 2.2% | PASS |
| `many_small` | ZIP (Zstd-93 L3) | **fastarc** | 121.4 | 358.0 | 5035.8 | 8.6 | 3.54 | 8.1% | PASS |
| `many_small` | TAR.ZST (L3) | **fastarc** | 309.0 | 140.6 | 4721.3 | 9.2 | 1.01 | 2.3% | PASS |
| `many_small` | FARC (Zstd L3) | **fastarc** | 614.0 | 70.8 | 4012.5 | 10.8 | 1.00 | 2.3% | PASS |
| `many_small` | FARC (LZ4) | **fastarc** | 208.9 | 208.0 | 3667.0 | 11.9 | 1.59 | 3.7% | PASS |
| `many_small` | FARC (Brotli L5) | **fastarc** | 358.1 | 121.4 | 3530.7 | 12.3 | 0.66 | 1.5% | PASS |
| `many_small` | 7z (Extract) | **Bandizip** | 1066.7 | 40.7 | 4006.9 | 10.8 | 0.79 | 1.8% | PASS |
| `many_small` | 7z (Extract) | **fastarc** | - | - | 4131.1 | 10.5 | 0.79 | 1.8% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **fastarc** | 75.2 | 1329.4 | 33.3 | 3004.1 | 50.97 | 51.0% | PASS |
| `mixed_media` | ZIP (Deflate L5) | **Bandizip** | 319.8 | 312.7 | 60.3 | 1657.8 | 50.99 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **fastarc** | 293.2 | 341.1 | 111.5 | 897.0 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.GZ (L5) | **Bandizip** | 1485.0 | 67.3 | 127.0 | 787.6 | 50.98 | 51.0% | PASS |
| `mixed_media` | ZIP (Zstd-93 L3) | **fastarc** | 50.0 | 2001.1 | 39.5 | 2533.0 | 51.02 | 51.0% | PASS |
| `mixed_media` | TAR.ZST (L3) | **fastarc** | 87.4 | 1144.5 | 119.1 | 839.8 | 51.01 | 51.0% | PASS |
| `mixed_media` | FARC (Zstd L3) | **fastarc** | 130.7 | 765.3 | 115.5 | 866.0 | 51.08 | 51.1% | PASS |
| `mixed_media` | FARC (LZ4) | **fastarc** | 143.4 | 697.4 | 126.3 | 791.7 | 51.67 | 51.7% | PASS |
| `mixed_media` | FARC (Brotli L5) | **fastarc** | 254.5 | 393.0 | 103.2 | 969.0 | 50.69 | 50.7% | PASS |
| `mixed_media` | 7z (Extract) | **Bandizip** | 3828.4 | 26.1 | 155.7 | 642.2 | 50.84 | 50.8% | PASS |
| `mixed_media` | 7z (Extract) | **fastarc** | - | - | 166.0 | 602.3 | 50.84 | 50.8% | PASS |

## Head-to-Head Speedup (`fastarc / Bandizip`)

- `large_text` **ZIP (Deflate L5)**: Compress **1.13×**, Extract **3.40×** vs Bandizip
- `large_text` **TAR.GZ (L5)**: Compress **1.35×**, Extract **1.35×** vs Bandizip
- `many_small` **ZIP (Deflate L5)**: Compress **3.98×**, Extract **1.18×** vs Bandizip
- `many_small` **TAR.GZ (L5)**: Compress **1.66×**, Extract **1.04×** vs Bandizip
- `many_small` **7z (Extract)**: Compress **-**, Extract **0.97×** vs Bandizip
- `mixed_media` **ZIP (Deflate L5)**: Compress **4.25×**, Extract **1.81×** vs Bandizip
- `mixed_media` **TAR.GZ (L5)**: Compress **5.07×**, Extract **1.14×** vs Bandizip
- `mixed_media` **7z (Extract)**: Compress **-**, Extract **0.94×** vs Bandizip

## Cross-Compatibility Verification

- `large_text` ZIP cross-compat: `bz.exe t fastarc.zip` = PASS, `fastarc x bz.zip` SHA-256 = PASS
- `large_text` TAR.GZ cross-compat: `bz.exe t fastarc.tar.gz` = PASS
- `many_small` ZIP cross-compat: `bz.exe t fastarc.zip` = PASS, `fastarc x bz.zip` SHA-256 = PASS
- `many_small` TAR.GZ cross-compat: `bz.exe t fastarc.tar.gz` = PASS
- `many_small` 7z cross-compat: `fastarc x bz.7z` SHA-256 = PASS
- `mixed_media` ZIP cross-compat: `bz.exe t fastarc.zip` = PASS, `fastarc x bz.zip` SHA-256 = PASS
- `mixed_media` TAR.GZ cross-compat: `bz.exe t fastarc.tar.gz` = PASS
- `mixed_media` 7z cross-compat: `fastarc x bz.7z` SHA-256 = PASS
