#![allow(clippy::expect_used)]

use std::fs;
use std::path::Path;
use std::process::Command;

use fastarc_core::codec::seekable_zstd;
use fastarc_core::io_util::sanitize_archive_path;
use fastarc_core::{
    CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EncryptionConfig,
    ExtractOptions, FastArcEngine, FastArcError, FormatId, NoopProgress,
};
use sha2::{Digest, Sha256};

fn write_sample_tree(root: &Path) {
    let sub = root.join("프로젝트").join("logs");
    fs::create_dir_all(&sub).expect("create sample dir");
    fs::write(
        sub.join("한글_로그.txt"),
        b"fastarc Korean UTF-8 test\n".repeat(400),
    )
    .expect("write korean log");
    fs::write(
        root.join("big.json"),
        b"{\"k\":\"value\",\"n\":12345}\n".repeat(200_000),
    )
    .expect("write big json");
    fs::write(root.join("empty.bin"), b"").expect("write empty file");
    for i in 0..20 {
        fs::write(
            sub.join(format!("small_{i:02}.rs")),
            format!("pub fn f_{i}() -> u32 {{ {i} }}\n").repeat(60),
        )
        .expect("write small file");
    }
}

fn fast_mpch_encryption(
    cipher: CipherId,
    password: Option<&str>,
    keyfile: Option<&Path>,
) -> EncryptionConfig {
    EncryptionConfig {
        cipher,
        password: password.map(str::to_owned),
        keyfile: keyfile.map(Path::to_path_buf),
        argon2_mem_kib: 4096,
        argon2_time_cost: 1,
        argon2_lanes: 1,
    }
}

fn assert_file_bytes_and_hashes_match(expected_path: &Path, actual_path: &Path) {
    let expected = fs::read(expected_path).expect("read expected file");
    let actual = fs::read(actual_path).expect("read actual file");
    assert_eq!(actual, expected, "raw byte mismatch for {actual_path:?}");
    assert_eq!(
        blake3::hash(&actual),
        blake3::hash(&expected),
        "BLAKE3 mismatch for {actual_path:?}"
    );
    assert_eq!(
        Sha256::digest(&actual),
        Sha256::digest(&expected),
        "SHA-256 mismatch for {actual_path:?}"
    );
}

#[test]
fn roundtrip_zip_all_methods_and_korean_names() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let methods = [
        CodecId::Store,
        CodecId::Deflate,
        CodecId::Zstd,
        CodecId::Bzip2,
        CodecId::Xz,
    ];
    for codec in methods {
        let arc = tmp.path().join(format!("test_{codec:?}.zip"));
        let out = tmp.path().join(format!("out_{codec:?}"));
        let opts = CompressOptions {
            format: Some(FormatId::Zip),
            codec: Some(codec),
            level: Some(3),
            ..CompressOptions::default()
        };
        let stats = FastArcEngine::compress(
            std::slice::from_ref(&src),
            &arc,
            &opts,
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("zip compress");
        assert!(stats.files_processed >= 22);

        let entries = FastArcEngine::list(&arc).expect("zip list");
        assert!(entries.iter().any(|e| e.path.contains("한글_로그.txt")));
        assert!(entries.iter().all(|e| !e.encrypted));

        FastArcEngine::test(&arc, None, &NoopProgress, &CancelToken::new()).expect("zip test");
        FastArcEngine::extract(
            &arc,
            &out,
            &ExtractOptions::default(),
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("zip extract");

        assert_file_bytes_and_hashes_match(
            &src.join("프로젝트/logs/한글_로그.txt"),
            &out.join("src/프로젝트/logs/한글_로그.txt"),
        );
        assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
        assert!(out.join("src/empty.bin").exists());
    }
}

#[test]
fn roundtrip_tar_compound_formats() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let formats = [
        ("a.tar", FormatId::Tar),
        ("a.tar.gz", FormatId::TarGz),
        ("a.tar.zst", FormatId::TarZst),
        ("a.tar.lz4", FormatId::TarLz4),
        ("a.tar.br", FormatId::TarBr),
        ("a.tar.sz", FormatId::TarSz),
        ("a.tar.bz2", FormatId::TarBz2),
        ("a.tar.xz", FormatId::TarXz),
        ("a.tar.lz", FormatId::TarLz),
    ];
    for (name, fmt) in formats {
        let arc = tmp.path().join(name);
        let out = tmp.path().join(format!("out_{name}"));
        let opts = CompressOptions {
            format: Some(fmt),
            level: Some(3),
            ..CompressOptions::default()
        };
        FastArcEngine::compress(
            std::slice::from_ref(&src),
            &arc,
            &opts,
            &NoopProgress,
            &CancelToken::new(),
        )
        .unwrap_or_else(|e| panic!("compress {name} failed: {e}"));

        FastArcEngine::test(&arc, None, &NoopProgress, &CancelToken::new())
            .unwrap_or_else(|e| panic!("test {name} failed: {e}"));

        FastArcEngine::extract(
            &arc,
            &out,
            &ExtractOptions::default(),
            &NoopProgress,
            &CancelToken::new(),
        )
        .unwrap_or_else(|e| panic!("extract {name} failed: {e}"));

        assert_eq!(
            fs::read(src.join("big.json")).expect("orig"),
            fs::read(out.join("src/big.json")).expect("ext"),
            "mismatch for {name}"
        );
    }
}

#[test]
fn roundtrip_mpch_4k_aligned_and_selective_extract() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    for codec in [CodecId::Zstd, CodecId::Lz4, CodecId::Brotli] {
        let arc = tmp.path().join(format!("test_{codec:?}.mpch"));
        let out = tmp.path().join(format!("out_mpch_{codec:?}"));
        let opts = CompressOptions {
            format: Some(FormatId::Mpch),
            codec: Some(codec),
            level: Some(3),
            align_4k: true,
            ..CompressOptions::default()
        };
        FastArcEngine::compress(
            std::slice::from_ref(&src),
            &arc,
            &opts,
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("mpch compress");

        let info = FastArcEngine::info(&arc).expect("mpch info");
        assert_eq!(info.format, FormatId::Mpch);
        assert!(info.align_4k);
        assert!(info.seekable);
        assert!(!info.encrypted);
        assert_eq!(info.cipher, CipherId::None);
        assert!(info.block_count.unwrap_or(0) >= 2);

        FastArcEngine::test(&arc, None, &NoopProgress, &CancelToken::new()).expect("mpch test");
        FastArcEngine::extract(
            &arc,
            &out,
            &ExtractOptions::default(),
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("mpch extract");
        assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
        assert_file_bytes_and_hashes_match(
            &src.join("프로젝트/logs/한글_로그.txt"),
            &out.join("src/프로젝트/logs/한글_로그.txt"),
        );

        // Selective single-file extraction.
        let sel_out = tmp.path().join(format!("sel_mpch_{codec:?}"));
        let sel_opts = ExtractOptions {
            filter_entries: Some(vec!["src/프로젝트/logs/한글_로그.txt".to_owned()]),
            ..ExtractOptions::default()
        };
        FastArcEngine::extract(
            &arc,
            &sel_out,
            &sel_opts,
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("mpch selective extract");
        assert!(sel_out.join("src/프로젝트/logs/한글_로그.txt").exists());
        assert!(!sel_out.join("src/big.json").exists());
    }
}

#[test]
fn roundtrip_mpch_aes256_gcm_password() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let arc = tmp.path().join("vault_aes.mpch");
    let password = "MetaPouch-AES-256-GCM-Password!";
    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        align_4k: true,
        encryption: Some(fast_mpch_encryption(
            CipherId::Aes256Gcm,
            Some(password),
            None,
        )),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch aes256-gcm compress");

    // info() succeeds without password and inspects header metadata.
    let info = FastArcEngine::info(&arc).expect("mpch info without creds");
    assert_eq!(info.format, FormatId::Mpch);
    assert!(info.encrypted);
    assert_eq!(info.cipher, CipherId::Aes256Gcm);
    assert!(info.align_4k);
    assert!(info.seekable);

    // Missing credentials must fail with PasswordRequired.
    assert!(matches!(
        FastArcEngine::list(&arc),
        Err(FastArcError::PasswordRequired(_))
    ));
    assert!(matches!(
        FastArcEngine::extract(
            &arc,
            &tmp.path().join("out_none"),
            &ExtractOptions::default(),
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::PasswordRequired(_))
    ));
    assert!(matches!(
        FastArcEngine::test(&arc, None, &NoopProgress, &CancelToken::new()),
        Err(FastArcError::PasswordRequired(_))
    ));
    assert!(matches!(
        FastArcEngine::read_entry_preview(&arc, "src/big.json", 256),
        Err(FastArcError::PasswordRequired(_))
    ));

    // Wrong password must fail with InvalidPassword.
    let wrong_creds = DecryptCredentials {
        password: Some("totally-wrong-password".to_owned()),
        keyfile: None,
    };
    assert!(matches!(
        FastArcEngine::list_with_credentials(&arc, Some(&wrong_creds)),
        Err(FastArcError::InvalidPassword(_))
    ));
    assert!(matches!(
        FastArcEngine::extract(
            &arc,
            &tmp.path().join("out_wrong"),
            &ExtractOptions {
                credentials: Some(wrong_creds.clone()),
                ..ExtractOptions::default()
            },
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::InvalidPassword(_))
    ));
    assert!(matches!(
        FastArcEngine::test_with_credentials(
            &arc,
            None,
            Some(&wrong_creds),
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::InvalidPassword(_))
    ));

    // Right password roundtrips exact bytes + BLAKE3/SHA-256.
    let good_creds = DecryptCredentials {
        password: Some(password.to_owned()),
        keyfile: None,
    };
    let entries = FastArcEngine::list_with_credentials(&arc, Some(&good_creds))
        .expect("mpch list with creds");
    assert!(entries.iter().any(|e| e.path.contains("한글_로그.txt")));
    assert!(entries.iter().all(|e| e.encrypted));

    FastArcEngine::test_with_credentials(
        &arc,
        None,
        Some(&good_creds),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch test with creds");

    let expected_big = fs::read(src.join("big.json")).expect("read big.json");
    let preview = FastArcEngine::read_entry_preview_with_credentials(
        &arc,
        "src/big.json",
        1024,
        Some(&good_creds),
    )
    .expect("mpch preview with creds");
    assert_eq!(&preview[..], &expected_big[..1024]);

    let out = tmp.path().join("out_good");
    FastArcEngine::extract(
        &arc,
        &out,
        &ExtractOptions {
            credentials: Some(good_creds),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch extract with creds");

    assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
    assert_file_bytes_and_hashes_match(
        &src.join("프로젝트/logs/한글_로그.txt"),
        &out.join("src/프로젝트/logs/한글_로그.txt"),
    );
    assert!(out.join("src/empty.bin").exists());
}

#[test]
fn roundtrip_mpch_xchacha20_poly1305_password() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let arc = tmp.path().join("vault_xchacha.mpch");
    let password = "MetaPouch-XChaCha20-Poly1305!";
    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Lz4),
        level: Some(3),
        encryption: Some(fast_mpch_encryption(
            CipherId::XChaCha20Poly1305,
            Some(password),
            None,
        )),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch xchacha compress");

    let info = FastArcEngine::info(&arc).expect("mpch xchacha info");
    assert!(info.encrypted);
    assert_eq!(info.cipher, CipherId::XChaCha20Poly1305);

    let wrong_creds = DecryptCredentials {
        password: Some("wrong-xchacha-pass".to_owned()),
        keyfile: None,
    };
    assert!(matches!(
        FastArcEngine::extract(
            &arc,
            &tmp.path().join("out_wrong"),
            &ExtractOptions {
                credentials: Some(wrong_creds),
                ..ExtractOptions::default()
            },
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::InvalidPassword(_))
    ));

    let good_creds = DecryptCredentials {
        password: Some(password.to_owned()),
        keyfile: None,
    };
    FastArcEngine::test_with_credentials(
        &arc,
        None,
        Some(&good_creds),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch xchacha test");

    let out = tmp.path().join("out_good");
    FastArcEngine::extract(
        &arc,
        &out,
        &ExtractOptions {
            credentials: Some(good_creds),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch xchacha extract");

    assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
    assert_file_bytes_and_hashes_match(
        &src.join("프로젝트/logs/한글_로그.txt"),
        &out.join("src/프로젝트/logs/한글_로그.txt"),
    );
}

#[test]
fn roundtrip_mpch_keyfile_only() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let keyfile = tmp.path().join("vault.key");
    let wrong_keyfile = tmp.path().join("wrong.key");
    fs::write(&keyfile, b"metapouch-keyfile-material-v1-secret-bytes").expect("write keyfile");
    fs::write(&wrong_keyfile, b"different-keyfile-material-v1-wrong-bytes")
        .expect("write wrong keyfile");

    let arc = tmp.path().join("vault_keyfile.mpch");
    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        encryption: Some(fast_mpch_encryption(
            CipherId::Aes256Gcm,
            None,
            Some(&keyfile),
        )),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch keyfile compress");

    let info = FastArcEngine::info(&arc).expect("mpch keyfile info");
    assert!(info.encrypted);
    assert_eq!(info.cipher, CipherId::Aes256Gcm);

    // Missing keyfile fails with PasswordRequired.
    assert!(matches!(
        FastArcEngine::list(&arc),
        Err(FastArcError::PasswordRequired(_))
    ));

    // Wrong keyfile fails with InvalidPassword.
    let wrong_creds = DecryptCredentials {
        password: None,
        keyfile: Some(wrong_keyfile),
    };
    assert!(matches!(
        FastArcEngine::extract(
            &arc,
            &tmp.path().join("out_wrong"),
            &ExtractOptions {
                credentials: Some(wrong_creds),
                ..ExtractOptions::default()
            },
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::InvalidPassword(_))
    ));

    // Correct keyfile roundtrips cleanly.
    let good_creds = DecryptCredentials {
        password: None,
        keyfile: Some(keyfile),
    };
    let out = tmp.path().join("out_good");
    FastArcEngine::extract(
        &arc,
        &out,
        &ExtractOptions {
            credentials: Some(good_creds),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch keyfile extract");

    assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
    assert_file_bytes_and_hashes_match(
        &src.join("프로젝트/logs/한글_로그.txt"),
        &out.join("src/프로젝트/logs/한글_로그.txt"),
    );
}

#[test]
fn roundtrip_mpch_password_and_keyfile() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let keyfile = tmp.path().join("combo.key");
    let wrong_keyfile = tmp.path().join("combo_wrong.key");
    fs::write(&keyfile, b"combo-keyfile-entropy-0123456789abcdef").expect("write combo keyfile");
    fs::write(&wrong_keyfile, b"combo-keyfile-wrong-fedcba9876543210")
        .expect("write wrong combo keyfile");

    let password = "ComboPassword#2026";
    let arc = tmp.path().join("vault_combo.mpch");
    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        encryption: Some(fast_mpch_encryption(
            CipherId::XChaCha20Poly1305,
            Some(password),
            Some(&keyfile),
        )),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch combo compress");

    // Password without required keyfile must fail with PasswordRequired.
    let missing_kf_creds = DecryptCredentials {
        password: Some(password.to_owned()),
        keyfile: None,
    };
    assert!(matches!(
        FastArcEngine::extract(
            &arc,
            &tmp.path().join("out_missing_kf"),
            &ExtractOptions {
                credentials: Some(missing_kf_creds),
                ..ExtractOptions::default()
            },
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::PasswordRequired(_))
    ));

    // Right password + wrong keyfile must fail with InvalidPassword.
    let wrong_kf_creds = DecryptCredentials {
        password: Some(password.to_owned()),
        keyfile: Some(wrong_keyfile),
    };
    assert!(matches!(
        FastArcEngine::test_with_credentials(
            &arc,
            None,
            Some(&wrong_kf_creds),
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::InvalidPassword(_))
    ));

    // Wrong password + right keyfile must fail with InvalidPassword.
    let wrong_pw_creds = DecryptCredentials {
        password: Some("WrongComboPassword".to_owned()),
        keyfile: Some(keyfile.clone()),
    };
    assert!(matches!(
        FastArcEngine::test_with_credentials(
            &arc,
            None,
            Some(&wrong_pw_creds),
            &NoopProgress,
            &CancelToken::new(),
        ),
        Err(FastArcError::InvalidPassword(_))
    ));

    // Right password + right keyfile roundtrips exact bytes + hashes.
    let good_creds = DecryptCredentials {
        password: Some(password.to_owned()),
        keyfile: Some(keyfile),
    };
    let out = tmp.path().join("out_combo");
    FastArcEngine::extract(
        &arc,
        &out,
        &ExtractOptions {
            credentials: Some(good_creds),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch combo extract");

    assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
    assert_file_bytes_and_hashes_match(
        &src.join("프로젝트/logs/한글_로그.txt"),
        &out.join("src/프로젝트/logs/한글_로그.txt"),
    );
}

#[test]
fn roundtrip_zip_winzip_aes256_and_bandizip_compat() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let password = "BandizipAes2026Pass";
    for codec in [CodecId::Deflate, CodecId::Store, CodecId::Zstd] {
        let arc = tmp.path().join(format!("enc_{codec:?}.zip"));
        let opts = CompressOptions {
            format: Some(FormatId::Zip),
            codec: Some(codec),
            level: Some(3),
            encryption: Some(EncryptionConfig {
                cipher: CipherId::WinZipAes256,
                password: Some(password.to_owned()),
                keyfile: None,
                argon2_mem_kib: 65_536,
                argon2_time_cost: 3,
                argon2_lanes: 4,
            }),
            ..CompressOptions::default()
        };
        FastArcEngine::compress(
            std::slice::from_ref(&src),
            &arc,
            &opts,
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("zip aes256 compress");

        // info() and list() succeed without password, flagging encrypted entries.
        let info = FastArcEngine::info(&arc).expect("zip aes info");
        assert_eq!(info.format, FormatId::Zip);
        assert!(info.encrypted);
        assert_eq!(info.cipher, CipherId::WinZipAes256);

        let entries = FastArcEngine::list(&arc).expect("zip aes list without password");
        assert!(entries.iter().any(|e| e.path.contains("한글_로그.txt")));
        assert!(entries.iter().filter(|e| !e.is_dir).all(|e| e.encrypted));

        // Missing password fails with PasswordRequired.
        assert!(matches!(
            FastArcEngine::extract(
                &arc,
                &tmp.path().join(format!("out_none_{codec:?}")),
                &ExtractOptions::default(),
                &NoopProgress,
                &CancelToken::new(),
            ),
            Err(FastArcError::PasswordRequired(_))
        ));
        assert!(matches!(
            FastArcEngine::test(&arc, None, &NoopProgress, &CancelToken::new()),
            Err(FastArcError::PasswordRequired(_))
        ));
        assert!(matches!(
            FastArcEngine::read_entry_preview(&arc, "src/big.json", 512),
            Err(FastArcError::PasswordRequired(_))
        ));

        // Wrong password fails with InvalidPassword.
        let wrong_creds = DecryptCredentials {
            password: Some("WrongZipPass999".to_owned()),
            keyfile: None,
        };
        assert!(matches!(
            FastArcEngine::extract(
                &arc,
                &tmp.path().join(format!("out_wrong_{codec:?}")),
                &ExtractOptions {
                    credentials: Some(wrong_creds.clone()),
                    ..ExtractOptions::default()
                },
                &NoopProgress,
                &CancelToken::new(),
            ),
            Err(FastArcError::InvalidPassword(_))
        ));
        assert!(matches!(
            FastArcEngine::test_with_credentials(
                &arc,
                None,
                Some(&wrong_creds),
                &NoopProgress,
                &CancelToken::new(),
            ),
            Err(FastArcError::InvalidPassword(_))
        ));

        // Right password succeeds on test, preview, and extract.
        let good_creds = DecryptCredentials {
            password: Some(password.to_owned()),
            keyfile: None,
        };
        FastArcEngine::test_with_credentials(
            &arc,
            None,
            Some(&good_creds),
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("zip aes test with creds");

        let expected_big = fs::read(src.join("big.json")).expect("read big.json");
        let preview = FastArcEngine::read_entry_preview_with_credentials(
            &arc,
            "src/big.json",
            1024,
            Some(&good_creds),
        )
        .expect("zip aes preview with creds");
        assert_eq!(&preview[..], &expected_big[..1024]);

        let out = tmp.path().join(format!("out_good_{codec:?}"));
        FastArcEngine::extract(
            &arc,
            &out,
            &ExtractOptions {
                credentials: Some(good_creds),
                ..ExtractOptions::default()
            },
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("zip aes extract with creds");

        assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
        assert_file_bytes_and_hashes_match(
            &src.join("프로젝트/logs/한글_로그.txt"),
            &out.join("src/프로젝트/logs/한글_로그.txt"),
        );
        assert!(out.join("src/empty.bin").exists());

        // Cross-compatibility check with Bandizip CLI if installed (Deflate + WinZip AES-256 AE-2).
        let bz_path = Path::new(r"C:\Program Files\Bandizip\bz.exe");
        if codec == CodecId::Deflate && bz_path.exists() {
            let bz_out = tmp.path().join("out_bandizip");
            fs::create_dir_all(&bz_out).expect("create bandizip out dir");
            let output = Command::new(bz_path)
                .arg("x")
                .arg("-y")
                .arg("-aoa")
                .arg(format!("-p:{password}"))
                .arg(format!("-o:{}", bz_out.display()))
                .arg(&arc)
                .output()
                .expect("run Bandizip bz.exe");
            assert!(
                output.status.success(),
                "Bandizip extract failed (exit {:?}): stdout={} stderr={}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_file_bytes_and_hashes_match(&src.join("big.json"), &bz_out.join("src/big.json"));
            assert_file_bytes_and_hashes_match(
                &src.join("프로젝트/logs/한글_로그.txt"),
                &bz_out.join("src/프로젝트/logs/한글_로그.txt"),
            );
            assert!(bz_out.join("src/empty.bin").exists());
        }
    }
}

#[test]
fn seekable_zstd_range_read_and_dict_training() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let raw_file = tmp.path().join("data.bin");
    let mut payload = Vec::new();
    for i in 0..20_000u32 {
        payload.extend_from_slice(format!("record-{i:06}-payload-text-block;\n").as_bytes());
    }
    fs::write(&raw_file, &payload).expect("write data");

    let seek_arc = tmp.path().join("data.zst");
    let opts = CompressOptions {
        format: Some(FormatId::SingleZst),
        level: Some(3),
        seekable: true,
        chunk_size: 128 * 1024,
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&raw_file),
        &seek_arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("seekable compress");

    assert!(seekable_zstd::is_seekable_zst(&seek_arc));
    let slice = seekable_zstd::read_range(&seek_arc, 200_000, 1024).expect("range read");
    assert_eq!(&slice[..], &payload[200_000..201_024]);

    // Standard full decompression still reads Seekable Zstd seamlessly.
    let out = tmp.path().join("out");
    FastArcEngine::extract(
        &seek_arc,
        &out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("seekable extract");
    assert_eq!(fs::read(out.join("data")).expect("ext data"), payload);

    // Dictionary training smoke test.
    let samples = tmp.path().join("samples");
    fs::create_dir_all(&samples).expect("mkdir samples");
    for i in 0..20 {
        fs::write(
            samples.join(format!("s_{i}.json")),
            format!("{{\"type\":\"sensor\",\"id\":{i},\"unit\":\"mTorr\",\"status\":\"OK\",\"msg\":\"chamber_ready\"}}\n")
                .repeat(16),
        )
        .expect("write sample");
    }
    let dict_path = tmp.path().join("trained.dict");
    let dict_len = FastArcEngine::train_dict(&samples, &dict_path, 32 * 1024).expect("train dict");
    assert!(dict_len > 0 && dict_path.exists());
}

#[test]
fn zip_slip_and_reserved_names_rejected() {
    let bad = [
        "../evil.txt",
        "a/../../evil.txt",
        "/etc/passwd",
        "\\windows\\system32\\cmd.exe",
        "C:/Windows/win.ini",
        "foo/CON",
        "bar/nul.txt",
        "a/b\0c.txt",
        "file.txt:stream",
        "dir/sub:ads.txt",
        "foo:bar",
    ];
    for p in bad {
        assert!(
            sanitize_archive_path(p).is_err(),
            "expected Zip Slip / ADS rejection for '{p}'"
        );
    }
    assert!(sanitize_archive_path("normal/subdir/한글.txt").is_ok());
}

fn resign_mpch_header_and_footer(buf: &mut [u8]) {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&buf[0..88]);
    hasher.update(&buf[120..256]);
    let digest = *hasher.finalize().as_bytes();
    buf[88..120].copy_from_slice(&digest);
    let footer_start = buf.len() - 64;
    buf[footer_start + 24..footer_start + 32].copy_from_slice(&digest[..8]);
}

#[test]
fn security_mpch_dos_and_tamper_rejected() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    // 1. Plaintext MPCH for toc_raw_len DoS, entry_count mismatch, and footer toc_offset mismatch.
    let plain_arc = tmp.path().join("plain.mpch");
    let plain_opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &plain_arc,
        &plain_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("plain mpch compress");
    let plain_bytes = fs::read(&plain_arc).expect("read plain mpch");

    // 1a. Mutated toc_raw_len > 256 MiB rejected immediately.
    let mut big_toc = plain_bytes.clone();
    let over_limit: u64 = 256 * 1024 * 1024 + 1;
    big_toc[48..56].copy_from_slice(&over_limit.to_le_bytes());
    resign_mpch_header_and_footer(&mut big_toc);
    let big_toc_path = tmp.path().join("dos_toc_raw_len.mpch");
    fs::write(&big_toc_path, &big_toc).expect("write dos_toc_raw_len");
    assert!(
        matches!(
            FastArcEngine::info(&big_toc_path),
            Err(FastArcError::InvalidArchive(_))
        ),
        "expected InvalidArchive for toc_raw_len > 256 MiB"
    );
    assert!(
        matches!(
            FastArcEngine::list(&big_toc_path),
            Err(FastArcError::InvalidArchive(_))
        ),
        "expected list() InvalidArchive for toc_raw_len > 256 MiB"
    );

    // 1b. Mutated header entry_count (with re-signed header) rejected on TOC read.
    let mut bad_entries = plain_bytes.clone();
    let orig_count = u64::from_le_bytes(bad_entries[16..24].try_into().expect("entry_count"));
    bad_entries[16..24].copy_from_slice(&(orig_count + 1).to_le_bytes());
    resign_mpch_header_and_footer(&mut bad_entries);
    let bad_entries_path = tmp.path().join("tamper_entry_count.mpch");
    fs::write(&bad_entries_path, &bad_entries).expect("write tamper_entry_count");
    assert!(
        matches!(
            FastArcEngine::list(&bad_entries_path),
            Err(FastArcError::InvalidArchive(_))
        ),
        "expected InvalidArchive for header/TOC entry_count mismatch"
    );

    // 1c. Mutated footer toc_offset mismatch rejected in both info() and list().
    let mut bad_footer = plain_bytes;
    let footer_off = bad_footer.len() - 64;
    let orig_toc_off = u64::from_le_bytes(
        bad_footer[footer_off + 8..footer_off + 16]
            .try_into()
            .expect("footer toc_offset"),
    );
    bad_footer[footer_off + 8..footer_off + 16]
        .copy_from_slice(&(orig_toc_off.wrapping_add(4096)).to_le_bytes());
    let bad_footer_path = tmp.path().join("tamper_footer_toc_offset.mpch");
    fs::write(&bad_footer_path, &bad_footer).expect("write tamper_footer_toc_offset");
    assert!(
        matches!(
            FastArcEngine::info(&bad_footer_path),
            Err(FastArcError::InvalidArchive(_))
        ),
        "expected info() InvalidArchive for footer toc_offset mismatch"
    );
    assert!(
        matches!(
            FastArcEngine::list(&bad_footer_path),
            Err(FastArcError::InvalidArchive(_))
        ),
        "expected list() InvalidArchive for footer toc_offset mismatch"
    );

    // 2. Encrypted MPCH: mutated mem_kib > 1 GiB (u32::MAX) rejected fast without OOM.
    let enc_arc = tmp.path().join("enc.mpch");
    let enc_opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        encryption: Some(fast_mpch_encryption(
            CipherId::Aes256Gcm,
            Some("DosTestPass#1"),
            None,
        )),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &enc_arc,
        &enc_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("enc mpch compress");
    let mut bad_mem = fs::read(&enc_arc).expect("read enc mpch");
    bad_mem[124..128].copy_from_slice(&u32::MAX.to_le_bytes());
    resign_mpch_header_and_footer(&mut bad_mem);
    let bad_mem_path = tmp.path().join("dos_mem_kib.mpch");
    fs::write(&bad_mem_path, &bad_mem).expect("write dos_mem_kib");
    assert!(
        matches!(
            FastArcEngine::info(&bad_mem_path),
            Err(FastArcError::CryptoError(_))
        ),
        "expected CryptoError for Argon2 mem_kib = u32::MAX"
    );
}

#[test]
fn security_zip_cipher_keyfile_and_verify_credentials() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);
    let keyfile = tmp.path().join("k.key");
    fs::write(&keyfile, b"keyfile-bytes-not-allowed-for-zip").expect("write keyfile");

    // 1. CipherId::Aes256Gcm on .zip must be rejected with UnsupportedCodec (no silent downgrade).
    let bad_cipher_zip = tmp.path().join("bad_cipher.zip");
    let bad_cipher_opts = CompressOptions {
        format: Some(FormatId::Zip),
        codec: Some(CodecId::Deflate),
        encryption: Some(EncryptionConfig {
            cipher: CipherId::Aes256Gcm,
            password: Some("ZipPass123!".to_owned()),
            keyfile: None,
            argon2_mem_kib: 65_536,
            argon2_time_cost: 3,
            argon2_lanes: 4,
        }),
        ..CompressOptions::default()
    };
    assert!(
        matches!(
            FastArcEngine::compress(
                std::slice::from_ref(&src),
                &bad_cipher_zip,
                &bad_cipher_opts,
                &NoopProgress,
                &CancelToken::new(),
            ),
            Err(FastArcError::UnsupportedCodec(_))
        ),
        "expected UnsupportedCodec for Aes256Gcm on .zip"
    );

    // 2. keyfile: Some(...) on .zip must be rejected with UnsupportedCodec (no silent drop).
    let bad_kf_zip = tmp.path().join("bad_kf.zip");
    let bad_kf_opts = CompressOptions {
        format: Some(FormatId::Zip),
        codec: Some(CodecId::Deflate),
        encryption: Some(EncryptionConfig {
            cipher: CipherId::WinZipAes256,
            password: Some("ZipPass123!".to_owned()),
            keyfile: Some(keyfile),
            argon2_mem_kib: 65_536,
            argon2_time_cost: 3,
            argon2_lanes: 4,
        }),
        ..CompressOptions::default()
    };
    assert!(
        matches!(
            FastArcEngine::compress(
                std::slice::from_ref(&src),
                &bad_kf_zip,
                &bad_kf_opts,
                &NoopProgress,
                &CancelToken::new(),
            ),
            Err(FastArcError::UnsupportedCodec(_))
        ),
        "expected UnsupportedCodec for keyfile on .zip"
    );

    // 3. FastArcEngine::verify_credentials on encrypted .zip.
    let password = "ZipVerifyCredentials#2026";
    let ok_zip = tmp.path().join("ok_enc.zip");
    let ok_opts = CompressOptions {
        format: Some(FormatId::Zip),
        codec: Some(CodecId::Deflate),
        encryption: Some(EncryptionConfig {
            cipher: CipherId::WinZipAes256,
            password: Some(password.to_owned()),
            keyfile: None,
            argon2_mem_kib: 65_536,
            argon2_time_cost: 3,
            argon2_lanes: 4,
        }),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &ok_zip,
        &ok_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("compress encrypted zip");

    assert!(matches!(
        FastArcEngine::verify_credentials(&ok_zip, None),
        Err(FastArcError::PasswordRequired(_))
    ));
    let wrong_creds = DecryptCredentials {
        password: Some("WrongPassword!".to_owned()),
        keyfile: None,
    };
    assert!(matches!(
        FastArcEngine::verify_credentials(&ok_zip, Some(&wrong_creds)),
        Err(FastArcError::InvalidPassword(_))
    ));
    let good_creds = DecryptCredentials {
        password: Some(password.to_owned()),
        keyfile: None,
    };
    FastArcEngine::verify_credentials(&ok_zip, Some(&good_creds))
        .expect("verify_credentials should accept valid zip password");
}

#[test]
fn security_mpch_long_password_and_keyfile_roundtrip() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    let keyfile = tmp.path().join("long_pw.key");
    fs::write(
        &keyfile,
        b"streaming-blake3-keyfile-entropy-0123456789abcdef".repeat(256),
    )
    .expect("write keyfile");

    // 64-byte password (within 40..=72 bytes) + keyfile exercises pre-sized Zeroizing buffer.
    let long_password = "MetaPouch-Long-Secret-Password-For-Zeroize-Buffer-Check-2026!!!!";
    assert!((40..=72).contains(&long_password.len()));

    let arc = tmp.path().join("long_pw_kf.mpch");
    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(3),
        encryption: Some(fast_mpch_encryption(
            CipherId::Aes256Gcm,
            Some(long_password),
            Some(&keyfile),
        )),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("long password + keyfile mpch compress");

    let good_creds = DecryptCredentials {
        password: Some(long_password.to_owned()),
        keyfile: Some(keyfile),
    };
    FastArcEngine::verify_credentials(&arc, Some(&good_creds))
        .expect("verify_credentials on long password + keyfile mpch");

    let out = tmp.path().join("out_long_pw");
    FastArcEngine::extract(
        &arc,
        &out,
        &ExtractOptions {
            credentials: Some(good_creds),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("extract long password + keyfile mpch");

    assert_file_bytes_and_hashes_match(&src.join("big.json"), &out.join("src/big.json"));
    assert_file_bytes_and_hashes_match(
        &src.join("프로젝트/logs/한글_로그.txt"),
        &out.join("src/프로젝트/logs/한글_로그.txt"),
    );
}

#[test]
fn entry_preview_zip_mpch_tar_zst() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);
    let expected = fs::read(src.join("big.json")).expect("read big.json");

    for (name, fmt) in [
        ("p.zip", FormatId::Zip),
        ("p.mpch", FormatId::Mpch),
        ("p.tar.zst", FormatId::TarZst),
    ] {
        let arc = tmp.path().join(name);
        let opts = CompressOptions {
            format: Some(fmt),
            level: Some(3),
            ..CompressOptions::default()
        };
        FastArcEngine::compress(
            std::slice::from_ref(&src),
            &arc,
            &opts,
            &NoopProgress,
            &CancelToken::new(),
        )
        .expect("compress for preview");

        let preview =
            FastArcEngine::read_entry_preview(&arc, "src/big.json", 1024).expect("preview");
        assert_eq!(preview.len(), 1024, "len mismatch for {name}");
        assert_eq!(
            &preview[..],
            &expected[..1024],
            "content mismatch for {name}"
        );
    }
}

#[test]
fn roundtrip_mpch_raw_lz4_and_skip_incompressible() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("media");
    fs::create_dir_all(&src).expect("create media dir");

    // Deterministic high-entropy payload (>= 2 MiB large + 96 KiB small) + compressible log.
    let mut rng_state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut make_incompressible = |len: usize| -> Vec<u8> {
        let mut buf = Vec::with_capacity(len);
        while buf.len() < len {
            rng_state = rng_state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let bytes = rng_state.to_le_bytes();
            let take = (len - buf.len()).min(bytes.len());
            buf.extend_from_slice(&bytes[..take]);
        }
        buf
    };

    let big_tex = src.join("texture_2_5m.ktx2");
    let small_png = src.join("thumb_96k.png");
    let big_log = src.join("trace_2_5m.log");
    fs::write(&big_tex, make_incompressible(2_621_440)).expect("write ktx2");
    fs::write(&small_png, make_incompressible(98_304)).expect("write png");
    fs::write(
        &big_log,
        b"2026-12-27 INFO chamber=A pressure=1.25mTorr status=OK\n".repeat(50_000),
    )
    .expect("write log");

    let arc = tmp.path().join("raw_lz4_skip.mpch");
    let opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Lz4),
        level: Some(3),
        align_4k: true,
        skip_incompressible: true,
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch raw lz4 compress");

    // Verify FLAG_RAW_LZ4 bit is set in the 4 KiB header flags field at [12..16].
    let hdr = fs::read(&arc).expect("read mpch header");
    let flags = u32::from_le_bytes(hdr[12..16].try_into().expect("header flags bytes"));
    assert_ne!(
        flags & fastarc_core::format::mpch::FLAG_RAW_LZ4,
        0,
        "expected FLAG_RAW_LZ4 to be set on LZ4 .mpch archive"
    );

    FastArcEngine::test(&arc, None, &NoopProgress, &CancelToken::new()).expect("mpch test");
    let out = tmp.path().join("out_raw_lz4");
    FastArcEngine::extract(
        &arc,
        &out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch extract");

    assert_file_bytes_and_hashes_match(&big_tex, &out.join("media/texture_2_5m.ktx2"));
    assert_file_bytes_and_hashes_match(&small_png, &out.join("media/thumb_96k.png"));
    assert_file_bytes_and_hashes_match(&big_log, &out.join("media/trace_2_5m.log"));
}
