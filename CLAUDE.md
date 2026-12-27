# Goosecoin: notes for agents and contributors

- **This repository is public.** Never commit keys,
  tokens, webhook links, hosting deployment hostnames or ids, private working paths or chat links, or e-mail
  addresses. `tools/repo_policy.py` (CI job "Repository policy") checks this on every push; it also checks that the
  wallet makes no sound (no audio code, files or libraries). No session links or model names in commits.
- **Old wallets look at this repo's name.** Goosecoin-2 wallets follow `4gary/goosecoin`, this repo's old name,
  which GitHub sends here, for updates and news. Every release here is a Goosecoin wallet release.
  GitHub's "Latest" label may stay on the newest one. **Never upload a file named `manifest.json` to any release.**
  Goosecoin-2 wallets read that file from the latest release and act on it. Never touch the `release-log` branch by hand.
- **Chain rules (consensus)** change only with the maintainer's approval and a named block height, announced at least
  7 days ahead once the chain is live. The Rust code in `node/` and the Python reference in `chain3/` must agree on
  every vector in `spec/vectors`.
- **Ask the maintainer first** for: releases and tags, launch values (first block time, chain id, launch keys),
  anything touching funds, keys or secrets, CI workflows, rulesets and branch protection (a PR never weakens its own
  checks), dependency and lockfile bumps, build or packaging scripts, and deleting branches or data.
- **Signing stays with the maintainer.** Cloud sessions never create tags or releases and never see the release key.
  The key is offline; mainnet signing is done by hand on the maintainer's own machine.
- **The wallet never censors:** it never blacklists or blocks an address or a send. Its first goal is to be small,
  private and provably trustworthy.
- **GPU science belongs to the person:** the wallet never turns science back on after it is switched off or paused,
  and quitting the wallet stops the science client.
- Words: "mining", "science vault", "goose pool" (the GPU science side; CPU mining is "RandomX", never "goose pool").
  Keep the wallet UI minimal.
- **The web wallet's page has its own repository**, plzgib/goosecoin-web-wallet, with its own checks and releases. Here are the screens,
  the languages and the shared browser code (`web/src`, `web/vendor`) it takes from a fixed commit: changing those changes the web wallet later.
- Every crate and the wallet app share one version; the wallet's is in `node/crates/goose-wallet-app/Cargo.toml`.
  The version changes only in a release PR (setting 1.0.0 in the repo's first PR was the one exception).
- **Flow:** issue first, `type/issue-words` branch, one small PR on `main`, a second-model review, squash merge.
  Plans and private working files live in the private ops repo, never here.
