# Build the wallet from source

For people who want to run a wallet they built themselves, or work on the code. To check that an official
download is honest, use [VERIFY.md](VERIFY.md) instead: a build of your own is for running, not for verifying,
and it will not match a release byte for byte unless you follow the release's exact recipe
(`node/tools/rebuild-release.sh` does that on Linux).

## What a build of your own is

- **It never updates itself.** Only the release workflow builds with `GOOSE_UPDATES=on`. A plain `cargo build`
  makes no update request at all; `goosecoin-wallet --check` prints `"updates":"off"`. Do not set
  `GOOSE_UPDATES` yourself: an update would replace your build with the signed release.
- **It is not an official release.** Do not share it under the release names (`goosecoin-wallet-<version>-...`)
  or with a `SHA256SUMS.txt`: official means signed and in the release log, and people check for exactly those
  names. If you pass a build on, say plainly that it is a self-built, unsigned copy.
- **Same chain, same rules.** It refuses to start if its built-in chain values do not match the pinned ones, as
  the release does.

## The short way: build.sh

From the top folder of a clone, on Linux or in Git Bash on Windows (install the tools below first):

    ./build.sh --test

On Windows you can also run `build.cmd --test` from CMD or PowerShell: it loads Visual Studio's 64-bit compiler
for you and then runs `build.sh` in Git Bash, so it takes the same options.

It checks that you have the release's compiler and that the vendored sources are at their pinned commits with no
local changes, builds
the wallet with the release's own compiler flags, checks that it starts and says `"updates":"off"`, and puts it in `outputs/<os>-x86_64/` with a `BUILD-INFO.txt`
(version, commit, compiler). `--test` also checks that any node/CLI binaries start and runs RandomX's
known answers (the mining hash, built the same way), so a build that would mine on a different chain stops there.
`./build.sh --help` lists the rest: `--all` and `--node` for the node and the command line wallet, `--clean`,
`--jobs N`.

`--package` makes an archive named `goosecoin-SELFBUILT-UNSIGNED-<version>-<os>-x86_64` and a
`SHA256SUMS-selfbuilt-unsigned.txt`, never the release names. The script stops on a wrong compiler or a source
that is not at its pin; it never works around one, and it ignores settings that would swap the compiler or change
how RandomX is built (`RUSTC`, `RUSTC_WRAPPER`, `RUSTFLAGS`, `CC`, `CFLAGS`, `CMAKE_GENERATOR` and the like). With
`--test`, nothing goes to `outputs/` unless every check passes.

Everything it does is below, by hand.

## Everyone: the compiler, the source and the pins

Use the compiler the release uses (the `RUST:` line of `.github/workflows/goosecoin-wallet-release.yml`, now
1.100.1), and always `--locked`, so every dependency is the one in `node/Cargo.lock`:

    rustup toolchain install 1.100.1 --profile minimal
    git clone --recurse-submodules https://github.com/plzgib/goosecoin
    cd goosecoin/node
    ./vendor/check-pins.sh

`check-pins.sh` checks that the vendored C sources (RandomX, ML-DSA) are at the pinned commits. It must print no
error before you build. On Windows run it from Git Bash.

## Linux

The packages for Ubuntu, Debian, Fedora, Arch and openSUSE are in [LINUX.md](LINUX.md), with how to run GPU
science. Then, in `goosecoin/node`:

    cargo +1.100.1 build --release --locked -p goose-wallet-app --bin goosecoin-wallet

The wallet is `target/release/goosecoin-wallet`. Leave out `-p ... --bin ...` to also build `goosenode` (the
node on its own) and `goosewallet` (a command line wallet); they need no WebKitGTK or GTK. `install.sh` in
`node/tools/install/` (and in `outputs/linux-x86_64/` after `build.sh`) adds the wallet to your menu.

## Windows

You need, once:

1. **Visual Studio 2022 (or 2019) Build Tools** with the "Desktop development with C++" workload (the MSVC compiler and the
   Windows SDK). The free Build Tools are enough.
2. **CMake** (`winget install Kitware.CMake`) and **Git for Windows** (`winget install Git.Git`).
3. **Rust** from <https://rustup.rs> (the default `x86_64-pc-windows-msvc`), then the pinned compiler as above.

**Clone into a short folder**, such as `C:\src\goosecoin`. The RandomX build makes deep folders under
`node\target`, and from a long folder (your Desktop, Documents or OneDrive) they can pass Windows' 260-character
path limit and fail with a "file not found" or "path too long" error. If you must build from a long folder, use
`build.cmd` (or `build.sh` from Git Bash started in an "x64 Native Tools Command Prompt"): when Ninja is there
(Visual Studio's C++ CMake tools bring it, or `winget install Ninja-build.Ninja`), RandomX is built with Ninja,
which keeps the paths short. (Found by SidGrip, community PR #75.)

Then, in Git Bash, in `goosecoin/node`:

    cargo +1.100.1 build --release --locked -p goose-wallet-app --bin goosecoin-wallet

The wallet is `target\release\goosecoin-wallet.exe`. It uses the Microsoft Edge WebView2 runtime, which Windows
10 and 11 already have. GPU science needs the BOINC client, which the official zip carries and a build of your
own does not.

To run the build on another PC with no Visual Studio, build the C runtime in, as the release does (`build.sh`
does this):

    RUSTFLAGS="-C target-feature=+crt-static" cargo +1.100.1 build --release --locked -p goose-wallet-app --bin goosecoin-wallet

## macOS

`build.sh` stops on macOS. Mac test builds have their own script: see
[node/tools/macos/README.md](../node/tools/macos/README.md). Please do not share a Mac app as if it were a goosecoin
release.

## Check your build

    ./target/release/goosecoin-wallet --check

prints the wallet's version, `"ok":true` and `"updates":"off"`. `cargo +1.100.1 test --locked` runs the tests
(the full suite takes a while; the wallet app's tests need the same libraries as the build).
`cargo +1.100.1 test --release --locked -p goose-ffi --test randomx` runs only RandomX's known answers.

## Thanks

`build.sh`, the Windows notes and the push for this page come from SidGrip's community build scripts (PR #75).
