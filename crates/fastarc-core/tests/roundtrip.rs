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

#[test]
fn roundtrip_7z_compress_and_aes256_password() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("src");
    write_sample_tree(&src);

    // 1. Plaintext .7z compress -> info -> test -> list -> preview -> extract.
    let plain_arc = tmp.path().join("plain.7z");
    let plain_opts = CompressOptions {
        format: Some(FormatId::SevenZ),
        level: Some(3),
        ..CompressOptions::default()
    };
    let stats = FastArcEngine::compress(
        std::slice::from_ref(&src),
        &plain_arc,
        &plain_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z compress plain");
    assert!(stats.files_processed >= 22);

    let info = FastArcEngine::info(&plain_arc).expect("7z info plain");
    assert_eq!(info.format, FormatId::SevenZ);
    assert!(!info.encrypted);
    assert_eq!(info.cipher, CipherId::None);

    FastArcEngine::test(&plain_arc, None, &NoopProgress, &CancelToken::new()).expect("7z test");
    let entries = FastArcEngine::list(&plain_arc).expect("7z list");
    assert!(entries.iter().any(|e| e.path.contains("한글_로그.txt")));

    let preview =
        FastArcEngine::read_entry_preview(&plain_arc, "src/big.json", 64).expect("7z preview");
    assert_eq!(preview.len(), 64);

    let plain_out = tmp.path().join("out_plain_7z");
    FastArcEngine::extract(
        &plain_arc,
        &plain_out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z extract plain");
    assert_file_bytes_and_hashes_match(
        &src.join("프로젝트/logs/한글_로그.txt"),
        &plain_out.join("src/프로젝트/logs/한글_로그.txt"),
    );
    assert_file_bytes_and_hashes_match(&src.join("big.json"), &plain_out.join("src/big.json"));

    // 2. AES-256 encrypted .7z (header + content encryption).
    let enc_arc = tmp.path().join("secret.7z");
    let enc_opts = CompressOptions {
        format: Some(FormatId::SevenZ),
        level: Some(3),
        encryption: Some(EncryptionConfig {
            cipher: CipherId::SevenZAes256,
            password: Some("SevenZ!Pass99".to_owned()),
            keyfile: None,
            ..EncryptionConfig::default()
        }),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &enc_arc,
        &enc_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z compress encrypted");

    let enc_info = FastArcEngine::info(&enc_arc).expect("7z info encrypted");
    assert_eq!(enc_info.format, FormatId::SevenZ);
    assert!(enc_info.encrypted);
    assert_eq!(enc_info.cipher, CipherId::SevenZAes256);

    assert!(matches!(
        FastArcEngine::list_with_credentials(&enc_arc, None),
        Err(FastArcError::PasswordRequired(_))
    ));
    let wrong_creds = DecryptCredentials {
        password: Some("WrongPass!".to_owned()),
        keyfile: None,
    };
    assert!(matches!(
        FastArcEngine::verify_credentials(&enc_arc, Some(&wrong_creds)),
        Err(FastArcError::InvalidPassword(_) | FastArcError::PasswordRequired(_))
    ));

    let good_creds = DecryptCredentials {
        password: Some("SevenZ!Pass99".to_owned()),
        keyfile: None,
    };
    FastArcEngine::verify_credentials(&enc_arc, Some(&good_creds)).expect("7z verify good creds");
    FastArcEngine::test_with_credentials(
        &enc_arc,
        None,
        Some(&good_creds),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z test encrypted");

    let enc_out = tmp.path().join("out_enc_7z");
    FastArcEngine::extract(
        &enc_arc,
        &enc_out,
        &ExtractOptions {
            credentials: Some(good_creds),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z extract encrypted");
    assert_file_bytes_and_hashes_match(
        &src.join("프로젝트/logs/한글_로그.txt"),
        &enc_out.join("src/프로젝트/logs/한글_로그.txt"),
    );

    // Optional Bandizip cross-compat check when installed.
    let bz = Path::new(r"C:\Program Files\Bandizip\bz.exe");
    if bz.exists() {
        let status = Command::new(bz)
            .args(["t", "-y"])
            .arg(&plain_arc)
            .output()
            .expect("run bz.exe t on plain.7z");
        assert!(status.status.success(), "bz.exe failed on plain.7z");

        let enc_status = Command::new(bz)
            .args(["t", "-y", "-p:SevenZ!Pass99"])
            .arg(&enc_arc)
            .output()
            .expect("run bz.exe t on secret.7z");
        assert!(enc_status.status.success(), "bz.exe failed on secret.7z");
    }
}

#[test]
fn roundtrip_cab_ar_and_iso() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("pkg");
    fs::create_dir_all(&src).expect("create pkg dir");
    let alpha = src.join("alpha.txt");
    let beta = src.join("beta_data.bin");
    fs::write(&alpha, b"MetaPouch CAB/AR/ISO alpha payload\n".repeat(120)).expect("write alpha");
    fs::write(&beta, (0u8..=255).cycle().take(12_345).collect::<Vec<_>>()).expect("write beta");

    // 1. CAB (MSZIP) roundtrip.
    let cab_path = tmp.path().join("bundle.cab");
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &cab_path,
        &CompressOptions {
            format: Some(FormatId::Cab),
            ..CompressOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("cab compress");
    assert_eq!(
        FastArcEngine::detect_format(&cab_path).expect("detect cab"),
        FormatId::Cab
    );
    FastArcEngine::test(&cab_path, None, &NoopProgress, &CancelToken::new()).expect("cab test");
    let cab_entries = FastArcEngine::list(&cab_path).expect("cab list");
    assert_eq!(cab_entries.len(), 2);
    let cab_preview =
        FastArcEngine::read_entry_preview(&cab_path, "pkg/alpha.txt", 16).expect("cab preview");
    assert_eq!(&cab_preview, b"MetaPouch CAB/AR");
    let cab_out = tmp.path().join("out_cab");
    FastArcEngine::extract(
        &cab_path,
        &cab_out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("cab extract");
    assert_file_bytes_and_hashes_match(&alpha, &cab_out.join("pkg/alpha.txt"));
    assert_file_bytes_and_hashes_match(&beta, &cab_out.join("pkg/beta_data.bin"));

    // 2. AR (GNU variant) roundtrip.
    let ar_path = tmp.path().join("libsample.ar");
    FastArcEngine::compress(
        &[alpha.clone(), beta.clone()],
        &ar_path,
        &CompressOptions {
            format: Some(FormatId::Ar),
            ..CompressOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("ar compress");
    assert_eq!(
        FastArcEngine::detect_format(&ar_path).expect("detect ar"),
        FormatId::Ar
    );
    FastArcEngine::test(&ar_path, None, &NoopProgress, &CancelToken::new()).expect("ar test");
    let ar_entries = FastArcEngine::list(&ar_path).expect("ar list");
    assert_eq!(ar_entries.len(), 2);
    let ar_preview =
        FastArcEngine::read_entry_preview(&ar_path, "alpha.txt", 9).expect("ar preview");
    assert_eq!(&ar_preview, b"MetaPouch");
    let ar_out = tmp.path().join("out_ar");
    FastArcEngine::extract(
        &ar_path,
        &ar_out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("ar extract");
    assert_file_bytes_and_hashes_match(&alpha, &ar_out.join("alpha.txt"));
    assert_file_bytes_and_hashes_match(&beta, &ar_out.join("beta_data.bin"));

    // 3. ISO 9660 + Joliet image (created via hadris-iso writer).
    use hadris_iso::joliet::JolietLevel;
    use hadris_iso::read::PathSeparator;
    use hadris_iso::write::options::{CreationFeatures, IsoFormatOptions};
    use hadris_iso::write::{File as IsoFile, InputFiles, IsoImageWriter};
    use std::io::Cursor;
    use std::sync::Arc;

    let iso_path = tmp.path().join("disc.iso");
    let files = InputFiles {
        path_separator: PathSeparator::ForwardSlash,
        files: vec![IsoFile::File {
            name: Arc::new("readme.txt".to_owned()),
            contents: fs::read(&alpha).expect("read alpha"),
        }],
    };
    let options = IsoFormatOptions {
        volume_name: "METAPOUCH".to_owned(),
        system_id: None,
        volume_set_id: None,
        publisher_id: None,
        preparer_id: None,
        application_id: None,
        sector_size: 2048,
        path_separator: PathSeparator::ForwardSlash,
        features: CreationFeatures {
            joliet: Some(JolietLevel::Level3),
            ..CreationFeatures::default()
        },
        strict_charset: false,
    };
    let mut iso_buf = Cursor::new(vec![0u8; 2 * 1024 * 1024]);
    IsoImageWriter::create(&mut iso_buf, files, options).expect("create iso image");
    fs::write(&iso_path, iso_buf.into_inner()).expect("write iso file");

    assert_eq!(
        FastArcEngine::detect_format(&iso_path).expect("detect iso"),
        FormatId::Iso
    );
    // Also verify magic CD001 detection without .iso extension.
    let iso_no_ext = tmp.path().join("disc_blob.dat");
    fs::copy(&iso_path, &iso_no_ext).expect("copy iso blob");
    assert_eq!(
        FastArcEngine::detect_format(&iso_no_ext).expect("detect iso by magic"),
        FormatId::Iso
    );

    let iso_entries = FastArcEngine::list(&iso_path).expect("iso list");
    assert!(
        iso_entries
            .iter()
            .any(|e| e.path.eq_ignore_ascii_case("readme.txt")),
        "expected readme.txt in ISO entries: {iso_entries:?}"
    );
    FastArcEngine::test(&iso_path, None, &NoopProgress, &CancelToken::new()).expect("iso test");
    let iso_out = tmp.path().join("out_iso");
    FastArcEngine::extract(
        &iso_path,
        &iso_out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("iso extract");
    let extracted_readme = iso_entries
        .iter()
        .find(|e| e.path.eq_ignore_ascii_case("readme.txt"))
        .expect("find readme");
    let iso_preview = FastArcEngine::read_entry_preview(&iso_path, &extracted_readme.path, 9)
        .expect("iso preview");
    assert_eq!(&iso_preview, b"MetaPouch");
    assert_file_bytes_and_hashes_match(&alpha, &iso_out.join(&extracted_readme.path));
}

fn push_rar5_vint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn build_rar5_block(hdr_type: u64, flags: u64, body: &[u8], data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    push_rar5_vint(&mut payload, hdr_type);
    push_rar5_vint(&mut payload, flags);
    if (flags & 0x0002) != 0 {
        push_rar5_vint(&mut payload, data.len() as u64);
    }
    payload.extend_from_slice(body);

    let mut framed = Vec::new();
    push_rar5_vint(&mut framed, payload.len() as u64);
    framed.extend_from_slice(&payload);
    let crc = crc32fast::hash(&framed);

    let mut block = Vec::with_capacity(4 + framed.len() + data.len());
    block.extend_from_slice(&crc.to_le_bytes());
    block.extend_from_slice(&framed);
    block.extend_from_slice(data);
    block
}

fn build_stored_rar5(name: &str, data: &[u8]) -> Vec<u8> {
    let mut out = b"Rar!\x1A\x07\x01\x00".to_vec();
    // Main archive header (type 1, flags 0, archive flags 0).
    out.extend_from_slice(&build_rar5_block(1, 0, &[0x00], &[]));

    // File header (type 2, flags 0x0002 = has data area).
    let mut body = Vec::new();
    push_rar5_vint(&mut body, 0x0004); // file flags: data CRC32 present
    push_rar5_vint(&mut body, data.len() as u64); // unpacked size
    push_rar5_vint(&mut body, 0x20); // attributes (archive)
    body.extend_from_slice(&crc32fast::hash(data).to_le_bytes()); // data CRC32
    push_rar5_vint(&mut body, 0); // compression info: v0, method=store (0)
    push_rar5_vint(&mut body, 0); // host OS: Windows
    push_rar5_vint(&mut body, name.len() as u64);
    body.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&build_rar5_block(2, 0x0002, &body, data));

    // End-of-archive header (type 5, flags 0, end flags 0).
    out.extend_from_slice(&build_rar5_block(5, 0, &[0x00], &[]));
    out
}

fn lzh_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= u16::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

fn build_stored_lzh_lh0(name: &str, data: &[u8]) -> Vec<u8> {
    let name_bytes = name.as_bytes();
    let mut hdr = Vec::new();
    hdr.extend_from_slice(b"-lh0-");
    hdr.extend_from_slice(&(data.len() as u32).to_le_bytes()); // compressed size
    hdr.extend_from_slice(&(data.len() as u32).to_le_bytes()); // uncompressed size
    hdr.extend_from_slice(&0x5821_0000u32.to_le_bytes()); // DOS timestamp
    hdr.push(0x20); // attribute
    hdr.push(0x00); // level 0
    hdr.push(name_bytes.len() as u8);
    hdr.extend_from_slice(name_bytes);
    hdr.extend_from_slice(&lzh_crc16(data).to_le_bytes());

    let sum: u8 = hdr.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    let mut out = Vec::with_capacity(2 + hdr.len() + data.len() + 1);
    out.push(hdr.len() as u8);
    out.push(sum);
    out.extend_from_slice(&hdr);
    out.extend_from_slice(data);
    out.push(0); // archive terminator
    out
}

#[test]
fn rar_and_lzh_extract_and_format_detection() {
    // 1. Extension and magic detection matrix.
    let cases = [
        ("a.rar", FormatId::Rar),
        ("a.cab", FormatId::Cab),
        ("a.iso", FormatId::Iso),
        ("a.lzh", FormatId::Lzh),
        ("a.lha", FormatId::Lzh),
        ("a.ar", FormatId::Ar),
        ("pkg.deb", FormatId::Ar),
        ("app.jar", FormatId::Zip),
        ("web.war", FormatId::Zip),
        ("app.apk", FormatId::Zip),
        ("book.epub", FormatId::Zip),
        ("pkg.whl", FormatId::Zip),
        ("pkg.nupkg", FormatId::Zip),
    ];
    for (filename, expected) in cases {
        assert_eq!(
            FormatId::from_path(Path::new(filename)),
            Some(expected),
            "extension detection mismatch for {filename}"
        );
    }

    assert_eq!(
        FormatId::detect(Path::new("x.bin"), b"Rar!\x1A\x07\x01\x00"),
        Some(FormatId::Rar)
    );
    assert_eq!(
        FormatId::detect(Path::new("x.bin"), b"Rar!\x1A\x07\x00"),
        Some(FormatId::Rar)
    );
    assert_eq!(
        FormatId::detect(Path::new("x.bin"), b"MSCF\x00\x00\x00\x00"),
        Some(FormatId::Cab)
    );
    assert_eq!(
        FormatId::detect(Path::new("x.bin"), b"!<arch>\n"),
        Some(FormatId::Ar)
    );
    assert_eq!(
        FormatId::detect(Path::new("x.bin"), b"\x1a\x00-lh5-\x00\x00"),
        Some(FormatId::Lzh)
    );

    let tmp = tempfile::tempdir().expect("tempdir");
    let payload = b"Hello MetaPouch RAR5 and LZH payload verification!\n".repeat(40);

    // 2. Stored RAR5 end-to-end (detect, list, test, preview, extract).
    let rar_path = tmp.path().join("sample.rar");
    fs::write(&rar_path, build_stored_rar5("hello_rar.txt", &payload)).expect("write rar5");
    assert_eq!(
        FastArcEngine::detect_format(&rar_path).expect("detect rar"),
        FormatId::Rar
    );
    let rar_entries = FastArcEngine::list(&rar_path).expect("rar list");
    assert_eq!(rar_entries.len(), 1);
    assert_eq!(rar_entries[0].path, "hello_rar.txt");
    FastArcEngine::test(&rar_path, None, &NoopProgress, &CancelToken::new()).expect("rar test");
    let rar_preview =
        FastArcEngine::read_entry_preview(&rar_path, "hello_rar.txt", 15).expect("rar preview");
    assert_eq!(&rar_preview, b"Hello MetaPouch");
    let rar_out = tmp.path().join("out_rar");
    FastArcEngine::extract(
        &rar_path,
        &rar_out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("rar extract");
    assert_eq!(
        fs::read(rar_out.join("hello_rar.txt")).expect("read rar extracted"),
        payload
    );

    // 3. Stored LZH (-lh0-) end-to-end (detect, list, test, preview, extract).
    let lzh_path = tmp.path().join("sample.lzh");
    fs::write(&lzh_path, build_stored_lzh_lh0("hello.txt", &payload)).expect("write lzh");
    assert_eq!(
        FastArcEngine::detect_format(&lzh_path).expect("detect lzh"),
        FormatId::Lzh
    );
    let lzh_entries = FastArcEngine::list(&lzh_path).expect("lzh list");
    assert_eq!(lzh_entries.len(), 1);
    assert_eq!(lzh_entries[0].path, "hello.txt");
    FastArcEngine::test(&lzh_path, None, &NoopProgress, &CancelToken::new()).expect("lzh test");
    let lzh_preview =
        FastArcEngine::read_entry_preview(&lzh_path, "hello.txt", 15).expect("lzh preview");
    assert_eq!(&lzh_preview, b"Hello MetaPouch");
    let lzh_out = tmp.path().join("out_lzh");
    FastArcEngine::extract(
        &lzh_path,
        &lzh_out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("lzh extract");
    assert_eq!(
        fs::read(lzh_out.join("hello.txt")).expect("read lzh extracted"),
        payload
    );
}

#[test]
fn ar_flat_basenames_and_duplicate_rejected() {
    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Directory with unique basenames flattens cleanly and extracts byte-exact.
    let uniq_dir = tmp.path().join("uniq_ar");
    fs::create_dir_all(uniq_dir.join("sub")).expect("create sub");
    let f1 = uniq_dir.join("one.txt");
    let f2 = uniq_dir.join("sub").join("two_long_filename_example.bin");
    fs::write(&f1, b"first ar payload\n".repeat(20)).expect("write f1");
    fs::write(&f2, b"second ar payload\n".repeat(30)).expect("write f2");

    let ar_ok = tmp.path().join("flat.ar");
    FastArcEngine::compress(
        std::slice::from_ref(&uniq_dir),
        &ar_ok,
        &CompressOptions {
            format: Some(FormatId::Ar),
            ..CompressOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("ar compress unique dir");

    let entries = FastArcEngine::list(&ar_ok).expect("ar list");
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|e| e.path == "one.txt"));
    assert!(
        entries
            .iter()
            .any(|e| e.path == "two_long_filename_example.bin")
    );

    let out_dir = tmp.path().join("out_flat_ar");
    FastArcEngine::extract(
        &ar_ok,
        &out_dir,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("ar extract flat");
    assert_file_bytes_and_hashes_match(&f1, &out_dir.join("one.txt"));
    assert_file_bytes_and_hashes_match(&f2, &out_dir.join("two_long_filename_example.bin"));

    // 2. Duplicate basenames across subdirectories are rejected cleanly.
    let dup_dir = tmp.path().join("dup_ar");
    fs::create_dir_all(dup_dir.join("a")).expect("create a");
    fs::create_dir_all(dup_dir.join("b")).expect("create b");
    fs::write(dup_dir.join("a").join("same.txt"), b"alpha").expect("write a");
    fs::write(dup_dir.join("b").join("same.txt"), b"beta").expect("write b");

    let ar_dup = tmp.path().join("dup.ar");
    let err = FastArcEngine::compress(
        std::slice::from_ref(&dup_dir),
        &ar_dup,
        &CompressOptions {
            format: Some(FormatId::Ar),
            ..CompressOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    );
    assert!(
        matches!(err, Err(FastArcError::InvalidArchive(_))),
        "expected InvalidArchive for duplicate ar basenames, got {err:?}"
    );
}

fn pseudo_random_bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let bytes = z.to_le_bytes();
        let take = (len - out.len()).min(bytes.len());
        out.extend_from_slice(&bytes[..take]);
    }
    out
}

#[test]
fn roundtrip_7z_solid_and_copy_skip() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("mix");
    let sub = src.join("small");
    fs::create_dir_all(&sub).expect("create mix sub dir");

    let log_line =
        b"[2026-12-27 INFO] MetaPouch solid-block 7z regression payload line 0123456789\n";
    let log_bytes = log_line.repeat((2 * 1024 * 1024) / log_line.len() + 1);
    let log_path = src.join("app.log");
    fs::write(&log_path, &log_bytes).expect("write app.log");

    let empty_path = src.join("empty.dat");
    fs::write(&empty_path, b"").expect("write empty.dat");

    let ktx2_bytes = pseudo_random_bytes(0x7A20_2611, 2_621_440);
    let ktx2_path = src.join("texture.ktx2");
    fs::write(&ktx2_path, &ktx2_bytes).expect("write texture.ktx2");

    let mut png_bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    png_bytes.extend_from_slice(&pseudo_random_bytes(0x9E00_1337, 98_304 - 8));
    let png_path = src.join("icon.png");
    fs::write(&png_path, &png_bytes).expect("write icon.png");

    let mut small_paths = Vec::new();
    for i in 0..6 {
        let p = sub.join(format!("note_{i:02}.txt"));
        fs::write(&p, format!("small file #{i} repeated content\n").repeat(80))
            .expect("write small file");
        small_paths.push(p);
    }

    let check_extracted = |out_root: &Path| {
        assert_file_bytes_and_hashes_match(&log_path, &out_root.join("mix/app.log"));
        assert_file_bytes_and_hashes_match(&empty_path, &out_root.join("mix/empty.dat"));
        assert_file_bytes_and_hashes_match(&ktx2_path, &out_root.join("mix/texture.ktx2"));
        assert_file_bytes_and_hashes_match(&png_path, &out_root.join("mix/icon.png"));
        for (i, sp) in small_paths.iter().enumerate() {
            assert_file_bytes_and_hashes_match(
                sp,
                &out_root.join(format!("mix/small/note_{i:02}.txt")),
            );
        }
    };

    // 1. Plaintext solid 7z + COPY skip for incompressible media.
    let plain_arc = tmp.path().join("solid_skip_plain.7z");
    let plain_opts = CompressOptions {
        format: Some(FormatId::SevenZ),
        level: Some(3),
        skip_incompressible: true,
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &plain_arc,
        &plain_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z plain solid+copy compress");

    let plain_info = FastArcEngine::info(&plain_arc).expect("7z plain info");
    assert_eq!(plain_info.format, FormatId::SevenZ);
    assert!(!plain_info.encrypted);
    assert_eq!(plain_info.cipher, CipherId::None);
    assert_eq!(plain_info.block_count, Some(2));

    let plain_entries = FastArcEngine::list(&plain_arc).expect("7z plain list");
    for expected_name in [
        "mix/app.log",
        "mix/empty.dat",
        "mix/texture.ktx2",
        "mix/icon.png",
    ] {
        assert!(
            plain_entries.iter().any(|e| e.path == expected_name),
            "missing {expected_name} in plain 7z list"
        );
    }
    FastArcEngine::test(&plain_arc, None, &NoopProgress, &CancelToken::new())
        .expect("7z plain test");
    assert_eq!(
        FastArcEngine::read_entry_preview(&plain_arc, "mix/app.log", 128).expect("7z log preview"),
        &log_bytes[..128]
    );
    assert_eq!(
        FastArcEngine::read_entry_preview(&plain_arc, "mix/texture.ktx2", 128)
            .expect("7z ktx2 preview"),
        &ktx2_bytes[..128]
    );
    let plain_out = tmp.path().join("out_plain");
    FastArcEngine::extract(
        &plain_arc,
        &plain_out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z plain extract");
    check_extracted(&plain_out);

    // Filtered extract of a later entry inside a solid block must drain earlier entries cleanly.
    let sel_out = tmp.path().join("out_plain_sel");
    FastArcEngine::extract(
        &plain_arc,
        &sel_out,
        &ExtractOptions {
            filter_entries: Some(vec!["mix/texture.ktx2".to_owned()]),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z plain selective extract");
    assert_file_bytes_and_hashes_match(&ktx2_path, &sel_out.join("mix/texture.ktx2"));
    assert!(!sel_out.join("mix/icon.png").exists());

    // 2. AES-256 encrypted solid 7z + COPY skip.
    let pw = "SolidCopy7z#2026";
    let enc_arc = tmp.path().join("solid_skip_enc.7z");
    let enc_opts = CompressOptions {
        format: Some(FormatId::SevenZ),
        level: Some(3),
        skip_incompressible: true,
        encryption: Some(EncryptionConfig {
            cipher: CipherId::SevenZAes256,
            password: Some(pw.to_owned()),
            keyfile: None,
            argon2_mem_kib: 65_536,
            argon2_time_cost: 3,
            argon2_lanes: 4,
        }),
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &enc_arc,
        &enc_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z enc solid+copy compress");

    let enc_info = FastArcEngine::info(&enc_arc).expect("7z enc info");
    assert_eq!(enc_info.format, FormatId::SevenZ);
    assert!(enc_info.encrypted);
    assert_eq!(enc_info.cipher, CipherId::SevenZAes256);

    let creds = DecryptCredentials {
        password: Some(pw.to_owned()),
        keyfile: None,
    };
    let enc_entries =
        FastArcEngine::list_with_credentials(&enc_arc, Some(&creds)).expect("7z enc list");
    for expected_name in [
        "mix/app.log",
        "mix/empty.dat",
        "mix/texture.ktx2",
        "mix/icon.png",
    ] {
        assert!(
            enc_entries.iter().any(|e| e.path == expected_name),
            "missing {expected_name} in encrypted 7z list"
        );
    }
    FastArcEngine::test_with_credentials(
        &enc_arc,
        None,
        Some(&creds),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z enc test");
    assert_eq!(
        FastArcEngine::read_entry_preview_with_credentials(
            &enc_arc,
            "mix/app.log",
            128,
            Some(&creds),
        )
        .expect("7z enc log preview"),
        &log_bytes[..128]
    );
    assert_eq!(
        FastArcEngine::read_entry_preview_with_credentials(
            &enc_arc,
            "mix/texture.ktx2",
            128,
            Some(&creds),
        )
        .expect("7z enc ktx2 preview"),
        &ktx2_bytes[..128]
    );
    let enc_out = tmp.path().join("out_enc");
    FastArcEngine::extract(
        &enc_arc,
        &enc_out,
        &ExtractOptions {
            credentials: Some(creds),
            ..ExtractOptions::default()
        },
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("7z enc extract");
    check_extracted(&enc_out);

    let bz = Path::new(r"C:\Program Files\Bandizip\bz.exe");
    if bz.exists() {
        let plain_status = Command::new(bz)
            .args(["t", "-y"])
            .arg(&plain_arc)
            .output()
            .expect("run bz.exe t on solid_skip_plain.7z");
        assert!(
            plain_status.status.success(),
            "bz.exe failed on solid_skip_plain.7z: {}",
            String::from_utf8_lossy(&plain_status.stderr)
        );

        let enc_status = Command::new(bz)
            .args(["t", "-y", &format!("-p:{pw}")])
            .arg(&enc_arc)
            .output()
            .expect("run bz.exe t on solid_skip_enc.7z");
        assert!(
            enc_status.status.success(),
            "bz.exe failed on solid_skip_enc.7z: {}",
            String::from_utf8_lossy(&enc_status.stderr)
        );
    }
}

#[test]
fn roundtrip_cab_multifolder_and_skip() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("cabmix");
    let sub = src.join("small");
    fs::create_dir_all(&sub).expect("create cabmix sub dir");

    let log_line = b"[2026-12-27 WARN] MetaPouch multi-folder CAB regression payload abcdefghij\n";
    let log_bytes = log_line.repeat(2_621_440 / log_line.len() + 1);
    let log_path = src.join("large.log");
    fs::write(&log_path, &log_bytes).expect("write large.log");

    let ktx2_bytes = pseudo_random_bytes(0xCAB0_2026, 2_621_440);
    let ktx2_path = src.join("asset.ktx2");
    fs::write(&ktx2_path, &ktx2_bytes).expect("write asset.ktx2");

    let mut small_paths = Vec::new();
    for i in 0..6 {
        let p = sub.join(format!("item_{i:02}.txt"));
        fs::write(&p, format!("cab small item {i}\n").repeat(64)).expect("write small item");
        small_paths.push(p);
    }

    let cab_arc = tmp.path().join("multifolder_skip.cab");
    let opts = CompressOptions {
        format: Some(FormatId::Cab),
        skip_incompressible: true,
        ..CompressOptions::default()
    };
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &cab_arc,
        &opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("cab multifolder compress");

    let entries = FastArcEngine::list(&cab_arc).expect("cab list");
    assert_eq!(entries.len(), 8);
    let log_entry = entries
        .iter()
        .find(|e| e.path == "cabmix/large.log")
        .expect("find large.log in cab list");
    assert_eq!(log_entry.codec, CodecId::Deflate);
    let ktx2_entry = entries
        .iter()
        .find(|e| e.path == "cabmix/asset.ktx2")
        .expect("find asset.ktx2 in cab list");
    assert_eq!(ktx2_entry.codec, CodecId::Store);

    FastArcEngine::test(&cab_arc, None, &NoopProgress, &CancelToken::new()).expect("cab test");
    assert_eq!(
        FastArcEngine::read_entry_preview(&cab_arc, "cabmix/large.log", 128)
            .expect("cab log preview"),
        &log_bytes[..128]
    );
    assert_eq!(
        FastArcEngine::read_entry_preview(&cab_arc, "cabmix/asset.ktx2", 128)
            .expect("cab ktx2 preview"),
        &ktx2_bytes[..128]
    );

    let out = tmp.path().join("out_cab");
    FastArcEngine::extract(
        &cab_arc,
        &out,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("cab extract");
    assert_file_bytes_and_hashes_match(&log_path, &out.join("cabmix/large.log"));
    assert_file_bytes_and_hashes_match(&ktx2_path, &out.join("cabmix/asset.ktx2"));
    for (i, sp) in small_paths.iter().enumerate() {
        assert_file_bytes_and_hashes_match(sp, &out.join(format!("cabmix/small/item_{i:02}.txt")));
    }

    let bz = Path::new(r"C:\Program Files\Bandizip\bz.exe");
    if bz.exists() {
        let status = Command::new(bz)
            .args(["t", "-y"])
            .arg(&cab_arc)
            .output()
            .expect("run bz.exe t on multifolder_skip.cab");
        assert!(
            status.status.success(),
            "bz.exe failed on multifolder_skip.cab: {}",
            String::from_utf8_lossy(&status.stderr)
        );
    }
}

#[test]
fn mpch_zstd_lv9_beats_zip_deflate_lv6_on_mixed_corpus() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("corpus");
    fs::create_dir_all(src.join("nested")).expect("create corpus dir");

    for i in 0..16 {
        let json = format!(
            "{{\"id\":{i},\"module\":\"fastarc_core\",\"kind\":\"telemetry\",\"payload\":\"{}\"}}\n",
            "alpha_beta_gamma_delta_".repeat(12)
        )
        .repeat(80);
        fs::write(src.join(format!("nested/rec_{i:02}.json")), json).expect("write json");
    }
    let log = (0..1800)
        .map(|i| {
            format!(
                "2026-12-28T01:02:03Z INFO worker={} event=compress bytes={} status=ok\n",
                i % 8,
                1024 + (i * 13) % 4096
            )
        })
        .collect::<String>();
    fs::write(src.join("service.log"), &log).expect("write log");
    let md = "# Meta-Pouch Notes\nSolid Zstd compression across similar source and log files.\n"
        .repeat(400);
    fs::write(src.join("README.md"), &md).expect("write md");

    let mpch_out = tmp.path().join("corpus.mpch");
    let zip_out = tmp.path().join("corpus.zip");

    let mpch_opts = CompressOptions {
        format: Some(FormatId::Mpch),
        codec: Some(CodecId::Zstd),
        level: Some(9),
        chunk_size: 4 * 1024 * 1024,
        align_4k: false,
        ..CompressOptions::default()
    };
    let zip_opts = CompressOptions {
        format: Some(FormatId::Zip),
        codec: Some(CodecId::Deflate),
        level: Some(6),
        ..CompressOptions::default()
    };

    assert!(!CompressOptions::default().align_4k);
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &mpch_out,
        &mpch_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch compress");
    FastArcEngine::compress(
        std::slice::from_ref(&src),
        &zip_out,
        &zip_opts,
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("zip compress");

    let mpch_size = fs::metadata(&mpch_out).expect("mpch stat").len();
    let zip_size = fs::metadata(&zip_out).expect("zip stat").len();
    assert!(
        mpch_size < zip_size,
        "expected .mpch ({mpch_size} B) < .zip ({zip_size} B)"
    );

    let extracted = tmp.path().join("out_mpch");
    FastArcEngine::extract(
        &mpch_out,
        &extracted,
        &ExtractOptions::default(),
        &NoopProgress,
        &CancelToken::new(),
    )
    .expect("mpch extract");
    assert_file_bytes_and_hashes_match(
        &src.join("service.log"),
        &extracted.join("corpus/service.log"),
    );
    assert_file_bytes_and_hashes_match(
        &src.join("nested/rec_07.json"),
        &extracted.join("corpus/nested/rec_07.json"),
    );
}
