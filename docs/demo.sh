#!/usr/bin/env bash
# Opens a shell for recording the demo, with three example servers on a private network.
# Real servers on this computer can't be seen or stopped from it. Needs node and python3.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)

if [ "${1:-}" != inside ]; then
    # The first namespace may turn on its network. The second one switches back to a normal user.
    exec unshare --map-root-user --net bash -c \
        'ip link set lo up; exec unshare --user --map-user="$1" "$2" inside' _ "$(id -u)" "$0"
fi

demo=/tmp/portdash-demo
mkdir -p "$demo"/{shop-frontend,shop-api,blog}
echo '{}' | tee "$demo/shop-frontend/package.json" > "$demo/blog/package.json"
touch "$demo/shop-api/pyproject.toml"
echo 'require("http").createServer((_, res) => res.end("hello")).listen(process.argv[2], "127.0.0.1")' |
    tee "$demo/shop-frontend/server.js" > "$demo/blog/server.js"

# The real programs, because version managers put a wrapper in front of them.
node=$(node -p process.execPath)
python=$(python3 -c 'import os, sys; print(os.path.realpath(sys.executable))')
PYTHONHOME=$(python3 -c 'import sys; print(sys.base_prefix)')
export PYTHONHOME

(cd "$demo/shop-frontend" && exec -a node "$node" server.js 3000) &
(cd "$demo/blog" && exec -a node "$node" server.js 4321) &
(cd "$demo/shop-api" && exec -a python3 "$python" -m http.server 8000 --bind 127.0.0.1) > /dev/null 2>&1 &
servers=$(jobs -p)
trap 'kill $servers 2> /dev/null || true; rm -rf "$demo"' EXIT

cd "$demo"
PATH="$repo/target/release:$PATH" PS1='$ ' bash --norc --noprofile
