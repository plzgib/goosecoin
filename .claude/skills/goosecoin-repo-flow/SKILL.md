---
name: goosecoin-repo-flow
description: Goosecoin GitHub development flow and watchdog. Keeps every change on the ideal path (issue first, one short-lived named branch, one small PR on main, labels, review by a different AI, squash merge only on g's yes, branch deleted, version bumped only in a release PR), runs a health check that warns g in plain words when too much is going on, the flow is slipping, or versions and claims don't add up, and says which machine does what (cloud at work, home PC at home). Use at the start and end of any Goosecoin task that touches git, branches, PRs, issues, labels, releases or repo settings; when running plan-builder on a GOOSECOIN repo; and when g asks status, how's the repo, is this getting crazy, tidy, clean up, or set up the new (mainnet) repo.
---

# GOOSECOIN repo flow

"g" is the maintainer. One rule underneath everything: **one task = one issue = one branch = one PR = one session.**
If you can't name the issue a change belongs to, stop and make the issue first.

Two rules come before all others: **nothing starts until g says "execute"**, and **no AI merges anything without g's yes**, small fixes
included. Pushing a branch and opening a PR need no extra yes.

## Watchdog: tell g when things get crazy

g wants to hear it from you, early and plainly, when the repo is getting messy. Run
`python health.py <owner/repo> --ops 4gary/goosecoin-ops` (read-only; `--json` for data; thresholds in `thresholds.json`).
It reads GitHub only through the REST API (`gh api`, or plain HTTPS when gh is missing or blocked), so it also
works in cloud sessions where `gh pr list` is blocked. Exit 3 / UNKNOWN means it could not read GitHub at all:

- **When:** at the start of every GOOSECOIN session, before opening a PR, before merging, after a merge
  burst, and whenever g asks "status" or "how's it going".
- It checks three things: **Too much going on** (open PRs, PRs crowding one area, old PRs, merge pace, stale
  branches, items waiting on g, plans running at once in `goosecoin-ops`), **Flow not followed** (size, base not main,
  branch names, reused branches, no linked issue, unreviewed or minutes-old merges, reverts, "do not merge" merged),
  **Doesn't add up** (version file vs release tag vs CHANGELOG, several PRs bumping or claiming one version, "docs
  only" PRs changing code, merged PRs whose issue is still open, red CI on main).

How to report it:

| Result | What you say |
|---|---|
| GREEN | One line at the end: "Repo health: green." |
| YELLOW | First lines of the reply: "Heads up:" plus the top 3 warnings in plain words, then your one recommendation. Carry on with the task. |
| RED | First line: "Stop: the repo needs attention before more work." List the STOP items (max 5), recommend one fix, and ask one question. Don't open new branches or PRs, and don't merge, until g answers. Finishing or closing existing work is fine. |

Also say so yourself, without the script, when you notice in the conversation:
- g asks for a new thing while 2+ things are already half done: name them and ask which to finish first.
- A task has grown past its issue (new files, new area, over ~400 lines): suggest splitting it into a new issue.
- You're about to change files another open PR changes.
- A claim doesn't match the evidence: a PR body says tested but CI is red, a title says one version and the
  file says another, a "done" task whose check never ran, numbers in a plan that don't sum.
- More than 3 sessions or lanes working on the same repo at once.

Keep it short and calm: what's wrong, why it matters in one sentence, the fix. Never bury it at the end.

The project's own `CLAUDE.md` still wins on what needs g's approval (releases, tags, consensus, keys, funds, CI,
branch protection, dependency bumps, build scripts). This skill only says *how* work flows through GitHub.

## Repos

| Repo | Visibility | What lives there |
|---|---|---|
| `plzgib/goosecoin` | public | The coin: chain, node, pools, desktop wallet, the screens and the shared browser code. |
| `plzgib/goosecoin-web-wallet` | public | The web wallet's page, its tests and its own releases (tags `web-wallet-*`), on a fixed commit of goosecoin. |
| `4gary/goosecoin-ops` | **private** | Plans (`plans/<slug>/`), `status.json`, handoffs, rehearsal notes, test results, audit notes. Anything that must not be public or that only matters to how we work. |
| `4gary/goose3` | public | The old test network. Never work there. |

`4gary/goosecoin` is only the old name of `plzgib/goosecoin`: GitHub sends it here, and old wallets still look there. Never make a new
repo with that name.

Plans and status files never go in the public code repo. Commit them to `goosecoin-ops` so any machine
(work laptop, cloud session, home PC) can resume them. If `goosecoin-ops` doesn't exist yet, say so once and keep
plans in the session folder until g creates it.

## Start of a task

1. Find the issue (`gh api -X GET search/issues -f q='repo:plzgib/goosecoin is:issue <words>'`). None? Create it from the task template:
   title in plain words, labels `type:*` + `area:*` (+ `risk:*` if it applies). Plan-builder cards: one issue per
   card, PR group = milestone. Never put plan codes (F3, N4) in a title: the title is plain words, the target
   version is the milestone, and the card code goes only in the body (`Plan card: F3 in plan <slug>`).
2. Branch from fresh `main`, named `<type>/<issue>-<2-4-words>`:
   `fix/42-self-send`, `feat/57-linux-boinc`, `docs/60-linux-guide`, `ci/61-rust-cache`, `chore/63-bump-clap`,
   `release/wallet-3.1.0`. Never `claude/<random-name>`: if the tool picks one, rename it before the first push
   (`git branch -m <new-name>`). A cloud chat that may only push its own `claude/` branch uses that one.
3. Never reuse a branch after its PR merged. Next task = new branch from `main`.
4. Base is always `main`. No PRs stacked on other PR branches or on plan branches. If work truly depends on an
   unmerged PR, wait for it to merge, or put both in one PR.

## While working

- Small commits, messages like `fix(wallet): refuse a send to your own address`.
  Types: feat, fix, docs, test, ci, chore, refactor, release. Scope = area.
- Keep a PR under ~400 changed lines. Over 1,000 = split it (generated files and test vectors don't count, but say so).
- No binaries, build outputs, wallets, logs or chain data in git. Big test vectors go through Git LFS.
- No version bumps in ordinary PRs. The version changes once, in the release PR.

## Opening the PR

- Title = the squash commit: `fix(wallet): refuse a send to your own address (#42)`.
- Body from `templates/pull_request_template.md`: what, why, how tested, risk, `Closes #42`.
- Same labels as the issue. Draft until tests pass locally.
- Not ready to merge on purpose? Add label `do-not-merge` (a required check fails while it's there). Never put
  "DO NOT MERGE" only in the title.
- Push and open the PR. Never arm auto-merge.

## Review and merge

Every merge waits for **g's explicit yes in chat**. Bring green, checked PRs as one batch, risky ones named one by one, and
say which live services each merge restarts.

| PR labels | What it needs before g is asked |
|---|---|
| `risk:low` (docs, tests, UI text, small fixes) | Green CI + a review by a different AI than the one that wrote it. |
| `risk:release`, `area:ci` | The same. |
| `risk:consensus`, `risk:keys-funds` | Green CI + two reviewers who didn't write it, others trying to break it, then the final all clear, as `goosecoin-task-router` says. A change after that needs a new all clear. |

- After g's yes, write "approved <date>" in the PR, then merge.

- Squash merge only. Branch is deleted on merge. Issue closes from `Closes #N`.
- Fix review and CI comments in the same PR; never open a "fix the fix" PR.
- After merging check that the services it restarted are up.
- Then cross the task off on the project grind board (the `goosecoin-grind-board` skill says how).

## End of a task

1. Confirm: PR merged or closed, branch gone, issue closed (or left open with a comment saying what's left).
2. Update the plan's `status.json` in `goosecoin-ops` if a plan is running.
3. A PR closed without merging: comment why, and whether the work moved to another PR (link it) or is dropped.

## Which machine does what

| Work | Where | Why |
|---|---|---|
| Code, docs, CI, reviews, PRs, issues | Cloud session (Claude Code on the web) on the repo, from anywhere | Needs only GitHub. Nothing to keep in sync. |
| Long builds, local tools | the home PC, via Remote Control or the desktop app | Has the hardware. |
| Wallet tests: GUI, GPU / BOINC / science, 5-distro WSL | the test PC, never the home PC | Has test wallets, WSL distros and BOINC. |
| Release signing, Kessler sign-ins, secrets | Home PC, g types | Project rules. |

- GitHub is the only shared state. Before leaving a machine: push the branch (even half done, as a draft PR) and
  write the next step in the PR or the plan's `status.json`. Nothing important lives only in a WSL folder,
  OneDrive folder or scratchpad.
- Work PC: never clone secret or key folders or wallets there.
- The repo's `.devcontainer/` (when added) is the one toolchain definition: cloud sessions, Codespaces and a
  local container all build the same way (Rust pinned to CI's version, Python for `chain3/`).

## Weekly tidy (or when g says "tidy")

Run `python health.py <owner/repo> --ops 4gary/goosecoin-ops` and `tidy.sh <owner/repo>` (both read-only), then propose the fixes as one list.
Branches in `keep_branches` (`thresholds.json`) are never leftovers: **never delete `release-log`**, it is the
signed release log the wallets read to check updates. Before deleting any branch, check its PR merged and its
changes are on `main`.
- open PRs older than 3 days (merge, close with a reason, or mark blocked),
- branches with no open PR (delete after g's OK),
- issues with no labels,
- merged PRs whose issue is still open.

## New repo (mainnet) or resetting settings

`repo-setup.sh <owner/repo>` prints every setting it would apply (squash only, delete branch on merge, auto-merge
off, labels, ruleset with the required checks, Dependabot alerts, secret scanning and push protection; a re-run
updates the existing ruleset). It changes nothing unless
run with `--apply`, and running it with `--apply` is a branch-protection change: **ask g first**.
The PR and issue templates in `templates/` go into the repo's `.github/` in a normal PR.
`templates/workflows/do-not-merge.yml` is a CI change: it goes in its own `area:ci` PR and waits for g's explicit yes.

## Using this with plan-builder

- Card -> issue. Lane -> one branch at a time per lane. PR group -> one PR (or a milestone if it needs several).
- At most 3 lanes building at once, one open PR per lane (the watchdog warns at 4 open PRs). Each card's model comes from
  `goosecoin-task-router`; progress goes on the project grind board, not a board per plan.
- Release mode "integration branch" is **not** used here: lanes put small PRs on `main`, merged on g's yes; the release is one
  release PR at the end that bumps the version and the changelog.
- Plan files go to `goosecoin-ops/plans/<slug>/`, never into the code repo.
