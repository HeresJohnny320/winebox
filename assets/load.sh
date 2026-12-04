#!/bin/bash
# winebox bundle loader. On the Linux server:
#   tar -xf winebox-bundle-*.tar && ./winebox-bundle/load.sh
# (the winebox app does this for you with "Load bundle" / `winebox load FILE.tar`)
#
# Installs into ~/winebox (or --dir DIR) and loads the Docker image.
# SAFE TO RE-RUN WITH NEWER BUNDLES: apps already on this server are NOT touched
# (saves, settings, game files stay) unless you ask:
#   --settings APP   take the bundle's settings (app.env, sidecar code) for APP, keep the server's data
#   --replace APP    replace APP completely with the bundle's copy (server's copy is backed up first)
# Other options:
#   --dir DIR        where winebox keeps its apps (default ~/winebox)
#   --start          start all apps without asking     --no-start   start nothing
#   --build          build the image here instead of loading the bundled one
#   --no-system      skip the sudo step (ntsync autoload)
set -euo pipefail
SRC=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
START=ask BUILD=0 SYSTEM=1 DIR= REPLACE=() SETTINGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --start) START=yes ;; --no-start) START=no ;; --build) BUILD=1 ;; --no-system) SYSTEM=0 ;;
    --dir) DIR=$2; shift ;;
    --replace) REPLACE+=("$2"); shift ;;
    --settings) SETTINGS+=("$2"); shift ;;
    -h|--help) sed -n 2,17p "$0"; exit 0 ;;
    *) echo "unknown option $1 (see --help)"; exit 1 ;;
  esac
  shift
done
say() { printf '\n== %s\n' "$*"; }
in_list() { local x=$1; shift; for i in "$@"; do [ "$i" = "$x" ] && return 0; done; return 1; }
# sudo: ask for a password only when someone can type it
SUDO=
if [ "$(id -u)" != 0 ]; then if [ -t 0 ]; then SUDO=sudo; else SUDO="sudo -n"; fi; fi

OWNER=${SUDO_USER:-$(id -un)}
[ "$OWNER" = root ] && echo "NOTE: running as plain root; better run as your normal user (files stay editable without sudo)."
if [ -n "${SUDO_USER:-}" ]; then OWNER_HOME=$(getent passwd "$OWNER" | cut -d: -f6); else OWNER_HOME=$HOME; fi
OUID=$(id -u "$OWNER") OGID=$(id -g "$OWNER")
as_owner() { if [ "$(id -u)" = "$OUID" ]; then "$@"; else sudo -u "$OWNER" "$@"; fi; }
DIR=${DIR:-$OWNER_HOME/winebox}
as_owner mkdir -p "$DIR"; DIR=$(cd "$DIR" && pwd)

rt_of() { local r; r=$(sed -n 's/^[[:space:]]*WB_RUNTIME=[[:space:]]*//p' "$1/app.env" 2>/dev/null | tail -1); echo "${r:-docker}"; }
NEED_DOCKER=0 NEED_NATIVE=0
for a in "$SRC"/apps/*/ "$DIR"/apps/*/; do [ -f "$a/app.env" ] || continue; [ "$(rt_of "$a")" = native ] && NEED_NATIVE=1 || NEED_DOCKER=1; done
[ "$BUILD" = 1 ] && NEED_DOCKER=1
native() { bash "$DIR/runtime/bin/wb-native" "$@"; }

if [ "$NEED_DOCKER" = 0 ]; then say "Docker: not needed (only native apps)"
else
say "checking Docker"
if ! command -v docker >/dev/null; then
  echo "Docker is not installed. In the winebox app use 'Set up server', or run:"
  echo "  curl -fsSL https://get.docker.com | sudo sh && sudo usermod -aG docker $OWNER   (then log out/in)"; exit 1
fi
if ! docker info >/dev/null 2>&1; then
  echo "Can't talk to Docker. Start it (sudo systemctl enable --now docker) and add $OWNER to the docker group"
  echo "(sudo usermod -aG docker $OWNER, then log out and back in)."; exit 1
fi
docker compose version >/dev/null 2>&1 || { echo "Docker Compose plugin missing (package docker-compose-plugin)"; exit 1; }
echo "ok: docker $(docker version --format '{{.Server.Version}}'), compose $(docker compose version --short)"
fi

say "ntsync (fast Windows thread sync, kernel 6.14+)"
if [ "$SYSTEM" = 1 ] && [ ! -e /dev/ntsync ]; then $SUDO modprobe ntsync 2>/dev/null || true; fi
if [ -e /dev/ntsync ]; then
  if [ "$SYSTEM" = 1 ] && [ ! -f /etc/modules-load.d/ntsync.conf ]; then
    echo ntsync | $SUDO tee /etc/modules-load.d/ntsync.conf >/dev/null 2>&1 || echo "(could not make it load at boot: run 'Set up server' in the app, or: echo ntsync | sudo tee /etc/modules-load.d/ntsync.conf)"
  fi
  echo "ok: /dev/ntsync present"
else
  echo "NOT available (kernel $(uname -r)). Apps still run, just slower. 'Set up server' in the app turns it on if the kernel has it."
fi

say "installing winebox files into $DIR"
for d in image templates; do
  [ -d "$SRC/$d" ] || continue
  as_owner rm -rf "$DIR/$d.new"; as_owner cp -r "$SRC/$d" "$DIR/$d.new"; as_owner rm -rf "$DIR/$d"; as_owner mv "$DIR/$d.new" "$DIR/$d"
done
if [ -d "$SRC/runtime/bin" ]; then as_owner mkdir -p "$DIR/runtime/bin"; as_owner cp -f "$SRC"/runtime/bin/* "$DIR/runtime/bin/"; fi
if [ "$NEED_NATIVE" = 1 ] && [ ! -f "$DIR/runtime/.native-ok" ]; then
  echo "NOTE: native apps need the native runtime set up once on this machine: in winebox 'Set up server' -> Native"
  echo "      (or: sudo bash $DIR/runtime/bin/wb-native setup-root $OWNER && bash $DIR/runtime/bin/wb-native setup-user)"
fi
if [ -x "$SRC/bin/winebox" ]; then
  as_owner mkdir -p "$DIR/bin" "$OWNER_HOME/.local/bin"
  as_owner cp -f "$SRC/bin/winebox" "$DIR/bin/winebox"
  as_owner ln -sfn "$DIR/bin/winebox" "$OWNER_HOME/.local/bin/winebox"
  echo "winebox command: $OWNER_HOME/.local/bin/winebox"
fi

say "apps from the bundle"
as_owner mkdir -p "$DIR/apps" "$DIR/backups"
for src in "$SRC"/apps/*/; do
  [ -f "$src/app.env" ] || continue
  a=$(basename "$src") dst="$DIR/apps/$a"
  if [ ! -d "$dst" ]; then
    as_owner cp -a "$src" "$dst"; echo "added:    $a (new on this server)"
  elif in_list "$a" "${REPLACE[@]+"${REPLACE[@]}"}"; then
    if [ "$(rt_of "$dst")" = native ]; then native stop "$a" 2>/dev/null || true; else (cd "$dst" && docker compose down 2>/dev/null) || true; fi
    bk="$DIR/backups/$a-$(date +%Y%m%d-%H%M%S).tar.gz"
    echo "backing up this server's copy of $a -> $bk"
    # the app's files all belong to its owner (winebox fixes that on every start), so no sudo needed
    tar -czf "$bk" -C "$DIR/apps" "$a"
    rm -rf "$dst"; as_owner cp -a "$src" "$dst"; echo "replaced: $a (old copy in backups/)"
  elif in_list "$a" "${SETTINGS[@]+"${SETTINGS[@]}"}"; then
    as_owner cp -f "$dst/app.env" "$DIR/backups/$a-app.env.$(date +%Y%m%d-%H%M%S)"
    as_owner cp -f "$src/app.env" "$dst/app.env"
    [ -d "$src/sidecar" ] && as_owner cp -a "$src/sidecar/." "$dst/sidecar/"
    for f in compose.yml compose.ntsync.yml install.sh; do [ -f "$src/$f" ] && as_owner cp -f "$src/$f" "$dst/$f"; done
    echo "settings: $a updated (data kept, old app.env in backups/)"
  else
    echo "kept:     $a (already here: saves/settings untouched; --settings $a or --replace $a to change)"
  fi
done

if [ "$NEED_DOCKER" = 1 ]; then
say "base image"
if [ "$BUILD" = 1 ]; then
  docker build -t winebox:latest "$DIR/image"
elif [ -f "$SRC/winebox-image.tar.gz" ]; then
  echo "loading bundled image (a minute or two)..."
  gunzip -c "$SRC/winebox-image.tar.gz" | docker load
elif docker image inspect winebox:latest >/dev/null 2>&1; then
  echo "already here"
else
  echo "no image in the bundle, building it here (~10 min)..."
  docker build -t winebox:latest "$DIR/image"
fi
fi

say "apps"
APPS=()
for d in "$DIR"/apps/*/; do [ -f "$d/app.env" ] && APPS+=("$(basename "$d")"); done
[ ${#APPS[@]} = 0 ] && { echo "no apps yet"; START=no; }
for a in "${APPS[@]+"${APPS[@]}"}"; do
  if [ "$(rt_of "$DIR/apps/$a")" = native ]; then echo "$a: native"; continue; fi
  [ -x "$DIR/apps/$a/install.sh" ] && (cd "$DIR/apps/$a" && ./install.sh --no-start | grep 'runs as' | sed "s/^/$a: /") || true
done
if [ "$START" = ask ]; then
  if [ -t 0 ]; then read -rp "Start all apps now (${APPS[*]})? [Y/n] " r; [[ "$r" =~ ^[Nn] ]] && START=no || START=yes
  else START=no; fi
fi
if [ "$START" = yes ]; then
  for a in "${APPS[@]}"; do
    say "starting $a"
    if [ "$(rt_of "$DIR/apps/$a")" = native ]; then
      if [ -f "$DIR/runtime/.native-ok" ]; then native start "$a"; else echo "skipped: native runtime not set up here"; fi
    else (cd "$DIR/apps/$a" && docker compose up -d); fi
  done
fi
[ "$NEED_DOCKER" = 1 ] && { docker image prune -f >/dev/null 2>&1 || true; }

say "done"
echo "  apps + saves:  $DIR/apps/<app>/data   (normal folders owned by $OWNER)"
echo "  backups:       $DIR/backups"
