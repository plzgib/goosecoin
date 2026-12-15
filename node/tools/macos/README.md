# Mac test build (unsigned)

The wallet builds and runs on macOS, on Apple Silicon and Intel Macs. There is **no official Mac release yet**:
what is made here is an UNSIGNED test build for testers.

- Not signed by Apple or by the Goosecoin release key. Not on the release log. It never updates itself.
- Every change to the Rust code is built and tested on GitHub's macOS runners (`.github/workflows/mac.yml`). Runs
  on `main` (never pull requests) keep the test app for 7 days as an artifact of that run.
- The app is named `Goosecoin Wallet UNSIGNED.app` and its About box says it is a test build.

## Build it yourself

On a Mac with the Xcode Command Line Tools (`xcode-select --install`), cmake and rustup:

```
git clone --recursive <this repository>
cd goosecoin
node/tools/macos/build-app.sh
```

It builds for this Mac's CPU with the same Rust version as the official releases and writes
`outputs/macos/goosecoin-wallet-<version>-macos-<arm64|x86_64>-UNSIGNED.zip`. Needs macOS 12 or newer
(checked on macOS 15).

## Open it

macOS blocks apps that Apple has not checked. The first time: double-click the app, then open
System Settings > Privacy & Security (System Preferences > Security & Privacy on macOS 12) and click
**Open Anyway**.

## What works and what doesn't yet

| Should work (being tested) | Not on Mac yet |
|---|---|
| Wallet, sends, light mode and its own node | GPU science (BOINC) |
| RandomX mining (Apple Silicon and Intel) | The GPU dial and GPU temperature |
| The window, the menu bar (Cmd+Q, copy and paste), the Dock icon | Pausing on battery |

Please report what you find in an issue, with your Mac model and macOS version.

The `.app` layout follows SidGrip's build script (community PR 75).
