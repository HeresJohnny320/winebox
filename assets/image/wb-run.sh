#!/bin/bash
# winebox runtime: the same script runs inside the Docker image AND natively (LXC/VM/bare metal, via wb-native).
# Commands:
#   run (default)   prepare prefix, install/update app, start EXE, save-aware stop
#   setup           same prep, then just keep the virtual screen + VNC up (for installers / poking around)
#   steam-login     interactive steamcmd login (Steam Guard) so later updates work unattended
#   shell           bash with the wine env set
#   wine|winecfg|winetricks|regedit ...   run that tool in the app prefix
# Docker defaults below; wb-native overrides DATA / WB_RT / WB_STATE / WB_DISPLAY / VNC_* per app.
set -Eeuo pipefail

DATA=${DATA:-/data}
WB_RT=${WB_RT:-/opt}                         # runtime files: steamcmd-dist/, prefix-template/, novnc
export HOME=${WB_HOME:-/home/wine}
export WINEPREFIX=${WINEPREFIX:-$DATA/prefix}
export WINEARCH=win64
export WINEDEBUG=${WINEDEBUG:--all}
# the Windows user is always "wine": an app can move between Docker and native without path changes
export WINEUSERNAME=wine
export DISPLAY=${WB_DISPLAY:-:99}
APP_DIR=${APP_DIR:-$DATA/app}
STATE=${WB_STATE:-/tmp/winebox-state}
SCREEN=${SCREEN:-1280x720x24}
VNC=${VNC:-0}
VNC_LISTEN=${VNC_LISTEN:-6080}               # websockify listen ("port" or "addr:port")
VNC_RFB=${VNC_RFB:-5900}                     # x11vnc port (localhost only)
NOVNC_DIR=${NOVNC_DIR:-/usr/share/novnc}
STOP_TIMEOUT=${STOP_TIMEOUT:-100}
STEAM_LOGIN=${STEAM_LOGIN:-anonymous}
STEAM_UPDATE=${STEAM_UPDATE:-start}
DNUM=${DISPLAY#:}

log() { printf '[winebox] %s\n' "$*"; }
state() { echo "$1" > "$STATE"; }
# settings are written for Docker (/data/...); natively the app's data folder is elsewhere
dpath() { case "$1" in /data) echo "$DATA" ;; /data/*) echo "$DATA${1#/data}" ;; *) echo "$1" ;; esac; }
mkdir -p "$APP_DIR"

# processes of THIS app only (natively other apps' wine processes share the machine)
mine() { # mine PATTERN -> pids whose cmdline matches and that run in our WINEPREFIX
    local p
    for p in $(pgrep -fi -- "$1" 2>/dev/null || true); do
        tr '\0' '\n' < "/proc/$p/environ" 2>/dev/null | grep -qxF "WINEPREFIX=$WINEPREFIX" && echo "$p"
    done
}

# ---------- virtual screen + optional browser VNC ----------
# screen helpers (Xvfb, fluxbox, x11vnc, websockify) are tracked in a file: owner pid, then helper pids.
# Native apps run under tmux, whose processes systemd can't clean up, so we do it ourselves.
HELPERS="$(dirname "$STATE")/.screen-$DNUM"
stop_display() { # only the owner closes the screen
    [ -f "$HELPERS" ] || return 0
    [ "$(head -1 "$HELPERS")" = "$$" ] || return 0
    tail -n +2 "$HELPERS" | xargs -r kill 2>/dev/null || true
    rm -f "$HELPERS"
}
start_display() {
    if [ -f "$HELPERS" ]; then
        local owner; owner=$(head -1 "$HELPERS")
        # someone (the running app) owns a working screen: share it (e.g. shell / winecfg while it runs)
        if [ -n "$owner" ] && kill -0 "$owner" 2>/dev/null && xdotool getdisplaygeometry >/dev/null 2>&1; then return; fi
        # left over from a run that's gone: close it
        tail -n +2 "$HELPERS" | xargs -r kill 2>/dev/null || true; rm -f "$HELPERS"; sleep 0.5
    elif [ -e "/tmp/.X11-unix/X$DNUM" ] && xdotool getdisplaygeometry >/dev/null 2>&1; then
        # a screen from an older winebox (no helper file): close what is ours on this display
        pkill -u "$(id -u)" -f "^Xvfb $DISPLAY " 2>/dev/null || true
        pkill -u "$(id -u)" -f "^x11vnc -display $DISPLAY " 2>/dev/null || true
        [ -n "${VNC_LISTEN:-}" ] && { pkill -u "$(id -u)" -f "websockify.* $VNC_LISTEN " 2>/dev/null || true; }
        sleep 0.5
    fi
    rm -f "/tmp/.X$DNUM-lock" "/tmp/.X11-unix/X$DNUM"
    local pids=()
    Xvfb "$DISPLAY" -screen 0 "$SCREEN" -nolisten tcp -ac >/dev/null 2>&1 & pids+=($!)
    for _ in $(seq 50); do [ -e "/tmp/.X11-unix/X$DNUM" ] && break; sleep 0.1; done
    if [ "$VNC" = 1 ]; then
        fluxbox >/dev/null 2>&1 & pids+=($!)
        local pw=() pf; pf="$(dirname "$STATE")/.vncpass-$DNUM"
        if [ -n "${VNC_PASSWORD:-}" ]; then
            x11vnc -storepasswd "$VNC_PASSWORD" "$pf" >/dev/null 2>&1; chmod 600 "$pf"; pw=(-rfbauth "$pf")
        else pw=(-nopw); log "WARNING: the screen has no password (set VNC_PASSWORD)"; fi
        x11vnc -display "$DISPLAY" -forever -shared -quiet -localhost -rfbport "$VNC_RFB" "${pw[@]}" >/dev/null 2>&1 & pids+=($!)
        "$NOVNC_DIR/utils/websockify/run" --web "$NOVNC_DIR" "$VNC_LISTEN" "localhost:$VNC_RFB" >/dev/null 2>&1 & pids+=($!)
        log "VNC screen in your browser on port ${VNC_LISTEN##*:}"
    fi
    printf '%s\n' "$$" "${pids[@]}" > "$HELPERS"
    trap stop_display EXIT
}

# ---------- prefix ----------
prepare_prefix() {
    if [ ! -f "$WINEPREFIX/system.reg" ]; then
        log "creating Wine prefix from template (first start)"
        mkdir -p "$WINEPREFIX"
        cp -r --preserve=mode,timestamps,links "$WB_RT/prefix-template/." "$WINEPREFIX/"
        wineboot -u >/dev/null 2>&1 || true; wineserver -w
    fi
    local verbs=${WINETRICKS:-} done_file="$WINEPREFIX/.winebox-verbs"
    touch "$done_file"
    for v in $verbs; do
        grep -qx "$v" "$done_file" && continue
        state installing; log "winetricks $v (can take a while, e.g. dotnet48 ~10 min)"
        if winetricks -q --unattended "$v"; then echo "$v" >> "$done_file"; else log "WARNING: winetricks $v failed"; fi
        wineserver -w
    done
    # LINK_DIRS="path/under/drive_c=/data/dir;other=/data/x" -> keeps saves/config outside the prefix
    local IFS=';'
    for pair in ${LINK_DIRS:-}; do
        [ -z "$pair" ] && continue
        local win="$WINEPREFIX/drive_c/${pair%%=*}" host; host=$(dpath "${pair#*=}")
        win=${win//\{USER\}/wine}
        mkdir -p "$host" "$(dirname "$win")"
        if [ -d "$win" ] && [ ! -L "$win" ]; then cp -rn "$win/." "$host/" 2>/dev/null || true; rm -rf "$win"; fi
        ln -sfn "$host" "$win"
    done
}

# PATH_FIX_FILES: config files (under data/) that store the app's full Windows path (Z:\data\app\...).
# When the app moves between Docker and native or to another machine, rewrite the old path to the new one.
fix_paths() {
    local marker="$DATA/.winebox-datapath" old; old=$(cat "$marker" 2>/dev/null || echo /data)
    if [ "$old" != "$DATA" ] && [ -n "${PATH_FIX_FILES:-}" ]; then
        log "app folder moved ($old -> $DATA): updating paths in: $PATH_FIX_FILES"
        OLD="$old" NEW="$DATA" FILES="$PATH_FIX_FILES" python3 - <<'PY' || log "WARNING: path update failed"
import os
old, new, data = os.environ["OLD"], os.environ["NEW"], os.environ["NEW"]
def forms(p):
    w = "Z:" + p.replace("/", "\\")
    return [w, w.replace("\\", "\\\\"), "Z:" + p]   # Z:\x, JSON-escaped Z:\\x, Z:/x
for f in os.environ["FILES"].split():
    path = os.path.join(data, f)
    if not os.path.isfile(path): continue
    raw = open(path, "rb").read()
    t = raw.decode("utf-8", "surrogateescape")
    for a, b in zip(forms(old), forms(new)):
        for sep in ("\\", "\\\\", "/", '"', "<", "'"):
            t = t.replace(a + sep, b + sep)
    if t.encode("utf-8", "surrogateescape") != raw:
        open(path, "wb").write(t.encode("utf-8", "surrogateescape")); print("[winebox]   updated", f)
PY
    fi
    echo "$DATA" > "$marker"
}

ntsync_report() {
    if [ -c /dev/ntsync ] && [ -r /dev/ntsync ]; then log "ntsync: /dev/ntsync available"
    else log "ntsync: NOT available (falls back to slower wineserver sync; host needs kernel 6.14+ and 'modprobe ntsync')"; fi
}
ntsync_verify() {
    local ws; ws=$(mine wineserver | head -1 || true)
    [ -z "$ws" ] && return
    if [ "$(ls -l /proc/"$ws"/fd 2>/dev/null | grep -c ntsync)" -gt 0 ]; then log "ntsync: ACTIVE (wineserver is using /dev/ntsync)"
    else log "ntsync: wineserver is not using ntsync"; fi
}

# ---------- app install / update ----------
steamcmd_run() {
    if [ ! -x "$DATA/steamcmd/steamcmd.sh" ]; then
        mkdir -p "$DATA/steamcmd" && tar -xzf "$WB_RT/steamcmd-dist/steamcmd_linux.tar.gz" -C "$DATA/steamcmd"
    fi
    "$DATA/steamcmd/steamcmd.sh" "$@"
}
install_app() {
    if [ -n "${STEAM_APP:-}" ]; then
        if [ "$STEAM_UPDATE" = start ] || [ ! -f "$APP_DIR/.winebox-steam-ok" ] || [ -f "$DATA/.winebox-update-now" ]; then
            state installing; log "steamcmd: installing/updating app $STEAM_APP as $STEAM_LOGIN"
            local beta=(); [ -n "${STEAM_BETA:-}" ] && beta=(-beta "$STEAM_BETA")
            local ok=0
            for try in 1 2 3 4 5; do
                if steamcmd_run +@sSteamCmdForcePlatformType windows +force_install_dir "$APP_DIR" \
                    +login $STEAM_LOGIN +app_update "$STEAM_APP" "${beta[@]}" ${STEAM_VALIDATE:+validate} +quit; then ok=1; break; fi
                log "steamcmd attempt $try failed, retrying"; sleep 5
            done
            if [ $ok = 1 ]; then touch "$APP_DIR/.winebox-steam-ok"
            elif [ -f "$APP_DIR/.winebox-steam-ok" ]; then log "steam update failed, starting the installed version"
            else log "ERROR: steamcmd install failed (for a paid game run: winebox steam-login <app>)"; exit 1; fi
        fi
    fi
    if [ -n "${DOWNLOAD_URL:-}" ] && [ -f "$APP_DIR/.winebox-download-ok" ] && { [ "${DOWNLOAD_UPDATE:-never}" = start ] || [ -f "$DATA/.winebox-update-now" ]; }; then
        if download_changed; then
            log "a new version of $DOWNLOAD_URL is out: updating"; rm -f "$APP_DIR/.winebox-download-ok"
        fi
    fi
    if [ -n "${DOWNLOAD_URL:-}" ] && [ ! -f "$APP_DIR/.winebox-download-ok" ]; then
        state installing; log "downloading $DOWNLOAD_URL"
        local dest="$APP_DIR/${DOWNLOAD_DIR:-}" tmp; tmp=$(mktemp -d)
        mkdir -p "$dest"
        curl -fL --retry 3 -o "$tmp/dl" "$DOWNLOAD_URL"
        case "$(file -b --mime-type "$tmp/dl" 2>/dev/null || echo x)$DOWNLOAD_URL" in
            *zip*|*.zip) unzip -oq "$tmp/dl" -d "$dest" ;;
            *.7z|*x-7z*) 7z x -y -o"$dest" "$tmp/dl" >/dev/null ;;
            *.tar*|*gzip*|*x-xz*) tar -xf "$tmp/dl" -C "$dest" ;;
            *) cp "$tmp/dl" "$dest/$(basename "${DOWNLOAD_URL%%\?*}")" ;;
        esac
        rm -rf "$tmp"; download_stamp > "$APP_DIR/.winebox-download-ok"
    fi
    if [ -n "${INSTALLER:-}" ] && [ ! -f "$APP_DIR/.winebox-installer-ok" ]; then
        state installing; log "running installer $INSTALLER (open the VNC page to click through it)"
        local inst; inst=$(dpath "$INSTALLER"); [ "${inst:0:1}" = / ] || inst="$APP_DIR/$inst"
        eval "set -- ${INSTALLER_ARGS:-}"
        wine "$inst" "$@" || true; wineserver -w
        touch "$APP_DIR/.winebox-installer-ok"
    fi
}

# what the download server says about the file (changes when a new build is published)
download_stamp() {
    curl -fsIL --max-time 20 "$DOWNLOAD_URL" 2>/dev/null | tr -d '\r' | grep -iE '^(etag|last-modified|content-length):' | tail -3 | tr '\n' ' '
}
download_changed() { # 0 = the server has a different file than the one we installed
    local m="$APP_DIR/.winebox-download-ok" now; now=$(download_stamp)
    [ -n "$now" ] || return 1
    if [ ! -s "$m" ]; then echo "$now" > "$m"; return 1; fi   # installed by an older winebox: remember, don't guess
    [ "$now" != "$(cat "$m")" ]
}

# ---------- updates ----------
steam_buildids() { # -> "installed latest" build ids for STEAM_APP
    local inst latest
    inst=$(sed -n 's/^[[:space:]]*"buildid"[[:space:]]*"\([0-9]*\)".*/\1/p' "$APP_DIR/steamapps/appmanifest_${STEAM_APP}.acf" 2>/dev/null | head -1)
    latest=$(steamcmd_run +login $STEAM_LOGIN +app_info_update 1 +app_info_print "$STEAM_APP" +quit 2>/dev/null | python3 -c '
import re, sys
t = sys.stdin.read(); b = sys.argv[1]
m = re.search(r"\"branches\"\s*\{.*?\"" + re.escape(b) + r"\"\s*\{[^}]*?\"buildid\"\s*\"(\d+)\"", t, re.S)
print(m.group(1) if m else "")' "${STEAM_BETA:-public}")
    echo "${inst:-0} ${latest:-}"
}
updates_available() { # prints what is new; exit 0 if something is
    local found=1
    if [ -n "${STEAM_APP:-}" ]; then
        read -r i l < <(steam_buildids)
        if [ -n "$l" ] && [ "$i" != "$l" ]; then echo "Steam app $STEAM_APP: build $i -> $l"; found=0; fi
    fi
    if [ -n "${DOWNLOAD_URL:-}" ] && [ -f "$APP_DIR/.winebox-download-ok" ]; then
        if download_changed; then echo "new download: $DOWNLOAD_URL"; found=0; fi
    fi
    return $found
}
# UPDATE_NOTICE_URL + UPDATE_NOTICE_REGEX: read the latest version from an official page (just tells you)
update_notice() {
    [ -n "${UPDATE_NOTICE_URL:-}" ] || return 0
    local v; v=$(curl -fsL --max-time 30 "$UPDATE_NOTICE_URL" 2>/dev/null | python3 -c '
import html, re, sys
t = re.sub(r"<[^>]+>", " ", sys.stdin.read()); t = html.unescape(re.sub(r"\s+", " ", t))
m = re.search(sys.argv[1], t, re.S | re.I)
print(m.group(1) if m else "")' "${UPDATE_NOTICE_REGEX:-Update ([0-9]+(?:\.[0-9]+)+)}" 2>/dev/null || true)
    [ -z "$v" ] && return 0
    local old; old=$(cat "$DATA/.winebox-latest-version" 2>/dev/null || true)
    echo "$v" > "$DATA/.winebox-latest-version"
    if [ -n "$old" ] && [ "$old" != "$v" ]; then log "UPDATE: official latest version is now $v (was $old). ${UPDATE_NOTICE_TEXT:-}"
    else log "official latest version: $v ${UPDATE_NOTICE_TEXT:-}"; fi
}
# AUTO_UPDATE=off | daily@05:00 | every:6h : check, and if something is new: stop (save), update, start
next_wait() {
    case "${AUTO_UPDATE:-off}" in
        daily@*) local t=${AUTO_UPDATE#daily@} now nxt; now=$(date +%s); nxt=$(date -d "today $t" +%s 2>/dev/null || echo 0)
                 [ "$nxt" -le "$now" ] && nxt=$(date -d "tomorrow $t" +%s); echo $((nxt - now)) ;;
        every:*h) local n=${AUTO_UPDATE#every:}; n=${n%h}; echo $(( n * 3600 )) ;;
        every:*m) local n=${AUTO_UPDATE#every:}; n=${n%m}; echo $(( n * 60 )) ;;
        *) echo 0 ;;
    esac
}
update_watcher() {
    local main=$1 w
    while :; do
        w=$(next_wait); [ "${w:-0}" -gt 0 ] || return 0
        sleep "$w"
        update_notice || true
        local what; if what=$(updates_available); then
            log "AUTO_UPDATE: $what -> stopping (saves), updating, starting again"
            [ -n "${UPDATE_WARN_CMD:-}" ] && { bash -c "$UPDATE_WARN_CMD" || true; sleep "${UPDATE_WARN_WAIT:-0}"; }
            touch "$DATA/.winebox-update-now"; kill -USR1 "$main"; return 0
        else log "AUTO_UPDATE: up to date"; fi
    done
}

resolve_exe() {
    local e="$1"
    case "$e" in
        [A-Za-z]:\\*|[A-Za-z]:/*) echo "$e" ;;
        /*) dpath "$e" ;;
        *) echo "$APP_DIR/$e" ;;
    esac
}

# ---------- run with save-aware stop ----------
APP_PID=
stop_app() {
    state stopping
    log "stop requested"
    if [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; then
        if [ -n "${STOP_CMD:-}" ]; then
            log "running STOP_CMD"; bash -c "$STOP_CMD" || log "STOP_CMD failed"
        fi
        # STOP_CLOSE_EXES: close these first, in order, waiting for each (e.g. the game server before its launcher/web UI)
        for ex in ${STOP_CLOSE_EXES:-}; do
            [ -n "$(mine "$ex")" ] || continue
            log "closing $ex (WM_CLOSE) and waiting up to ${STOP_TIMEOUT}s for it to save + exit"
            wine taskkill /im "$ex" >/dev/null 2>&1 || true
            for _ in $(seq "$STOP_TIMEOUT"); do [ -n "$(mine "$ex")" ] || break; sleep 1; done
            [ -n "$(mine "$ex")" ] && log "$ex still running after ${STOP_TIMEOUT}s"
        done
        if kill -0 "$APP_PID" 2>/dev/null; then
            log "asking $EXE_BASE to close (WM_CLOSE, like clicking X)"
            wine taskkill /im "$EXE_BASE" >/dev/null 2>&1 || true
        fi
        for _ in $(seq "$STOP_TIMEOUT"); do kill -0 "$APP_PID" 2>/dev/null || break; sleep 1; done
        kill -0 "$APP_PID" 2>/dev/null && log "app did not exit in ${STOP_TIMEOUT}s, killing"
    fi
    wineserver -k 2>/dev/null || true
    state stopped
    # 75 = "restart me for an update": Docker (unless-stopped) and the native service both start it again
    exit "${EXIT_CODE:-0}"
}

cmd=${1:-run}; [ $# -gt 0 ] && shift
case "$cmd" in
    run|setup)
        state starting
        ntsync_report
        start_display
        prepare_prefix
        fix_paths
        update_notice || true
        install_app
        if [ "$cmd" = setup ] || [ -z "${EXE:-}" ]; then
            state setup; log "setup mode: prefix ready, no EXE started. VNC=$VNC. Use 'winebox shell <app>' or set EXE."
            trap 'wineserver -k 2>/dev/null; exit 0' TERM INT
            sleep infinity & wait $!; exit 0
        fi
        [ -n "${PRESTART_CMD:-}" ] && { log "PRESTART_CMD"; DATA=$DATA APP_DIR=$APP_DIR bash -c "$PRESTART_CMD"; }
        EXE_PATH=$(resolve_exe "$EXE")
        EXE_BASE=$(basename "${EXE_PATH//\\//}")
        cd "$(dpath "${WORKDIR:-$(dirname "${EXE_PATH//\\//}")}")" 2>/dev/null || cd "$APP_DIR"
        eval "set -- ${ARGS:-}"
        trap stop_app TERM INT
        trap 'EXIT_CODE=75; stop_app' USR1
        echo $$ > "$STATE.pid"   # native/tmux: the stop signal goes straight to us
        rm -f "$DATA/.winebox-update-now"
        log "starting: $EXE_PATH $*"
        state running
        wine "$EXE_PATH" "$@" &
        APP_PID=$!
        (sleep 15; ntsync_verify) &
        [ "${AUTO_UPDATE:-off}" != off ] && { log "AUTO_UPDATE=$AUTO_UPDATE"; update_watcher $$ & }
        set +e; wait "$APP_PID"; rc=$?
        # wait returns early when a trap fires; the trap exits itself
        log "app exited with code $rc"; state exited
        wineserver -k 2>/dev/null || true
        exit "$rc"
        ;;
    update) # run while the app is stopped: check + download everything new now
        state installing; prepare_prefix; fix_paths; update_notice || true
        if what=$(updates_available); then log "updating: $what"; else log "already up to date (checking files anyway)"; fi
        touch "$DATA/.winebox-update-now"; install_app; rm -f "$DATA/.winebox-update-now"; state stopped
        log "update done"
        ;;
    check-update)
        update_notice || true
        if what=$(updates_available); then log "update available: $what"; else log "up to date"; fi
        ;;
    steam-login)
        read -rp "Steam username: " u
        steamcmd_run +login "$u" +quit
        log "login cached in the app's data/steamcmd. Set STEAM_LOGIN=$u in app.env"
        ;;
    steam-login-stdin)
        # for GUIs: 3 lines on stdin: username, password, Steam Guard code (may be empty)
        IFS= read -r u; IFS= read -r p; IFS= read -r code || true
        if steamcmd_run +login "$u" "$p" ${code:+"$code"} +quit; then log "Steam login OK and cached for $u"
        else log "Steam login FAILED (wrong password, or a Steam Guard code is needed: check your email/app and try again with it)"; exit 1; fi
        ;;
    shell)  start_display; exec bash "$@" ;;
    wine|winecfg|winetricks|regedit|wineconsole) start_display; "$cmd" "$@"; wineserver -w ;;
    *) exec "$cmd" "$@" ;;
esac
