# Goosecoin

Goosecoin is a small proof-of-work coin with a light, private wallet. It is mined on ordinary CPUs (RandomX, the
same work for every miner) and also pays for GPU science done for Kessler@Home. Sends are signed with ML-DSA-44
(post-quantum signatures). The wallet is one small app: light mode by default, with a "Run my own node" switch.

**Status: mainnet is live.**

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
  The wallet’s Explorer tab shows blocks, sends and addresses from its own node or pool. Its extra pages (all sends, top holders, charts and the full history of an address) come from the explorer server the website uses too, which sees the address you look up.
  See [node/README.md](node/README.md) to run a node with `--explorer`.
- Goose pool: https://pool.plzgib.info, with the backup https://pool2.plzgib.info that the wallet mines on while the main pool
  does not answer (or run your own: [docs/PRIVATE-POOL.md](docs/PRIVATE-POOL.md))
- Run a public node that wallets can find: [docs/PUBLIC-NODE.md](docs/PUBLIC-NODE.md)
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

`goosenode --help` lists every node option. A build of your own never updates itself. To check that a download is
the real signed release, see [docs/VERIFY.md](docs/VERIFY.md).

Or, from the top folder, `./build.sh --test` (Linux, or Git Bash on Windows) checks the compiler and the pinned
sources, builds with the release's flags and tests the result: [docs/BUILDING.md](docs/BUILDING.md).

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
