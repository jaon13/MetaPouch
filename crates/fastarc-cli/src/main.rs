mod inbox;
mod mcp;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use fastarc_core::{
    CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EncryptionConfig,
    ExtractOptions, FastArcEngine, FormatId, NoopProgress, OperationStats,
};

#[derive(Debug, Parser)]
#[command(
    name = "metapouch",
    version,
    about = "MetaPouch — Cross-platform high-performance compression & encryption engine (ZIP, TAR.*, 7z, Zstd, LZ4, Brotli, Snappy, Lzip, XZ, BZip2, MPCH)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Compress files or directories into an archive
    #[command(alias = "compress")]
    A {
        /// Output archive path
        archive: PathBuf,
        /// Input files or directories
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// Override archive format (zip, mpch, tar.zst, tar.gz, tar.br, tar.lz4, tar.xz, tar.bz2, tar.sz, tar.lz, zst, seekable-zst, gz, lz4, br, sz, lz, xz, bz2)
        #[arg(short = 'f', long)]
        format: Option<String>,
        /// Override codec (store, deflate, zstd, lz4, brotli, bzip2, xz, lzma, snappy, lzip)
        #[arg(short = 'c', long)]
        codec: Option<String>,
        /// Compression level (codec-specific, e.g. Deflate 0-12, Zstd 1-22, Brotli 0-11, XZ 0-9)
        #[arg(short = 'l', long)]
        level: Option<i32>,
        /// Worker threads (0 = all logical CPUs)
        #[arg(short = 't', long)]
        threads: Option<usize>,
        /// Emit Zstd Seekable Format (when writing .zst)
        #[arg(long)]
        seekable: bool,
        /// Optional Zstd dictionary file
        #[arg(long)]
        dict: Option<PathBuf>,
        /// Disable automatic Store fallback for incompressible files
        #[arg(long)]
        no_skip_incompressible: bool,
        /// Disable 4KB block alignment for .mpch archives
        #[arg(long)]
        no_align_4k: bool,
        /// Chunk/block size in KiB (default: 2048)
        #[arg(long)]
        chunk_kib: Option<usize>,
        /// Encryption password (enables AES-256-GCM on .mpch or WinZip AES-256 on .zip)
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Keyfile path for .mpch encryption
        #[arg(long)]
        keyfile: Option<PathBuf>,
        /// Cipher override (aes256-gcm, xchacha20-poly1305, winzip-aes256, none)
        #[arg(long)]
        cipher: Option<String>,
    },

    /// Extract archive contents
    #[command(alias = "extract")]
    X {
        /// Archive path
        archive: PathBuf,
        /// Output directory
        #[arg(short = 'o', long, default_value = ".")]
        output: PathBuf,
        /// Worker threads (0 = all logical CPUs)
        #[arg(short = 't', long)]
        threads: Option<usize>,
        /// Extract only specific entry paths (or prefixes)
        #[arg(long)]
        only: Vec<String>,
        /// Skip overwriting existing files
        #[arg(long)]
        no_overwrite: bool,
        /// Skip checksum verification during extraction
        #[arg(long)]
        no_verify: bool,
        /// Decryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Decryption keyfile path
        #[arg(long)]
        keyfile: Option<PathBuf>,
    },

    /// List entries inside an archive
    #[command(alias = "list")]
    L {
        /// Archive path
        archive: PathBuf,
        /// Output JSON array
        #[arg(long)]
        json: bool,
        /// Decryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Decryption keyfile path
        #[arg(long)]
        keyfile: Option<PathBuf>,
    },

    /// Test integrity of an archive without writing files to disk
    #[command(alias = "test")]
    T {
        /// Archive path
        archive: PathBuf,
        /// Worker threads (0 = all logical CPUs)
        #[arg(short = 't', long)]
        threads: Option<usize>,
        /// Decryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Decryption keyfile path
        #[arg(long)]
        keyfile: Option<PathBuf>,
    },

    /// Train a Zstd compression dictionary from a directory of sample files
    DictTrain {
        /// Output dictionary file path
        dict_out: PathBuf,
        /// Directory containing representative sample files
        samples_dir: PathBuf,
        /// Maximum dictionary size in bytes (default: 112640)
        #[arg(long, default_value_t = 112_640)]
        max_size: usize,
    },

    /// Inspect archive format, codec breakdown, alignment, and seekability
    Info {
        /// Archive path
        archive: PathBuf,
        /// Output JSON
        #[arg(long)]
        json: bool,
    },

    /// Start the stdio JSON-RPC 2.0 MCP server for AI clients
    Mcp,

    /// Print a ready-to-paste mcpServers.metapouch JSON configuration snippet
    McpConfig,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let cancel = CancelToken::new();
    match cli.command {
        Commands::A {
            archive,
            inputs,
            format,
            codec,
            level,
            threads,
            seekable,
            dict,
            no_skip_incompressible,
            no_align_4k,
            chunk_kib,
            password,
            keyfile,
            cipher,
        } => {
            let parsed_format = match format {
                Some(name) => Some(
                    FormatId::from_name(&name)
                        .ok_or_else(|| format!("unknown format: '{name}'"))?,
                ),
                None => None,
            };
            let parsed_codec = match codec {
                Some(name) => Some(
                    CodecId::from_name(&name).ok_or_else(|| format!("unknown codec: '{name}'"))?,
                ),
                None => None,
            };
            let parsed_cipher = match cipher {
                Some(name) => Some(
                    CipherId::from_name(&name)
                        .ok_or_else(|| format!("unknown cipher: '{name}'"))?,
                ),
                None => None,
            };
            let effective_format = parsed_format
                .or_else(|| FormatId::from_path(&archive))
                .unwrap_or(FormatId::Zip);
            let encryption = if password.is_some()
                || keyfile.is_some()
                || matches!(parsed_cipher, Some(c) if c != CipherId::None)
            {
                let chosen_cipher = parsed_cipher.unwrap_or(match effective_format {
                    FormatId::Mpch => CipherId::Aes256Gcm,
                    FormatId::Zip => CipherId::WinZipAes256,
                    FormatId::SevenZ => CipherId::SevenZAes256,
                    _ => CipherId::Aes256Gcm,
                });
                if chosen_cipher == CipherId::None {
                    None
                } else {
                    Some(EncryptionConfig {
                        cipher: chosen_cipher,
                        password,
                        keyfile,
                        ..EncryptionConfig::default()
                    })
                }
            } else {
                None
            };
            let zstd_dict = match dict {
                Some(path) => Some(fs::read(path)?),
                None => None,
            };
            let mut opts = CompressOptions {
                format: parsed_format,
                codec: parsed_codec,
                level,
                threads,
                skip_incompressible: !no_skip_incompressible,
                zstd_dict,
                align_4k: !no_align_4k,
                seekable,
                encryption,
                ..CompressOptions::default()
            };
            if let Some(kib) = chunk_kib {
                opts.chunk_size = kib.saturating_mul(1024);
            }
            let stats = FastArcEngine::compress(&inputs, &archive, &opts, &NoopProgress, &cancel)?;
            print_stats("compressed", &stats);
        }
        Commands::X {
            archive,
            output,
            threads,
            only,
            no_overwrite,
            no_verify,
            password,
            keyfile,
        } => {
            let opts = ExtractOptions {
                threads,
                overwrite: !no_overwrite,
                filter_entries: if only.is_empty() { None } else { Some(only) },
                verify_checksums: !no_verify,
                smart_extract: false,
                credentials: build_credentials(password, keyfile),
            };
            let stats = FastArcEngine::extract(&archive, &output, &opts, &NoopProgress, &cancel)?;
            print_stats("extracted", &stats);
        }
        Commands::L {
            archive,
            json,
            password,
            keyfile,
        } => {
            let creds = build_credentials(password, keyfile);
            let entries = FastArcEngine::list_with_credentials(&archive, creds.as_ref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else {
                println!("{:>12}  {:>10}  {:>8}  PATH", "RAW", "COMP", "CODEC");
                for e in entries {
                    let kind = if e.is_dir && !e.path.ends_with('/') {
                        "/"
                    } else {
                        ""
                    };
                    println!(
                        "{:>12}  {:>10}  {:>8?}  {}{}",
                        e.uncompressed_size, e.compressed_size, e.codec, e.path, kind
                    );
                }
            }
        }
        Commands::T {
            archive,
            threads,
            password,
            keyfile,
        } => {
            let creds = build_credentials(password, keyfile);
            let stats = FastArcEngine::test_with_credentials(
                &archive,
                threads,
                creds.as_ref(),
                &NoopProgress,
                &cancel,
            )?;
            print_stats("verified", &stats);
        }
        Commands::DictTrain {
            dict_out,
            samples_dir,
            max_size,
        } => {
            let len = FastArcEngine::train_dict(&samples_dir, &dict_out, max_size)?;
            println!(
                "trained Zstd dictionary: {} ({} bytes)",
                dict_out.display(),
                len
            );
        }
        Commands::Info { archive, json } => {
            let info = FastArcEngine::info(&archive)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                println!("Format      : {:?}", info.format);
                println!(
                    "File size   : {:.2} MiB ({} bytes)",
                    info.file_size as f64 / 1_048_576.0,
                    info.file_size
                );
                println!("Entries     : {}", info.entry_count);
                println!("Ratio       : {:.2}%", info.ratio_pct);
                println!("4KB aligned : {}", info.align_4k);
                println!("Seekable    : {}", info.seekable);
                println!("Encrypted   : {}", info.encrypted);
                println!("Cipher      : {:?}", info.cipher);
                if let Some(bc) = info.block_count {
                    println!("Blocks      : {bc}");
                }
                if !info.codec_counts.is_empty() {
                    let breakdown: Vec<String> = info
                        .codec_counts
                        .iter()
                        .map(|(c, n)| format!("{c:?}={n}"))
                        .collect();
                    println!("Codecs      : {}", breakdown.join(", "));
                }
            }
        }
        Commands::Mcp => {
            mcp::serve_stdio()?;
        }
        Commands::McpConfig => {
            println!("{}", mcp::print_mcp_config());
        }
    }
    Ok(())
}

fn build_credentials(
    password: Option<String>,
    keyfile: Option<PathBuf>,
) -> Option<DecryptCredentials> {
    if password.is_none() && keyfile.is_none() {
        None
    } else {
        Some(DecryptCredentials { password, keyfile })
    }
}

fn print_stats(verb: &str, s: &OperationStats) {
    let raw_mb = s.bytes_in as f64 / (1024.0 * 1024.0);
    let arc_mb = s.bytes_out as f64 / (1024.0 * 1024.0);
    println!(
        "{verb} {} entries ({:?}): {raw_mb:.2} MiB -> {arc_mb:.2} MiB ({:.1}%) in {:.1} ms ({:.1} MiB/s)",
        s.files_processed, s.format, s.ratio_pct, s.elapsed_ms, s.throughput_mb_s
    );
}
