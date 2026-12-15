# Check a wallet download

How to make sure the wallet you downloaded is the real, signed release, and (on Linux) that it is built from the
source in this repository. Wallets already do checks 1 to 3 on their own before they install an update
([RELEASES.md](../node/docs/RELEASES.md)); this page is for a first download, or for anyone who wants to look
for themselves.

**Official means signed and in the release log.** A file is an official release only if it is on this
repository's release page, it is listed in that release's signed `SHA256SUMS.txt`, and the release is a line of
the public release log. A build you make yourself is never an official release,
and a file from anywhere else is not one either, whatever its name.

## What a release holds

Each release, `https://github.com/plzgib/goosecoin/releases/tag/goosecoin-wallet-<version>`, has:

| File | What |
|---|---|
| `goosecoin-wallet-<version>-windows-x86_64.zip` | for people: the program, `README.txt`, `install.cmd`, the icon |
| `goosecoin-wallet-<version>-linux-x86_64.tar.gz` | for people: the program, `README.txt`, `install.sh`, the icon |
| `goosecoin-wallet-windows-x86_64`, `goosecoin-wallet-linux-x86_64` | the bare programs, what wallets download to update |
| `SHA256SUMS.txt` and `SHA256SUMS.txt.sig` | the SHA-256 of every file above, signed by the release key |
| `goosecoin-wallet-manifest.json` and `.sig` | what wallets read to update, signed by the release key |
| `release-log-entry.txt` | the line this release has in the release log |

## Check 1: the file is the one the release lists

Download `SHA256SUMS.txt` from the same release and compare.

- Linux: `sha256sum -c --ignore-missing SHA256SUMS.txt` (in the folder with your download). It must say `OK`.
- Windows (PowerShell): `Get-FileHash .\goosecoin-wallet-<version>-windows-x86_64.zip`, then find the same
  64 digits on that file's line in `SHA256SUMS.txt`.

This shows the download was not damaged or swapped on the way. It does not yet show who made the list: that is
check 2.

## Check 2: the list is signed, and the release is in the log

First download every file of the release from its page into a new folder, `DIR`, holding those files and nothing
else. Then, with `git`, `python3` and `gcc` (to build the signature library from its pinned source):

    git clone --recurse-submodules https://github.com/plzgib/goosecoin && cd goosecoin
    chain3/native/build.sh
    curl -fsSLO https://raw.githubusercontent.com/plzgib/goosecoin/release-log/goosecoin-wallet.log
    python3 -I node/tools/release_log.py check --dist DIR --log goosecoin-wallet.log

(The log is downloaded into the clone, outside `DIR`; add `--partial` if you only downloaded some of the files.)
It prints `OK: <version> (<tag>) is line <n> of the release log` when the release is a line of the log, was not
withdrawn, and the manifest, `SHA256SUMS.txt`, both signatures and every file check against the key that signed
that line. Anything else is an error that says what failed: do not run that download.

## Check 3: the log is whole

    python3 -I node/tools/release_log.py verify goosecoin-wallet.log

checks every line from the first: each is signed by the release key in force and chained to the line before, so
no line can be changed, removed or reordered without this failing. It prints the number of lines and the hash
of the last one. Anyone can compare that pair with what someone else sees: two people who see different logs
for the same number of lines have found a problem worth raising.

## Check 4: the release key is the right one

The tool and the wallet have the release key built in. Its public half is printed in full in
[RELEASE-KEY.md](../node/docs/RELEASE-KEY.md); the first digits of its SHA-256 are `4bc5a281`. A release key
can only move through a `key` line in the log, signed by the separate recovery key, and wallets wait a week
before trusting a move: `verify` shows any such line.

## Check 5 (Linux): the program is built from this source

Needs `git`, `curl`, `rustup` and the webview libraries (Ubuntu or Debian:
`sudo apt-get install libwebkit2gtk-4.1-dev libgtk-3-dev`). Then, in the clone from check 2:

    bash node/tools/rebuild-release.sh <version>

clones the release's tag, builds the Linux program the way the release workflow does (the pinned Rust compiler
and update switch read from the workflow at that tag, and the same build flags) and compares it with the
`goosecoin-wallet-linux-x86_64` line of the release's `SHA256SUMS.txt`.

- `SAME`: the program on the release is exactly what this source builds.
- `DIFFERENT`: look closer, it is not proof of a bad release. Releases are built on GitHub's Ubuntu 22.04
  image, and another linker or C compiler can give other bytes. Try again on Ubuntu 22.04 (a container is fine)
  before raising it. Checks 1 to 4 still hold either way.

The release workflow builds both programs twice, on separate machines, and the two builds must match byte for
byte before anything is published. There is no one-command rebuild of the Windows program yet.

## Found something wrong?

Do not run the download. Open an issue on this repository (or tell the maintainer in the community chat) with
the release, the file and what the check printed. A release can be withdrawn with a signed `withdraw` line in
the log; wallets then refuse to install it, even by clicking "Update now".
