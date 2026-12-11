# Building Goosecoin From Source

Goosecoin includes native-first, cross-platform build scripts at the repository root (`build.sh` for Linux, macOS, and Git Bash on Windows, plus `build.cmd` for Windows Command Prompt and PowerShell).

Both scripts build release binaries with:
- `--locked` (exact `node/Cargo.lock` dependencies)
- vendored submodule verification (`node/vendor/check-pins.sh`)
- portable RandomX (`ARCH=default`, runtime CPU detection)
- reproducible path remapping (`--remap-path-prefix`)
- self-updates disabled (`GOOSE_UPDATES` unset) so user-compiled builds are never overwritten

Outputs are written under `outputs/<Platform>/` with `build-info.txt` and `SHA256SUMS.txt`.

---

## Quick Start (Native — No Docker Needed)

Clone with submodules:

```sh
git clone --recurse-submodules https://github.com/plzgib/goosecoin
cd goosecoin
```

### Linux

Prerequisites (Debian / Ubuntu):

```sh
sudo apt-get update
sudo apt-get install -y build-essential cmake pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev git
```

(See [docs/LINUX.md](LINUX.md) for Fedora, Arch, openSUSE, and GPU science setup. If you only want headless `goosenode` + `goosewallet`, you do not need WebKitGTK or GTK 3.)

Install Rust from <https://rustup.rs>, then run:

```sh
./build.sh              # builds goosenode, goosewallet, and goosecoin-wallet
./build.sh --daemon     # headless only (goosenode + goosewallet)
./build.sh --wallet     # desktop wallet only (goosecoin-wallet)
./build.sh --test       # also runs post-build --check sanity tests
```

Outputs: `outputs/Linux-<arch>/` (run `./outputs/Linux-<arch>/install.sh` to install `goosecoin-wallet` into `~/.local/bin` with the desktop menu and taskbar icon; pass `--uninstall` to remove it without touching wallet data).

### Windows (Single Standalone `.exe`, Zero Companion DLLs)

Each Windows binary (`goosecoin-wallet.exe`, `goosenode.exe`, `goosewallet.exe`) is built as a single self-contained `.exe` using the MSVC toolchain with static CRT (`+crt-static`), static `WebView2LoaderStatic.lib`, static RandomX and ML-DSA-44, embedded UI assets, and embedded `.ico` + Windows version metadata.

Prerequisites:
1. Visual Studio Build Tools with **Desktop development with C++**
2. CMake (`winget install Kitware.CMake`)
3. Rust MSVC toolchain (`x86_64-pc-windows-msvc`) from <https://rustup.rs>

From **Command Prompt** or **PowerShell** (auto-detects `vcvars64.bat` via `vswhere.exe`):

```cmd
.\build.cmd
.\build.cmd --daemon
.\build.cmd --wallet
.\build.cmd --release
```

Or from **Git Bash** (inside an x64 Native Tools environment):

```sh
./build.sh
```

Outputs: `outputs/Windows-x86_64/`

### macOS (Apple Silicon & Intel)

Prerequisites:
1. Xcode Command Line Tools (`xcode-select --install`)
2. CMake (`brew install cmake`)
3. Rust from <https://rustup.rs>

```sh
./build.sh              # builds bare binaries + Goose3 Wallet.app bundle
./build.sh --daemon     # headless goosenode + goosewallet only
./build.sh --no-app     # bare binaries only (skip Goose3 Wallet.app)
```

Outputs: `outputs/macOS-<arch>/` (includes ad-hoc signed `Goose3 Wallet.app` alongside `goosenode`, `goosewallet`, and `goosecoin-wallet`).

---

## Optional Docker Builds (No Host Toolchain Required)

Container builds are opt-in and work on Linux, Windows (Docker Desktop / WSL2), and macOS (Docker Desktop). Images are built locally from `docker/Dockerfile.linux` and `docker/Dockerfile.windows`, and source directories are mounted read-only so no root-owned build files are left in the workspace.

```sh
# Portable Linux binaries (Ubuntu 22.04 / glibc 2.35; host arch, or set DOCKER_PLATFORM=linux/amd64)
./build.sh --linux --docker
./build.sh --ubuntu22              # explicit Ubuntu 22.04
./build.sh --ubuntu24              # Ubuntu 24.04
./build.sh --ubuntu26              # Ubuntu 26.04

# Single-file Windows MSVC .exe binaries cross-compiled from Linux/macOS/Windows Docker
./build.sh --windows --docker
# Or on Windows Command Prompt / PowerShell without Git Bash:
.\build.cmd --docker

# Rebuild local Docker image(s) before building
./build.sh --windows --build-docker
./build.sh --linux --build-docker

# Build all available platforms and create release archives + checksums
./build.sh --all --release
```

---

## Useful Flags

| Flag | Description |
|---|---|
| `--daemon` / `--node` / `--cli` | Headless `goosenode` + `goosewallet` only |
| `--wallet` / `--gui` | Desktop `goosecoin-wallet` only |
| `--both` | All three binaries (default) |
| `--check-only` | Verify submodules, pins, and prerequisites without compiling |
| `--test` | Run post-build `--help` and `goosecoin-wallet --check` verification |
| `--release` | Create `.tar.gz` / `.zip` archives in `outputs/release/` with `SHA256SUMS.txt` |
| `--strip` | Strip debug symbols on Linux / macOS |
| `--clean` | Clean Cargo build artifacts first |
| `--jobs N` / `-j N` | Limit parallel Cargo jobs |
| `--copy DIR` | Copy outputs into `DIR` |
