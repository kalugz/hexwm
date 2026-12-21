#!/usr/bin/env bash
set -e

cargo build

Xephyr :5 -br -ac -noreset -screen 1280x720 2>/dev/null &
XEPHYR_PID=$!

trap "kill $XEPHYR_PID 2>/dev/null || true" EXIT

sleep 0.5
env -u WAYLAND_DISPLAY \
    -u HYPRLAND_INSTANCE_SIGNATURE \
    -u XDG_CURRENT_DESKTOP \
    -u XDG_SESSION_DESKTOP \
    -u DESKTOP_SESSION \
    XDG_SESSION_TYPE=x11 \
    DISPLAY=:5 ./target/debug/hexwm
