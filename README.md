# winebox

Run Windows programs and game servers (Space Engineers + Torch, Farming Simulator, any `.exe`)
in Docker on Linux, using Wine 11 with ntsync, so they run almost like on Windows.

You control it from **Windows or Linux** with a window (GUI), a terminal UI, or commands.
The programs themselves always run in Docker on a **Linux** machine:
- **this PC** (when winebox runs on Linux),
- **a Linux server over SSH** (from Windows or Linux),
- or **WSL** on a Windows PC.

Everything winebox needs (the Docker image recipe, templates, scripts) is built into the one program.

## Files

| | |
|---|---|
| `winebox.exe` (Windows) | the window: double-click it |
| `winebox-cli.exe` (Windows) | for a terminal: `winebox-cli tui`, `winebox-cli list`, ... |
| `winebox` (Linux) | no arguments = window, `winebox tui` = terminal UI, `winebox --help` = commands |

## First time

1. Start winebox and **➕ Add** the Linux machine:
   - Server: `user@address` plus the password **once**. winebox installs an SSH key, so it never asks again.
     Windows 10/11 already includes the `ssh` it uses.
   - If the password step fails, open a terminal and run `winebox-cli ssh-setup user@address`.
     It asks for the password there.
2. If the bar at the top isn't green, click **🛠 Set up server** and enter the sudo password.
   This installs Docker, lets your user use it, and turns on ntsync (now and on every boot).
3. **➕ New app**: pick a template, or point it at any `.exe` or folder on your PC (it gets copied over).
4. **▶ Start**. The first start downloads and installs things, so watch it under **📜 Logs**.
   Space Engineers + Torch takes about 10 minutes (8.7 GB) the first time.
5. **🖥 Open screen** shows the program's desktop in your browser.
   Use it for Torch's window, installers, and Farming Sim's web panel setup.

## Templates

| template | what |
|---|---|
| `space-engineers-torch` | SE dedicated server + Torch. Both are downloaded, a new world is made on first start, port 27016/udp |
| `space-engineers` | vanilla SE dedicated server |
| `farming-simulator-25` | FS25 dedicated server (web UI on 8080). Needs your Steam login (🔑 Steam login…) or the GIANTS installer |
| `generic` | any .exe |

All settings are in the app's `app.env`. The Settings form shows the common ones; tick
"edit app.env directly" for all of them, with a comment explaining each.

## Your files and saves

- Each app is a normal folder on the Docker machine: `~/winebox/apps/<app>/`
  - `data/app`: the program files
  - `data/prefix`: the Wine "Windows" install
  - saves are in `data/app/Instance` (Torch) or `data/saves`/`data/instance` (other templates)
  - `app.env` holds the settings
- Everything inside belongs to **your** user, never root. winebox fixes ownership on every start,
  so you can edit, copy and back up files without sudo.
- Updating winebox or rebuilding the image **never** touches `data/`.
  Only Delete or Restore replaces an app's files, and both make a backup first.
- **📂 Files** opens the folder: directly on Linux and in WSL. For a server it copies an `sftp://` address,
  which you can paste into WinSCP or FileZilla.
- **⬆ Upload folder** copies a folder from your PC into the app, e.g. an existing world or mods.

## Stop = save

**⏹ Stop** closes the program like clicking X, waits for it to save and exit (`STOP_TIMEOUT`), then stops the container.
For Torch this runs its "autosave on unload". Programs with more than one exe (Farming Sim: game server + web UI)
list the ones to close first in `STOP_CLOSE_EXES`.

## Backups, moving to another machine

- **💾 Backup**: a full `.tar.gz` in `~/winebox/backups/` on the Docker machine.
- **💾⬇ Saves to this PC**: settings and saves only (no game files), downloaded to your PC.
- **♻ Restore**: puts a backup back. The current copy is backed up first.
- **🚚 Copy to another machine**: sends the app straight to another saved machine. The image only goes if theirs differs.
  If the app already exists there, their saves are kept unless you tick REPLACE.
- **📦 Pack**: one `.tar` on your PC with apps, image and tool. Then use **📥 Load bundle** on any machine,
  or on a Linux server with no winebox: `tar -xf winebox-bundle-*.tar && ./winebox-bundle/load.sh`.
  Loading again later is safe, because apps that already exist keep their saves.

## Commands

```
winebox list | doctor | templates | places
winebox place-add myserver user@1.2.3.4      (or: wsl, local)   ·  --on NAME picks one per command
winebox new se -t space-engineers-torch      ·  winebox new tool --exe C:\Games\Tool\tool.exe --ports "7777/udp"
winebox up|down|restart|status|logs -f NAME
winebox set NAME VNC=1 WB_PORTS="27016/udp"  ·  winebox edit NAME
winebox vnc NAME  ·  shell NAME  ·  winetricks NAME dotnet48  ·  steam-login NAME
winebox backup NAME [--small] [--download DIR]  ·  restore FILE [--upload]
winebox pack [APPS] [-o FILE] [--no-data] [--no-image]  ·  load FILE [--start] [--replace APP]
winebox deploy APP --to otherplace [--replace] [--start]
winebox setup-host  ·  build  ·  ssh-setup user@host
```

## Notes

- ntsync needs Linux kernel 6.14 or newer. Without it things still run, just slower.
- WSL's kernel may not have ntsync. A real Linux server is best.
- The image is about 1.5 GB compressed. Each app's Wine install adds roughly 1 to 2 GB, plus the game itself.
- Steam passwords are only passed to steamcmd inside the app. Sudo and SSH passwords are only used once. None of them are stored.
