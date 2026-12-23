# BOINC with the wallet

The wallet runs a BOINC client of its own for GPU science, and drives only that one. On Windows the official
client comes with the wallet, so GPU science needs no separate install (g, 12-03). On Linux the wallet ships
no BOINC: it runs the client the distribution installed, as a program in a folder of its own (see "Linux"
below). Everything under "How the wallet runs it" holds for both.

## What ships (Windows)

`goosecoin-wallet-<version>-windows-x86_64.zip` holds the wallet next to a `boinc` folder:

| File | What |
|---|---|
| `boinc/boinc.exe` | the BOINC 8.2.11 client, unchanged (the same file the goosecoin-2 wallets bundled) |
| `boinc/boinccmd.exe` | BOINC's own command-line tool, unchanged (shipped and checked; the wallet itself talks to the port) |
| `boinc/COPYING`, `boinc/COPYRIGHT` | BOINC's licence (LGPL) and copyright notice |

Both programs come from the Space Sciences Laboratory's official installer
(`https://boinc.berkeley.edu/dl/boinc_8.2.11_windows_x86_64.exe`). `node/tools/boinc-pins.json` pins the
installer and every file by SHA-256; `node/tools/fetch_boinc.py` downloads and unpacks it (needs `7z`) and
refuses anything that does not match; `node/tools/package_wallet.py --boinc-dir DIR` puts the files in the zip
and refuses a folder that does not match. The wallet itself checks both programs against the same hashes
(`crates/goose-wallet-app/src/bundle.rs`) before every start and runs nothing else.

## How the wallet runs it

- **Own folder, own port, own client.** Data in `%LOCALAPPDATA%\GOOSECOIN-3\science` (Linux:
  `$XDG_DATA_HOME/GOOSECOIN-3/science`, else `~/.local/share/GOOSECOIN-3/science`), control port 31428. A mainnet
  wallet uses `GOOSECOIN-MAIN` and port 31429, so a testnet and a mainnet wallet's clients can run side by side.
  It never touches `C:\Program Files\BOINC` or `C:\ProgramData\BOINC` (Linux: the BOINC service and
  `/var/lib/boinc*`), nor a BOINC the person runs.
- **Only while science is on.** The wallet starts it when GPU science is turned on (and for a Kessler sign-in
  or sign-out), keeps it while science is paused, and stops it when science is turned off and when the wallet
  quits. A killed or crashed wallet ends it too (Windows: a job object; Linux: see below), and the next start
  reads "off" until the person turns science on (a pause in force reads "paused" and is left to run out).
  Science starts off.
- **GPU only.** BOINC may use one CPU core (`max_ncpus_pct` 1, which feeds the GPU), and the wallet ends any
  task that would compute on the CPU: at each start of the client the CPU mode (and the GPU mode unless science
  may run) is set to "never" first, since a crash or kill can leave "auto" saved; the CPU tasks are ended; only
  then is the CPU mode "auto". A CPU task that arrives later is ended at the next look (within 10 s). Each task
  ended counts at Kessler as a failed task; after 3, or if one cannot be ended, the Science screen says so and
  asks the person to turn off "Use CPU" in their Kessler preferences. BOINC's CPU mode is "auto" while science runs, never
  "never": in BOINC 8.2.11 CPU "never" suspends every task, the GPU's too ("Suspending computation - user
  request"; `check_suspend_processing` looks at the GPU mode only when the CPU is free). Until 2026-12-03 the
  wallet set it to "never", and on the 1.0.0 test PC 26 GPU tasks waited and none started. The client is left
  at CPU "never" when it quits.
  The GPU follows the wallet's switch and the rule in `UI-CONTRACT.md` (off and pause are never overridden;
  only the person's turn-on or resume gives the GPU back).
- **Quiet.** `--suppress_net_info` (the PC's name and local address stay off the project's server),
  `--no_info_fetch`, no contact with BOINC's reference site, a 15 GB disk cap.
- **Its own password, never read from a file.** Before every start the wallet makes a new control password
  (32 hex characters, 128 random bits), writes it into the client's own folder as `gui_rpc_auth.cfg` (mode
  0600 on Linux: this account only) for the client to load, and keeps it in memory. It then talks to the client directly on
  127.0.0.1:31428 (mainnet 31429; BOINC's GUI RPC, the way BOINC Manager does), logging in with that password. It never reads
  a BOINC password file, its own client's or any other BOINC's. (Until 2026-12-03 it used `boinccmd`, which on
  Windows took the password of a BOINC named in the registry, such as a leftover `C:\ProgramData\BOINC`, and
  so every call failed.) The Kessler account key goes to the client over the port, not on a command line.
- **A client it cannot talk to does not run.** If the client does not answer (a minute after it last answered,
  or at once when science is off or the wallet quits), the wallet ends it and says why on the Science screen; it
  is not started again by itself for five minutes. A client just started gets five minutes to answer for the
  first time while science is on or a sign-in needs it (BOINC 8.2.11 looks into every WSL distro before it
  answers; 65 seconds were measured with 7 distros, #85), and the screen says "Science is starting". While
  science is paused or held (and no sign-in needs the client), the wait stays one minute, and a client the wallet
  had to end is not started again until science may run. A client that answers but keeps refusing a stop for a
  minute is ended the same way; meanwhile the wallet sets its CPU mode to "never", which holds the GPU's tasks too.

## Linux: the distribution's client

The wallet runs the BOINC client of the PC's own package (`boinc-client` on Debian, Ubuntu, Fedora and openSUSE,
`boinc-nox` on Arch), the same way the Windows wallet runs its bundled one. The package's service is not used and never
touched; it may run beside the wallet's client (the wallet starts its own with `--allow_multiple_clients`, in
its own folder and on its own port).

- **Which file.** `/usr/bin/boinc`, else `/usr/bin/boinc_client` (`/usr/local/bin` is not looked in). Every
  distribution builds its own client, so there is no hash to pin (the SHA-256 pin is Windows only). Instead the
  wallet runs the file only if it is a regular file (a link is judged by its target) owned by root that neither
  its group nor anyone else can write, and checks that again before every start. Whoever can replace such a
  file is root already. A file that fails the check is not run, and the Science screen says so in words; the
  wallet then does not fall back to driving a BOINC the person runs.
- **Same as Windows.** Own folder, port 31428 (mainnet 31429; inside WSL 31438 and 31439, because WSL forwards a distro's
  localhost ports to Windows, where a Windows wallet's client already has 31428 or 31429), a fresh 128-bit control password written as `gui_rpc_auth.cfg`
  (mode 0600, in a folder of mode 0700) and never read back, the same flags (`--suppress_net_info`,
  `--no_info_fetch`, the 15 GB disk cap and the GPU-only CPU guard from the settings the wallet writes), and
  the same rules: started only while science is on or paused (or for a Kessler sign-in or sign-out), stopped
  when science is turned off and when the wallet quits. Off and pause are never overridden; only the person's
  turn-on or resume gives the GPU back. The wallet never reads another BOINC's password file. The one thing it reads from an installed BOINC is the Kessler@Home account file, read-only, for one job, and only after the person has said yes to "use the Kessler account from your BOINC?" (it keeps no copy of the key; before the yes it only checks that the file can be opened).
- **It ends with the wallet, even if the wallet is killed.** The client is started as
  `setpriv --pdeathsig KILL -- boinc ...` (util-linux's `setpriv` sets the signal, then becomes the client, so
  the process is the client itself). The kernel then kills the client when the wallet's process is gone: a
  normal quit, a crash or `kill -9` (tested: gone at once). The signal follows the thread that started the
  client, not the process, and the wallet starts it from many short-lived threads, so every client is started by
  one thread of its own that lives as long as the wallet. A science task the client had started ends by BOINC's
  own rule for a task whose client is gone. No library or crate is added for this. Without `setpriv` the wallet
  would be unable to promise it, so it then has no client of its own on Linux.
- **The old way, kept as a fallback.** Where there is no distribution client, or no `setpriv`, the wallet
  drives the BOINC already on the PC (the service on port 31416) through `boinccmd`, as it did before: it never
  installs, starts or stops it, and quitting only sets its GPU to "never". That code is shared with the
  Windows build without a bundle, so it stays. The screen shows which one it is (`client`: "bundled" for the
  wallet's own client, "installed" for the fallback, "none").
- **NVIDIA under WSL.** The driver's CUDA library is in `/usr/lib/wsl/lib`. BOINC looks for `libcuda.so`,
  which the loader's cache does not list there, so the wallet adds that folder at the end of the client's
  `LD_LIBRARY_PATH` when it holds `libcuda.so` (tested on Fedora 42 under WSL2 with BOINC 8.2.4: without it
  "No usable GPUs found", with it the GPU is found). Native Linux is not touched.
- **Test.** `cargo test -p goose-wallet-app --test distro_client -- --ignored --nocapture` runs the real client
  without a window: no client before science is on, one while it is on, gone within 10 seconds of switching
  science off, of the wallet closing and of the wallet being killed. It needs the package and port 31428 (31438 inside WSL).

## Traffic and the proxy setting

The wallet's own requests (the Kessler sign-in, the goose pool, nodes) follow the proxy setting, and so does the
BOINC client the wallet runs: its traffic to kesslerathome.org (scheduler requests, downloads of the science app,
uploads) goes through the same proxy.

- **How.** The wallet writes the proxy into `proxy_info` in the client's `cc_config.xml` before every start. BOINC
  (read in the 8.2.11 source, and the same in 7.16 and 7.18 for the Linux packages) loads that file before its first
  contact and gives every request of its own to the proxy named there. `socks5_remote_dns` makes a SOCKS5 proxy look
  the names up (`CURLPROXY_SOCKS5_HOSTNAME`), so this PC does not ask for them; an HTTP proxy always does.
  `no_autodetect` turns Windows' own proxy search off. The variables `NO_PROXY` and `no_proxy` are not passed on to
  the client then: libcurl would leave the proxy out for the hosts they name.
- **A change.** BOINC takes a new proxy while it runs but not the end of one, so for any change the wallet asks the
  running client to leave at once and starts it again with the new setting; science goes on from BOINC's last save.
- **An address BOINC may read another way** (anything but letters, digits and `.-_:`) is not written: the client is
  not started, and the Science screen says why. It never runs without the proxy the person set.
- **The BOINC the person installed** (the fallback above) keeps its own proxy setting: the wallet does not change it,
  and says so in Settings and on the Science screen.
- **Not covered.** A science app is a program of the project's own; BOINC does its downloads and uploads, and has no
  way to put an app's own connections, if it made any, through a proxy. With no proxy set in the wallet the client
  reads the PC's `HTTP_PROXY` and `SOCKS5_SERVER` variables, as any BOINC does.
- **Tested** with a stand-in for the client (`tests/science_proxy.rs`), not with BOINC's real traffic.
