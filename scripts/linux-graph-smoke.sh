#!/usr/bin/env bash
# Exercise the actual Linux executable and WebKitGTK without a physical
# desktop. Run under dbus-run-session. No toolkit sandbox overrides.
set -euo pipefail

binary="${1:-target/debug/relatitor}"
work=$(mktemp -d)
cleanup() {
    if [[ -n ${weston_pid:-} ]]; then
        kill "$weston_pid" 2>/dev/null || :
        wait "$weston_pid" || :
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET
export XDG_RUNTIME_DIR="$work" RELATITOR_SECRETS=memory LIBGL_ALWAYS_SOFTWARE=1

echo "Testing WebKitGTK on X11"
XDG_SESSION_TYPE=x11 timeout 90s xvfb-run -a -s "-screen 0 1440x900x24" \
    "$binary" --settings-dir "$work/x11" --theme light --selftest

echo "Testing WebKitGTK under XWayland"
export XDG_SESSION_TYPE=wayland
weston --backend=headless-backend.so --width=1440 --height=900 --xwayland \
    --socket=relatitor-wayland --idle-time=0 --log="$work/weston.log" &
weston_pid=$!
for _ in {1..100}; do
    if [[ -r $work/weston.log ]]; then
        display=$(sed -n 's/.*xserver listening on display \(:[0-9]*\).*/\1/p' "$work/weston.log")
        if [[ -n $display && -S $work/relatitor-wayland ]]; then
            export DISPLAY="$display" WAYLAND_DISPLAY=relatitor-wayland
            timeout 90s "$binary" --settings-dir "$work/xwayland" --theme dark --selftest
            exit 0
        fi
    fi
    kill -0 "$weston_pid" 2>/dev/null || break
    sleep 0.1
done
cat "$work/weston.log" >&2
echo "Weston did not start XWayland" >&2
exit 1
