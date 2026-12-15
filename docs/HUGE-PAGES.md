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

On a computer with under 6 GB of memory the wallet does not ask for huge pages (2 GiB the system can never page out
would squeeze every other program), and when less than about 3 GB is free it mines in light mode (the line
`too little free memory for fast mode`): a dataset partly paged out to disk mines slower than light mode.
`GOOSE_RANDOMX=fast` skips that check.

## How many threads

Each RandomX thread keeps a 2 MiB scratchpad in the CPU's last-level (L3) cache. More threads than the cache holds
push each other out and every thread slows down, so the most hashes usually come from one thread per 2 MiB of L3
(a Ryzen 7 5825U with 16 MiB: 8 threads, not 15). The wallet reads the cache size and its Settings presets top out at
that number ("Flat out"); the thread dial still goes to every thread but one, so you can try more.

Measured (fast mode, `cargo test --release -p goose-ffi --test randomx fast_timing -- --ignored --nocapture`):

| Computer | Threads | Normal memory | Huge pages | Gain |
|---|---|---|---|---|
| Windows 11, Intel i7-13700K | 1 | 460 to 464 H/s | 636 to 649 H/s | +39% |
| Windows 11, Intel i7-13700K | 4 | 1,967 to 2,038 H/s | 2,389 to 2,414 H/s | +20% |
| 4-core cloud Linux VM | 1 | 299 H/s | 403 H/s | +35% |
| 4-core cloud Linux VM | 4 | 1,204 to 1,314 H/s | 1,562 to 1,586 H/s | +21% to +30% |

## Windows

Windows hands out large pages only to accounts that hold the right "Lock pages in memory".

1. Press Start, type `secpol.msc` and open Local Security Policy (Windows Pro, Enterprise and Education; Windows Home
   does not have this tool).
2. Go to Local Policies, then User Rights Assignment, and open "Lock pages in memory".
3. Click Add User or Group, type your Windows user name, click Check Names, then OK twice.
4. Sign out of Windows and back in (the right only takes effect at sign-in), then start the wallet.

Windows Home has no Local Security Policy tool and no simple built-in way to give this right yet; the wallet mines
with normal memory there. `whoami /priv` in a terminal shows `SeLockMemoryPrivilege` when your account has the right
("Disabled" there is normal: the wallet switches it on for itself, without admin rights or a prompt).

Large pages cannot be paged out, so while the wallet mines it keeps 2 GiB of RAM to itself; it lets go when mining
stops. Windows may still refuse when its memory is fragmented after a long uptime; a restart helps.

## Linux

Reserve enough 2 MiB huge pages: 1,040 for the dataset, one for each mining thread, and a few spare.

```sh
sudo sysctl -w vm.nr_hugepages=1100
echo 'vm.nr_hugepages=1100' | sudo tee /etc/sysctl.d/90-goosecoin-hugepages.conf   # keep it after a restart
```

Check that the kernel found room for them with `grep HugePages_Total /proc/meminfo` (it can reserve fewer without
saying so). Reserved huge pages (about 2.15 GiB here) are taken from RAM until you set the number back to 0. Without them
the wallet asks for transparent huge pages, which works when
`cat /sys/kernel/mm/transparent_hugepage/enabled` shows `[madvise]` or `[always]`.

## macOS

Macs mine with normal memory (an Intel Mac may get huge pages for the small per-thread memory only). Nothing to set.

## Turning it off

Start the wallet or node with `GOOSE_RANDOMX_LARGE_PAGES=off` to mine with normal memory only. In a container with a
huge-page limit the node checks its own cgroup limit, but setting this is the safe choice there.
