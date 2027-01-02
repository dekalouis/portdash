# portdash

[![CI](https://github.com/dekalouis/portdash/actions/workflows/ci.yml/badge.svg)](https://github.com/dekalouis/portdash/actions/workflows/ci.yml)

A terminal dashboard that shows which project is listening on which port, and stops it safely.

![Finding a server by project name in portdash and stopping it](docs/demo.gif)

## Why

I kept starting a server and finding out that its port was already in use. Then I had to find out what was on it: a system service, so I had to pick another port, or something I could stop.

`ss -ltnp` shows the port and the PID, but not which project it belongs to. portdash shows the project next to the port, and stops the server with one key and a confirmation.

It was also a way for me to learn Rust with a more hands-on approach.

## Install

Linux only for now. You need [Rust](https://rustup.rs).

```sh
cargo install --git https://github.com/dekalouis/portdash
```

## Usage

| Command | What it does |
|---|---|
| `portdash` | Opens the dashboard, refreshed every 2 seconds |
| `portdash list` | Prints the table once |
| `portdash list --json` | Prints everything as JSON, for scripts |
| `portdash kill 3000` | Shows what is on port 3000, asks, then stops it |

Add `--yes` to `kill` to skip the question.

Keys in the dashboard:

| Key | What it does |
|---|---|
| `↑` `↓` or `j` `k` | Move |
| `g` `G` or `Home` `End` | First or last row |
| `/` | Filter by port, process or project |
| `s` | Change the sort order |
| `m` | Show only your own servers, or everyone's |
| `i` | Show or hide the details panel |
| `x` | Stop the selected server, after a confirmation |
| `r` | Refresh now |
| `q` or `Esc` | Quit |

The dashboard starts with only your own servers. The details panel shows full commands, which can contain passwords, so check it before you share a screenshot.

## How it works

- **Finding the project:** portdash looks at the folder the server runs in, and walks up to the nearest one with a file such as `.git`, `package.json` or `Cargo.toml`. That folder's name is the project.
- **Stopping safely:** it asks the server to shut down first (SIGTERM), and only forces it (SIGKILL) if it is still running after 5 seconds. Before each signal it checks that the PID still belongs to the same process.

## Known limits

- **Linux only:** macOS support is started but does not build yet, see the [roadmap](docs/ROADMAP.md#macos).
- **Docker:** a published container port shows `docker-proxy` as its owner (with `sudo`) or no owner (without), never the program inside the container. Stop it with `docker stop`, not `portdash kill`.
- **Permissions:** without `sudo`, servers of other users, such as `postgres`, show `-` for the PID, process and project, and can't be stopped. Run `sudo "$(which portdash)"` to see and stop them. Plain `sudo portdash` may not find it, because `sudo` often doesn't look in `~/.cargo/bin`.
- **TCP only:** programs that use UDP, such as many DNS and video call services, are not listed.

[docs/DETAILS.md](docs/DETAILS.md) explains how each part behaves, and [docs/ROADMAP.md](docs/ROADMAP.md) lists what is still open.

## License

[MIT](LICENSE). Not related to the npm package of the same name.
