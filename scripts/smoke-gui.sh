#!/usr/bin/env bash
# End-to-end GUI smoke test for Linux (X11 or XWayland).
#
#   ./scripts/smoke-gui.sh
#   ./scripts/smoke-gui.sh --headless
#
# It starts a local web page, drives the real application with xdotool, and
# verifies the flows that cannot be covered by the shared core tests:
#   * adding a website through the context menu and prompt,
#   * zooming a cell in and out,
#   * F2 input mode,
#   * mouse, scroll and keyboard input reaching the WebKit page in input mode,
#   * page zoom and the WebKit context menu.
#
# --headless runs inside Xvfb so it does not take over the desktop. It requires
# xvfb-run (Arch: xorg-server-xvfb). The test uses target/debug by default; set
# GRID_DISPLAY_BIN=target/release/grid-display to exercise a release build.
#
# Requirements: python3, xdotool, an X11/XWayland display, and a built binary.
# The application is launched with isolated XDG directories and killed on exit.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

headless=0
if [[ "${1:-}" == "--headless" ]]; then
    headless=1
    shift
fi

if ((headless)) && [[ -z "${GRID_DISPLAY_SMOKE_XVFB:-}" ]]; then
    if ! command -v xvfb-run >/dev/null 2>&1; then
        echo "error: --headless requires xvfb-run." >&2
        echo "install it with: sudo pacman -S xorg-server-xvfb" >&2
        exit 1
    fi
    export GRID_DISPLAY_SMOKE_XVFB=1
    exec xvfb-run -a -s "-screen 0 1440x900x24" \
        env LIBGL_ALWAYS_SOFTWARE="${LIBGL_ALWAYS_SOFTWARE:-1}" \
            WEBKIT_DISABLE_COMPOSITING_MODE="${WEBKIT_DISABLE_COMPOSITING_MODE:-1}" \
            WEBKIT_DISABLE_DMABUF_RENDERER="${WEBKIT_DISABLE_DMABUF_RENDERER:-1}" \
            "$0" --headless "$@"
fi

if [[ -z "${DISPLAY:-}" ]]; then
    echo "error: DISPLAY is not set; this smoke test needs X11 or XWayland." >&2
    exit 1
fi

for tool in xdotool python3; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "error: $tool is required." >&2
        exit 1
    }
done

if pgrep -x grid-display >/dev/null 2>&1; then
    echo "error: a grid-display instance is already running; close it first." >&2
    exit 1
fi

binary="${GRID_DISPLAY_BIN:-target/debug/grid-display}"
if [[ ! -x "$binary" ]]; then
    echo "==> cargo build"
    cargo build
fi

port="$(python3 - << 'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"

tmp="$(mktemp -d "${TMPDIR:-/tmp}/grid-display-smoke.XXXXXX")"
app_pid=""
server_pid=""

cleanup() {
    if [[ -n "$app_pid" ]]; then
        kill "$app_pid" 2>/dev/null || true
        wait "$app_pid" 2>/dev/null || true
    fi
    if [[ -n "$server_pid" ]]; then
        # The server runs in a subshell, so kill both the subshell and any
        # Python child it spawned.
        pkill -P "$server_pid" 2>/dev/null || true
        kill "$server_pid" 2>/dev/null || true
        wait "$server_pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT

fail() {
    echo "FAIL: $*" >&2
    echo "--- app log ---" >&2
    tail -40 "$tmp/run.log" >&2 || true
    echo "--- http log ---" >&2
    tail -20 "$tmp/http.log" >&2 || true
    exit 1
}

wait_for() {
    local pattern="$1" file="$2" timeout="${3:-10}"
    local end=$((SECONDS + timeout))
    while ((SECONDS < end)); do
        if grep -Eq -- "$pattern" "$file" 2>/dev/null; then
            return 0
        fi
        sleep 0.1
    done
    fail "timed out waiting for /$pattern/ in $file"
}

wait_for_file() {
    local pattern="$1" file="$2" timeout="${3:-10}"
    local end=$((SECONDS + timeout))
    while ((SECONDS < end)); do
        if [[ -f "$file" ]] && grep -Eq -- "$pattern" "$file" 2>/dev/null; then
            return 0
        fi
        sleep 0.1
    done
    fail "timed out waiting for /$pattern/ in $file"
}

# Wait for a pattern that appears after the given line count, so that a matching
# log line from an earlier step is not mistaken for the new step's output.
wait_new() {
    local pattern="$1" file="$2" skip="$3" timeout="${4:-10}"
    local end=$((SECONDS + timeout))
    while ((SECONDS < end)); do
        if tail -n "+$((skip + 1))" "$file" 2>/dev/null | grep -Eq -- "$pattern"; then
            return 0
        fi
        sleep 0.1
    done
    fail "timed out waiting for new /$pattern/ in $file"
}

# Line count of a log file, used as the starting point for wait_new.
mark() {
    wc -l < "$1" | tr -d ' '
}

mkdir -p "$tmp/site"
cat > "$tmp/site/index.html" << 'HTML'
<!doctype html>
<html><head><meta charset="utf-8"><title>Grid Display Smoke</title>
<style>
html,body{height:100%;margin:0;background:#f4f4f4;font-family:sans-serif}
main{display:flex;align-items:center;justify-content:center;height:100%;flex-direction:column}
#ok{font-size:28px}button,input{font-size:20px}
</style></head><body><main>
<h1 id="ok">Grid Display smoke page</h1>
<button id="btn">Click me</button>
<input id="field" placeholder="type here">
</main>
<script>
let moves = 0;
document.addEventListener('mousemove', () => { if (moves++ % 5 === 0) fetch('/move'); });
document.addEventListener('mousedown', (e) => { fetch('/down?b=' + e.button); });
document.addEventListener('wheel', (e) => { fetch('/wheel?d=' + e.deltaY); });
document.addEventListener('keydown', (e) => {
  if (e.key.length === 1) fetch('/key?k=' + encodeURIComponent(e.key));
});
document.addEventListener('click', () => { location.hash = 'click-' + Date.now(); });
</script></body></html>
HTML

(cd "$tmp/site" && python3 -m http.server "$port" --bind 127.0.0.1 > "$tmp/http.log" 2>&1) &
server_pid=$!

echo "==> starting Grid Display on 127.0.0.1:$port"
setsid env \
    NO_COLOR=1 \
    GDK_BACKEND=x11 \
    XDG_CONFIG_HOME="$tmp/config" \
    XDG_DATA_HOME="$tmp/data" \
    RUST_LOG=grid_display=debug \
    "$binary" > "$tmp/run.log" 2>&1 < /dev/null &
app_pid=$!

wid=""
for _ in $(seq 1 100); do
    wid="$(xdotool search --name '^Grid Display$' 2>/dev/null | head -1 || true)"
    [[ -n "$wid" ]] && break
    kill -0 "$app_pid" 2>/dev/null || fail "application exited during startup"
    sleep 0.1
done
[[ -n "$wid" ]] || fail "no Grid Display window appeared"
if ((headless)); then
    xdotool windowfocus --sync "$wid"
else
    xdotool windowactivate --sync "$wid"
fi
sleep 0.4
eval "$(xdotool getwindowgeometry --shell "$wid")"
cell_x=$((X + WIDTH / 4))
cell_y=$((Y + HEIGHT / 4))
mid_x=$((X + WIDTH / 2))
mid_y=$((Y + HEIGHT / 2))
state="$tmp/config/griddisplay/state.json"

echo "==> add a website through the context menu and prompt"
overlay_mark="$(mark "$tmp/run.log")"
xdotool mousemove "$cell_x" "$cell_y"
xdotool click 3
wait_new 'overlay page load event.*finished' "$tmp/run.log" "$overlay_mark"

prompt_mark="$(mark "$tmp/run.log")"
xdotool key Return
wait_new 'MenuCommand\(SetWebAddress\)' "$tmp/run.log" "$prompt_mark"
wait_new 'overlay page load event.*finished' "$tmp/run.log" "$prompt_mark"

load_mark="$(mark "$tmp/run.log")"
xdotool type --delay 15 "http://127.0.0.1:$port/"
xdotool key Return
wait_for_file "127\\.0\\.0\\.1:$port/" "$state"
wait_new 'page load event.*finished' "$tmp/run.log" "$load_mark"

echo "==> zoom in by clicking the web cell"
xdotool mousemove "$cell_x" "$cell_y"
xdotool click 1
wait_for 'zoom=Some\(0\)' "$tmp/run.log"

echo "==> F2 input mode"
xdotool key F2
wait_for 'input_mode=true' "$tmp/run.log"

echo "==> browser receives mouse input in input mode"
xdotool mousemove "$mid_x" "$mid_y"
sleep 0.2
xdotool mousemove $((mid_x + 20)) $((mid_y + 20))
wait_for 'GET /move' "$tmp/http.log"
xdotool click 1
wait_for 'GET /down\?b=0' "$tmp/http.log"
wait_for 'WebNavigated.*#click-' "$tmp/run.log"
wait_for_file '#click-' "$state"

echo "==> browser receives scroll input in input mode"
xdotool click 4
wait_for 'GET /wheel\?d=' "$tmp/http.log"

echo "==> browser page zoom shortcuts"
zoom_in_mark="$(mark "$tmp/run.log")"
xdotool key ctrl+equal
wait_new 'web view zoom changed zoom=1\.1' "$tmp/run.log" "$zoom_in_mark"
zoom_reset_mark="$(mark "$tmp/run.log")"
xdotool key ctrl+0
wait_new 'web view zoom changed zoom=1\.0$' "$tmp/run.log" "$zoom_reset_mark"
zoom_out_mark="$(mark "$tmp/run.log")"
xdotool key ctrl+minus
wait_new 'web view zoom changed zoom=0\.9' "$tmp/run.log" "$zoom_out_mark"
zoom_reset_mark="$(mark "$tmp/run.log")"
xdotool key ctrl+0
wait_new 'web view zoom changed zoom=1\.0$' "$tmp/run.log" "$zoom_reset_mark"

echo "==> browser page zoom with Ctrl+scroll"
zoom_scroll_mark="$(mark "$tmp/run.log")"
xdotool keydown ctrl
xdotool click 4
xdotool keyup ctrl
wait_new 'web view zoom changed zoom=1\.1' "$tmp/run.log" "$zoom_scroll_mark"
zoom_reset_mark="$(mark "$tmp/run.log")"
xdotool key ctrl+0
wait_new 'web view zoom changed zoom=1\.0$' "$tmp/run.log" "$zoom_reset_mark"

echo "==> right click in input mode opens the WebKit menu"
zoom_menu_mark="$(mark "$tmp/run.log")"
xdotool key ctrl+equal
wait_new 'web view zoom changed zoom=1\.1' "$tmp/run.log" "$zoom_menu_mark"
menu_mark="$(mark "$tmp/run.log")"
xdotool click 3
wait_new 'webkit context menu shown' "$tmp/run.log" "$menu_mark"
xdotool key End
xdotool key Return
wait_new 'web view zoom changed zoom=1\.0$' "$tmp/run.log" "$menu_mark"
sleep 0.2

echo "==> browser receives keyboard input in input mode"
xdotool key z
wait_for 'GET /key\?k=z' "$tmp/http.log"

echo "==> leave input mode and zoom out"
leave_mark="$(mark "$tmp/run.log")"
xdotool key F2
wait_new 'input_mode=false' "$tmp/run.log" "$leave_mark"
zoom_mark="$(mark "$tmp/run.log")"
xdotool key Escape
wait_new 'zoom=None' "$tmp/run.log" "$zoom_mark"

echo
echo "PASS: website, zoom, F2, page zoom, context menu, and browser input work."
