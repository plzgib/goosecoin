# The Goosecoin wallet on Linux

How to build and run the wallet on Linux, with GPU science through the distribution's BOINC client. Most people
should use the Linux download on the release page ([check it first](VERIFY.md)); this page is for building it
from this repository.

Tested on 7 December 2026 on Ubuntu 24.04, Debian 13, Fedora 42, Arch Linux and openSUSE Tumbleweed, all under
WSL2 with an NVIDIA card. A PC with Linux installed directly has not been tried.

The test (`node/crates/goose-wallet-app/tests/distro_client.rs`) runs the distribution's own BOINC client as the
wallet's own. "Gone" is how long the client lives on after the wallet stops it.

| Distribution (BOINC) | Test | Gone after science off | After wallet closed | After `kill -9` | GPU found |
|---|---|---|---|---|---|
| Ubuntu 24.04 (7.24.1) | pass | 0.99 s | 0.51 s | under 1 ms | yes, with `/usr/lib/wsl/lib` |
| Debian 13 (8.0.4) | pass | 0.86 s | 0.50 s | under 1 ms | yes, with `/usr/lib/wsl/lib` |
| Fedora 42 (version not recorded) | pass | 0.78 s | 0.50 s | under 1 ms | yes, with `/usr/lib/wsl/lib` |
| Arch Linux (8.2.15) | pass | 0.71 s | 0.51 s | under 1 ms | yes, no WSL note recorded |
| openSUSE Tumbleweed (8.2.15) | pass | 0.61 s | 0.51 s | under 1 ms | yes, no WSL note recorded |

Under WSL2 the NVIDIA driver's libraries are in `/usr/lib/wsl/lib`. Without that folder on `LD_LIBRARY_PATH`
BOINC reports "No usable GPUs found" (seen on Ubuntu, Debian and Fedora); the wallet adds it for its own client.
BOINC 8.2 starts about two dozen helper processes with the same command line for its first seconds, so the test
counts one client as one root process.

## 1. Packages

Ubuntu and Debian:

```sh
sudo apt-get update
sudo apt-get install -y build-essential cmake pkg-config perl libssl-dev libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev boinc-client git curl
```

Fedora:

```sh
sudo dnf install -y gcc gcc-c++ make cmake pkgconf-pkg-config perl openssl-devel webkit2gtk4.1-devel gtk3-devel libappindicator-gtk3-devel boinc-client git curl
```

Arch Linux:

```sh
sudo pacman -Syu --noconfirm --needed base-devel cmake pkgconf perl openssl webkit2gtk-4.1 gtk3 libayatana-appindicator boinc-nox git curl
```

openSUSE Tumbleweed:

```sh
sudo zypper -n refresh
sudo zypper -n install gcc gcc-c++ make cmake pkg-config perl libopenssl-devel 'pkgconfig(webkit2gtk-4.1)' gtk3-devel libayatana-appindicator3-devel boinc-client git curl
```

The wallet needs webkit2gtk 4.1 (`webkit2gtk-4.1`). On openSUSE the line above asks for it by that name, because
`webkit2gtk3-devel` can be the older 4.0 series there. `zypper search --provides 'pkgconfig(webkit2gtk-4.1)'` shows the
package it picks.

You also need Rust (<https://rustup.rs>). Releases are built with the version on the `RUST:` line of
`.github/workflows/goosecoin-wallet-release.yml` (1.100.1 now): `rustup toolchain install 1.100.1`, then build with
`cargo +1.100.1`.

## 2. Build

```sh
git clone --recurse-submodules https://github.com/plzgib/goosecoin.git
cd goosecoin/node
cargo build --release --locked
cargo test --locked
```

The wallet is `target/release/goosecoin-wallet`.

## 3. Run

```sh
./target/release/goosecoin-wallet
```

Its files are in `~/.local/share/goosecoin/` on mainnet (`~/.local/share/goosecoin-3/` on the testnets) (the key file and settings) and
`~/.local/share/GOOSECOIN-MAIN/science/` (BOINC's own folder; `GOOSECOIN-3` on the testnets). If `XDG_DATA_HOME` is set, both are under it
instead.

## GPU science

The wallet runs `/usr/bin/boinc` as a client of its own, in its own folder and on its own port (31428; a mainnet wallet 31429; inside WSL 31438 and 31439, so that it never meets a Windows wallet's client on the same PC). You do
not need to enable or start the distribution's BOINC service, and the wallet never touches it. Details are in
[BOINC.md](../node/docs/BOINC.md).

- GPU science starts switched off. You sign in to your Kessler@Home account on the Science screen, then turn it
  on. Off and pause stay until you change them.
- On a PC with Linux installed directly, BOINC needs the NVIDIA driver and its CUDA library from your
  distribution.
- Under WSL2 the card comes from the Windows NVIDIA driver. BOINC started by hand says "No usable GPUs found"
  unless `/usr/lib/wsl/lib` is on its library path; the wallet adds it for its own client.
- `setpriv` (part of util-linux, present on all five) ties the client to the wallet, so the client ends when
  the wallet ends. Without it the wallet does not run a client of its own.
