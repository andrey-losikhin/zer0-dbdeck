#!/usr/bin/env bash
# Own D-Bus session, runtime socket, framebuffer and configuration; never use the user's display.
set -euo pipefail
root=$(mktemp -d /tmp/dbdeck-gui-XXXXXX)
mkdir -m 700 "$root/runtime"
export XDG_RUNTIME_DIR="$root/runtime" XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_CACHE_HOME="$root/cache" XDG_STATE_HOME="$root/state"
unset DISPLAY WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE SESSION_MANAGER
export QT_QPA_PLATFORM=offscreen LIBGL_ALWAYS_SOFTWARE=1 QT_QUICK_BACKEND=software
export GTK_A11Y=none GIO_USE_VFS=local GSETTINGS_BACKEND=memory
export DBDECK_GUI_TEST_ROOT="$root"
exec dbus-run-session -- bash -c '
set -euo pipefail
kwin_wayland --virtual --width 1600 --height 1000 --no-lockscreen --no-global-shortcuts --no-kactivities --socket dbdeck-test >"$DBDECK_GUI_TEST_ROOT/compositor.log" 2>&1 &
compositor_pid=$!
cleanup() {
    if [[ -n ${hyprland_pid:-} ]]; then
        kill "$hyprland_pid" 2>/dev/null || true
        wait "$hyprland_pid" 2>/dev/null || true
    fi
    kill "$compositor_pid" 2>/dev/null || true
    wait "$compositor_pid" 2>/dev/null || true
}
trap cleanup EXIT
wait_for_socket() {
    local socket=$1 pid=$2 log=$3 attempt
    for ((attempt=0;attempt<100;attempt++)); do
        if [[ -S "$socket" ]]; then return; fi
        if ! kill -0 "$pid" 2>/dev/null; then break; fi
        sleep 0.1
    done
    cat "$log" >&2
    return 1
}
wait_for_socket "$XDG_RUNTIME_DIR/dbdeck-test" "$compositor_pid" "$DBDECK_GUI_TEST_ROOT/compositor.log"
export WAYLAND_DISPLAY=dbdeck-test GDK_BACKEND=wayland
if [[ ${DBDECK_TEST_HYPRLAND:-} == 1 ]]; then
    # Leave room for the instance signature in Hyprland IPC socket paths.
    hyprland_runtime=$(mktemp -d /tmp/dbd-w-XXXXXX)
    hyprland_log="$DBDECK_GUI_TEST_ROOT/hyprland.log"
    parent_display="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
    cat >"$DBDECK_GUI_TEST_ROOT/hypr.lua" <<EOF
hl.monitor({output = "", mode = "preferred", position = "0x0", scale = 1})
hl.config({animations={enabled=false}, misc={disable_hyprland_logo=true,disable_splash_rendering=true}})
EOF
    XDG_RUNTIME_DIR="$hyprland_runtime" WAYLAND_DISPLAY="$parent_display" \
        Hyprland --config "$DBDECK_GUI_TEST_ROOT/hypr.lua" >"$hyprland_log" 2>&1 &
    hyprland_pid=$!
    wait_for_socket "$hyprland_runtime/wayland-1" "$hyprland_pid" "$hyprland_log"
    export XDG_RUNTIME_DIR="$hyprland_runtime" WAYLAND_DISPLAY=wayland-1
fi
# The private GTK portal must see the final Wayland socket before its first activation.
dbus-update-activation-environment WAYLAND_DISPLAY XDG_RUNTIME_DIR XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME GTK_A11Y
"$@"
' dbdeck-headless "$@"
