// winebox.exe = window app (no console flashing up); winebox-cli.exe (feature "console") = for terminals
#![cfg_attr(all(windows, not(feature = "console")), windows_subsystem = "windows")]

mod assets;
mod config;
mod core;
mod envfile;
mod gui;
mod sshkey;
mod target;
mod tui;

use clap::{Parser, Subcommand};
use config::{Config, Place};
use core::{Ctx, LoadOpts, PackOpts, Source};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "winebox", version, about = "Run any Windows .exe / game server on Linux with Wine 11 + ntsync: in Docker or native (LXC, VM, bare metal).\nNo command = the window (GUI). `winebox tui` = the terminal UI.")]
struct Cli {
    /// which server machine: a saved place name, user@host[:port] (SSH), wsl, or local
    #[arg(long, global = true)]
    on: Option<String>,
    /// winebox folder on that machine (default ~/winebox)
    #[arg(long, global = true)]
    dir: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// the window (default)
    Gui,
    /// terminal UI (works over SSH too)
    Tui,
    /// saved server machines
    Places,
    /// save a server machine: winebox place-add myserver user@1.2.3.4   (or wsl / local)
    PlaceAdd { name: String, target: String, #[arg(long)] base: Option<String> },
    /// make a saved place the default
    PlaceUse { name: String },
    /// forget a saved machine (nothing on it is touched)
    PlaceRm { name: String },
    /// set up passwordless SSH to a server (asks the password once)
    SshSetup {
        host: String,
        #[arg(long)]
        port: Option<u16>,
        /// read the password from stdin instead of asking (scripts)
        #[arg(long)]
        password_stdin: bool,
    },
    /// check Docker / ntsync / image on the server machine
    Doctor,
    /// install Docker, give your user access, turn on ntsync (asks for sudo password)
    SetupHost {
        /// read the sudo password from stdin (scripts)
        #[arg(long)]
        password_stdin: bool,
    },
    /// set up the NATIVE runtime (no Docker): Wine 11 + tools straight on that Linux machine (LXC, VM, bare metal)
    SetupNative {
        #[arg(long)]
        password_stdin: bool,
    },
    /// build (or rebuild) the winebox image
    Build { #[arg(long)] no_cache: bool },
    /// list the app templates
    Templates,
    #[command(alias = "ls")]
    /// all apps on the machine, how they run and their state
    List,
    /// create an app: winebox new se -t space-engineers-torch   |   winebox new tool --exe C:\path\tool.exe
    New {
        name: String,
        #[arg(short, long, default_value = "generic")]
        template: String,
        /// an .exe on THIS computer (its whole folder is copied)
        #[arg(long)]
        exe: Option<PathBuf>,
        /// a folder on THIS computer, copied into the app
        #[arg(long)]
        folder: Option<PathBuf>,
        /// a folder already on the server machine
        #[arg(long)]
        server_folder: Option<String>,
        /// ports, e.g. "27016/udp 8080"
        #[arg(long)]
        ports: Option<String>,
        /// run it without Docker (Wine straight on the machine; needs setup-native once)
        #[arg(long, conflicts_with = "docker")]
        native: bool,
        /// run it in Docker (default when Docker is available)
        #[arg(long)]
        docker: bool,
    },
    /// rewrite compose.yml from app.env
    Apply { name: String },
    /// stop (saves) -> download updates (Steam / download URL) -> start again
    Update { name: String },
    /// just check: is there an update? (also shows the official latest version, if the app has a notice page)
    CheckUpdate { name: String },
    /// the app's live console (native apps: tmux; leave with Ctrl+B then D)
    Console { name: String },
    #[command(alias = "start")]
    /// start an app (alias: start)
    Up { name: String },
    #[command(alias = "stop")]
    /// stop an app: the program is closed so it saves first (alias: stop)
    Down { name: String },
    /// stop (saves) + start
    Restart { name: String },
    /// is it running, what is it doing
    Status { name: String },
    /// the app log (-f to follow)
    Logs { name: String, #[arg(short, long)] follow: bool, #[arg(long, default_value_t = 200)] tail: u32 },
    /// screen on, EXE not started (installers / first-time setup). --off to go back
    Setup { name: String, #[arg(long)] off: bool },
    /// print app.env
    Env { name: String },
    /// set settings: winebox set se VNC=1 WB_PORTS="27016/udp"
    Set { name: String, pairs: Vec<String> },
    /// edit app.env in your editor
    Edit { name: String },
    /// open the app's screen in the browser
    Vnc { name: String },
    /// a shell inside the app (Wine environment set up)
    Shell { name: String },
    /// Wine settings window (needs the screen: VNC=1)
    Winecfg { name: String },
    /// install Windows parts: winebox winetricks se dotnet48 vcrun2019
    Winetricks { name: String, verbs: Vec<String> },
    /// log steamcmd into your Steam account once (paid games)
    SteamLogin { name: String },
    /// copy a folder from this computer into the app (default into data/app)
    Upload { name: String, folder: PathBuf, #[arg(long, default_value = "data/app")] to: String },
    /// backup (on the server machine, in backups/). --download DIR also copies it here
    Backup { names: Vec<String>, #[arg(long)] small: bool, #[arg(long)] download: Option<PathBuf> },
    /// list backups on the machine
    Backups,
    /// put a backup back. FILE = backups/x.tar.gz on the server machine, or a local file with --upload
    Restore { file: String, #[arg(long)] name: Option<String>, #[arg(long)] upload: bool },
    /// everything (apps + image + tool) in one .tar on THIS computer
    Pack { apps: Vec<String>, #[arg(long)] no_data: bool, #[arg(long)] no_image: bool, #[arg(short, long)] out: Option<PathBuf> },
    /// load a bundle .tar from this computer onto the server machine
    Load {
        file: PathBuf,
        #[arg(long)]
        start: bool,
        #[arg(long)]
        replace: Vec<String>,
        #[arg(long)]
        settings: Vec<String>,
        #[arg(long)]
        build: bool,
    },
    /// copy apps straight to another machine: winebox deploy se --to myserver
    Deploy {
        apps: Vec<String>,
        #[arg(long)]
        to: String,
        #[arg(long)]
        no_data: bool,
        #[arg(long)]
        no_image: bool,
        #[arg(long)]
        start: bool,
        /// replace the other side's copy (it's backed up there first); default keeps their saves
        #[arg(long)]
        replace: bool,
    },
    /// delete an app (a full backup is made first unless --no-backup)
    Delete { name: String, #[arg(long)] no_backup: bool },
}

pub fn place_for(cfg: &Config, on: Option<&str>, dir: Option<&str>) -> Result<Place, String> {
    let mut p = match on {
        Some(o) => cfg.find(o).cloned().unwrap_or(Place { name: o.to_string(), target: config::parse_target(o), base: config::default_base() }),
        None => cfg.current().cloned().ok_or("no server machine set up yet: winebox place-add NAME user@server   (or use the GUI)")?,
    };
    if let Some(d) = dir {
        p.base = d.to_string();
    }
    Ok(p)
}

fn main() {
    // we are ssh's password helper (GUI "Copy my key" button)
    if let Ok(pw) = std::env::var("WINEBOX_ASKPASS_PW") {
        println!("{pw}");
        return;
    }
    let cli = Cli::parse();
    let r = match cli.cmd {
        None | Some(Cmd::Gui) => gui::run(),
        Some(Cmd::Tui) => {
            attach_console();
            tui::run(cli.on.as_deref(), cli.dir.as_deref())
        }
        Some(c) => {
            attach_console();
            run_cli(c, cli.on.as_deref(), cli.dir.as_deref())
        }
    };
    if let Err(e) = r {
        eprintln!("winebox: {e}");
        std::process::exit(1);
    }
}

fn run_cli(c: Cmd, on: Option<&str>, dir: Option<&str>) -> Result<(), String> {
    let mut cfg = Config::load();
    match &c {
        Cmd::Places => {
            for (i, p) in cfg.places.iter().enumerate() {
                println!("{} {:16} {:28} {}", if i == cfg.current { "*" } else { " " }, p.name, p.target.label(), p.base);
            }
            if cfg.places.is_empty() {
                println!("none yet: winebox place-add myserver user@server");
            }
            return Ok(());
        }
        Cmd::PlaceAdd { name, target, base } => {
            let i = cfg.add(Place { name: name.clone(), target: config::parse_target(target), base: base.clone().unwrap_or_else(config::default_base) });
            cfg.current = i;
            cfg.save();
            println!("saved '{name}' and made it the default. Check it: winebox doctor");
            return Ok(());
        }
        Cmd::PlaceUse { name } => {
            cfg.current = cfg.places.iter().position(|p| &p.name == name).ok_or("no such place")?;
            cfg.save();
            return Ok(());
        }
        Cmd::PlaceRm { name } => {
            cfg.places.retain(|p| &p.name != name);
            cfg.current = 0;
            cfg.save();
            return Ok(());
        }
        Cmd::SshSetup { host, port, password_stdin } => {
            let pw = if *password_stdin {
                let mut l = String::new();
                std::io::stdin().read_line(&mut l).map_err(|e| e.to_string())?;
                Some(l.trim_end_matches(['\r', '\n']).to_string())
            } else {
                None
            };
            return sshkey::setup(host, *port, pw.as_deref(), &target::print_sink());
        }
        Cmd::Templates => {
            for (n, t) in assets::TEMPLATES {
                println!("  {n:24} {}", assets::template_desc(t));
            }
            return Ok(());
        }
        _ => {}
    }
    let place = place_for(&cfg, on, dir)?;
    let ctx = Ctx::new(place.target.clone(), &place.base, target::print_sink());
    match c {
        Cmd::Doctor => {
            let h = ctx.health();
            if !h.reachable {
                return Err(format!("can't reach {}: {}", place.target.label(), h.error));
            }
            println!("machine:  {} ({}, {}), winebox folder {}", place.target.label(), h.user, h.arch, h.base_abs);
            println!("system:   {}{}", h.os, if h.container.is_empty() { String::new() } else { format!(" (inside a {} container)", h.container) });
            println!("docker:   {}", if !h.docker { "not installed (winebox setup-host installs it)".to_string() } else if !h.docker_access { "installed, but no access -> winebox setup-host (adds you to the docker group)".into() } else { format!("ok, compose {}, image {}", h.compose, h.image) });
            println!("native:   {}", if h.native_ok { format!("ok, {} (apps run as {} services)", h.wine, h.svc) } else { "not set up (winebox setup-native: Wine straight on this machine, no Docker)".into() });
            println!("ntsync:   {}", if h.ntsync { "on".to_string() } else if h.ntsync_module { "off -> winebox setup-host".into() } else { format!("kernel {} has none (works, slower)", h.kernel) });
            println!("free:     {}", h.free);
            Ok(())
        }
        Cmd::SetupHost { password_stdin } => ctx.host_setup(stdin_pw(password_stdin)?),
        Cmd::SetupNative { password_stdin } => ctx.native_setup(stdin_pw(password_stdin)?),
        Cmd::Build { no_cache } => ctx.build_image(no_cache),
        Cmd::List => {
            let apps = ctx.list_apps()?;
            if apps.is_empty() {
                println!("no apps on {} yet: winebox new NAME -t generic --exe path\\to\\thing.exe", place.target.label());
            }
            for a in apps {
                let exe = a.get("EXE");
                println!("  {:20} {:7} {:16} {:30} {}", a.name, a.runtime(), a.short_state(), a.status, if exe.is_empty() { "(no EXE yet)".into() } else { exe });
            }
            Ok(())
        }
        Cmd::New { name, template, exe, folder, server_folder, ports, native, docker } => {
            let rt = if native { "native" } else if docker { "docker" } else { ctx.health().default_runtime() };
            let src = if let Some(e) = exe {
                Source::LocalExe(e)
            } else if let Some(f) = folder {
                Source::LocalFolder(f)
            } else if let Some(s) = server_folder {
                Source::ServerFolder(s)
            } else {
                Source::None
            };
            ctx.new_app(&name, &template, src, ports.as_deref(), rt)?;
            println!("next: winebox up {name}    then: winebox logs {name} -f");
            Ok(())
        }
        Cmd::Apply { name } => ctx.apply(&name),
        Cmd::Update { name } => ctx.update_now(&name),
        Cmd::CheckUpdate { name } => ctx.check_update(&name),
        Cmd::Console { name } => ctx.console(&name),
        Cmd::Up { name } => ctx.up(&name),
        Cmd::Down { name } => ctx.down(&name),
        Cmd::Restart { name } => ctx.restart(&name),
        Cmd::Status { name } => ctx.status(&name),
        Cmd::Logs { name, follow, tail } => ctx.logs(&name, tail, follow),
        Cmd::Setup { name, off } => ctx.setup_mode(&name, !off),
        Cmd::Env { name } => {
            print!("{}", ctx.app_env(&name)?);
            Ok(())
        }
        Cmd::Set { name, pairs } => {
            let mut t = ctx.app_env(&name)?;
            for p in pairs {
                let (k, v) = p.split_once('=').ok_or(format!("'{p}': use KEY=value"))?;
                t = envfile::set(&t, k, v);
            }
            ctx.save_env(&name, &t)?;
            ctx.apply(&name)?;
            println!("saved. restart the app to use it: winebox restart {name}");
            Ok(())
        }
        Cmd::Edit { name } => {
            let t = ctx.app_env(&name)?;
            let tmp = std::env::temp_dir().join(format!("winebox-{name}-app.env"));
            std::fs::write(&tmp, &t).map_err(|e| e.to_string())?;
            let ed = std::env::var("EDITOR").unwrap_or_else(|_| if cfg!(windows) { "notepad".into() } else { "nano".into() });
            std::process::Command::new(ed).arg(&tmp).status().map_err(|e| e.to_string())?;
            let n = std::fs::read_to_string(&tmp).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&tmp);
            if n != t {
                ctx.save_env(&name, &n)?;
                ctx.apply(&name)?;
                println!("saved. restart the app to use it: winebox restart {name}");
            }
            Ok(())
        }
        Cmd::Vnc { name } => {
            let t = ctx.open_screen(&name)?;
            if let Some(mut t) = t {
                println!("tunnel open; Ctrl+C to close it");
                let _ = t.wait();
            }
            Ok(())
        }
        Cmd::Shell { name } => ctx.exec_interactive(&name, "shell", &[]),
        Cmd::Winecfg { name } => ctx.exec_interactive(&name, "winecfg", &[]),
        Cmd::Winetricks { name, verbs } => ctx.winetricks(&name, &verbs.join(" ")),
        Cmd::SteamLogin { name } => ctx.exec_interactive(&name, "steam-login", &[]),
        Cmd::Upload { name, folder, to } => ctx.upload_dir(&folder, &format!("apps/{name}/{}", to.trim_matches('/'))),
        Cmd::Backup { names, small, download } => {
            let names = if names.is_empty() { ctx.list_apps()?.into_iter().map(|a| a.name).collect() } else { names };
            for n in names {
                let f = ctx.backup(&n, small)?;
                if let Some(d) = &download {
                    ctx.fetch(&f, &d.join(f.rsplit('/').next().unwrap()))?;
                }
            }
            Ok(())
        }
        Cmd::Backups => {
            for b in ctx.list_backups()? {
                println!("{b}");
            }
            Ok(())
        }
        Cmd::Restore { file, name, upload } => {
            let f = if upload {
                let p = PathBuf::from(&file);
                let rel = format!("backups/{}", p.file_name().ok_or("bad file")?.to_string_lossy());
                ctx.send(&p, &rel)?;
                rel
            } else {
                file
            };
            ctx.restore(&f, name.as_deref())
        }
        Cmd::Pack { apps, no_data, no_image, out } => {
            let tag = if apps.is_empty() { "all".into() } else { apps.join("-") };
            let out = out.unwrap_or_else(|| default_out_dir().join(format!("winebox-bundle-{tag}-{}.tar", today())));
            ctx.pack_to_file(&PackOpts { apps, no_data, no_image }, &out)
        }
        Cmd::Load { file, start, replace, settings, build } => ctx.load_file(&file, &LoadOpts { start, replace, settings, build }),
        Cmd::Deploy { apps, to, no_data, no_image, start, replace } => {
            let tp = place_for(&cfg, Some(&to), None)?;
            let to_ctx = Ctx::new(tp.target, &tp.base, target::print_sink());
            let lo = LoadOpts { start, replace: if replace { apps.clone() } else { vec![] }, settings: vec![], build: false };
            ctx.deploy(&to_ctx, &PackOpts { apps, no_data, no_image }, &lo)
        }
        Cmd::Delete { name, no_backup } => ctx.delete_app(&name, !no_backup),
        _ => unreachable!(),
    }
}

fn stdin_pw(on: bool) -> Result<Option<String>, String> {
    if !on {
        return Ok(None);
    }
    let mut l = String::new();
    std::io::stdin().read_line(&mut l).map_err(|e| e.to_string())?;
    Ok(Some(l.trim_end_matches(['\r', '\n']).to_string()))
}

pub fn default_out_dir() -> PathBuf {
    dirs::desktop_dir().filter(|d| d.is_dir()).or_else(dirs::download_dir).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."))
}

pub fn today() -> String {
    // yyyy-mm-dd without a date crate
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as i64;
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Windows GUI-subsystem exe started from a terminal: reattach to it so CLI output shows.
#[cfg(all(windows, not(feature = "console")))]
fn attach_console() {
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
        fn AllocConsole() -> i32;
    }
    unsafe {
        if AttachConsole(0xFFFF_FFFF) == 0 {
            AllocConsole();
        }
    }
}
#[cfg(any(not(windows), feature = "console"))]
fn attach_console() {}
