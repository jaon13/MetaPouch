#!/usr/bin/env python3
"""Build a TinPack self-extracting Windows x64 Setup.exe installer for Meta-Pouch."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
from collections.abc import Sequence
from pathlib import Path

REQUIRED_FONTS: tuple[str, ...] = (
    "Pretendard-Medium.ttf",
    "PretendardJP-Medium.ttf",
    "NotoSansSC-Medium.ttf",
    "JetBrainsMono-Regular.ttf",
)
LEGAL_DOCS: tuple[str, ...] = (
    "LICENSE-COMMERCIAL.md",
    "PRIVACY.md",
    "THIRD_PARTY_NOTICES.txt",
)
TINPACK_RELEASE_API = "https://api.github.com/repos/jaon13/tinpack/releases/latest"
TINPACK_ZIP_SUFFIX = "x86_64-pc-windows-msvc.zip"
APP_ID = "jaon13.MetaPouch"
BYTES_PER_MIB = 1024 * 1024


def sha256_file(path: Path) -> str:
    """Compute lowercase SHA-256 hex digest of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(BYTES_PER_MIB), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run_cmd(cmd: Sequence[str], *, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    """Run a subprocess without a shell and fail loudly on non-zero exit."""
    print(f"+ {' '.join(cmd)}")
    proc = subprocess.run(cmd, cwd=cwd, text=True, capture_output=True, check=False)  # noqa: S603
    if proc.returncode != 0:
        if proc.stdout:
            print(proc.stdout, end="")
        if proc.stderr:
            print(proc.stderr, end="", file=sys.stderr)
        raise RuntimeError(f"Command failed (exit {proc.returncode}): {cmd[0]}")
    return proc


def read_workspace_version(cargo_toml: Path) -> str:
    """Extract [workspace.package] version from Cargo.toml."""
    text = cargo_toml.read_text(encoding="utf-8")
    in_section = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            in_section = stripped == "[workspace.package]"
            continue
        if in_section:
            match = re.match(r'^version\s*=\s*"(\d+\.\d+\.\d+)"', stripped)
            if match:
                return match.group(1)
    raise ValueError(f"Could not find [workspace.package] version in {cargo_toml}")


def normalize_version(raw: str | None, cargo_toml: Path) -> str:
    """Normalize explicit version string or derive from Cargo.toml."""
    candidate = raw.strip() if raw else read_workspace_version(cargo_toml)
    if candidate.startswith(("v", "V")):
        candidate = candidate[1:]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?", candidate):
        raise ValueError(f"Invalid version string: {raw!r}")
    return candidate


def png_to_ico(png_path: Path, ico_path: Path) -> None:
    """Wrap a 256x256 PNG inside a Vista+ PNG-in-ICO container."""
    png_bytes = png_path.read_bytes()
    header = struct.pack(
        "<HHHBBBBHHII",
        0,  # reserved
        1,  # type: icon
        1,  # count: 1 image
        0,  # width (0 == 256)
        0,  # height (0 == 256)
        0,  # color count
        0,  # reserved
        1,  # color planes
        32,  # bits per pixel
        len(png_bytes),
        22,  # offset = 6 + 16
    )
    ico_path.write_bytes(header + png_bytes)


def download_latest_tinpack(dest_dir: Path) -> tuple[Path, Path]:
    """Download the latest TinPack Windows portable ZIP from GitHub Releases."""
    req = urllib.request.Request(
        TINPACK_RELEASE_API,
        headers={
            "Accept": "application/vnd.github+json",
            "User-Agent": "metapouch-tinpack-builder",
        },
    )
    with urllib.request.urlopen(req, timeout=60) as resp:  # noqa: S310
        release = json.loads(resp.read().decode("utf-8"))

    assets = release.get("assets", [])
    asset = next(
        (a for a in assets if str(a.get("name", "")).endswith(TINPACK_ZIP_SUFFIX)),
        None,
    )
    if not asset:
        raise RuntimeError(f"No asset ending with {TINPACK_ZIP_SUFFIX!r} found in {TINPACK_RELEASE_API}")

    download_url = str(asset["browser_download_url"])
    if not download_url.startswith("https://"):
        raise RuntimeError(f"Refusing non-HTTPS TinPack download URL: {download_url}")

    zip_path = dest_dir / str(asset["name"])
    print(f"Downloading TinPack toolchain: {asset['name']}...")
    dl_req = urllib.request.Request(download_url, headers={"User-Agent": "metapouch-tinpack-builder"})
    with urllib.request.urlopen(dl_req, timeout=180) as resp, zip_path.open("wb") as out:  # noqa: S310
        shutil.copyfileobj(resp, out)

    extract_dir = dest_dir / "tinpack_bin"
    extract_dir.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(zip_path, "r") as zf:
        for member in zf.infolist():
            name = Path(member.filename).name
            if name in ("tinpack.exe", "tinpack-stub.exe"):
                target = extract_dir / name
                with zf.open(member) as src, target.open("wb") as dst:
                    shutil.copyfileobj(src, dst)

    tinpack_exe = extract_dir / "tinpack.exe"
    stub_exe = extract_dir / "tinpack-stub.exe"
    if not tinpack_exe.is_file() or not stub_exe.is_file():
        raise RuntimeError(f"Downloaded archive did not contain tinpack.exe and tinpack-stub.exe")
    return tinpack_exe, stub_exe


def resolve_tinpack_tools(
    repo_root: Path,
    tinpack_dir: Path | None,
    tmp_root: Path,
) -> tuple[Path, Path]:
    """Locate tinpack.exe and tinpack-stub.exe from flag, sibling repo, PATH, or GitHub Releases."""
    candidates: list[Path] = []
    if tinpack_dir is not None:
        candidates.append(tinpack_dir)
    else:
        candidates.append(repo_root.parent / "TinPack" / "target" / "release")

    for directory in candidates:
        tp = directory / "tinpack.exe"
        stub = directory / "tinpack-stub.exe"
        if tp.is_file() and stub.is_file():
            print(f"Using local TinPack toolchain from {directory}")
            return tp, stub
        if tinpack_dir is not None:
            raise FileNotFoundError(f"Missing tinpack.exe or tinpack-stub.exe in {directory}")

    which_tp = shutil.which("tinpack.exe") or shutil.which("tinpack")
    which_stub = shutil.which("tinpack-stub.exe") or shutil.which("tinpack-stub")
    if which_tp and which_stub:
        print(f"Using TinPack toolchain from PATH: {which_tp}")
        return Path(which_tp), Path(which_stub)

    return download_latest_tinpack(tmp_root)


def stage_payload(repo_root: Path, tmp_root: Path, gui_exe: Path, cli_exe: Path) -> None:
    """Copy binaries, docs, bundled fonts, and generated icons into TinPack staging directories."""
    payload_dir = tmp_root / "payload"
    fonts_dst = payload_dir / "Fonts"
    assets_dir = tmp_root / "assets"
    icons_tmp = tmp_root / "icons_tmp"
    for directory in (payload_dir, fonts_dst, assets_dir, icons_tmp):
        directory.mkdir(parents=True, exist_ok=True)

    shutil.copy2(gui_exe, payload_dir / "metapouch-gui.exe")
    shutil.copy2(cli_exe, payload_dir / "metapouch.exe")

    for doc in LEGAL_DOCS:
        src = repo_root / doc
        if not src.is_file():
            raise FileNotFoundError(f"Missing legal doc: {src}")
        shutil.copy2(src, payload_dir / doc)

    fonts_src = repo_root / "assets" / "fonts"
    for font in REQUIRED_FONTS:
        src = fonts_src / font
        if not src.is_file():
            raise FileNotFoundError(f"Missing bundled font: {src}")
        shutil.copy2(src, fonts_dst / font)

    run_cmd([str(gui_exe), "--export-icon-previews", str(icons_tmp)])
    app_png = icons_tmp / "metapouch_app_256.png"
    mpch_png = icons_tmp / "mpch_file_256.png"
    if not app_png.is_file() or not mpch_png.is_file():
        raise FileNotFoundError(f"Icon export missing expected PNGs in {icons_tmp}")

    png_to_ico(app_png, assets_dir / "metapouch_app.ico")
    png_to_ico(mpch_png, payload_dir / "mpch_file.ico")
    shutil.copy2(app_png, assets_dir / "metapouch_logo.png")


def build_installer(
    *,
    repo_root: Path,
    version: str,
    out_dir: Path,
    skip_build: bool,
    tinpack_dir: Path | None,
) -> Path:
    """Build and verify Meta-Pouch-<version>-x64-setup.exe using TinPack."""
    if not skip_build:
        run_cmd(["cargo", "build", "--release", "-p", "fastarc-cli", "-p", "fastarc-gui"], cwd=repo_root)

    gui_exe = repo_root / "target" / "release" / "metapouch-gui.exe"
    cli_exe = repo_root / "target" / "release" / "metapouch.exe"
    if not gui_exe.is_file():
        raise FileNotFoundError(f"Missing {gui_exe}")
    if not cli_exe.is_file():
        raise FileNotFoundError(f"Missing {cli_exe}")

    template_path = repo_root / "packaging" / "tinpack.toml"
    manifest_template = template_path.read_text(encoding="utf-8")
    manifest_text, count = re.subn(
        r'(?m)^version\s*=\s*"[^"]*"',
        f'version = "{version}"',
        manifest_template,
        count=1,
    )
    if count != 1:
        raise ValueError(f"Could not substitute version in {template_path}")

    out_dir.mkdir(parents=True, exist_ok=True)
    setup_path = out_dir / f"Meta-Pouch-{version}-x64-setup.exe"
    if setup_path.exists():
        setup_path.unlink()

    with tempfile.TemporaryDirectory(prefix="metapouch-tinpack-") as tmp:
        tmp_root = Path(tmp)
        tinpack_exe, stub_exe = resolve_tinpack_tools(repo_root, tinpack_dir, tmp_root)
        stage_payload(repo_root, tmp_root, gui_exe, cli_exe)

        manifest_path = tmp_root / "tinpack.toml"
        manifest_path.write_text(manifest_text, encoding="utf-8", newline="\n")

        run_cmd([str(tinpack_exe), "validate", "--manifest", str(manifest_path)])
        run_cmd(
            [
                str(tinpack_exe),
                "build",
                "--manifest",
                str(manifest_path),
                "--stub",
                str(stub_exe),
                "--out",
                str(setup_path),
                "--level",
                "19",
            ]
        )

        inspect_proc = run_cmd([str(tinpack_exe), "inspect", str(setup_path), "--json"])
        info = json.loads(inspect_proc.stdout)
        if info.get("app_id") != APP_ID or info.get("version") != version:
            raise RuntimeError(f"Unexpected tinpack inspect output: {info}")

    size_mib = setup_path.stat().st_size / BYTES_PER_MIB
    print("")
    print("SUCCESS:")
    print(f"  {setup_path.name} ({size_mib:,.2f} MiB / {setup_path.stat().st_size} bytes)")
    print(f"    SHA-256: {sha256_file(setup_path)}")
    return setup_path


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    """Parse CLI arguments."""
    parser = argparse.ArgumentParser(description="Build TinPack Setup.exe installer for Meta-Pouch.")
    parser.add_argument("--version", help="Release version or tag (default: Cargo.toml workspace version)")
    parser.add_argument("--skip-build", action="store_true", help="Reuse existing target/release binaries")
    parser.add_argument("--out-dir", default="dist", help="Output directory (default: dist)")
    parser.add_argument(
        "--tinpack-dir",
        type=Path,
        help="Optional directory containing tinpack.exe and tinpack-stub.exe",
    )
    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entry point."""
    args = parse_args(argv)
    repo_root = Path(__file__).resolve().parent.parent.parent
    out_dir = Path(args.out_dir)
    if not out_dir.is_absolute():
        out_dir = repo_root / out_dir

    try:
        version = normalize_version(args.version, repo_root / "Cargo.toml")
        build_installer(
            repo_root=repo_root,
            version=version,
            out_dir=out_dir,
            skip_build=args.skip_build,
            tinpack_dir=args.tinpack_dir,
        )
    except (FileNotFoundError, RuntimeError, ValueError, OSError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
