#!/usr/bin/env python3
"""Bump and synchronize Meta-Pouch version metadata across workspace manifests."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import sys
from collections.abc import Sequence
from pathlib import Path

WORKSPACE_CRATES: frozenset[str] = frozenset(
    {
        "fastarc-core",
        "fastarc-cli",
        "fastarc-bench",
        "fastarc-gui",
    }
)
SEMVER_RE = re.compile(r"^(\d+)\.(\d+)\.(\d+)$")


def parse_semver(raw: str) -> tuple[int, int, int]:
    """Parse strict X.Y.Z semver string."""
    cleaned = raw.strip().lstrip("vV")
    match = SEMVER_RE.fullmatch(cleaned)
    if not match:
        raise ValueError(f"Expected X.Y.Z semver, got {raw!r}")
    return int(match.group(1)), int(match.group(2)), int(match.group(3))


def compute_next_version(current: str, bump: str, explicit: str | None) -> str:
    """Resolve target version from bump mode or explicit override."""
    if explicit and explicit.strip():
        major, minor, patch = parse_semver(explicit)
        return f"{major}.{minor}.{patch}"

    major, minor, patch = parse_semver(current)
    if bump == "none":
        return f"{major}.{minor}.{patch}"
    if bump == "patch":
        return f"{major}.{minor}.{patch + 1}"
    if bump == "minor":
        return f"{major}.{minor + 1}.0"
    if bump == "major":
        return f"{major + 1}.0.0"
    raise ValueError(f"Unsupported bump mode: {bump!r}")


def read_cargo_version(cargo_toml: Path) -> str:
    """Read [workspace.package] version from Cargo.toml."""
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


def update_cargo_toml(path: Path, new_version: str) -> None:
    """Update [workspace.package] version in Cargo.toml."""
    lines = path.read_text(encoding="utf-8").splitlines(keepends=True)
    in_section = False
    updated = False
    out: list[str] = []
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            in_section = stripped == "[workspace.package]"
            out.append(line)
            continue
        if in_section and not updated and re.match(r'^version\s*=\s*"[^"]+"', stripped):
            out.append(re.sub(r'"[^"]+"', f'"{new_version}"', line, count=1))
            updated = True
        else:
            out.append(line)
    if not updated:
        raise ValueError(f"Failed to update [workspace.package] version in {path}")
    path.write_text("".join(out), encoding="utf-8")


def update_cargo_lock(path: Path, new_version: str) -> int:
    """Update version only for local workspace crates (no source field) in Cargo.lock."""
    if not path.is_file():
        return 0

    text = path.read_text(encoding="utf-8")
    newline = "\r\n" if "\r\n" in text else "\n"
    blocks = re.split(r"(?m)(?=^\[\[package\]\]\s*$)", text)
    updated_count = 0
    new_blocks: list[str] = []

    for block in blocks:
        if not block.startswith("[[package]]"):
            new_blocks.append(block)
            continue
        name_match = re.search(r'(?m)^name\s*=\s*"([^"]+)"\s*$', block)
        has_source = re.search(r"(?m)^source\s*=", block) is not None
        if name_match and name_match.group(1) in WORKSPACE_CRATES and not has_source:
            replaced, count = re.subn(
                r'(?m)^(version\s*=\s*)"[^"]+"',
                rf'\1"{new_version}"',
                block,
                count=1,
            )
            if count != 1:
                raise ValueError(f"Failed to update version for crate {name_match.group(1)} in {path}")
            updated_count += 1
            new_blocks.append(replaced)
        else:
            new_blocks.append(block)

    result = "".join(new_blocks)
    if newline == "\r\n":
        result = result.replace("\r\n", "\n").replace("\n", "\r\n")
    path.write_text(result, encoding="utf-8")
    return updated_count


def update_feed_json(path: Path, new_version: str) -> None:
    """Update latest_version inside feed/metapouch_feed.json while preserving ads."""
    data = json.loads(path.read_text(encoding="utf-8"))
    data["latest_version"] = new_version
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def update_tinpack_manifest(path: Path, new_version: str) -> None:
    """Update [app] version inside packaging/tinpack.toml."""
    if not path.is_file():
        return
    text = path.read_text(encoding="utf-8")
    updated, count = re.subn(
        r'(?m)^(version\s*=\s*)"[^"]+"',
        rf'\1"{new_version}"',
        text,
        count=1,
    )
    if count != 1:
        raise ValueError(f"Failed to update version in {path}")
    path.write_text(updated, encoding="utf-8")


def update_snapcraft(path: Path, new_version: str) -> None:
    """Update version and tarball source URL in snapcraft.yaml."""
    if not path.is_file():
        return
    text = path.read_text(encoding="utf-8")
    text, v_count = re.subn(
        r"(?m)^(version:\s*)'[^']+'",
        rf"\1'{new_version}'",
        text,
        count=1,
    )
    if v_count != 1:
        raise ValueError(f"Failed to update version in {path}")
    tarball_url = (
        f"https://github.com/jaon13/MetaPouch-Public/releases/download/"
        f"v{new_version}/Meta-Pouch-{new_version}-linux-x86_64.tar.gz"
    )
    text, s_count = re.subn(
        r"(?m)^(\s*source:\s*)https://github\.com/jaon13/MetaPouch-Public/releases/download/v[^/]+/Meta-Pouch-[^/]+-linux-x86_64\.tar\.gz",
        rf"\1{tarball_url}",
        text,
        count=1,
    )
    if s_count != 1:
        raise ValueError(f"Failed to update source URL in {path}")
    path.write_text(text, encoding="utf-8")


def update_flatpak(path: Path, new_version: str) -> None:
    """Update release tarball URL in Flatpak manifest."""
    if not path.is_file():
        return
    text = path.read_text(encoding="utf-8")
    tarball_url = (
        f"https://github.com/jaon13/MetaPouch-Public/releases/download/"
        f"v{new_version}/Meta-Pouch-{new_version}-linux-x86_64.tar.gz"
    )
    updated, count = re.subn(
        r"(?m)^(\s*url:\s*)https://github\.com/jaon13/MetaPouch-Public/releases/download/v[^/]+/Meta-Pouch-[^/]+-linux-x86_64\.tar\.gz",
        rf"\1{tarball_url}",
        text,
        count=1,
    )
    if count != 1:
        raise ValueError(f"Failed to update archive URL in {path}")
    path.write_text(updated, encoding="utf-8")


def update_metainfo(path: Path, new_version: str, release_date: str) -> None:
    """Prepend a <release> entry inside AppStream metainfo XML if not already listed."""
    if not path.is_file():
        return
    text = path.read_text(encoding="utf-8")
    if re.search(rf'<release\s+version="{re.escape(new_version)}"', text):
        return
    entry = f'    <release version="{new_version}" date="{release_date}" />\n'
    updated, count = re.subn(
        r"(?m)^([ \t]*<releases>\r?\n)",
        rf"\1{entry}",
        text,
        count=1,
    )
    if count != 1:
        raise ValueError(f"Failed to locate <releases> block in {path}")
    path.write_text(updated, encoding="utf-8")


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    """Parse CLI arguments."""
    parser = argparse.ArgumentParser(description="Bump Meta-Pouch version metadata.")
    parser.add_argument(
        "--bump",
        choices=("patch", "minor", "major", "none"),
        default="patch",
        help="Semver component to increment (default: patch)",
    )
    parser.add_argument("--version", help="Explicit target X.Y.Z version (overrides --bump)")
    parser.add_argument("--print-only", action="store_true", help="Print resolved version without writing files")
    parser.add_argument(
        "--date",
        default=dt.datetime.now(dt.UTC).strftime("%Y-%m-%d"),
        help="Release date YYYY-MM-DD for AppStream metainfo (default: today UTC)",
    )
    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entry point."""
    args = parse_args(argv)
    repo_root = Path(__file__).resolve().parent.parent
    cargo_toml = repo_root / "Cargo.toml"

    try:
        current = read_cargo_version(cargo_toml)
        target = compute_next_version(current, args.bump, args.version)
        if not args.print_only:
            update_cargo_toml(cargo_toml, target)
            update_cargo_lock(repo_root / "Cargo.lock", target)
            update_feed_json(repo_root / "feed" / "metapouch_feed.json", target)
            update_tinpack_manifest(repo_root / "packaging" / "tinpack.toml", target)
            update_snapcraft(repo_root / "packaging" / "linux" / "snap" / "snapcraft.yaml", target)
            update_flatpak(repo_root / "packaging" / "linux" / "flatpak" / "io.github.jaon13.MetaPouch.yml", target)
            update_metainfo(
                repo_root / "packaging" / "linux" / "io.github.jaon13.MetaPouch.metainfo.xml",
                target,
                args.date,
            )
    except (FileNotFoundError, ValueError, OSError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    print(target)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
