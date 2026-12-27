#!/usr/bin/env bash
# Runs a command with what a Linux desktop session gives the capture tests: a
# D-Bus session, PipeWire with its session manager, and an X display.
# Usage: desktop-session <command> [args...]
set -euo pipefail
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
    exec dbus-run-session -- "$0" "$@"
fi
export XDG_RUNTIME_DIR=/tmp/runtime DISPLAY=:9
mkdir -m 700 -p "$XDG_RUNTIME_DIR"
# -noreset: without it the server drops the next client when the last one leaves.
Xvfb "$DISPLAY" -noreset -screen 0 1280x720x24 >/tmp/xvfb.log 2>&1 &
pipewire >/tmp/pipewire.log 2>&1 &
for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && break; sleep 0.1; done
wireplumber >/tmp/wireplumber.log 2>&1 &
for _ in $(seq 50); do pw-cli ls Client 2>/dev/null | grep -q WirePlumber && break; sleep 0.1; done
"$@"
