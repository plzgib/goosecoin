# Releases of the Goosecoin wallet: the public log and the wait

The maintainer's decision (card, 2026-12-02 08:46 UTC): the release key moves to a hardware key or an offline device,
**every release goes in a public log**, and **wallets wait before installing an update by
themselves** unless the person clicks "Update now". The wait was one day; for the launch the maintainer
set it to **20 minutes, with a look at the log every 10 minutes**, so testers have a new release within the
hour (2026-12-04). **Mainnet waits a day, with a look every hour** (issue 193): see "The wait on mainnet"
below. A release key move still waits a week. This page is the format and the rules. The key move is
[RELEASE-KEY.md](RELEASE-KEY.md).

## Why

One release key signs every update, and every wallet installs what it signs. If that key were stolen (or
the person holding it were forced), a bad update could reach every wallet within hours, quietly, perhaps
only some of them. The log and the wait change that:

- **Nothing is installed that is not in the public log.** A bad release has to be published where everyone
  can see it, in order, forever. A wallet that sees the log rewritten (a line changed, removed or
  reordered) stops updating instead of trusting it.
- **A day to notice.** A wallet installs by itself only a full day after it first saw the release in the
  log, measured on its own clock (the time written in the log is not trusted, so it cannot be backdated).
  In that day the maintainer, anyone watching the log, or the community can raise the alarm, and the maintainer
  can publish a `withdraw` line: no wallet then installs that release, even by clicking.
- **The person stays in charge.** "Update now" skips the wait, never the checks. Once a new version is in
  place, the wallet restarts into it only when it is idle (no send on its way or being made, and not an open
  password wallet, which a restart would lock), and mining and science carry on as they were: science that
  was off or paused stays that way (maintainer, 2026-12-04; it used to wait for the next open).
- **A key move waits a week, and needs the recovery key.** A `key` line may be signed only by a separate
  recovery key (kept offline, used for nothing else) once the maintainer has made one, so a stolen release key cannot
  move the log to its thief's key. And a release signed by a newly moved key waits a week from when the
  wallet first saw the move, even with "Update now".

## The log

A text file, `goosecoin-wallet.log`, on the repository's `release-log` branch
(<https://github.com/plzgib/goosecoin/blob/release-log/goosecoin-wallet.log>), which wallets read from
`https://raw.githubusercontent.com/plzgib/goosecoin/release-log/goosecoin-wallet.log`. Only the
`release-log` workflow writes it, one line at a time, and only lines that pass every check below.

One entry per line, each line `<signature> <entry>`:

- `<signature>`: 4,840 lower-case hex digits, the ML-DSA-44 signature (FIPS 204, 2,420 bytes) by the release
  key, with the context string `goosecoin|release`, of the bytes `goose3 release log v1\n` followed by
  `<entry>` exactly as it is in the line. (The same key and context also sign the release manifest and
  `SHA256SUMS.txt`, which carry no prefix: the tool signs those two only with the line that names them, after
  it has checked all three against each other. The context keeps
  these signatures apart from every signature on the chain, which uses the same scheme.)
- `<entry>`: a JSON object, written with sorted keys and no spaces:

| field | what |
|---|---|
| `log` | `"goosecoin-wallet"`: an entry of another log signed by the same key never fits this one |
| `n` | the line's number, from 0 |
| `prev` | SHA-256 (hex) of the whole line before, 64 zeros for line 0: the lines are a chain |
| `time` | when it was signed (seconds since 1970; shown to people, never trusted to shorten the wait) |
| `kind` | `release`, `withdraw` or `key` (a kind a wallet does not know is checked and skipped) |
| `version`, `tag` | `release`: the new version (`1.2.3`, always above every earlier release) and its GitHub release tag |
| `manifest_sha256`, `sums_sha256` | `release`: SHA-256 of the release's signed `goosecoin-wallet-manifest.json` and `SHA256SUMS.txt` |
| `version`, `why` | `withdraw`: the version no wallet may install, and why, in plain words |
| `new_key`, `why` | `key`: the release key moves to `new_key` (2,624 hex digits, an ML-DSA-44 public key), signed by the recovery key (or, while there is none, by the key it replaces); later lines use the new key |

Line 0 is signed by the release key built into the wallet (`goose_update::official::ROOT_KEY_HEX`, the key
printed in full in [RELEASE-KEY.md](RELEASE-KEY.md)). The recovery key is built in too
(`goose_update::official::RECOVERY_KEY_HEX`), so only it can sign a `key` line from the first release on.
The entry is written in one spelling only (sorted keys, no spaces, ASCII, whole numbers): the tool refuses
anything else, so no line can mean one thing to one checker and another to the next.

Anyone can check the whole log with standard tools or with:

    python3 -I node/tools/release_log.py verify goosecoin-wallet.log

## What a wallet checks (node/crates/goose-update)

Every 10 minutes (first 2 minutes after it starts), through the proxy setting like every other
request, and only in release builds (a build from source makes no update request at all):

1. Reads the log and checks every line from 0: its signature by the key in force (the recovery key for
   a `key` line), `n`, `prev`, the fields. Any fault refuses the whole log.
2. The log must extend what this wallet saw last time (`update.json` in its data folder: the number of
   lines, the hash of the last, and when it first saw each release and each key move line). Shorter or changed:
   updates stop and the screen says why. An `update.json` that is there but cannot be read, is not a JSON
   object, or has a field of the wrong kind (a length that is text or a fraction) also stops updates
   (forgetting it would accept a rewritten log); only a missing one is a fresh start. The wallet writes it
   whole: a new file beside it, synced to disk, renamed over it, so a power cut does not leave it empty.
   The log must also hold the lines the running version was made after (its checkpoint, below), and a key
   move inside them is already trusted: a fresh install does not wait a week for an old move.
3. Picks the newest release above the running version that is not withdrawn. If this wallet first saw it
   less than the wait ago (20 minutes on the test network, a day on mainnet), it waits (the screen shows when it will install, and an "Update now" button).
   "First saw" is never earlier than the line's own time, so a computer whose clock is far behind cannot
   start the wait in the past. A clock pushed far ahead can still shorten the wait: that is a limit.
4. Fetches the release's `goosecoin-wallet-manifest.json` and its `.sig` from
   `https://github.com/plzgib/goosecoin/releases/download/<tag>/`: the manifest must hash to the log line's
   `manifest_sha256`, carry the signature of the key that signed that line, name the same version and tag,
   and give this computer's program at exactly `<that address><tag>/<file>`.
5. Downloads the program (`goosecoin-wallet-linux-x86_64` or `goosecoin-wallet-windows-x86_64`, the bare
   program, so no unpacking code is needed), checks its size and SHA-256 against the manifest, writes it
   beside the running program under a new random name (never through a file or link already there, so two
   wallets run from one program never meet), syncs it, reads it back, and renames it into place. The wallet
   then restarts into it when it is idle (above).
   A folder the wallet cannot write (a system install) is found before anything is downloaded.
6. At the first look after the next start, the program put in place must say it is (at least) the version
   it was installed as. If it says an older one while the file is still exactly what was written, the
   release did not hold the program it names: the screen says so and the wallet does not install that
   version again (a newer one still installs). A program put back by hand, or a copy started before the
   install, is not counted. This holds for programs that know the rule (3.0.7 on).

Every update request, redirects included, goes only over https to `github.com` or
`*.githubusercontent.com`. A build without `GOOSE_UPDATES=on` (any plain `cargo build`) or without a real
version number (`0.0.0`) makes none. `goosecoin-wallet --check` prints `"updates": "on"` or `"off"`.

The screens see it as `update.check`, `update.now` and the `update` event (UI-CONTRACT.md).

## Making a release (the maintainer, with the signing device)

The version lives in `node/crates/goose-wallet-app/Cargo.toml` (each release raises it, in a PR). The same
PR sets the build's checkpoint, `CHECKPOINT` in `node/crates/goose-update/src/lib.rs` (`official`), to the
log as it stands then: the line count and head that
`python3 -I node/tools/release_log.py verify goosecoin-wallet.log` prints, as `<lines> <head>` (empty
only before the first release; `release_log.py checkpoint goosecoin-wallet.log` checks it, and the build stops
when the log does not hold it). The `goosecoin-wallet release build` workflow
(`.github/workflows/goosecoin-wallet-release.yml`) builds the program with `GOOSE_UPDATES` set by the workflow's `UPDATES` switch (**on** since the launch,
maintainer 2026-12-04; a build made with "off" never checks for or installs updates)
for Linux (on Ubuntu 22.04, for an older C library) and Windows (C runtime
built in, no console window), twice each on separate machines, and refuses to go on unless both builds are
byte-for-byte the same. Every build uses one exact compiler (the workflow's `RUST`), since two compiler
versions make two different programs. It runs on every PR that touches it; a tag makes the draft.

0. The maintainer tags the release commit: `git tag goosecoin-wallet-3.0.0 <commit>` and `git push origin goosecoin-wallet-3.0.0`
   (the tag must match the version in Cargo.toml and be a commit of `main`, or the build stops; a re-run never
   replaces the files of a release that is already published).
1. CI makes the draft with "latest" off. GitHub can still add the "Latest" label when you publish it.
   The draft holds the two bare programs (what wallets update from),
   `goosecoin-wallet-<version>-linux-x86_64.tar.gz` and `goosecoin-wallet-<version>-windows-x86_64.zip`
   for people (made by `node/tools/package_wallet.py`, the same bytes every time; each holds the program,
   README.txt and a small installer, `install.sh` or `install.cmd`, that adds a menu or Start menu entry
   for the person only, no root or admin, and takes it out again with `--uninstall` or `/uninstall`;
   the Windows program carries the goose icon and its name and version), a GitHub build record
   for each, and these steps in its notes. Download its files into a folder `DIST`, and the current log:
   `curl -fsSLO https://raw.githubusercontent.com/plzgib/goosecoin/release-log/goosecoin-wallet.log`
   (for the very first release there is no log yet: make an empty file of that name).
2. **Never upload a file named `manifest.json` to any release.** Goosecoin-2 wallets read that file
   from the latest release here and act on it. Write `goosecoin-wallet-manifest.json` and the log line
   (no key needed):

       python3 -I node/tools/release_log.py manifest --version 3.0.1 --dist DIST
       python3 -I node/tools/release_log.py prepare release --version 3.0.1 --dist DIST --log goosecoin-wallet.log

3. Sign on the signing device ([RELEASE-KEY.md](RELEASE-KEY.md)): `sign --key-file <seed file>` on the
   offline PC (the file can live on a USB stick), or `targets` then `attach` for each signature made elsewhere. Every signature is checked
   against the key in force before it is written. Both first check that the line, the manifest and
   `SHA256SUMS.txt` belong together, and show the SHA-256 of every file of the release: compare them with
   the list in the draft release's notes, **read on another device** (a phone), since that list comes from
   CI and not from the PC the files passed through. `sign` signs only after you type `yes`.
4. Upload `goosecoin-wallet-manifest.json` and its `.sig`, `SHA256SUMS.txt` and its `.sig`, and
   `release-log-entry.txt` to the draft release and publish it. Every release here is a Goosecoin
   wallet release, so the "Latest" label may stay on the newest one.
5. The `release-log` workflow starts by itself. Before anything is appended, a read-only job checks:
   - the line against the whole log, and a release or key line's time against now (10 minutes ahead at most);
   - every file of the release (`release_log.py check`): the manifest and `SHA256SUMS.txt` hash to the line
     and carry the signatures of the key that signed it, the manifest names both programs, and every file
     is exactly the one both lists name, with no file on the release that `SHA256SUMS.txt` leaves out;
   - that the tag's commit is on `main`;
   - GitHub's build record of every file: built by `goosecoin-wallet-release.yml` from that tag and commit,
     on GitHub's own machines;
   - that the Linux program says it is the line's version (`--check`), so a higher number cannot carry an
     older program.

   Then the append job takes only that same line, checks it and every file once more and appends it. The checking tool comes
   from the default branch, not from the tagged commit. From that moment wallets see it, and install it by
   themselves 20 minutes later on the test network (within the hour, counting the log append, GitHub's cache
   and the 10-minute looks), and a day later on mainnet. If a check fails, nothing is appended: fix the release and run
   the workflow by hand with the tag, or take the release down (it is not in the log: there is nothing to withdraw).

**Pulling a release back** during its day: `prepare withdraw --version 3.0.1 --why "..."`, sign the line,
then run the `release-log` workflow by hand (Actions, release-log, Run workflow) and paste the line from
`release-log-entry.txt` into `line`. Wallets that have not installed it never will; the ones that did
(by clicking) show that their version was withdrawn.

## The wait on mainnet (issue 193)

A withdraw is the only defence against a stolen release key or a bad build, and it has to land inside the
wait: notice the line, write and sign a `withdraw` line on the offline device, run the release-log workflow,
then up to 5 more minutes of GitHub's cache. That takes hours, so 20 minutes is fine for testers and too short
for people's funds. The wait is a wallet setting, not a chain rule, so it ships in a normal release.

- The settings are `AUTO_INSTALL_SECONDS` and `CHECK_SECONDS` in `goose_update::official`
  (`node/crates/goose-update/src/lib.rs`). The test network: 20 minutes and 10 minutes. **The mainnet repo
  sets 86,400 (a day) and 3,600 (an hour).**
- A build whose release key or log address is not the test network's (compared by SHA-256, so editing or
  replacing the text does not fool it) is a mainnet build: it never waits less than a day and never looks
  less often than hourly, whatever the settings say, and the test `mainnet_waits_a_day` fails until the
  settings say so too.
- "Update now" still installs at once, with every check. A key move still waits its week.
- Text outside the wallet also names the wait: `node/tools/package_wallet.py` (the README in each download),
  `node/tools/release_log.py`'s help, the top-level README and `UI-CONTRACT.md`. The mainnet repo changes
  them to "a day" with the settings.

## Limits (said plainly)

- An update keeps the program it replaced beside it (`<name>.prev`); a second update before the restart keeps
  the one that is running, not the update that never ran. A wallet that cannot save its count of starts
  (`launch.json`) installs no update and says so. Three failed starts are the limit: before the new program can fail
  four times in a row without a healthy minute (or a quit of its own), the next start puts the old one back,
  restarts into it and never installs that version again. A start that fails while the wallet opens counts too.
  If the start that puts the old one back cannot open the wallet either, it ends there, and the old program
  runs when the wallet is started again. A release withdrawn in the log after it was put
  in place but before the restart is put back the same way. A build that dies before the wallet's own
  start-up code runs cannot do this and needs a download by hand. One that the system will not even start when
  the wallet restarts into it is put back after a few tries, and installed again at a later look; after the third such
  time it is never installed again.
- A thief with the release key could still publish a bad release, in the open, and wallets would install
  it after the wait (20 minutes on the test network, a day on mainnet) unless someone notices and the maintainer
  withdraws it in that time (the maintainer still has the key too). The log makes that loud; it cannot make it impossible. Watching the log is part of the chain-watch work (anyone
  can: `verify` prints every line).
- The log lives on GitHub. Someone who controls GitHub could show one wallet a log nobody else sees; that
  wallet only notices if it had seen the real log before. A second copy of the log elsewhere, which
  wallets compare, is a later step.
- The recovery key is built in from 1.0.0, so a thief with the release key alone cannot sign a `key` line.
  A thief with both keys could; the move is public and wallets wait a week before installing anything it
  signs, but the only remedy would be a new wallet build.
- Wallets read the log through `raw.githubusercontent.com`, which may serve a copy up to five minutes old
  (`Cache-Control: max-age=300`, measured 12-03): a `withdraw` reaches wallets up to five minutes late, and
  "Update now" in those minutes still installs.
- The manifest is signed as plain bytes, in goosecoin-2's `manifest.json` format, with the same key. That is
  safe because a goosecoin-2 wallet finds no package of its own in it and this wallet takes only
  the manifest whose SHA-256 is in the log; it rests on the two package name sets never overlapping.
- The wallet's download refuses a body shorter than its `Content-Length`. A body sent with no length at
  all and cut short would be taken as whole; GitHub always sends a length today (measured 12-03), and the
  manifest's SHA-256 would refuse such a program anyway.
- On Windows the program swap is two renames (a second update before the restart needs only one); a cut
  between them leaves the old program as `<name>.prev` (rename it back). If `<name>.prev` is gone, a new
  version that fails cannot be put back: the previous version is on the release page.
- The `release-log` branch must be protected by the maintainer (no force-push, no deletion, only the workflow pushes):
  nothing in the repository can enforce that by itself.
- goosecoin-2's Python wallets do not read this log, and their releases live in another repository.
