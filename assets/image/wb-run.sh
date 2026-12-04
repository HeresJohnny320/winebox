#!/bin/bash
# winebox runtime (runs as user "wine"). Commands:
#   run (default)   prepare prefix, install/update app, start EXE, save-aware stop
#   setup           same prep, then just keep the virtual screen + VNC up (for installers / poking around)
#   steam-login     interactive steamcmd login (Steam Guard) so later updates work unattended
#   shell           bash with the wine env set
#   wine|winecfg|winetricks|regedit ...   run that tool in the app prefix
set -Eeuo pipefail

export HOME=/home/wine
export WINEPREFIX=${WINEPREFIX:-/data/prefix}
export WINEARCH=win64
export WINEDEBUG=${WINEDEBUG:--all}
export DISPLAY=${DISPLAY:-:99}
APP_DIR=${APP_DIR:-/data/app}
STATE=/tmp/winebox-state
SCREEN=${SCREEN:-1280x720x24}
VNC=${VNC:-0}
STOP_TIMEOUT=${STOP_TIMEOUT:-100}
STEAM_LOGIN=${STEAM_LOGIN:-anonymous}
STEAM_UPDATE=${STEAM_UPDATE:-start}

log() { printf '[winebox] %s\n' "$*"; }
state() { echo "$1" > "$STATE"; }
mkdir -p "$APP_DIR"

# ---------- virtual screen + optional browser VNC ----------
start_display() {
    pgrep -x Xvfb >/dev/null && return
    rm -f /tmp/.X99-lock
    Xvfb "$DISPLAY" -screen 0 "$SCREEN" -nolisten tcp -ac >/dev/null 2>&1 &
    for _ in $(seq 50); do [ -e /tmp/.X11-unix/X99 ] && break; sleep 0.1; done
    if [ "$VNC" = 1 ]; then
        fluxbox >/dev/null 2>&1 &
        local pw=()
        if [ -n "${VNC_PASSWORD:-}" ]; then
            x11vnc -storepasswd "$VNC_PASSWORD" /tmp/vncpass >/dev/null 2>&1; pw=(-rfbauth /tmp/vncpass)
        else pw=(-nopw); fi
        x11vnc -display "$DISPLAY" -forever -shared -quiet -localhost -rfbport 5900 "${pw[@]}" >/dev/null 2>&1 &
        /usr/share/novnc/utils/websockify/run --web /usr/share/novnc 6080 localhost:5900 >/dev/null 2>&1 &
        log "VNC screen in your browser: http://<host>:6080"
    fi
}

# ---------- prefix ----------
prepare_prefix() {
    if [ ! -f "$WINEPREFIX/system.reg" ]; then
        log "creating Wine prefix from template (first start)"
        mkdir -p "$WINEPREFIX"
        cp -r --preserve=mode,timestamps,links /opt/prefix-template/. "$WINEPREFIX/"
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
        local win="$WINEPREFIX/drive_c/${pair%%=*}" host="${pair#*=}"
        win=${win//\{USER\}/wine}
        mkdir -p "$host" "$(dirname "$win")"
        if [ -d "$win" ] && [ ! -L "$win" ]; then cp -rn "$win/." "$host/" 2>/dev/null || true; rm -rf "$win"; fi
        ln -sfn "$host" "$win"
    done
}

ntsync_report() {
    if [ -c /dev/ntsync ] && [ -r /dev/ntsync ]; then log "ntsync: /dev/ntsync available"
    else log "ntsync: NOT available (falls back to slower wineserver sync; host needs kernel 6.14+ and 'modprobe ntsync')"; fi
}
ntsync_verify() {
    local ws; ws=$(pgrep -x wineserver | head -1 || true)
    [ -z "$ws" ] && return
    if [ "$(ls -l /proc/"$ws"/fd 2>/dev/null | grep -c ntsync)" -gt 0 ]; then log "ntsync: ACTIVE (wineserver is using /dev/ntsync)"
    else log "ntsync: wineserver is not using ntsync"; fi
}

# ---------- app install / update ----------
steamcmd_run() {
    if [ ! -x /data/steamcmd/steamcmd.sh ]; then
        mkdir -p /data/steamcmd && tar -xzf /opt/steamcmd-dist/steamcmd_linux.tar.gz -C /data/steamcmd
    fi
    /data/steamcmd/steamcmd.sh "$@"
}
install_app() {
    if [ -n "${STEAM_APP:-}" ]; then
        if [ "$STEAM_UPDATE" = start ] || [ ! -f "$APP_DIR/.winebox-steam-ok" ]; then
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
        rm -rf "$tmp"; touch "$APP_DIR/.winebox-download-ok"
    fi
    if [ -n "${INSTALLER:-}" ] && [ ! -f "$APP_DIR/.winebox-installer-ok" ]; then
        state installing; log "running installer $INSTALLER (open the VNC page to click through it)"
        local inst="$INSTALLER"; [ "${inst:0:1}" = / ] || inst="$APP_DIR/$inst"
        eval "set -- ${INSTALLER_ARGS:-}"
        wine "$inst" "$@" || true; wineserver -w
        touch "$APP_DIR/.winebox-installer-ok"
    fi
}

resolve_exe() {
    local e="$1"
    case "$e" in
        [A-Za-z]:\\*|[A-Za-z]:/*) echo "$e" ;;
        /*) echo "$e" ;;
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
            pgrep -fi "$ex" >/dev/null || continue
            log "closing $ex (WM_CLOSE) and waiting up to ${STOP_TIMEOUT}s for it to save + exit"
            wine taskkill /im "$ex" >/dev/null 2>&1 || true
            for _ in $(seq "$STOP_TIMEOUT"); do pgrep -fi "$ex" >/dev/null || break; sleep 1; done
            pgrep -fi "$ex" >/dev/null && log "$ex still running after ${STOP_TIMEOUT}s"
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
    exit 0
}

cmd=${1:-run}; [ $# -gt 0 ] && shift
case "$cmd" in
    run|setup)
        state starting
        ntsync_report
        start_display
        prepare_prefix
        install_app
        if [ "$cmd" = setup ] || [ -z "${EXE:-}" ]; then
            state setup; log "setup mode: prefix ready, no EXE started. VNC=$VNC. Use 'winebox shell <app>' or set EXE."
            trap 'wineserver -k 2>/dev/null; exit 0' TERM INT
            sleep infinity & wait $!; exit 0
        fi
        [ -n "${PRESTART_CMD:-}" ] && { log "PRESTART_CMD"; bash -c "$PRESTART_CMD"; }
        EXE_PATH=$(resolve_exe "$EXE")
        EXE_BASE=$(basename "${EXE_PATH//\\//}")
        cd "${WORKDIR:-$(dirname "${EXE_PATH//\\//}")}" 2>/dev/null || cd "$APP_DIR"
        eval "set -- ${ARGS:-}"
        trap stop_app TERM INT
        log "starting: $EXE_PATH $*"
        state running
        wine "$EXE_PATH" "$@" &
        APP_PID=$!
        (sleep 15; ntsync_verify) &
        set +e; wait "$APP_PID"; rc=$?
        # wait returns early when a trap fires; the trap exits itself
        log "app exited with code $rc"; state exited
        wineserver -k 2>/dev/null || true
        exit "$rc"
        ;;
    steam-login)
        read -rp "Steam username: " u
        steamcmd_run +login "$u" +quit
        log "login cached in /data/steamcmd. Set STEAM_LOGIN=$u in app.env"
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
