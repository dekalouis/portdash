# Progress and details

I'm building portdash stage by stage as a way to learn Rust and systems programming. This file keeps track of the stages and explains how each part behaves. For a short introduction, see the [README](../README.md).

## Status

- [x] Stage 1: project setup
- [x] Stage 2: read the TCP sockets (macOS through `lsof`, Linux through `/proc/net/tcp`)
- [x] Stage 3: parse one socket into a struct (Linux from `/proc/net/tcp`, macOS from `lsof`)
- [x] Stage 4: decode IPv4 addresses and list only LISTEN sockets, sorted by port (Linux matches `ss -4ltn`, macOS matches `lsof -nP -iTCP -sTCP:LISTEN -a -i4`)
- [x] Stage 5: add IPv6 (Linux merges `/proc/net/tcp6` and matches `ss -ltn`, macOS gets it from the same `lsof` call and matches `lsof -nP -iTCP -sTCP:LISTEN`)
- [x] Stage 6: map sockets to PIDs (Linux scans `/proc/<pid>/fd` and matches `ss -ltnp`, macOS groups the `lsof` records by socket). A forked server shows both PIDs on both
- [x] Stage 7: read process details (Linux reads `/proc/<pid>/stat`, `cmdline` and `cwd` and shows name, command and working directory under each listener. macOS not done yet)
- [x] Stage 8: detect the project (Linux walks up from the working directory to the nearest folder with a marker such as `.git`, `package.json` or `Cargo.toml`, stops before `$HOME`, and shows the folder name as the last column. macOS not done yet)
- [x] Stage 8a: readable errors (`ParseError` implements `Display` and `Error`, with a separate variant for bad addresses, and warnings print with `{}` instead of `{:?}`)
- [x] Stage 9: the list command (`portdash list` prints an aligned table with one row per socket, `--json` prints the full data, a footer counts ports with unknown owners, and a closed pipe exits quietly. macOS not done yet)
- [x] Stage 10: the kill command (`portdash kill <port>` asks first, sends SIGTERM to the main process, waits up to 5 seconds, then sends SIGKILL to any owner still alive. It refuses PID 0, 1 and its own, and re-checks the start time so a reused PID is never hit. macOS not done yet)
- [x] Stage 11: the first screen (`portdash` with no arguments opens a full-screen view that quits on `q`, `Esc` or `Ctrl+C` and always restores the terminal, even after a panic. Without a terminal, like `portdash | cat`, it prints a message and exits with 1)
- [x] Stage 12: the real table (the dashboard scans once at startup and shows the same columns as `portdash list` in a bordered table with a key footer, or a centered message when nothing is listening. Tests draw it on a fake terminal)
- [x] Stage 13: move through the list (arrows or `j`/`k` move a highlighted row and wrap around at both ends, `g`/`Home` and `G`/`End` jump to the first and last row, and the table scrolls to keep the selection visible. Key handling is tested without a terminal. Page keys are left out for now)
- [x] Stage 14: live refresh (a scan thread and an input thread send messages to the main loop over a channel, so the table updates every 2 seconds and a slow scan never blocks the keys. The selection follows the same address and port when rows move, `r` refreshes right away, and a failed scan keeps the last list and shows the error in the footer)
- [x] Stage 15: stop from the dashboard (`x` opens a popup for the selected server, `y` stops it on a background thread with the same code as `portdash kill`, and the footer shows the progress and the result. The target is fixed when the popup opens, so a refresh can't change what gets stopped. macOS not done yet)
- [x] Stage 16: filter and sort (`/` filters by port, process or project while you type, `s` changes the order, and `m` shows or hides other users' ports. The title counts the visible rows, and moving, refreshing and stopping all use only those rows. macOS not done yet)
- [x] Stage 17: the details panel (shows the selected server's process, user, parent, project, folder, uptime, memory and full command under the table. `i` turns it off, and a short window hides it. All of it comes from the scan, so drawing never reads `/proc`. macOS not done yet)
- [x] Stage 19: robustness (odd names can't break the table: control characters show as `�` and wide characters such as Japanese line up. Integration tests run the real program against real servers. Checked with deleted folders, 900 open ports, `sudo`, `NO_COLOR` and Docker, with the limits listed in the README. macOS not done yet)
- [ ] Stage 20: ship it (in progress)
  - [x] MIT license, package info and a smaller release build
  - [x] CI runs the format check, clippy and tests on every push
  - [x] README for new users, with a demo GIF recorded from `docs/demo.tape`
  - [ ] Finish the macOS side first. The steps below wait for it
  - [ ] Release workflow: pushing a version tag builds a program that runs without installing Rust (a static `musl` build on Linux)
  - [ ] Test the install on a clean machine
  - [ ] `cargo publish` version 0.1.0 (permanent, the dry run already passes on Linux)

### Progress per device

| Device | Last finished stage |
|---|---|
| macOS | Stage 6 |
| Linux | Stage 19 (Stage 18, restart, comes later) |

## Near future plans

Stage 18 (restart), the macOS side and the rest of Stage 20 are still open. These are the optional ideas from Stage 21.

Small:

- [ ] Exposure warning: mark servers on `0.0.0.0` or `::`, which other devices on the network may be able to reach
- [ ] Open in browser: a key that opens `http://localhost:<port>` for the selected server
- [ ] `portdash free`: print a port nobody is using
- [ ] `portdash why <port>`: explain in one sentence what holds a port and how to free it

Medium:

- [ ] Docker names: show the container's name instead of `docker-proxy`
- [ ] `pidfd`: close the tiny gap where a PID could be reused just before the signal

Big:

- [ ] `portdash run -- <command>`: start the server from portdash, so it can always be restarted and its logs can be shown
- [ ] Local domains: names like `https://shop-frontend.localhost` instead of port numbers

Only if someone asks: a config file, themes, mouse support and UDP sockets.

## Run

```sh
cargo run
cargo run -- list
cargo run -- list --json
cargo run -- kill 8765
cargo run -- kill 8765 --yes --force
cargo run -- --help
```

On macOS this runs `/usr/sbin/lsof`, so no extra install is needed. It prints each listening socket as `address:port: [pids]`, sorted by port, with IPv6 in brackets, like `[::1]:6379: [1593]`. Without `sudo`, only your own user's ports are visible, so other users' ports are missing from the list instead of showing an unknown owner. On my machine that hides Postgres on 5432 and `launchd` on 8021. (I don't feel it's worth the trouble writing unsafe code for a dev server dashboard :P)

On Linux it reads `/proc/net/tcp` and `/proc/net/tcp6` (a missing `tcp6` file is fine), finds each socket's owners by scanning `/proc/<pid>/fd`, and prints one row per listening socket, sorted by port:

```
PORT   ADDRESS     PID         PROCESS  PROJECT
5432   ::1         -           -        -
8765   127.0.0.1   1948479     python3  demo-app
8767   127.0.0.1   2460215 +3  python3  portdash
```

When several processes share a socket (a forked server), the row shows the first PID and `+N` for the others. The project is found by walking up from the owner's working directory to the nearest folder with a marker such as `.git`, `package.json` or `Cargo.toml`. The walk stops before your home folder, so home itself is never a project. Known limit: home is read from `$HOME`, which is the home of the user running portdash and not of each process owner. Under `sudo` that is `/root`, so `/home/<user>` is not protected and a marker directly in it would label processes running there.

`--json` prints every socket with its address, port, project and owners. Each owner has its PID, name, full command and working directory, with `null` for anything unknown. The full command is left out of the table because it can run to thousands of characters.

Without `sudo` you can only read your own processes, so other users' sockets show `-` and a footer on stderr says how many, like `11 ports have unknown owners (try sudo)`. Results go to stdout and messages to stderr, so `portdash list --json | jq` stays clean, and `portdash list | head -1` exits quietly instead of panicking on the closed pipe.

`kill <port>` lists every process holding the port and asks `stop it? [y/N]` (skip it with `--yes`). It sends SIGTERM to the main process, meaning an owner whose parent is not also an owner, so a server with workers can shut them down itself. If anything is still running after 5 seconds, every remaining owner gets SIGKILL. `--force` sends SIGKILL right away. Before each signal it refuses PID 0, 1 and its own PID, and re-reads the process start time, so a PID that was reused by another process is skipped. A zombie (exited, waiting for its parent) counts as stopped. It exits with 1 if nothing is listening, the owner belongs to another user, or something could not be stopped. Known limit: a PID can still be reused in the tiny gap between the check and the signal, which a pidfd would close.

Running `portdash` with no command opens the dashboard: the same columns as `portdash list` in a bordered table, refreshed every 2 seconds, or right away with `r`. The arrow keys or `j`/`k` move the highlighted row and wrap around at the ends, `g`/`Home` and `G`/`End` jump to the first and last row, and the table scrolls to keep the selection in view. The highlight stays on the same server when rows move, and on the same row number if that server stops. If a scan fails, the last list stays on screen and the footer shows the error. A release build uses about 0.7% of one CPU core when idle on my machine. `q`, `Esc` or `Ctrl+C` quits. It needs a terminal, so piping it, like `portdash | cat`, prints a message pointing to `portdash list` and exits with 1.

`/` starts a filter: the rows narrow as you type, matching the port, process or project in any letter case. `Enter` keeps the filter, and `Esc` clears it. `s` cycles the order through port, process, project and newest (the most recently started process first). At startup only your own ports are shown, which hides most system services, and `m` shows every user's. Under `sudo`, "yours" still means the user who ran `sudo`. The title says what you are looking at, like `portdash: 3 of 12 shown, sort: port, mine only`.

A panel under the table shows more about the selected server: every PID, the user, the parent process, the project folder, the working directory, uptime, memory and the full command. The parent often explains why a server comes back after you stop it, for example `nodemon`. If the owner is hidden, the panel still shows the port and user and suggests `sudo`. `i` hides the panel, and it hides by itself in a window shorter than 16 lines. Command lines can contain passwords, so check the panel before sharing a screenshot.

`x` stops the selected server (`k` already means up). A popup shows its port, address, process and project, and waits for `y` to stop it or `n`/`Esc` to cancel. Stopping works like `portdash kill` without `--force`: SIGTERM first, then SIGKILL if it is still running after 5 seconds. The dashboard stays usable in the meantime, but only one stop runs at a time, so pressing `x` again shows `already stopping port 8765, please wait`. The footer shows `stopping port 8765...` and then the result for about 4 seconds, and the row goes away as soon as the stop finishes. If the owner is unknown, there is no popup, and the footer suggests `sudo` instead.

Run the tests with:

```sh
cargo test
```

The unit tests sit next to the code they check. `tests/cli.rs` runs the real program (Linux only).

## Debug output

Errors read as sentences that name the input, like `skipping <line>: uid is not a valid number: "abc"`. On macOS the PID list after each address (`[1234, 1235]`) is still Rust's `Debug` format and is temporary until its side of Stage 9 replaces it with a table.
