#!/bin/bash
# Root part: remap the "wine" user to PUID/PGID, fix /dev/ntsync access, drop privileges.
set -Eeuo pipefail

PUID=${PUID:-1000}
PGID=${PGID:-1000}
# never run the Windows app as root: root-owned save files are a pain to edit/back up on the host
if [ "$PUID" = 0 ]; then echo "[winebox] PUID=0 refused, using 1000"; PUID=1000; fi
if [ "$PGID" = 0 ]; then PGID=1000; fi

if [ "$(id -g wine)" != "$PGID" ]; then groupmod -o -g "$PGID" wine; fi
if [ "$(id -u wine)" != "$PUID" ]; then usermod -o -u "$PUID" wine; fi
chown wine:wine /home/wine /tmp/xdg-runtime /opt/prefix-template 2>/dev/null || true

mkdir -p /data
chown wine:wine /data
# Every file under /data must belong to the host user (PUID:PGID) so you can edit, back up and
# replace saves from the host without sudo. Fixes anything copied in as root, from another PC, etc.
n=$(find /data -xdev \( ! -user "$PUID" -o ! -group "$PGID" \) -print -exec chown -h "$PUID:$PGID" {} + 2>/dev/null | wc -l)
[ "$n" -gt 0 ] && echo "[winebox] fixed ownership of $n file(s) in data/ -> $PUID:$PGID"
# owner can always read+write everything (some Windows installers set odd modes)
find /data -xdev ! -type l ! -perm -u+rw -exec chmod u+rw {} + 2>/dev/null || true

# ntsync: the device node inside the container is our own copy, so opening it up is safe.
if [ -e /dev/ntsync ]; then chmod 666 /dev/ntsync; fi

exec gosu wine /usr/local/bin/wb-run.sh "$@"
