# Details

How each part of portdash behaves, and where its limits are. For a short introduction, see the [README](../README.md). For what is still open, see the [roadmap](ROADMAP.md).

Everything here describes Linux, except the [macOS](#macos) section.

## Finding listening sockets

portdash reads `/proc/net/tcp` and `/proc/net/tcp6`, and keeps only the sockets in the LISTEN state, sorted by port. The result matches `ss -ltn`. A missing `tcp6` file means IPv6 is turned off, and is fine.

It finds each socket's owners by scanning `/proc/<pid>/fd`, which matches `ss -ltnp`. The name, command, working directory and other process details come from `/proc/<pid>`.

Known limits:

- Only TCP is read, so programs that use UDP are not listed.
- Without `sudo` you can only read your own processes, so sockets of other users have no known owner.
- A published Docker port shows `docker-proxy` as its owner (with `sudo`) or no owner (without), never the program inside the container. Stop it with `docker stop`, not `portdash kill`.

## Finding the project

The project is found by walking up from the owner's working directory to the nearest folder with a marker such as `.git`, `package.json` or `Cargo.toml`. That folder's name is the project. The walk stops before your home folder, so home itself is never a project.

Known limit: home is read from `$HOME`, which is the home of the user running portdash and not of each process owner. Under `sudo` that is `/root`, so `/home/<user>` is not protected and a marker directly in it would label processes running there.

## `portdash list`

Prints one row per listening socket, sorted by port:

```
PORT   ADDRESS     PID         PROCESS  PROJECT
5432   ::1         -           -        -
8765   127.0.0.1   1948479     python3  demo-app
8767   127.0.0.1   2460215 +3  python3  portdash
```

When several processes share a socket (a forked server), the row shows the first PID and `+N` for the others. Sockets with an unknown owner show `-`, and a footer on stderr says how many, like `11 ports have unknown owners (try sudo)`.

The full command is left out of the table because it can run to thousands of characters. Control characters in names show as `�`, and wide characters such as Japanese line up, so odd names can't break the table.

`--json` prints every socket with its address, port, project and owners. Each owner has its PID, name, full command and working directory, with `null` for anything unknown.

Results go to stdout and messages to stderr, so `portdash list --json | jq` stays clean. `portdash list | head -1` exits quietly instead of panicking on the closed pipe.

## `portdash kill <port>`

Lists every process holding the port and asks `stop it? [y/N]`. `--yes` skips the question.

1. SIGTERM goes to the main process, meaning an owner whose parent is not also an owner, so a server with workers can shut them down itself.
2. If anything is still running after 5 seconds, every remaining owner gets SIGKILL. `--force` skips the first step and sends SIGKILL right away.

Before each signal it refuses PID 0, 1 and its own PID, and re-reads the process start time, so a PID that was reused by another process is skipped. A zombie (exited, waiting for its parent) counts as stopped.

It exits with 1 if nothing is listening, the owner belongs to another user, or something could not be stopped.

Known limit: a PID can still be reused in the tiny gap between the check and the signal. A `pidfd` would close it.

## The dashboard

`portdash` with no command opens a full-screen view with the same columns as `portdash list`. `q`, `Esc` or `Ctrl+C` quits, and the terminal is always restored, even after a panic.

It needs a terminal, so piping it, like `portdash | cat`, prints a message pointing to `portdash list` and exits with 1.

### Refreshing

The table updates every 2 seconds, or right away with `r`. Scans run on their own thread, so a slow scan never blocks the keys. If a scan fails, the last list stays on screen and the footer shows the error. A release build uses about 0.7% of one CPU core when idle on my machine.

### Moving

The arrow keys or `j`/`k` move the highlighted row and wrap around at the ends. `g`/`Home` and `G`/`End` jump to the first and last row, and the table scrolls to keep the selection in view. The highlight stays on the same server when rows move, and on the same row number if that server stops.

Known limit: `PageUp` and `PageDown` do nothing.

### Filtering and sorting

`/` starts a filter: the rows narrow as you type, matching the port, process or project in any letter case. `Enter` keeps the filter, and `Esc` clears it.

`s` cycles the order through port, process, project and newest (the most recently started process first).

At startup only your own ports are shown, which hides most system services, and `m` shows every user's. Under `sudo`, "yours" still means the user who ran `sudo`.

The title says what you are looking at, like `portdash: 3 of 12 shown, sort: port, mine only`. Moving, refreshing and stopping use only the visible rows.

### Details panel

A panel under the table shows more about the selected server: every PID, the user, the parent process, the project folder, the working directory, uptime, memory and the full command. The parent often explains why a server comes back after you stop it, for example `nodemon`. If the owner is hidden, the panel still shows the port and user and suggests `sudo`.

`i` hides the panel, and it hides by itself in a window shorter than 16 lines.

Command lines can contain passwords, so check the panel before sharing a screenshot.

### Stopping a server

`x` stops the selected server (`k` already means up). A popup shows its port, address, process and project, and waits for `y` to stop it or `n`/`Esc` to cancel. The target is fixed when the popup opens, so a refresh can't change what gets stopped.

Stopping works like `portdash kill` without `--force`. The footer shows `stopping port 8765...` and then the result for about 4 seconds, and the row goes away as soon as the stop finishes. If the owner is unknown, there is no popup, and the footer suggests `sudo` instead.

Known limit: the dashboard stays usable during a stop, but only one runs at a time. Pressing `x` again shows `already stopping port 8765, please wait`.

## macOS

macOS is not supported yet. The code for reading ports and PIDs is there, but the program does not build on macOS at the moment, because the stop code and the dashboard exist only for Linux. The [roadmap](ROADMAP.md#macos) lists what is missing.

What the existing code does:

- It runs `/usr/sbin/lsof`, so no extra install is needed, and matches `lsof -nP -iTCP -sTCP:LISTEN`.
- `list` prints each listening socket as `address:port: [pids]`, sorted by port, with IPv6 in brackets, like `[::1]:6379: [1593]`, and then a line with socket counts. This is development output, not the final format. `--json` is ignored.
- There are no process details and no project names.

Known limit: without `sudo`, `lsof` shows only your own user's ports, so other users' ports are missing from the list instead of showing an unknown owner. On my machine that hides Postgres on 5432 and `launchd` on 8021. Avoiding `lsof` would need unsafe code, which is not worth it for a dev server dashboard.

## Errors

Errors read as sentences that name the input, like `skipping <line>: uid is not a valid number: "abc"`.

## Development

```sh
cargo run
cargo run -- list
cargo run -- kill 8765
cargo test
```

The unit tests sit next to the code they check, and draw the dashboard on a fake terminal. `tests/cli.rs` runs the real program against real servers (Linux only). CI runs the format check, clippy and the tests on every push.

portdash was also checked by hand with deleted folders, 900 open ports, `sudo`, `NO_COLOR` and Docker.

The demo GIF is recorded from [demo.tape](demo.tape).
