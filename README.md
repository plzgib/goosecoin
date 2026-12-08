# Goose3

Goose3 is a small proof-of-work coin with a light, private wallet. It is mined on ordinary CPUs (RandomX, the same
work for every miner) and also pays for GPU science done for Kessler@Home. Sends are signed with ML-DSA-44
(post-quantum signatures). The wallet is one small app: light mode by default, with a "Run my own node" switch.

**Status: Goose3 is live as a test network.** Its first block time was 2026-12-04 09:30:00 UTC (pinned in
`node/crates/goose-rules/src/pinned.rs`) and wallet 1.0.0 is released and signed. It is still a test network: its coins
have no value, and nothing here is a mainnet.

## What is here

| Folder | What |
|---|---|
| `node/` | The Rust code: chain rules, node (`goosenode`), miner, goose pool, wallet core (`goosewallet`) and the wallet app. See [node/README.md](node/README.md). |
| `spec/` | The rules, in plain words, and the test vectors every implementation must match. |
| `chain3/` | The Python reference of the rules, used only to check the Rust code (it never runs a public node). |
| `fetchers/` | The three science fetchers: they read Kessler@Home's public statistics and sign them, two of three must agree. |
| `tools/` | Repository checks run by CI. |

## Build

You need Rust (stable), cmake and a C/C++ compiler. On Linux the wallet app also needs the WebKitGTK and GTK 3
development files (`libwebkit2gtk-4.1-dev libgtk-3-dev` on Debian and Ubuntu). RandomX and ML-DSA-44 are built from
pinned source in `node/vendor` (git submodules, checked against `node/vendor/PINS`). On Linux,
[docs/LINUX.md](docs/LINUX.md) has the package command for each distribution and what GPU science needs.

    git clone --recurse-submodules https://github.com/plzgib/goosecoin
    cd goosecoin/node
    cargo build --release --locked
    cargo test --locked

## Run a node

    node/target/release/goosenode --net goosecoin-3 --data ./goose3-data --peer https://seed.goose3.plzgib.info

`--mine ADDRESS --threads N` mines to an address; `goosenode --help` lists every option. goosecoin-3 starts only in
a build that has its first time pinned (spec 06 §2); for local testing without it, use `--net goosecoin-3-test`.

Public services of goosecoin-3:

| Service | Address |
|---|---|
| Seed node | https://seed.goose3.plzgib.info |
| Second seed node (another host) | https://seed2.goose3.plzgib.info |
| Goose pool | https://pool.goose3.plzgib.info (the wallet's default) |

## Run the wallet

    node/target/release/goosecoin-wallet

Wallet 1.0.0 is the first signed release: see [Releases](https://github.com/plzgib/goosecoin/releases). Every release is in
a public, signed, append-only log and a wallet waits 20 minutes before it installs one, so testers have it within the hour (mainnet will wait a day) ([node/docs/RELEASES.md](node/docs/RELEASES.md)).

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
