# Goosecoin repo map

One page: what each folder is. Rules are in [CLAUDE.md](CLAUDE.md); the chain rules are in `spec/`.

| Folder | What |
|---|---|
| `node/` | The Rust node, miner, goose pool, wallet core and wallet app (`node/crates/`, 8 crates sharing one version; the wallet's is in `goose-wallet-app/Cargo.toml`). |
| `spec/` | The rulebook (consensus spec) and its test vectors in `spec/vectors`. Rust and Python must agree on every vector. |
| `chain3/` | Python reference of the rulebook, used as the test reference for the Rust node. |
| `fetchers/` | Test fetchers (oracles) and their harness. |
| `web/` | The browser code the web wallet and the website's explorer page share, and that page's build. |
| `tools/` | `repo_policy.py`, the public-repo check run by CI. |
| `docs/` | Announcements and public docs. |
| `.github/` | CI: `ci.yml`, `goosecoin-wallet-release.yml`, `release-log.yml`, `virustotal.yml`. |
| `.claude/` | Claude Code settings and the repo-flow skill. |

The web wallet's page, its tests and its releases are in [goosecoin-web-wallet](https://github.com/plzgib/goosecoin-web-wallet), which uses
this repository at one fixed commit. A change to the page goes there, not here.

Live services deploy from `main`; which paths redeploy which service is set in the hosting settings, not in this repo.
