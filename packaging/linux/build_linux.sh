#!/usr/bin/env bash
set -euo pipefail

APP_ID="io.github.jaon13.MetaPouch"
MIME_NAME="metapouch.xml"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
DIST_DIR="${REPO_ROOT}/dist/linux"

SKIP_BUILD=0
VERSION=""

usage() {
  cat <<'EOF'
Usage: build_linux.sh [--skip-build] [--version <ver>]

Options:
  --skip-build       Skip 'cargo build --release -p fastarc-cli -p fastarc-gui'
  --version <ver>    Override package version (default: [workspace.package] version in Cargo.toml)
  -h, --help         Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --version)
      if [[ $# -lt 2 ]]; then
        echo "error: --version requires an argument" >&2
        exit 1
      fi
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ -z "${VERSION}" ]]; then
  VERSION="$(awk '
    /^\[workspace\.package\]$/ { in_sec = 1; next }
    /^\[/ { in_sec = 0 }
    in_sec && $0 ~ /^[[:space:]]*version[[:space:]]*=/ {
      sub(/^[^=]*=[[:space:]]*"/, "")
      sub(/".*$/, "")
      gsub(/\r/, "")
      print
      exit
    }
  ' "${REPO_ROOT}/Cargo.toml")"
fi

if [[ -z "${VERSION}" ]]; then
  echo "error: failed to determine version from Cargo.toml" >&2
  exit 1
fi

RAW_ARCH="$(uname -m)"
case "${RAW_ARCH}" in
  x86_64|amd64)
    ARCH="x86_64"
    DEB_ARCH="amd64"
    ;;
  aarch64|arm64)
    ARCH="aarch64"
    DEB_ARCH="arm64"
    ;;
  *)
    echo "error: unsupported architecture: ${RAW_ARCH}" >&2
    exit 1
    ;;
esac

if [[ "${SKIP_BUILD}" -eq 0 ]]; then
  echo "==> Building release binaries (fastarc-cli, fastarc-gui)..."
  (cd "${REPO_ROOT}" && cargo build --release -p fastarc-cli -p fastarc-gui)
fi

BIN_DIR="${REPO_ROOT}/target/release"
for bin in metapouch metapouch-gui; do
  if [[ ! -x "${BIN_DIR}/${bin}" ]]; then
    echo "error: missing executable ${BIN_DIR}/${bin}" >&2
    exit 1
  fi
done

WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT

echo "==> Exporting hicolor PNG icons..."
mkdir -p "${WORK}/icons_out"
"${BIN_DIR}/metapouch-gui" --export-linux-icons "${WORK}/icons_out"

if [[ ! -d "${WORK}/icons_out/hicolor" ]]; then
  echo "error: expected ${WORK}/icons_out/hicolor directory from --export-linux-icons" >&2
  exit 1
fi

mkdir -p "${DIST_DIR}"

stage_usr_tree() {
  local target_usr="$1"
  local doc_dir="$2"

  install -Dm755 "${BIN_DIR}/metapouch" "${target_usr}/bin/metapouch"
  install -Dm755 "${BIN_DIR}/metapouch-gui" "${target_usr}/bin/metapouch-gui"

  install -d "${target_usr}/share/metapouch/fonts"
  if [[ -d "${REPO_ROOT}/assets/fonts" ]]; then
    shopt -s nullglob
    local fonts=("${REPO_ROOT}/assets/fonts/"*.ttf)
    shopt -u nullglob
    if [[ ${#fonts[@]} -gt 0 ]]; then
      install -m644 "${fonts[@]}" "${target_usr}/share/metapouch/fonts/"
    fi
  fi

  install -Dm644 "${SCRIPT_DIR}/${APP_ID}.desktop" \
    "${target_usr}/share/applications/${APP_ID}.desktop"
  install -Dm644 "${SCRIPT_DIR}/${APP_ID}.metainfo.xml" \
    "${target_usr}/share/metainfo/${APP_ID}.metainfo.xml"
  install -Dm644 "${SCRIPT_DIR}/metapouch-mime.xml" \
    "${target_usr}/share/mime/packages/${MIME_NAME}"

  install -d "${target_usr}/share/icons/hicolor"
  cp -a "${WORK}/icons_out/hicolor/." "${target_usr}/share/icons/hicolor/"

  install -Dm644 "${REPO_ROOT}/LICENSE-COMMERCIAL.md" "${doc_dir}/LICENSE-COMMERCIAL.md"
  install -Dm644 "${REPO_ROOT}/PRIVACY.md" "${doc_dir}/PRIVACY.md"
  install -Dm644 "${REPO_ROOT}/THIRD_PARTY_NOTICES.txt" "${doc_dir}/THIRD_PARTY_NOTICES.txt"
}

# 1. Portable tar.gz (flat root so Snap 'plugin: dump' and Flatpak 'strip-components: 0' match)
echo "==> Building portable tarball..."
TAR_STAGE="${WORK}/tar_stage"
mkdir -p "${TAR_STAGE}"
stage_usr_tree "${TAR_STAGE}" "${TAR_STAGE}"

cat > "${TAR_STAGE}/install-user.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX_BIN="${HOME}/.local/bin"
DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}"
APP_ID="io.github.jaon13.MetaPouch"

install -Dm755 "${SCRIPT_DIR}/bin/metapouch" "${PREFIX_BIN}/metapouch"
install -Dm755 "${SCRIPT_DIR}/bin/metapouch-gui" "${PREFIX_BIN}/metapouch-gui"

install -d "${DATA_DIR}/metapouch/fonts"
if [[ -d "${SCRIPT_DIR}/share/metapouch/fonts" ]]; then
  cp -a "${SCRIPT_DIR}/share/metapouch/fonts/." "${DATA_DIR}/metapouch/fonts/"
fi

install -Dm644 "${SCRIPT_DIR}/share/metainfo/${APP_ID}.metainfo.xml" \
  "${DATA_DIR}/metainfo/${APP_ID}.metainfo.xml"
install -Dm644 "${SCRIPT_DIR}/share/mime/packages/metapouch.xml" \
  "${DATA_DIR}/mime/packages/metapouch.xml"

install -d "${DATA_DIR}/icons/hicolor"
cp -a "${SCRIPT_DIR}/share/icons/hicolor/." "${DATA_DIR}/icons/hicolor/"

install -d "${DATA_DIR}/applications"
sed "s|^Exec=metapouch-gui |Exec=${PREFIX_BIN}/metapouch-gui |" \
  "${SCRIPT_DIR}/share/applications/${APP_ID}.desktop" \
  > "${DATA_DIR}/applications/${APP_ID}.desktop"
chmod 0644 "${DATA_DIR}/applications/${APP_ID}.desktop"

if command -v update-mime-database >/dev/null 2>&1; then
  update-mime-database "${DATA_DIR}/mime" || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${DATA_DIR}/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${DATA_DIR}/icons/hicolor" || true
fi

echo "Installed Meta-Pouch to ${PREFIX_BIN} and ${DATA_DIR}."
EOF
chmod 0755 "${TAR_STAGE}/install-user.sh"

TAR_OUT="${DIST_DIR}/Meta-Pouch-${VERSION}-linux-${ARCH}.tar.gz"
tar -C "${TAR_STAGE}" -czf "${TAR_OUT}" .
echo "    Created ${TAR_OUT}"

# 2. Debian package (.deb)
if command -v dpkg-deb >/dev/null 2>&1; then
  echo "==> Building Debian package..."
  DEB_STAGE="${WORK}/deb_stage"
  mkdir -p "${DEB_STAGE}/DEBIAN"
  stage_usr_tree "${DEB_STAGE}/usr" "${DEB_STAGE}/usr/share/doc/meta-pouch"

  INSTALLED_KB="$(du -sk "${DEB_STAGE}/usr" | awk '{print $1}')"
  cat > "${DEB_STAGE}/DEBIAN/control" <<EOF
Package: meta-pouch
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_KB}
Maintainer: Kim Jae-eon <jaon13@users.noreply.github.com>
Homepage: https://github.com/jaon13/MetaPouch-Public
Depends: libc6 (>= 2.35), libgcc-s1, libgtk-3-0t64 | libgtk-3-0, libglib2.0-0t64 | libglib2.0-0, libxkbcommon0, libwayland-client0, libegl1, libgl1, libx11-6, curl
Recommends: shared-mime-info, desktop-file-utils, xdg-utils, libglib2.0-bin
Description: Fast, local-first archive manager and encryptor
 Meta-Pouch supports MPCH, ZIP, 7z, TAR, GZIP, BZIP2, XZ, ZSTD, RAR, ISO,
 CAB, LZH, AR, and DEB archives with strong local encryption and BLAKE3
 integrity verification. Free for personal, student, non-profit, enterprise,
 and government use with zero third-party ad SDKs or telemetry.
EOF
  chmod 0644 "${DEB_STAGE}/DEBIAN/control"

  cat > "${DEB_STAGE}/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-mime-database >/dev/null 2>&1; then
  update-mime-database /usr/share/mime || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi
exit 0
EOF
  chmod 0755 "${DEB_STAGE}/DEBIAN/postinst"

  cat > "${DEB_STAGE}/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if command -v update-mime-database >/dev/null 2>&1; then
  update-mime-database /usr/share/mime || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi
exit 0
EOF
  chmod 0755 "${DEB_STAGE}/DEBIAN/postrm"

  DEB_OUT="${DIST_DIR}/meta-pouch_${VERSION}_${DEB_ARCH}.deb"
  dpkg-deb --build --root-owner-group "${DEB_STAGE}" "${DEB_OUT}"
  echo "    Created ${DEB_OUT}"
else
  echo "==> Skipping .deb build (dpkg-deb not found)"
fi

# 3. AppImage
if command -v appimagetool >/dev/null 2>&1; then
  echo "==> Building AppImage..."
  APPDIR="${WORK}/AppDir"
  mkdir -p "${APPDIR}/usr"
  stage_usr_tree "${APPDIR}/usr" "${APPDIR}/usr/share/doc/meta-pouch"

  install -Dm644 "${SCRIPT_DIR}/${APP_ID}.desktop" "${APPDIR}/${APP_ID}.desktop"
  install -Dm644 "${APPDIR}/usr/share/icons/hicolor/256x256/apps/${APP_ID}.png" \
    "${APPDIR}/${APP_ID}.png"
  ln -sf "${APP_ID}.png" "${APPDIR}/.DirIcon"

  cat > "${APPDIR}/AppRun" <<'EOF'
#!/bin/sh
set -eu
APPDIR="$(dirname "$(readlink -f "$0")")"
export XDG_DATA_DIRS="${APPDIR}/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
exec "${APPDIR}/usr/bin/metapouch-gui" "$@"
EOF
  chmod 0755 "${APPDIR}/AppRun"

  APPIMAGE_OUT="${DIST_DIR}/Meta-Pouch-${VERSION}-${ARCH}.AppImage"
  ARCH="${ARCH}" APPIMAGE_EXTRACT_AND_RUN="${APPIMAGE_EXTRACT_AND_RUN:-1}" \
    appimagetool "${APPDIR}" "${APPIMAGE_OUT}"
  echo "    Created ${APPIMAGE_OUT}"
else
  echo "==> Skipping AppImage build (appimagetool not found)"
fi

# 4. SHA-256 checksums
echo "==> Generating SHA256SUMS.txt..."
(
  cd "${DIST_DIR}"
  shopt -s nullglob
  artifacts=(
    "Meta-Pouch-${VERSION}-linux-${ARCH}.tar.gz"
    "meta-pouch_${VERSION}_${DEB_ARCH}.deb"
    "Meta-Pouch-${VERSION}-${ARCH}.AppImage"
  )
  existing=()
  for f in "${artifacts[@]}"; do
    if [[ -f "${f}" ]]; then
      existing+=("${f}")
    fi
  done
  if [[ ${#existing[@]} -eq 0 ]]; then
    echo "error: no release artifacts produced in ${DIST_DIR}" >&2
    exit 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -- "${existing[@]}" > SHA256SUMS.txt
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 -- "${existing[@]}" > SHA256SUMS.txt
  else
    echo "error: neither sha256sum nor shasum found" >&2
    exit 1
  fi
)
cat "${DIST_DIR}/SHA256SUMS.txt"
