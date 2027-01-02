# Roadmap

What is still open. For how portdash behaves today, see the [details](DETAILS.md).

## macOS

Reading ports and their PIDs through `lsof` is written. Still missing:

- [ ] Make it build again: the stop code and the dashboard exist only for Linux
- [ ] Process details: name, command, working directory, user, parent, uptime and memory
- [ ] Project names
- [ ] `portdash list` as a table, and `--json`, in place of the development output
- [ ] `portdash kill`
- [ ] The dashboard: stopping, filtering and sorting, and the details panel
- [ ] Odd names, and integration tests

## Restart

- [ ] Stop a server and start it again with the same command, folder and environment, from the dashboard and with `portdash restart <port>`

## Release

These steps wait for macOS:

- [ ] Release workflow: pushing a version tag builds a program that runs without installing Rust (a static `musl` build on Linux)
- [ ] Test the install on a clean machine
- [ ] `cargo publish` version 0.1.0 (permanent, the dry run already passes on Linux)

## Ideas

Small:

- [ ] Exposure warning: mark servers on `0.0.0.0` or `::`, which other devices on the network may be able to reach
- [ ] Open in browser: a key that opens `http://localhost:<port>` for the selected server
- [ ] `portdash free`: print a port nobody is using
- [ ] `portdash why <port>`: explain in one sentence what holds a port and how to free it
- [ ] `PageUp` and `PageDown` in the dashboard

Medium:

- [ ] Docker names: show the container's name instead of `docker-proxy`
- [ ] `pidfd`: close the tiny gap where a PID could be reused just before the signal

Big:

- [ ] `portdash run -- <command>`: start the server from portdash, so it can always be restarted and its logs can be shown
- [ ] Local domains: names like `https://shop-frontend.localhost` instead of port numbers

Only if someone asks: a config file, themes, mouse support and UDP sockets.
