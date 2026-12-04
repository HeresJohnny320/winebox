# winebox

Run Windows game servers and other Windows programs on Linux with **Wine 11 + ntsync**, and
make it easy for anyone: a window (GUI), a terminal UI (TUI) and plain commands (CLI).
Space Engineers + Torch, Farming Simulator, or any `.exe` you have.

Two ways to run an app, chosen per app:

| | **Docker** | **Native** (no Docker) |
|---|---|---|
| Where | any Linux with Docker: main rig, VM, TrueNAS, WSL on Windows | a Linux LXC, VM or PC (Debian/Ubuntu, Fedora, Arch) |
| What it does | each app in its own container | Wine straight on the machine, each app a systemd service in tmux |
| Good for | "just works", easy to move, no changes to the machine | Proxmox LXCs, lowest overhead, live console you can type into |
| Needs | Docker (Set up server installs it) | a one-time setup that installs Wine 11 + tools (Set up server → Native) |

Both use the same app folder, so you can switch an app between Docker and native at any time
(stop it, change **Runs with**, start it). Its saves and settings stay put.

**You don't need the winebox app to run anything.** It is a remote control. On the server,
everything is plain files plus normal `docker compose` or `systemd` + `tmux`, and the `wb`
command manages apps from a shell (see [Without the app](#without-the-app-the-wb-command)).

- [Get winebox](#get-winebox)
- [Where it can run](#where-it-can-run) (Proxmox LXC or VM, main rig, TrueNAS, Windows)
- [Quick start](#quick-start-the-window)
- [Your first server: Space Engineers + Torch](#example-space-engineers--torch)
- [Farming Simulator 25](#example-farming-simulator-25)
- [Ready-made game presets](#ready-made-game-presets)
- [Any other .exe](#any-other-exe)
- [The screen (VNC) and its password](#the-screen-vnc-and-its-password)
- [Updates](#updates)
- [Without the app: the `wb` command](#without-the-app-the-wb-command)
- [Saves, backups, moving to another machine](#saves-backups-moving)
- [Terminal UI and commands](#terminal-ui-and-commands)
- [Settings reference (app.env)](#settings-reference-appenv)
- [Troubleshooting](#troubleshooting)
- [Building from source](#building-from-source)

---

## Get winebox

Download the zip for your computer from the GitHub **Releases** page:

- **Windows:** `winebox-…-windows-x86_64.zip`. Unzip it, then double-click `winebox.exe`.
  (`winebox-cli.exe` is the same program for typing commands in a terminal.)
- **Linux:** `winebox-…-linux-x86_64.zip`. Unzip it, then run `./winebox` (or `./winebox tui` in a terminal).
  To get it on your PATH: `mkdir -p ~/.local/bin && cp winebox ~/.local/bin/`.

The app is just the remote control. Where the games actually run, the server, can be
this same PC or another machine.

## Where it can run

The server is always **Linux**. The winebox app reaches it with **SSH** (another machine),
**WSL** (Linux inside Windows), or runs things directly when it's **this Linux PC**.

**ntsync** makes Wine much faster for games. It needs Linux kernel **6.14 or newer** with the
`ntsync` module (Fedora, Arch, Ubuntu 25.04+ and Proxmox 9 kernels have it). Without it things
still run, just slower. winebox turns it on and tells you if it's active
(`ntsync: ACTIVE` in the app log).

### Proxmox: LXC container (native, recommended)

1. Create a **Debian 13** or **Ubuntu 24.04+** LXC (unprivileged is fine), 4+ cores, 8+ GB RAM,
   enough disk for the game (Space Engineers ≈ 10 GB).
2. Make ntsync available to the container. On the **Proxmox host**:
   ```
   modprobe ntsync && echo ntsync > /etc/modules-load.d/ntsync.conf
   ```
   and add these two lines to `/etc/pve/lxc/<ID>.conf`, then restart the container:
   ```
   lxc.cgroup2.devices.allow: c 10:* rwm
   lxc.mount.entry: /dev/ntsync dev/ntsync none bind,optional,create=file
   ```
3. In the container, make a normal user with sudo and turn on SSH:
   `adduser john && usermod -aG sudo john && apt install -y openssh-server sudo`.
4. In winebox: **➕ Add** → Linux server (SSH) → `john@<container IP>` + password (used once
   to install a login key) → **🛠 Set up server** → tick **Native** → enter the sudo password.
   It installs Wine 11, noVNC, winetricks, steamcmd and a ready Wine prefix (~5–10 min).

Docker inside an LXC also works (tick Docker in Set up server), but it needs `nesting=1`
and is usually more trouble than native.

### Proxmox: VM

Any Linux VM (Debian/Ubuntu/Fedora). Use **Docker** or **Native**. Both work; tick one or
both in Set up server. Kernel 6.14+ in the VM for ntsync.

### Your main rig (Linux)

winebox already lists **this PC** as a machine. **🛠 Set up server** → Docker (or Native).
Docker keeps your system clean. Native installs Wine 11 from WineHQ.

### TrueNAS SCALE (Docker)

TrueNAS SCALE runs Docker. Use the **Docker** way, not native (TrueNAS doesn't want packages
installed on it).
1. Make a user with a home folder on a dataset (e.g. `/mnt/tank/home/john`), shell `bash`, and
   allow SSH (password the first time). Give it Docker access (group `docker`) or use the
   `truenas_admin` account.
2. In winebox: **➕ Add** → SSH → `john@<truenas IP>`, and set **winebox folder** to a path on
   your pool, e.g. `/mnt/tank/winebox`.
3. **🛠 Set up server** only checks Docker here (it's already installed). TrueNAS kernels
   may lack ntsync; that's fine.

Or run a small VM/LXC on TrueNAS and treat it like the Proxmox cases above.

### Windows

Raw/native Wine is Linux-only, so on Windows the servers run in Linux inside **WSL**:
1. In PowerShell (admin): `wsl --install -d Ubuntu`, reboot, and create the Linux user it asks for.
2. In winebox: **➕ Add** → **WSL on this PC** → **🛠 Set up server** → Docker. It installs
   Docker inside WSL. (Docker Desktop with WSL integration works too.)
3. Game ports: WSL2 forwards `localhost` only. For friends to join, use WSL **mirrored
   networking** (`%UserProfile%\.wslconfig`: `[wsl2]` + `networkingMode=mirrored`) or a port proxy.

The WSL kernel often has no ntsync, so it's a bit slower. A Linux box is better for a real server.

## Quick start (the window)

1. **➕ Add** your server machine (or use **this PC** on Linux).
2. **🛠 Set up server** once: Docker, Native, or both. The welcome screen ticks off what's done.
3. **➕ New app**: pick a template (Space Engineers + Torch, Space Engineers, Farming
   Simulator 25) or **any .exe** / folder from this computer. Choose **Docker** or **Native**.
4. **▶ Start**, watch **📜 Logs**, and **🖥 Open screen** to see the program's window.
5. **⏹ Stop** closes the program like clicking X, so it **saves first**.

The top-right **⚙ Advanced** switch shows every setting and tool (setup mode, winetricks,
Steam login, CPU/RAM limits, raw app.env editing, …). Simple mode shows what most people need.

Buttons on an app:

| Button | What it does |
|---|---|
| ▶ Start / ⏹ Stop / 🔄 Restart | stop always lets the program save first |
| 🖥 Open screen | the app's desktop in your browser; the password is filled in for you |
| 📜 Logs | the app's log, live |
| ⌨ Console | a terminal with the live console. Native: you can type server commands (tmux; leave with **Ctrl+B then D**) |
| ⬆ Update | stop (saves) → download the newest version → start |
| 📂 Files / ⬆ Upload folder | open the app folder / copy a world, mods or the program in |
| 💾 Backup / 💾⬇ Saves to this PC / ♻ Restore | see [backups](#saves-backups-moving) |
| 🔧 Setup mode *(advanced)* | screen on but the program NOT started: run installers, first-time configs |
| 🍷 Winetricks *(advanced)* | add Windows parts (dotnet48, vcrun2019, d3dcompiler_47, …) |
| 🚚 Copy to another machine *(advanced)* | send the app (saves included) to another server |

## Example: Space Engineers + Torch

1. **➕ New app** → template **Space Engineers + Torch** → name `se` → Create.
2. Optional: set **World name** / **New world from** (scenario, e.g. `Star System`) / **Max players**.
3. **▶ Start**. The first start downloads the dedicated server through steamcmd (~9 GB),
   Torch, and .NET 4.8, so it takes a while; watch **📜 Logs**. When no world exists yet, one is
   made automatically from the scenario. "Game ready" in the log means people can join.
4. Join in Space Engineers: **Join game → Direct connect → `<server IP>:27016`**.
5. Torch's own window is on **🖥 Open screen**.

Already have a world or a Torch folder? **⬆ Upload folder** it into the app (or put it in the app's
`data/app/Instance/Saves/`) and set the world in Torch's UI or `Instance/SpaceEngineers-Dedicated.cfg`.

## Example: Farming Simulator 25

FS25's dedicated server is part of the full game (Windows), so you install your copy:

- **Steam copy:** the template uses Steam app `2300320` with your Steam login. Advanced →
  **🔑 Steam login…** once (Steam Guard code if asked), then **▶ Start**. steamcmd downloads
  and updates it.
- **GIANTS (eShop) copy:** **🔧 Setup mode**, **⬆ Upload** the installer, and run it on the screen
  (or upload an installed game folder into `data/app`). The template shows the **newest official
  version** from farming-simulator.com/updates.php in the log, so you know when to update.
  Updates come from the GIANTS eShop.

Then turn on the dedicated server in the game's web interface (port 8080 by default) via
**🖥 Open screen**. Ports and paths are in the template's comments (Advanced → edit app.env).

## Ready-made game presets

**➕ New app** → pick the game → **▶ Start**. Each preset downloads the Windows server from Steam
(free, no login), sets the right program, ports and save folders, and turns the screen on so you
can watch it like on a Windows desktop. All of them are **Windows-only** servers (no Linux version
from the developer), which is exactly what winebox is for:

| Preset | Steam app | Ports | Notes |
|---|---|---|---|
| Space Engineers + Torch / vanilla | 298740 | 27016/udp | makes a world on first start |
| Farming Simulator 25 | 2300320 (your login) | 10823, 8080 | or your GIANTS copy |
| Empyrion - Galactic Survival | 530870 | 30000-30004 | settings in `dedicated.yaml` |
| Medieval Engineers | 367970 | 27016/udp | first start: configurator on the screen |
| ASTRONEER | 728470 | 8777/udp | set PublicIP after first start |
| V Rising | 1829350 | 9876-9877/udp | saves in `save-data` |
| Enshrouded | 2278520 | 15636-15637/udp | `enshrouded_server.json` |
| Sons Of The Forest | 2465200 | 8766, 27016, 9700 udp | `dedicatedserver.cfg` |
| ARK: Survival Ascended | 2430930 | 7777/udp | 12+ GB RAM; change the admin password in Arguments |
| Icarus | 2089300 | 17777, 27015 udp | |
| Abiotic Factor | 2857200 | 7777, 27015 udp | name/players in Arguments |
| Stormworks | 1247090 | 25564-25566/udp | `server_config.xml` |

Each preset's first comment lines say where its settings and saves are. Servers with a Linux
version (Valheim, Palworld, Satisfactory, Conan Exiles, ...) are better run natively without Wine.

## Any other .exe

**➕ New app** → template **Any program (.exe)** → *an .exe on this computer* (its whole folder is copied) or *a folder*.
Set **Ports** (e.g. `27015/udp 27015 8080`) and **Arguments**. If it needs Windows parts, add
them under **Winetricks** (Advanced). Command-line programs work too; their output is in
**📜 Logs** and **⌨ Console**.

## The screen (VNC) and its password

Every app has a virtual desktop (**Screen (VNC)**, on by default) that shows the program just like a Windows desktop. **🖥 Open screen** opens it in your browser.

- The screen always has a password: winebox makes a **random one** the first time an app starts without one (`VNC_PASSWORD`, shown in the settings,
  change it any time). Only the first 8 characters count (that's how VNC works).
- By default the screen listens on the server's **localhost only**, and winebox opens it through
  an SSH tunnel, so nobody else on your network can reach it at all.
- To open it from other devices, set **Screen open to** (`WB_VNC_BIND`, Advanced) to `0.0.0.0` and
  browse to `http://<server>:<screen port>/`. Keep the password set.
- Without the app: `ssh -L 6080:localhost:6080 user@server`, then open http://localhost:6080/
  and type the password from `app.env`.

## Updates

- **Steam games** (`STEAM_APP` set): with `STEAM_UPDATE=start` (default), every start checks
  Steam and downloads a newer build.
- **⬆ Update** (or `winebox update NAME` / `wb update NAME`): stop (saves) → download updates → start.
- **🔎 Check for update** (Advanced) / `winebox check-update NAME`: only tells you.
- **Auto update** setting (`AUTO_UPDATE`): `off`, `daily@05:00` (every night at 5:00), or `every:6h`.
  While the app runs, winebox checks; if something is new it stops the app (it saves), updates
  and starts it again. `UPDATE_WARN_CMD` + `UPDATE_WARN_WAIT` can warn players first.
- **Downloads** (`DOWNLOAD_URL`, e.g. Torch): `DOWNLOAD_UPDATE=start` fetches a new build when the
  download server has one (the Torch template does this).
- **Official version pages** (`UPDATE_NOTICE_URL` + `UPDATE_NOTICE_REGEX`): for games that aren't on
  Steam, winebox reads the newest version from the official site and writes it in the log
  (FS25 template: farming-simulator.com/updates.php).

## Without the app: the `wb` command

Everything lives in plain folders on the server:

```
~/winebox/
  apps/<name>/app.env          settings (comments explain every line)
  apps/<name>/data/app/        the program / game files
  apps/<name>/data/prefix/     the Wine "C: drive"
  apps/<name>/winebox.log      the app log
  apps/<name>/compose.yml      (Docker apps) written by winebox from app.env
  backups/                     backups
  runtime/bin/                 wb-native (= wb), wb-run.sh  (native)
  image/                       the Docker image recipe
```

On a machine set up for native, `wb` is installed in `~/.local/bin` (log in again if it's not found):

```
wb list                      all apps + state (Docker apps too)
wb start se                  start (systemd service; starts again at boot)
wb stop se                   closes the program so it saves, then stops
wb restart se
wb status se
wb logs se 100 -f            last 100 lines and follow
wb console se                live console (tmux). Leave: Ctrl+B then D (the server keeps running)
wb update se                 stop -> update -> start
wb new myapp generic         new native app; put the program in apps/myapp/data/app, then wb edit myapp
wb edit se                   edit app.env
wb shell se                  shell with the Wine environment (wine, winetricks, ...)
wb winecfg se / wb winetricks se dotnet48
```

Native apps are systemd services named `winebox-<name>`, so `systemctl --user status winebox-se`
and `journalctl --user -u winebox-se` work too. The console is a normal tmux session:
`tmux -L wb-se attach`. **Ctrl+C is disabled in it** so you don't kill the server without saving;
stop it with `wb stop`.

Docker apps: `cd ~/winebox/apps/se && docker compose up -d` / `docker compose down` / `docker compose logs -f`
(or `wb start/stop/logs se`).

**Set up native by hand** (no app at all), from a copy of this repo on the server:
```
mkdir -p ~/winebox/runtime/bin ~/winebox/runtime/templates
cp assets/native/wb-native assets/image/wb-run.sh assets/image/wb-se-newworld ~/winebox/runtime/bin/
cp assets/templates/*.env ~/winebox/runtime/templates/
sudo bash ~/winebox/runtime/bin/wb-native setup-root $USER    # Wine 11, tools, ntsync, linger
bash ~/winebox/runtime/bin/wb-native setup-user                # noVNC, winetricks, steamcmd, prefix
wb new se space-engineers-torch && wb start se
```

## Saves, backups, moving

- **Stop = save.** Stop closes the program the way clicking X does and waits (`STOP_TIMEOUT`)
  so it saves. Torch prints "Autosave successful".
- **💾 Backup**: a full copy in `backups/` on the server. **💾⬇ Saves to this PC**: only settings + saves
  (`SAVE_DIRS`), small, downloaded to your computer. **♻ Restore** puts one back (a small backup
  merges over the app; a full backup of the current state is made first).
- **🚚 Copy to another machine**: straight from server to server. The other side keeps its own saves
  unless you choose replace.
- **📦 Pack / Load bundle**: one `.tar` with apps (+ Docker image + the tool) to carry over by USB
  etc. On the new server: `tar -xf winebox-bundle-*.tar && ./winebox-bundle/load.sh`.
- Moving between Docker and native, or to another machine, fixes the paths in the game configs
  automatically (`PATH_FIX_FILES`).

## Terminal UI and commands

`winebox tui` is the same thing in a terminal and works over SSH. Keys: **s** start, **x** stop,
**r** restart, **l** logs, **c** console, **v** screen, **u** update, **e** edit, **b** backup,
**n** new, **d** delete, **p** machine, **?** all keys.

Every button is also a command; `--on <machine>` picks the server:

```
winebox place-add home john@192.168.1.50     # save a machine (or: wsl, local)
winebox --on home setup-native               # or setup-host for Docker
winebox --on home new se -t space-engineers-torch --native
winebox --on home up se       /  down se  /  restart se  /  logs se -f  /  console se
winebox --on home update se   /  check-update se
winebox --on home set se VNC_PASSWORD=hunter22 AUTO_UPDATE=daily@05:00
winebox --on home backup se --small --download .
winebox --on home deploy se --to other
winebox help                                  # everything
```

## Settings reference (app.env)

Each app's `app.env` has comments for every line. In the GUI: Advanced → *edit app.env directly*.

| Setting | Meaning |
|---|---|
| `WB_RUNTIME` | `docker` or `native` |
| `EXE`, `ARGS` | program inside `data/app` and its arguments |
| `WB_PORTS` | ports to open: `27016/udp 8080` or `28016:27016/udp` (Docker; native uses the ports directly) |
| `STEAM_APP`, `STEAM_LOGIN`, `STEAM_UPDATE`, `STEAM_BETA` | steamcmd download/update of the Windows build |
| `DOWNLOAD_URL`, `DOWNLOAD_UPDATE` | download + unpack a zip/7z/exe into `data/app` |
| `AUTO_UPDATE`, `UPDATE_WARN_CMD`, `UPDATE_WARN_WAIT` | automatic updates while running |
| `UPDATE_NOTICE_URL`, `UPDATE_NOTICE_REGEX` | read the newest version from an official page |
| `WINETRICKS` | Windows parts installed once |
| `VNC`, `VNC_PASSWORD`, `WB_VNC_PORT`, `WB_VNC_BIND`, `SCREEN` | the screen |
| `STOP_TIMEOUT`, `STOP_CLOSE_EXES`, `STOP_CMD` | how it is stopped so it saves |
| `PRESTART_CMD` | command before start (SE templates make the first world with it) |
| `SAVE_DIRS`, `PATH_FIX_FILES`, `LINK_DIRS` | saves to back up, configs with paths, folders linked out of Wine |
| `WB_CPUS`, `WB_MEMORY` | CPU / RAM limits |
| `WB_TMUX` | `0` = native app without tmux (no console) |
| `WB_MODE` | `setup` = setup mode |

## Troubleshooting

- **Logs first**: **📜 Logs** / `wb logs NAME`. winebox's own lines start with `[winebox]`.
- **`ntsync: not available`**: kernel older than 6.14 or the module isn't loaded
  (`sudo modprobe ntsync`); in an LXC, see the two config lines above.
- **Can't join**: is the port in `WB_PORTS` and open in the firewall? Docker: `docker ps` shows
  the mapping. LXC/VM: the container/VM IP, not the Proxmox host's.
- **Program crashes or needs .NET/VC++**: add it to `WINETRICKS` (e.g. `dotnet48 vcrun2022`) and restart.
- **Screen is black**: the program may still be starting. **🔧 Setup mode** shows the desktop without it.
- **"Native runtime not set up"**: Set up server → Native (or the manual commands above).
- Stuck? **⌨ Console** / `wb console NAME` to see what it's doing.

## Building from source

Needs Rust (stable). Windows builds cross-compile from Linux with `cargo-zigbuild` + zig.

```
./build.sh            # Linux + Windows zips in dist/
./build.sh linux      # just Linux
./build.sh windows    # just Windows
cargo run -- tui      # run from source
```

Everything the server needs (Docker image recipe, native runtime, templates, bundle loader) is
inside the binary (`assets/`), so the zip is all you hand out.
