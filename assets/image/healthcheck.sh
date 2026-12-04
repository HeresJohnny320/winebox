#!/bin/bash
# healthy while installing/setting up; when running, the EXE's wine process must exist
s=$(cat /tmp/winebox-state 2>/dev/null || echo starting)
case "$s" in
    running)
        [ -n "${HEALTH_CMD:-}" ] && exec bash -c "$HEALTH_CMD"
        pgrep -f "${EXE##*[/\\]}" >/dev/null ;;
    exited|stopped) exit 1 ;;
    *) exit 0 ;;
esac
