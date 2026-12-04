# winebox base image: run (almost) any Windows .exe on Linux.
# Ubuntu 26.04 LTS + WineHQ 11 (built WITH ntsync; the Debian 13 build is not) + wine-mono + VC++ runtime + fonts
# + Xvfb/noVNC for GUI apps + steamcmd for Windows server downloads.
FROM ubuntu:26.04

ARG WINE_BRANCH=stable
ARG WINE_MONO_VERSION=11.3.0
ARG WINETRICKS_VERSION=20260125
ARG NOVNC_VERSION=1.7.0
ARG WEBSOCKIFY_VERSION=0.13.0

ENV DEBIAN_FRONTEND=noninteractive \
    LANG=C.UTF-8 \
    WINEARCH=win64 \
    WINEDEBUG=-all \
    XDG_RUNTIME_DIR=/tmp/xdg-runtime

SHELL ["/bin/bash", "-Eeuo", "pipefail", "-c"]

RUN dpkg --add-architecture i386 && apt-get update && \
    apt-get install -y --no-install-recommends \
        ca-certificates curl wget gnupg unzip p7zip-full cabextract xz-utils \
        xvfb xauth x11vnc fluxbox xdotool xterm python3 procps tini gosu \
        lib32gcc-s1 winbind jq file && \
    install -d -m 0755 /etc/apt/keyrings && \
    wget -qO- https://dl.winehq.org/wine-builds/winehq.key | gpg --dearmor -o /etc/apt/keyrings/winehq-archive.key && \
    wget -qNP /etc/apt/sources.list.d/ https://dl.winehq.org/wine-builds/ubuntu/dists/resolute/winehq-resolute.sources && \
    apt-get update && apt-get install -y --install-recommends winehq-${WINE_BRANCH} && \
    apt-get clean && rm -rf /var/lib/apt/lists/*

# noVNC (browser view of the virtual screen, for installers / GUI servers)
RUN mkdir -p /usr/share/novnc/utils/websockify && \
    wget -qO- "https://github.com/novnc/noVNC/archive/refs/tags/v${NOVNC_VERSION}.tar.gz" | \
        tar -xz --strip-components=1 -C /usr/share/novnc && \
    wget -qO- "https://github.com/novnc/websockify/archive/refs/tags/v${WEBSOCKIFY_VERSION}.tar.gz" | \
        tar -xz --strip-components=1 -C /usr/share/novnc/utils/websockify && \
    printf '<!DOCTYPE html><meta http-equiv="refresh" content="0;url=vnc.html?autoconnect=true&resize=scale">\n' \
        > /usr/share/novnc/index.html

# steamcmd is unpacked into /data/steamcmd at runtime (it self-updates + keeps logins)
RUN mkdir -p /opt/steamcmd-dist && \
    wget -qO /opt/steamcmd-dist/steamcmd_linux.tar.gz \
        https://steamcdn-a.akamaihd.net/client/installer/steamcmd_linux.tar.gz && \
    wget -qO /usr/local/bin/winetricks \
        "https://raw.githubusercontent.com/Winetricks/winetricks/${WINETRICKS_VERSION}/src/winetricks" && \
    chmod +x /usr/local/bin/winetricks

# Runtime user is always called "wine" (UID/GID remapped at start to PUID/PGID)
RUN (userdel -r ubuntu 2>/dev/null || true) && groupadd -g 1000 wine && useradd -m -u 1000 -g 1000 -s /bin/bash wine && \
    install -d -m 0700 -o wine -g wine /tmp/xdg-runtime && \
    install -d -m 0755 -o wine -g wine /opt/prefix-template

# Pre-built prefix template: copied to /data/prefix on an app's first start.
# Has wine-mono (.NET Framework apps mostly "just work"), VC++ 2015-2022, core fonts.
USER wine
ENV WINEPREFIX=/opt/prefix-template
RUN mkdir -p /tmp/wb && cd /tmp/wb && \
    wget -q "https://dl.winehq.org/wine/wine-mono/${WINE_MONO_VERSION}/wine-mono-${WINE_MONO_VERSION}-x86.msi" -O mono.msi && \
    WINEDLLOVERRIDES="mscoree,mshtml=" xvfb-run -a wineboot --init && wineserver --wait && \
    xvfb-run -a wine msiexec /i mono.msi /qn && wineserver --wait && \
    xvfb-run -a winetricks -q --unattended corefonts vcrun2022 && wineserver --wait && \
    for f in 'Microsoft Sans Serif' 'Segoe UI' 'MS Shell Dlg' 'MS Shell Dlg 2' 'MS Sans Serif'; do \
        wine reg add 'HKLM\Software\Microsoft\Windows NT\CurrentVersion\FontSubstitutes' /v "$f" /t REG_SZ /d Arial /f; \
    done && wineserver --wait && \
    printf 'corefonts\nvcrun2022\n' > "$WINEPREFIX/.winebox-verbs" && \
    cd / && rm -rf /tmp/wb ~/.cache/winetricks
USER root
ENV WINEPREFIX=/data/prefix

COPY --chmod=755 entrypoint.sh wb-run.sh healthcheck.sh wb-se-newworld /usr/local/bin/

VOLUME /data
EXPOSE 6080
HEALTHCHECK --interval=30s --timeout=10s --start-period=30m --retries=3 CMD ["/usr/local/bin/healthcheck.sh"]
# no -g: only wb-run.sh gets the stop signal, so it can close the program gracefully (save) itself
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
CMD ["run"]
