# Mining faster with huge pages

The built-in miner (RandomX) reads a 2 GiB dataset all the time. Held in huge pages ("large pages" on Windows), that
memory needs far fewer address look-ups, so the same CPU finds more hashes a second. The hashes are the same: this is
only how the memory is held, not a chain rule.

The wallet always tries huge pages first. When the computer does not allow them it mines with normal memory, as
before. It never changes system settings or asks for admin rights by itself: turning huge pages on is your choice.
The log says which it got, in the line `RandomX fast mode: dataset built in ...`:

- `huge pages on`: nothing to do.
- `transparent huge pages asked of the kernel` (Linux): usually most of the gain already; the steps below give the rest.
- `huge pages off`: follow the steps below for your system, then restart the wallet.

Measured (fast mode, `cargo test --release -p goose-ffi --test randomx fast_timing -- --ignored --nocapture`):

| Computer | Threads | Normal memory | Huge pages | Gain |
|---|---|---|---|---|
| 4-core cloud Linux VM | 1 | 299 H/s | 403 H/s | +35% |
| 4-core cloud Linux VM | 4 | 1,204 to 1,314 H/s | 1,562 to 1,586 H/s | +21% to +30% |

## Windows

Windows hands out large pages only to accounts that hold the right "Lock pages in memory".

1. Press Start, type `secpol.msc` and open Local Security Policy (Windows Pro, Enterprise and Education; Windows Home
   does not have this tool).
2. Go to Local Policies, then User Rights Assignment, and open "Lock pages in memory".
3. Click Add User or Group, type your Windows user name, click Check Names, then OK twice.
4. Sign out of Windows and back in (the right only takes effect at sign-in), then start the wallet.

Large pages cannot be paged out, so while the wallet mines it keeps 2 GiB of RAM to itself; it lets go when mining
stops. Windows may still refuse when its memory is fragmented after a long uptime; a restart helps.

## Linux

Reserve enough 2 MiB huge pages: 1,040 for the dataset, one for each mining thread, and a few spare.

```sh
sudo sysctl -w vm.nr_hugepages=1100
echo 'vm.nr_hugepages=1100' | sudo tee /etc/sysctl.d/90-goosecoin-hugepages.conf   # keep it after a restart
```

Reserved huge pages (about 2.2 GiB here) are taken from RAM for good until you set the number back to 0. Without them
the wallet asks for transparent huge pages, which works when
`cat /sys/kernel/mm/transparent_hugepage/enabled` shows `[madvise]` or `[always]`.

## macOS

Intel Macs may get superpages; Apple silicon Macs mine with normal memory. Nothing to set.

## Turning it off

Start the wallet or node with `GOOSE_RANDOMX_LARGE_PAGES=off` to mine with normal memory only.
