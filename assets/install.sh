#!/bin/bash
# Run on the server inside this app folder: loads the image (if bundled), enables ntsync, starts the app.
set -euo pipefail
cd "$(dirname "$0")"
command -v docker >/dev/null || { echo "Docker is not installed: https://docs.docker.com/engine/install/"; exit 1; }
if [ -f winebox-image.tar.gz ]; then echo "loading image..."; gunzip -c winebox-image.tar.gz | docker load && rm -f winebox-image.tar.gz; fi
SUDO=; if [ "$(id -u)" != 0 ]; then if [ -t 0 ]; then SUDO=sudo; else SUDO="sudo -n"; fi; fi
if [ ! -e /dev/ntsync ]; then
  echo "enabling ntsync kernel module..."
  $SUDO modprobe ntsync 2>/dev/null || true
  [ -e /dev/ntsync ] && echo ntsync | $SUDO tee /etc/modules-load.d/ntsync.conf >/dev/null || true
fi
if [ -e /dev/ntsync ]; then F=compose.yml:compose.ntsync.yml; echo "ntsync: yes"
else F=compose.yml; echo "ntsync: NOT available on this kernel ($(uname -r)); needs 6.14+. Runs anyway, a bit slower."; fi
# run the app as the folder's owner (never root): saves stay editable without sudo
U=$(stat -c %u .) G=$(stat -c %g .)
if [ "$U" = 0 ]; then U=${SUDO_UID:-1000}; G=${SUDO_GID:-$U}; chown -R "$U:$G" . 2>/dev/null || true; fi
printf 'COMPOSE_FILE=%s\nPUID=%s\nPGID=%s\n' "$F" "$U" "$G" > .env
echo "runs as uid $U ($(getent passwd "$U" | cut -d: -f1)) - files in data/ belong to that user"
mkdir -p data
[ "${1:-}" = --no-start ] || docker compose up -d
docker compose ps
