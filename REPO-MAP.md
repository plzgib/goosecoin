# Goose3 repo map

One page: what each folder is. Rules are in [CLAUDE.md](CLAUDE.md); the chain rules are in `spec/`.

| Folder | What |
|---|---|
| `node/` | The Rust node, miner, goose pool, wallet core and wallet app (`node/crates/`, 8 crates sharing one version; the wallet's is in `goose-wallet-app/Cargo.toml`). |
| `spec/` | The rulebook (consensus spec) and its test vectors in `spec/vectors`. Rust and Python must agree on every vector. |
| `chain3/` | Python reference of the rulebook, used as the test reference for the Rust node. |
| `fetchers/` | Test fetchers (oracles) and their harness. |
| `tools/` | `repo_policy.py` (public-repo CI check) and `tools/replay/` (portable adversarial regtest & live mainnet sync scripts; see [tools/replay/README.md](tools/replay/README.md)). |
| `docs/` | Announcements and public docs. |
| `.github/` | CI: `ci.yml`, `goosecoin-wallet-release.yml`, `release-log.yml`, `virustotal.yml`. |
| `.claude/` | Claude Code settings and the repo-flow skill. |

Live services deploy from `main`; which paths redeploy which service is set in the hosting settings, not in this repo.
