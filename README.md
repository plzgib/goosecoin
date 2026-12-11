# Goosecoin

Goosecoin is a small proof-of-work coin with a light, private wallet. It is mined on ordinary CPUs (RandomX, the
same work for every miner) and also pays for GPU science done for Kessler@Home. Sends are signed with ML-DSA-44
(post-quantum signatures). The wallet is one small app: light mode by default, with a "Run my own node" switch.

**Status: mainnet is launching soon.**

## The numbers

| | |
|---|---|
| Block time | 30 seconds |
| Reward | about 2.2 GOOSE per block, falling over time |
| Maximum supply | 10,000,000 GOOSE |
| Reward split | 20% miners, 30% goose pool, 50% science vault. No dev fee. |
| Fees | 70% to the goose pool, 30% burned |
| Payout day | 2,880 blocks (one real day) |
| Science vault | held 12 hours, then released evenly over 24 hours |
| Difficulty | ASERT |

The full rules, in plain words, are in [spec/](spec/), with test vectors that every implementation must match.

## Links

- Website: https://www.plzgib.info/goosecoin/
- Explorer: https://www.plzgib.info/goosecoin/explorer/
- Goose pool: https://pool.plzgib.info
- Wallet download: [Releases](https://github.com/plzgib/goosecoin/releases). Every release is in a public, signed,
  append-only log, and the wallet checks it before it updates ([node/docs/RELEASES.md](node/docs/RELEASES.md)).

## What is here

| Folder | What |
|---|---|
| `node/` | The Rust code: chain rules, node (`goosenode`), miner, goose pool, wallet core and the wallet app. See [node/README.md](node/README.md). |
| `spec/` | The rules and the test vectors. |
| `chain3/` | The Python reference of the rules, used only to check the Rust code. |
| `fetchers/` | The three science fetchers: they read Kessler@Home's public statistics and sign them, two of three must agree. |
| `tools/` | Repository checks run by CI. |

## Build

You need Rust (stable), cmake and a C/C++ compiler. On Linux the wallet app also needs the WebKitGTK and GTK 3
development files (`libwebkit2gtk-4.1-dev libgtk-3-dev` on Debian and Ubuntu); [docs/LINUX.md](docs/LINUX.md) has the
package command for each distribution and what GPU science needs.

    git clone --recurse-submodules https://github.com/plzgib/goosecoin
    cd goosecoin/node
    cargo build --release --locked
    cargo test --locked

`goosenode --help` lists every node option.

### Cross-platform build scripts

From the repository root (`goosecoin/`), run one-command native or optional Docker builds on Linux, Windows, and macOS (outputs go to `outputs/<Platform>/` with `SHA256SUMS.txt` and self-updates disabled):

- **Linux / macOS (native):** `./build.sh` (`--daemon`, `--wallet`, `--test`, `--strip`, `--release`)
- **Windows CMD / PowerShell (native MSVC, single standalone `.exe`, zero companion DLLs):** `.\build.cmd`
- **Optional Docker builds (no host toolchain needed):** `./build.sh --linux --docker` (Ubuntu 22.04 / 24.04) or `./build.sh --windows --docker` / `.\build.cmd --docker`

Full prerequisites, flags, desktop installer notes, and Docker builder details (`docker/`) are in [docs/BUILDING.md](docs/BUILDING.md).

## The wallet's promises

- It never blacklists, blocks or censors an address or a send.
- GPU science belongs to the person: the wallet never turns science back on after it is switched off or paused, and
  quitting the wallet stops the science client.
- It makes no sound.

## Contributing and security

Pull requests run the checks in `.github/workflows/ci.yml`. Report security problems privately: see
[SECURITY.md](SECURITY.md). Changes are listed in [CHANGELOG.md](CHANGELOG.md).

## License

MIT, see [LICENSE](LICENSE). The pinned sources in `node/vendor` (RandomX, mldsa-native) and the fonts in the wallet
app keep their own licenses, shipped beside them.
