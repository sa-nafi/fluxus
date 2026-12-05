# Packaging & Release Guide

This document covers Fluxus Linux packaging, runtime dependencies, checksum verification, install/upgrade/uninstall steps, XDG storage behavior, why Flatpak and Snap are unsupported, and the automated GitHub Actions release pipeline.

---

## Bundle Targets & Artifact Sizes

`npm run tauri build` produces three Linux release bundles (`x86_64` / `amd64`), with `bundleMediaFramework: false` on AppImage to avoid bundling unused GStreamer media plugins:

| Format | Filename (`v0.1.0`) | Measured Size | Target Distros |
| --- | --- | --- | --- |
| Debian package | `Fluxus_0.1.0_amd64.deb` | **5.78 MiB** | Ubuntu, Debian, Linux Mint, Pop!\_OS |
| RPM package | `Fluxus-0.1.0-1.x86_64.rpm` | **5.78 MiB** | Fedora, RHEL, openSUSE |
| AppImage | `Fluxus_0.1.0_amd64.AppImage` | **82.40 MiB** | Portable across Linux distributions |

### Runtime Dependencies

- **`.deb` (`Depends`):** `libayatana-appindicator3-1`, `libwebkit2gtk-4.1-0`, `libgtk-3-0`
- **`.rpm` (`Requires`):** `webkit2gtk4.1`, `gtk3`, `libayatana-appindicator-gtk3`
- **`.AppImage`:** Bundles WebKitGTK and GTK libraries; requires FUSE (`libfuse2` / `fuse3`) or `--appimage-extract-and-run`.

### Desktop Entry & Icon Assets

- Desktop entry template: [src-tauri/templates/fluxus.desktop](../src-tauri/templates/fluxus.desktop)
  - `Name=Fluxus`
  - `Comment=Lightweight Linux network activity monitor`
  - `Categories=Network;System;Monitor;`
  - `StartupWMClass=fluxus` (matches `/usr/bin/fluxus` so docks/taskbars group windows under the launcher icon)
- App icon source: [src-tauri/icons/logo.svg](../src-tauri/icons/logo.svg) and [src-tauri/icons/icon-1024.png](../src-tauri/icons/icon-1024.png). Regenerate all icon sizes after replacing the source image with:
  ```bash
  npm run tauri icon -- src-tauri/icons/icon-1024.png
  ```

---

## Verifying Checksums

Every GitHub Release includes a `SHA256SUMS` file alongside the `.deb`, `.rpm`, and `.AppImage` assets. Download `SHA256SUMS` and your chosen package into the same directory, then verify:

```bash
sha256sum -c --ignore-missing SHA256SUMS
```

---

## Fresh-Machine Install, Upgrade & Uninstall

### Debian / Ubuntu (`.deb`)

```bash
# Install (resolves WebKitGTK 4.1 & Ayatana AppIndicator dependencies)
sudo apt-get update
sudo apt-get install -y ./Fluxus_0.1.0_amd64.deb

# Launch (unprivileged, no root required)
fluxus

# Upgrade from a previous .deb (preserves ~/.local/share/com.fluxus.app and ~/.config/com.fluxus.app)
sudo apt-get install -y ./Fluxus_0.2.0_amd64.deb

# Uninstall package (preserves user usage history and settings)
sudo apt-get remove -y fluxus
```

### Fedora / RHEL (`.rpm`)

```bash
# Install
sudo dnf install -y ./Fluxus-0.1.0-1.x86_64.rpm

# Launch
fluxus

# Upgrade
sudo dnf upgrade -y ./Fluxus-0.2.0-1.x86_64.rpm

# Uninstall (preserves user data)
sudo dnf remove -y fluxus
```

### Portable AppImage (`.AppImage`)

```bash
chmod +x Fluxus_0.1.0_amd64.AppImage
./Fluxus_0.1.0_amd64.AppImage
```

To remove the AppImage, delete the `.AppImage` file.

---

## Unprivileged Execution & XDG Directories

Fluxus runs completely unprivileged (no `root`, `sudo`, or `setcap` required) and only writes inside standard XDG directories:

- **Usage database (`fluxus.db`):** `$XDG_DATA_HOME/com.fluxus.app/` (default `~/.local/share/com.fluxus.app/`)
- **Settings (`settings.json`):** `$XDG_CONFIG_HOME/com.fluxus.app/` (default `~/.config/com.fluxus.app/`)
- **WebKitGTK cache:** `$XDG_CACHE_HOME/com.fluxus.app/` (default `~/.cache/com.fluxus.app/`)

Uninstalling the `.deb` or `.rpm` package does **not** delete your usage history or settings. To remove all local Fluxus data:

```bash
rm -rf ~/.local/share/com.fluxus.app ~/.config/com.fluxus.app ~/.cache/com.fluxus.app
```

---

## Why Flatpak and Snap Are Unsupported

Fluxus requires direct visibility into host-level kernel diagnostics to attribute TCP bandwidth to running applications and inspect live sockets:

1. **`/proc/<pid>/fd`, `/proc/<pid>/exe`, `/proc/<pid>/cmdline`:** Flatpak and Snap run applications inside separate mount and PID namespaces, hiding host processes and their socket file descriptors.
2. **`NETLINK_SOCK_DIAG`:** Confined sandboxes restrict netlink socket diagnostics across host network namespaces.

Because per-app attribution and the Connection Inspector are core features of Fluxus, Flatpak and Snap are intentionally out of scope.

---

## Verification Results

### Local Build & Package Inspection

| Check | Status | Notes |
| --- | --- | --- |
| `npm run tauri build` (`.deb`, `.rpm`, `.AppImage`) | **Passed** | Built all 3 bundles (`5.78 MiB`, `5.78 MiB`, `82.40 MiB`) |
| `dpkg-deb -I` / `dpkg-deb -c` | **Passed** | Verified `Depends: libayatana-appindicator3-1, libwebkit2gtk-4.1-0, libgtk-3-0`, `/usr/bin/fluxus`, icons, and `/usr/share/applications/Fluxus.desktop` |
| `.desktop` fields | **Passed** | `Categories=Network;System;Monitor;`, `StartupWMClass=fluxus`, `Name=Fluxus` |
| `sha256sum -c SHA256SUMS` | **Passed** | Verified locally across all 3 artifacts |
| Clean Ubuntu container install / upgrade / uninstall (`Xvfb`) | **Not run locally** | `docker`, `podman`, and `xvfb-run` are not installed on the build host; run the verification commands below in a clean container |
| AppImage on a second distro (e.g., Fedora) | **Not run locally** | Test `./Fluxus_0.1.0_amd64.AppImage` on a non-Ubuntu distro |

### Container Verification Commands (Clean Ubuntu + Xvfb)

```bash
docker run --rm -it -v "$PWD/src-tauri/target/release/bundle/deb:/pkgs:ro" ubuntu:22.04 bash -lc '
  apt-get update && apt-get install -y xvfb dbus-x11 /pkgs/Fluxus_0.1.0_amd64.deb
  useradd -m tester
  su - tester -c "xvfb-run -a timeout 5s fluxus || true"
  ls -la /home/tester/.local/share/com.fluxus.app /home/tester/.config/com.fluxus.app
  apt-get remove -y fluxus
  ls -la /home/tester/.local/share/com.fluxus.app
'
```

---

## Versioning & Automated Releases

### Version Consistency

Versions must match across `package.json`, `src-tauri/tauri.conf.json`, and `src-tauri/Cargo.toml`:

```bash
# Check consistency (runs in CI)
npm run version:check

# Bump all three files to x.y.z
npm run version:bump -- 0.2.0
npm install --package-lock-only
cargo check --manifest-path src-tauri/Cargo.toml
```

### GitHub Actions Release Workflow

[.github/workflows/release.yml](../.github/workflows/release.yml) runs on `ubuntu-22.04` (older glibc for broader Linux compatibility) whenever a tag matching `v*.*.*` is pushed (or via `workflow_dispatch`):

1. **`test` job:** runs `npm run version:check`, verifies the Git tag matches `package.json`, and runs `lint`, `typecheck`, `vitest`, `build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.
2. **`release` job (`needs: test`):** builds `.deb`, `.rpm`, and `.AppImage`, generates `SHA256SUMS` (and verifies `sha256sum -c SHA256SUMS`), extracts the matching section from `CHANGELOG.md`, and creates a **draft** GitHub Release with `GITHUB_TOKEN` (no extra secrets required).

### Adding Optional Signing Later

To sign `SHA256SUMS` (or `.deb`/`.rpm` packages) in the future:
1. Store `GPG_PRIVATE_KEY` and `GPG_PASSPHRASE` as GitHub repository secrets.
2. Import the key in the `release` job and run `gpg --batch --yes --armor --detach-sign -o release-assets/SHA256SUMS.asc release-assets/SHA256SUMS`.
3. Attach `release-assets/SHA256SUMS.asc` in `softprops/action-gh-release`.
