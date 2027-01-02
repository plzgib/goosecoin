# Mac test build (unsigned)

This script packages the wallet for Apple Silicon and Intel Macs. There is **no official Mac release yet**:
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
`outputs/macos/goosecoin-wallet-<version>-macos-<arm64|x86_64>-UNSIGNED.zip`. The app needs macOS 12 or newer.

On Apple Silicon, run `node/tools/macos/build-app.sh --intel` from a native Terminal to build the
`x86_64` zip. The resulting app was not run on Intel hardware. If Rosetta is available, the script
runs the app under Rosetta to confirm its version and that updates are off. If Rosetta cannot run
x86_64 programs on this Mac, the script reports that it skipped those runtime checks. On an Intel
Mac, `--intel` does the usual native build.

## Open it

macOS blocks apps that Apple has not checked. To open the app the first time:

- **macOS 12 to 14:** Control-click or right-click the app, choose **Open**, then click **Open** again.
- **macOS 15 and newer:** Double-click the app, then go to **System Settings > Privacy & Security**
  and click **Open Anyway**.

## What works and what doesn't yet

| Should work (being tested) | Not on Mac yet |
|---|---|
| Wallet, sends, light mode and its own node | GPU science (BOINC) |
| RandomX mining (Apple Silicon and Intel) | The GPU dial and GPU temperature |
| The window, the menu bar (Cmd+Q, copy and paste), the Dock icon | Pausing on battery |

Please report what you find in an issue, with your Mac model and macOS version.

The `.app` layout follows SidGrip's build script (community PR 75).
