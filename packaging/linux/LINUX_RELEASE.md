# Meta-Pouch Linux Release Guide (배포 가이드)

소스 저장소(`jaon13/MetaPouch`)는 **비공개(Private)**로 유지하고, 배포 바이너리와 이슈·안내 문서는 공개 저장소(`jaon13/MetaPouch-Public`) Releases를 통해 제공합니다.

---

## 1. GitHub Actions Linux 빌드 (CI Build)

워크플로우: [`.github/workflows/linux-release.yml`](../../.github/workflows/linux-release.yml)

- **자동 실행**: `v*` 태그 푸시 시 (`git tag v0.1.0 && git push origin v0.1.0`)
- **수동 실행**: GitHub Actions 탭 → **Linux Release** → **Run workflow**
- **검증 항목**: `cargo fmt`, `cargo clippy -D warnings`, `cargo test`, `cargo deny check licenses advisories`, `desktop-file-validate`, `appstreamcli validate --no-net`, `xmllint`, `metapouch-gui --self-test`, `dpkg-deb --info`
- **산출물 아티팩트**: `MetaPouch-linux-x86_64` (`dist/linux/`)
  - `Meta-Pouch-<version>-linux-x86_64.tar.gz` (포터블 + `install-user.sh`)
  - `meta-pouch_<version>_amd64.deb` (Ubuntu / Debian)
  - `Meta-Pouch-<version>-x86_64.AppImage` (범용 실행 파일)
  - `SHA256SUMS.txt`

### 로컬 빌드 (Ubuntu / Debian)

```bash
chmod +x packaging/linux/build_linux.sh
bash packaging/linux/build_linux.sh
# 이미 cargo build --release 완료 시:
bash packaging/linux/build_linux.sh --skip-build --version 0.1.0
```

---

## 2. `jaon13/MetaPouch-Public` Releases 게시 (Publish Binaries)

Actions에서 내려받은 `dist/linux/` 파일들을 공개 저장소 Release에 업로드합니다. (소스 코드는 비공개 유지)

```bash
gh release create v0.1.0 \
  --repo jaon13/MetaPouch-Public \
  --title "Meta-Pouch v0.1.0" \
  --notes "Meta-Pouch Linux release (tar.gz, deb, AppImage, SHA256SUMS.txt)" \
  dist/linux/Meta-Pouch-0.1.0-linux-x86_64.tar.gz \
  dist/linux/meta-pouch_0.1.0_amd64.deb \
  dist/linux/Meta-Pouch-0.1.0-x86_64.AppImage \
  dist/linux/SHA256SUMS.txt
```

게시 후 `SHA256SUMS.txt`의 `tar.gz` SHA-256 해시를 기록해 Flathub 매니페스트에 반영합니다.

---

## 3. Snap Store 게시 (Snapcraft)

매니페스트: [`packaging/linux/snap/snapcraft.yaml`](snap/snapcraft.yaml)

1. `version`과 `parts.metapouch.source` URL을 새 릴리즈 태그에 맞춥니다.
2. 필요 시 아이콘을 로컬로 확인합니다 (`metapouch-gui --export-linux-icons <dir>` 또는 릴리즈 `tar.gz` 내부 `share/icons/hicolor/256x256/apps/io.github.jaon13.MetaPouch.png`).
3. 로그인 → 빌드 → 업로드:

```bash
cd packaging/linux
snapcraft login
snapcraft pack
snapcraft upload --release=stable meta-pouch_0.1.0_amd64.snap
```

---

## 4. Flathub PR 제출 (Flatpak)

매니페스트: [`packaging/linux/flatpak/io.github.jaon13.MetaPouch.yml`](flatpak/io.github.jaon13.MetaPouch.yml)

1. `sources[0].url`을 `https://github.com/jaon13/MetaPouch-Public/releases/download/v<ver>/Meta-Pouch-<ver>-linux-x86_64.tar.gz`로 갱신합니다.
2. `sources[0].sha256` 자리표시자(`0000...`, `# UPDATE_FROM_SHA256SUMS_TXT`)를 `SHA256SUMS.txt`의 실제 해시로 교체합니다.
3. 로컬 빌드 및 테스트:

```bash
flatpak-builder --force-clean --user --install-deps-from=flathub \
  build-dir packaging/linux/flatpak/io.github.jaon13.MetaPouch.yml
flatpak-builder --run build-dir \
  packaging/linux/flatpak/io.github.jaon13.MetaPouch.yml metapouch-gui --self-test
```

4. `flathub/flathub` 저장소를 포크한 뒤 `io.github.jaon13.MetaPouch` 브랜치에 매니페스트를 추가하고 PR을 생성합니다.
   - `LICENSE-COMMERCIAL.md` 기반 독점 프리웨어(`LicenseRef-proprietary`)이며 `jaon13/MetaPouch-Public` Releases의 공식 바이너리를 재배포하는 구조임을 PR 설명에 명시합니다.

---

## English Summary

1. **Build**: Trigger `.github/workflows/linux-release.yml` via `workflow_dispatch` or a `v*` tag to produce `.tar.gz`, `.deb`, `.AppImage`, and `SHA256SUMS.txt`.
2. **Publish**: Upload only the compiled release artifacts to `https://github.com/jaon13/MetaPouch-Public/releases` while keeping `jaon13/MetaPouch` private.
3. **Snap Store**: Update `packaging/linux/snap/snapcraft.yaml` if version changes, then run `snapcraft login`, `snapcraft pack`, and `snapcraft upload --release=stable meta-pouch_<version>_amd64.snap`.
4. **Flathub**: Replace the placeholder `sha256` in `packaging/linux/flatpak/io.github.jaon13.MetaPouch.yml` using `SHA256SUMS.txt`, test with `flatpak-builder`, and submit a PR to `flathub/flathub`.
