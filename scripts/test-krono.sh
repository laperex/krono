#!/usr/bin/env bash
set -euo pipefail

BIN="/home/laperex/Programming/krono/target/release/krono"

if [[ ! -x "$BIN" ]]; then
    echo "Building krono release binary..."
    (cd /home/laperex/Programming/krono && cargo build --release)
fi

if [[ $# -eq 0 ]]; then
    exec "$BIN" toggle
fi

case "$1" in
    stop|quit)
        exec "$BIN" quit
        ;;
    restart)
        "$BIN" quit 2>/dev/null || true
        for _ in $(seq 1 20); do
            pgrep -x krono >/dev/null 2>&1 || break
            sleep 0.05
        done
        pkill -x krono 2>/dev/null || true
        exec "$BIN" toggle "${@:2}"
        ;;
    --mode|-m)
        exec "$BIN" toggle "$@"
        ;;
    toggle|show|hide|reload-theme|dmenu|daemon)
        exec "$BIN" "$@"
        ;;
    *)
        exec "$BIN" toggle --mode "$1" "${@:2}"
        ;;
esac
