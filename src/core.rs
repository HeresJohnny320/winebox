//! Everything winebox does, independent of GUI/TUI/CLI. All work happens on the Docker machine
//! (the Target) through bash scripts; files move as tar streams over stdin/stdout.

use crate::assets;
use crate::envfile;
use crate::target::{sq, Sink, Target};
use base64::Engine;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Stdio};

pub const IMAGE: &str = "winebox:latest";

#[derive(Clone)]
pub struct Ctx {
    pub target: Target,
    /// folder on the Docker machine, e.g. ~/winebox
    pub base: String,
    pub sink: Sink,
}

#[derive(Clone, Debug, Default)]
pub struct AppInfo {
    pub name: String,
    /// docker status text ("Up 3 hours (healthy)", "Exited (0) ...", "not created")
    pub status: String,
    /// what wb-run.sh says inside: installing / running / setup / stopping ...
    pub phase: String,
    pub env: String,
}

impl AppInfo {
    pub fn running(&self) -> bool {
        self.status.starts_with("Up")
    }
    pub fn get(&self, k: &str) -> String {
        envfile::get(&self.env, k).unwrap_or_default()
    }
    pub fn short_state(&self) -> String {
        if self.running() {
            match self.phase.as_str() {
                "" | "running" => {
                    if self.status.contains("unhealthy") { "running (unhealthy)".into() } else { "running".into() }
                }
                p => p.to_string(),
            }
        } else if self.status == "not created" {
            "stopped".into()
        } else if self.status.starts_with("Restarting") {
            "crash-looping".into()
        } else {
            "stopped".into()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Health {
    pub reachable: bool,
    pub error: String,
    pub docker: bool,
    pub docker_access: bool,
    pub compose: String,
    pub ntsync: bool,
    pub ntsync_module: bool,
    pub kernel: String,
    pub image: String, // "missing" | "ok" | "outdated"
    pub user: String,
    pub in_docker_group: bool,
    pub free: String,
    pub arch: String,
    pub base_abs: String,
}

impl Health {
    pub fn summary(&self) -> String {
        if !self.reachable {
            return format!("can't reach: {}", self.error);
        }
        let mut v = vec![];
        v.push(if !self.docker { "Docker: NOT INSTALLED".into() } else if !self.docker_access { "Docker: no access (user not in docker group?)".into() } else { format!("Docker ok, compose {}", self.compose) });
        v.push(if self.ntsync { "ntsync ok".into() } else if self.ntsync_module { "ntsync: off (Set up server turns it on)".into() } else { format!("ntsync: kernel {} has none (still works, slower)", self.kernel) });
        v.push(format!("image {}", self.image));
        v.push(format!("{} free", self.free));
        v.join(" | ")
    }
    pub fn needs_setup(&self) -> bool {
        self.reachable && (!self.docker || !self.docker_access || (!self.ntsync && self.ntsync_module))
    }
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn need_name(n: &str) -> Result<(), String> {
    if valid_name(n) { Ok(()) } else { Err(format!("bad app name '{n}': use lowercase letters, digits, - and _")) }
}

pub enum Source {
    None,
    /// a folder on THIS computer, copied into data/app
    LocalFolder(std::path::PathBuf),
    /// an .exe on this computer: its whole folder is copied, EXE points at it
    LocalExe(std::path::PathBuf),
    /// a folder that is already on the Docker machine
    ServerFolder(String),
}

#[derive(Default, Clone)]
pub struct PackOpts {
    pub apps: Vec<String>,
    pub no_data: bool,
    pub no_image: bool,
}

#[derive(Default, Clone)]
pub struct LoadOpts {
    pub start: bool,
    pub replace: Vec<String>,
    pub settings: Vec<String>,
    pub build: bool,
}

impl Ctx {
    pub fn new(target: Target, base: &str, sink: Sink) -> Self {
        Ctx { target, base: base.to_string(), sink }
    }

    pub fn log(&self, s: &str) {
        (self.sink)(s)
    }

    fn base_expr(&self) -> String {
        let b = self.base.trim();
        if b == "~" {
            "\"$HOME\"".into()
        } else if let Some(r) = b.strip_prefix("~/") {
            format!("\"$HOME\"/{}", sq(r))
        } else {
            sq(b)
        }
    }

    /// common start of every script: strict mode, cd into the winebox folder
    pub fn prelude(&self) -> String {
        format!("set -eo pipefail\nB={}\nmkdir -p \"$B/apps\"\ncd \"$B\"\nB=$(pwd)\n", self.base_expr())
    }

    pub fn sh(&self, body: &str) -> Result<String, String> {
        self.target.run(&(self.prelude() + body))
    }

    pub fn sh_stream(&self, body: &str, input: Option<Box<dyn Read + Send>>) -> Result<(), String> {
        self.target.stream(&(self.prelude() + body), input, &self.sink)
    }

    // ------------------------------------------------------------ host
    pub fn health(&self) -> Health {
        let script = r#"
echo "base=$B"
echo "docker=$(command -v docker >/dev/null && echo yes || echo no)"
echo "access=$(docker info >/dev/null 2>&1 && echo yes || echo no)"
echo "compose=$(docker compose version --short 2>/dev/null || echo no)"
echo "ntsync=$([ -e /dev/ntsync ] && echo yes || echo no)"
echo "ntmod=$( { [ -e /dev/ntsync ] || modinfo ntsync >/dev/null 2>&1 || grep -qw ntsync /lib/modules/$(uname -r)/modules.builtin 2>/dev/null; } && echo yes || echo no)"
echo "kernel=$(uname -r)"
echo "label=$(docker image inspect -f '{{index .Config.Labels "winebox.assets"}}' winebox:latest 2>/dev/null || echo MISSING)"
echo "user=$(id -un)"
echo "group=$(id -nG | grep -qw docker && echo yes || echo no)"
echo "free=$(df -h "$B" | awk 'NR==2{print $4}')"
echo "arch=$(uname -m)"
"#;
        let mut h = Health::default();
        match self.sh(script) {
            Err(e) => {
                h.error = e.lines().last().unwrap_or("").to_string();
                h
            }
            Ok(out) => {
                h.reachable = true;
                for l in out.lines() {
                    let (k, v) = l.split_once('=').unwrap_or((l, ""));
                    let yes = v == "yes";
                    match k {
                        "base" => h.base_abs = v.into(),
                        "docker" => h.docker = yes,
                        "access" => h.docker_access = yes,
                        "compose" => h.compose = v.into(),
                        "ntsync" => h.ntsync = yes,
                        "ntmod" => h.ntsync_module = yes,
                        "kernel" => h.kernel = v.into(),
                        "label" => {
                            h.image = if v == "MISSING" { "missing".into() } else if v == assets::image_hash() { "ok".into() } else { "outdated (Rebuild image)".into() }
                        }
                        "user" => h.user = v.into(),
                        "group" => h.in_docker_group = yes,
                        "free" => h.free = v.into(),
                        "arch" => h.arch = v.into(),
                        _ => {}
                    }
                }
                h
            }
        }
    }

    /// Install Docker if missing, give the user Docker access, turn ntsync on (now + every boot).
    /// password: sudo password piped in (GUI); None = interactive terminal sudo.
    pub fn host_setup(&self, password: Option<String>) -> Result<(), String> {
        let body = r#"
if [ "$(id -u)" = 0 ]; then s() { "$@"; }
elif [ -n "${WB_PW_MODE:-}" ]; then IFS= read -r PW; s() { printf '%s\n' "$PW" | sudo -S -p '' "$@"; }
  printf '%s\n' "$PW" | sudo -S -p '' true || { echo "sudo password was wrong (or this user can't use sudo)"; exit 1; }
else s() { sudo "$@"; }; fi
ME=$(id -un)
if ! command -v docker >/dev/null; then
  echo "== installing Docker (get.docker.com, a few minutes)"
  curl -fsSL https://get.docker.com -o /tmp/get-docker.sh && s sh /tmp/get-docker.sh; rm -f /tmp/get-docker.sh
else echo "== Docker is installed"; fi
s systemctl enable --now docker >/dev/null 2>&1 || true
if ! docker compose version >/dev/null 2>&1 && ! s docker compose version >/dev/null 2>&1; then
  echo "== installing the compose plugin"
  if command -v apt-get >/dev/null; then s apt-get install -y docker-compose-plugin; elif command -v dnf >/dev/null; then s dnf install -y docker-compose-plugin; fi
fi
if [ "$ME" != root ] && ! id -nG "$ME" | grep -qw docker; then
  echo "== adding $ME to the docker group (lets winebox use Docker without sudo)"
  s usermod -aG docker "$ME"
  echo "   NOTE: takes effect on the next login. Over SSH that's automatic; on this desktop log out and back in."
fi
echo "== ntsync (fast Windows thread sync)"
s modprobe ntsync 2>/dev/null || true
if [ -e /dev/ntsync ]; then echo ntsync | s tee /etc/modules-load.d/ntsync.conf >/dev/null; echo "   on, and loads at every boot"
else echo "   this kernel ($(uname -r)) has no ntsync (needs 6.14+). Everything still works, a bit slower."; fi
echo "== done"
"#;
        match password {
            Some(pw) => {
                let script = format!("export WB_PW_MODE=1\n{}{}", self.prelude(), body);
                self.target.stream(&script, Some(Box::new(std::io::Cursor::new(format!("{pw}\n").into_bytes()))), &self.sink)
            }
            None => self.target.interactive(&(self.prelude() + body)),
        }
    }

    // ------------------------------------------------------------ files
    /// Write small files into a folder (relative to the winebox folder) via a tar on stdin.
    pub fn put_files(&self, dir: &str, files: &[(&str, &[u8], u32)]) -> Result<(), String> {
        let mut b = tar::Builder::new(Vec::new());
        for (name, data, mode) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(*mode);
            h.set_mtime(now());
            h.set_cksum();
            b.append_data(&mut h, name, *data).map_err(|e| e.to_string())?;
        }
        let bytes = b.into_inner().map_err(|e| e.to_string())?;
        self.target
            .run_with_input(&(self.prelude() + &format!("mkdir -p {d} && tar -x -m --no-same-owner -C {d}", d = sq(dir))), bytes)
    }

    pub fn read_file(&self, rel: &str) -> Result<String, String> {
        self.sh(&format!("cat {}", sq(rel)))
    }

    /// Copy a folder from THIS computer into `dest` (relative to the winebox folder), streaming a tar.
    pub fn upload_dir(&self, local: &Path, dest: &str) -> Result<(), String> {
        if !local.is_dir() {
            return Err(format!("{} is not a folder", local.display()));
        }
        self.log(&format!("copying {} -> {} on {} ...", local.display(), dest, self.target.label()));
        let (r, w) = std::io::pipe().map_err(|e| e.to_string())?;
        let src = local.to_path_buf();
        let sink = self.sink.clone();
        let t = std::thread::spawn(move || {
            let mut b = tar::Builder::new(w);
            b.follow_symlinks(false);
            b.mode(tar::HeaderMode::Deterministic);
            let r = append_tree(&mut b, &src, Path::new(""), &sink);
            let r2 = b.finish();
            r.and(r2.map_err(|e| e.to_string()))
        });
        let res = self.sh_stream(&format!("mkdir -p {d} && tar -x -m --no-same-owner -C {d} && echo \"copied: $(du -sh {d} | cut -f1) in {d}\"", d = sq(dest)), Some(Box::new(r)));
        let tr = t.join().unwrap_or(Err("upload thread died".into()));
        res?;
        tr
    }

    // ------------------------------------------------------------ apps
    pub fn list_apps(&self) -> Result<Vec<AppInfo>, String> {
        let script = r#"
declare -A ST
while IFS=$'\t' read -r n s; do ST[$n]=$s; done < <(docker ps -a --format '{{.Names}}	{{.Status}}' 2>/dev/null || true)
for d in apps/*/; do
  [ -f "$d/app.env" ] || continue
  n=$(basename "$d"); s=${ST[wb-$n]:-not created}; ph=
  case "$s" in Up*) ph=$(docker exec "wb-$n" cat /tmp/winebox-state 2>/dev/null || true) ;; esac
  printf '%s\t%s\t%s\t%s\n' "$n" "$s" "$ph" "$(base64 -w0 "$d/app.env")"
done
"#;
        let out = self.sh(script)?;
        let mut v = vec![];
        for l in out.lines() {
            let p: Vec<&str> = l.split('\t').collect();
            if p.len() < 4 {
                continue;
            }
            let env = base64::engine::general_purpose::STANDARD.decode(p[3]).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
            v.push(AppInfo { name: p[0].into(), status: p[1].into(), phase: p[2].trim().into(), env });
        }
        Ok(v)
    }

    pub fn app_env(&self, name: &str) -> Result<String, String> {
        need_name(name)?;
        self.read_file(&format!("apps/{name}/app.env")).map_err(|e| if e.contains("No such file") { format!("no app '{name}'") } else { e })
    }

    pub fn save_env(&self, name: &str, text: &str) -> Result<(), String> {
        need_name(name)?;
        self.put_files(&format!("apps/{name}"), &[("app.env", text.as_bytes(), 0o644)])
    }

    pub fn set_env(&self, name: &str, key: &str, value: &str) -> Result<(), String> {
        let t = self.app_env(name)?;
        self.save_env(name, &envfile::set(&t, key, value))
    }

    pub fn new_app(&self, name: &str, template: &str, source: Source, ports: Option<&str>) -> Result<(), String> {
        need_name(name)?;
        let tpl = assets::template(template).ok_or(format!("no template '{template}'"))?;
        let existing = self.list_apps()?;
        if existing.iter().any(|a| a.name == name) {
            return Err(format!("app '{name}' already exists"));
        }
        let mut vnc = 6080;
        while existing.iter().any(|a| envfile::get_or(&a.env, "WB_VNC_PORT", "6080") == vnc.to_string()) {
            vnc += 1;
        }
        let mut env = envfile::set(tpl, "WB_VNC_PORT", &vnc.to_string());
        if let Some(p) = ports.filter(|p| !p.trim().is_empty()) {
            env = envfile::set(&env, "WB_PORTS", p.trim());
        }
        let dest = format!("apps/{name}/data/app");
        match &source {
            Source::LocalExe(exe) => {
                let file = exe.file_name().ok_or("bad exe path")?.to_string_lossy().to_string();
                env = envfile::set(&env, "EXE", &file);
            }
            Source::ServerFolder(_) | Source::LocalFolder(_) | Source::None => {}
        }
        self.save_env(name, &env)?;
        self.sh(&format!("mkdir -p {}", sq(&dest)))?;
        let r = match source {
            Source::None => Ok(()),
            Source::LocalFolder(p) => self.upload_dir(&p, &dest),
            Source::LocalExe(p) => self.upload_dir(p.parent().ok_or("bad exe path")?, &dest),
            Source::ServerFolder(p) => {
                self.log(&format!("copying {p} -> {dest} ..."));
                let src = if let Some(r) = p.strip_prefix("~/") { format!("\"$HOME\"/{}", sq(r)) } else { sq(&p) };
                self.sh_stream(&format!("[ -d {src} ] || {{ echo \"no folder {p} on the server\"; exit 1; }}; cp -a {src}/. {}/", sq(&dest)), None)
            }
        };
        r?;
        self.apply(name)?;
        self.log(&format!("created app '{name}' (template {template}). Check its settings, then Start."));
        Ok(())
    }

    pub fn delete_app(&self, name: &str, keep_backup: bool) -> Result<(), String> {
        need_name(name)?;
        if keep_backup {
            self.backup(name, false)?;
        }
        self.sh_stream(&format!("cd apps/{name} && {} docker compose down --remove-orphans 2>&1 || true; cd \"$B\" && rm -rf apps/{name} && echo 'deleted {name}'", DOTENV), None)
    }

    /// app.env -> compose.yml (+ ntsync overlay, install.sh, host .env)
    pub fn apply(&self, name: &str) -> Result<(), String> {
        let env = self.app_env(name)?;
        let compose = gen_compose(name, &env, &self.sink);
        let ntsync = "# added automatically when the host has /dev/ntsync (fast Windows thread sync)\nservices:\n  app:\n    devices:\n      - /dev/ntsync:/dev/ntsync\n";
        self.put_files(
            &format!("apps/{name}"),
            &[("compose.yml", compose.as_bytes(), 0o644), ("compose.ntsync.yml", ntsync.as_bytes(), 0o644), ("install.sh", assets::INSTALL_SH.as_bytes(), 0o755)],
        )?;
        if envfile::get_or(&env, "WB_SIDECAR", "0") == "1" {
            self.sh(&format!("mkdir -p apps/{name}/sidecar"))?;
        }
        self.sh(&format!("cd apps/{name} && {DOTENV} mkdir -p data"))?;
        Ok(())
    }

    fn compose(&self, name: &str, args: &str) -> Result<(), String> {
        need_name(name)?;
        self.sh_stream(&format!("cd apps/{name} && {DOTENV} docker compose {args} 2>&1"), None)
    }

    pub fn image_state(&self) -> String {
        self.health().image
    }

    pub fn build_image(&self, no_cache: bool) -> Result<(), String> {
        self.log("building the winebox image (Ubuntu + Wine 11 + .NET + fonts; ~10 min the first time)...");
        let files: Vec<(&str, &[u8], u32)> = assets::IMAGE_FILES.iter().map(|(n, c, m)| (*n, c.as_bytes(), *m)).collect();
        self.put_files("image", &files)?;
        self.sh_stream(
            &format!(
                "docker build --progress=plain {} --label winebox.assets={} -t {IMAGE} image 2>&1 | grep --line-buffered -E '^#[0-9]+ (\\[|DONE|ERROR)|ERROR|error' || true; docker image inspect -f '{{{{index .Config.Labels \"winebox.assets\"}}}}' {IMAGE} | grep -qx {} && echo 'image built OK'",
                if no_cache { "--no-cache" } else { "" },
                assets::image_hash(),
                assets::image_hash()
            ),
            None,
        )
    }

    pub fn ensure_image(&self) -> Result<(), String> {
        let st = self.image_state();
        if st == "missing" {
            self.log("base image not here yet, building it once (~10 min)");
            self.build_image(false)?;
        } else if st != "ok" {
            self.log("note: a newer winebox image recipe is available: use 'Rebuild image' (apps keep their data)");
        }
        Ok(())
    }

    pub fn up(&self, name: &str) -> Result<(), String> {
        self.ensure_image()?;
        self.apply(name)?;
        self.compose(name, "up -d --remove-orphans")?;
        let env = self.app_env(name)?;
        if envfile::get_or(&env, "VNC", "0") == "1" {
            self.log(&format!("screen: use 'Open screen' (port {})", envfile::get_or(&env, "WB_VNC_PORT", "6080")));
        }
        self.log(&format!("{name} started. Watch it with Logs; first start installs things and can take a while."));
        Ok(())
    }

    pub fn down(&self, name: &str) -> Result<(), String> {
        self.log(&format!("stopping {name} (lets it save first; can take up to a couple of minutes)..."));
        self.compose(name, "down")
    }

    pub fn restart(&self, name: &str) -> Result<(), String> {
        self.ensure_image()?;
        self.apply(name)?;
        self.compose(name, "up -d --remove-orphans")?;
        self.compose(name, "restart")
    }

    pub fn status(&self, name: &str) -> Result<(), String> {
        self.compose(name, "ps -a")?;
        let _ = self.sh_stream(&format!("docker exec wb-{name} cat /tmp/winebox-state 2>/dev/null | sed 's/^/phase: /' || true"), None);
        Ok(())
    }

    /// `setup` mode: prefix ready + screen on, EXE not started (installers, first-time config)
    pub fn setup_mode(&self, name: &str, on: bool) -> Result<(), String> {
        let mut env = self.app_env(name)?;
        env = envfile::set(&env, "WB_MODE", if on { "setup" } else { "" });
        if on {
            env = envfile::set(&env, "VNC", "1");
        }
        self.save_env(name, &env)?;
        self.log(if on { "setup mode ON: the screen comes up without starting the EXE" } else { "setup mode OFF: the EXE starts normally" });
        self.up(name)
    }

    pub fn logs_child(&self, name: &str, tail: u32, follow: bool) -> Result<Child, String> {
        need_name(name)?;
        let f = if follow { "-f" } else { "" };
        self.target.spawn(&(self.prelude() + &format!("docker logs --tail {tail} {f} wb-{name} 2>&1")), false)
    }

    pub fn logs(&self, name: &str, tail: u32, follow: bool) -> Result<(), String> {
        let c = self.logs_child(name, tail, follow)?;
        self.target.finish(c, None, &self.sink)
    }

    fn exec_prefix(&self, name: &str, tty: bool) -> String {
        // running: exec into it; stopped: one-off container of the app
        let t = if tty { "-it" } else { "-i" };
        format!(
            "cd apps/{name} && {DOTENV} if [ \"$(docker inspect -f '{{{{.State.Running}}}}' wb-{name} 2>/dev/null)\" = true ]; then X=(docker exec {t} -u wine wb-{name} /usr/local/bin/wb-run.sh); else X=(docker compose run --rm {} --service-ports app); fi; ",
            if tty { "" } else { "-T" }
        )
    }

    pub fn exec_interactive(&self, name: &str, tool: &str, args: &[String]) -> Result<(), String> {
        need_name(name)?;
        self.ensure_image()?;
        self.apply(name)?;
        let a: Vec<String> = args.iter().map(|s| sq(s)).collect();
        self.target.interactive(&(self.prelude() + &self.exec_prefix(name, true) + &format!("\"${{X[@]}}\" {tool} {}", a.join(" "))))
    }

    pub fn winetricks(&self, name: &str, verbs: &str) -> Result<(), String> {
        need_name(name)?;
        self.ensure_image()?;
        self.apply(name)?;
        let v: Vec<String> = verbs.split_whitespace().map(sq).collect();
        self.log(&format!("winetricks {verbs} (can take 10+ minutes for dotnet)..."));
        self.sh_stream(&(self.exec_prefix(name, false) + &format!("\"${{X[@]}}\" winetricks -q {} 2>&1", v.join(" "))), None)
    }

    /// Steam login without a terminal: credentials go in on stdin (never on a command line).
    pub fn steam_login(&self, name: &str, user: &str, password: &str, guard: &str) -> Result<(), String> {
        need_name(name)?;
        self.ensure_image()?;
        self.apply(name)?;
        let input = format!("{user}\n{password}\n{guard}\n");
        self.sh_stream(&(self.exec_prefix(name, false) + "\"${X[@]}\" steam-login-stdin 2>&1"), Some(Box::new(std::io::Cursor::new(input.into_bytes()))))?;
        self.set_env(name, "STEAM_LOGIN", user)?;
        self.log(&format!("STEAM_LOGIN={user} saved in app settings"));
        Ok(())
    }

    // ------------------------------------------------------------ backup / restore
    /// tar.gz in backups/ on the Docker machine; returns its path relative to the winebox folder
    pub fn backup(&self, name: &str, small: bool) -> Result<String, String> {
        need_name(name)?;
        // small = settings + saves: everything except the re-downloadable parts of data/
        // (data/app, data/prefix, data/steamcmd), but WITH the SAVE_DIRS listed in app.env
        let members = if small {
            let env = self.app_env(name)?;
            let saves: Vec<String> = envfile::get_or(&env, "SAVE_DIRS", "").split_whitespace().map(|d| sq(&format!("{name}/data/{}", d.trim_matches('/')))).collect();
            format!(
                "m=(); for x in {n}/* {n}/.[!.]*; do [ -e \"$x\" ] || continue; case \"$x\" in {n}/data|{n}/.env) ;; *) m+=(\"$x\");; esac; done\n\
                 for x in {n}/data/* {n}/data/.[!.]*; do [ -e \"$x\" ] || continue; case \"${{x##*/}}\" in app|prefix|steamcmd) ;; *) m+=(\"$x\");; esac; done\n\
                 for x in {s}; do [ -e \"$x\" ] && m+=(\"$x\") || echo \"note: save folder $x not there (yet)\" >&2; done\n",
                n = name,
                s = if saves.is_empty() { "''".into() } else { saves.join(" ") }
            )
        } else {
            format!("m=({name})\n")
        };
        let out = self.sh(&format!(
            "mkdir -p backups; f=\"$B/backups/{name}-$(date +%Y%m%d-%H%M%S){}.tar.gz\"\n\
             [ \"$(docker inspect -f '{{{{.State.Running}}}}' wb-{name} 2>/dev/null)\" = true ] && echo 'note: app is running; files being written right now may be inconsistent' >&2\n\
             cd apps\n{members}\
             tar -czf \"$f\" --warning=no-file-changed --exclude={name}/sidecar/node_modules \"${{m[@]}}\" || [ $? = 1 ]\necho \"${{f#$B/}}\"",
            if small { "-small" } else { "" }
        ))?;
        let f = out.lines().last().unwrap_or("").trim().to_string();
        let size = self.sh(&format!("du -h {} | cut -f1", sq(&f))).unwrap_or_default();
        self.log(&format!("backup: {}/{} ({})", self.base, f, size.trim()));
        Ok(f)
    }

    pub fn list_backups(&self) -> Result<Vec<String>, String> {
        Ok(self.sh("ls -1t backups/*.tar.gz 2>/dev/null || true")?.lines().map(|s| s.to_string()).collect())
    }

    /// put a backup (path on the Docker machine, relative to winebox folder) back; current copy is backed up first
    pub fn restore(&self, file: &str, name: Option<&str>) -> Result<(), String> {
        let fname = file.rsplit('/').next().unwrap_or(file);
        let guess = fname.split('-').take_while(|p| !p.chars().all(|c| c.is_ascii_digit()) || p.len() != 8).collect::<Vec<_>>().join("-");
        let name = name.map(|s| s.to_string()).unwrap_or(guess);
        need_name(&name)?;
        // which top folder is in the tar?
        let top = self.sh(&format!("{{ tar -tzf {} 2>/dev/null || true; }} | head -1 | cut -d/ -f1", sq(file)))?.trim().to_string();
        if !valid_name(&top) {
            return Err(format!("{file} doesn't look like a winebox backup"));
        }
        let small = fname.contains("-small");
        if self.sh(&format!("[ -d apps/{name} ] && echo y || true"))?.trim() == "y" {
            self.log("backing up the current copy first...");
            let _ = self.compose(&name, "down");
            self.backup(&name, small)?;
        }
        let put = if small {
            // settings + saves only: lay them over the existing app (game files stay)
            format!("mkdir -p apps/{name} && cp -a .restore/{top}/. apps/{name}/")
        } else {
            format!("rm -rf apps/{name} && mv .restore/{top} apps/{name}")
        };
        self.sh_stream(
            &format!("rm -rf .restore && mkdir .restore && tar -xzf {} -C .restore && {put} && rm -rf .restore && echo 'restored {name}{}'", sq(file), if small { " (settings + saves)" } else { "" }),
            None,
        )?;
        self.apply(&name)
    }

    /// copy a file from the Docker machine to this computer
    pub fn fetch(&self, rel: &str, local: &Path) -> Result<(), String> {
        let mut f = std::fs::File::create(local).map_err(|e| format!("{}: {e}", local.display()))?;
        let n = self.target.download(&(self.prelude() + &format!("cat {}", sq(rel))), &mut f, &self.sink)?;
        self.log(&format!("saved {} ({} MB)", local.display(), n >> 20));
        Ok(())
    }

    /// copy a file from this computer to the Docker machine
    pub fn send(&self, local: &Path, rel: &str) -> Result<(), String> {
        let f = std::fs::File::open(local).map_err(|e| format!("{}: {e}", local.display()))?;
        self.log(&format!("sending {} ...", local.display()));
        self.sh_stream(&format!("mkdir -p \"$(dirname {r})\" && cat > {r}", r = sq(rel)), Some(Box::new(f)))
    }

    // ------------------------------------------------------------ pack / load / deploy
    /// Start a process on the Docker machine that writes a bundle .tar to its stdout.
    fn pack_child(&self, o: &PackOpts) -> Result<Child, String> {
        let apps = if o.apps.is_empty() { self.list_apps()?.into_iter().map(|a| a.name).collect() } else { o.apps.clone() };
        for a in &apps {
            need_name(a)?;
            self.apply(a)?;
        }
        if !o.no_image {
            self.ensure_image()?;
        }
        // stage the tool files (+ this program, if it's a Linux build) next to the apps
        let mut files: Vec<(String, Vec<u8>, u32)> = vec![
            ("winebox-bundle/.winebox-bundle".into(), b"unpacked winebox bundle: run ./load.sh\n".to_vec(), 0o644),
            ("winebox-bundle/load.sh".into(), assets::LOAD_SH.as_bytes().to_vec(), 0o755),
            ("winebox-bundle/README.md".into(), assets::README.as_bytes().to_vec(), 0o644),
        ];
        for (n, c, m) in assets::IMAGE_FILES {
            files.push((format!("winebox-bundle/image/{n}"), c.as_bytes().to_vec(), *m));
        }
        for (n, c) in assets::TEMPLATES {
            files.push((format!("winebox-bundle/templates/{n}.env"), c.as_bytes().to_vec(), 0o644));
        }
        if cfg!(target_os = "linux") {
            if let Ok(b) = std::env::current_exe().and_then(std::fs::read) {
                files.push(("winebox-bundle/bin/winebox".into(), b, 0o755));
            }
        }
        let fr: Vec<(&str, &[u8], u32)> = files.iter().map(|(a, b, c)| (a.as_str(), b.as_slice(), *c)).collect();
        let stage = format!(".pack-stage-{}", std::process::id());
        self.put_files(&stage, &fr)?;
        let mut excl = String::new();
        for a in &apps {
            excl += &format!(" --exclude=apps/{a}/.env --exclude=apps/{a}/winebox-image.tar.gz --exclude=apps/{a}/sidecar/node_modules");
            if o.no_data {
                excl += &format!(" --exclude=apps/{a}/data");
            }
        }
        let members: Vec<String> = apps.iter().map(|a| format!("apps/{a}")).collect();
        let img = if o.no_image { String::new() } else { format!("echo 'saving image (a few minutes)...'; docker save {IMAGE} | gzip -1 > {stage}/winebox-bundle/winebox-image.tar.gz\n") };
        let script = format!(
            "{}exec 3>&1 1>&2\ntrap 'rm -rf \"$B/{stage}\"' EXIT\n\
             for a in {apps_l}; do [ \"$(docker inspect -f '{{{{.State.Running}}}}' wb-$a 2>/dev/null)\" = true ] && echo \"note: $a is running; its saves are copied while in use (stop it first for a 100% clean copy)\"; done\n\
             {img}echo 'packing...'\n\
             tar -c -C {stage} winebox-bundle {excl} -C \"$B\" --transform 's,^apps/,winebox-bundle/apps/,S' {members} >&3\n",
            self.prelude(),
            apps_l = if apps.is_empty() { "''".into() } else { apps.join(" ") },
            members = members.join(" "),
        );
        self.log(&format!("bundle: apps [{}]{}{}", apps.join(", "), if o.no_data { ", no data" } else { "" }, if o.no_image { ", no image" } else { ", with image" }));
        let mut c = self.target.command(&script, false);
        c.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
        crate::target::no_window(&mut c);
        c.spawn().map_err(|e| e.to_string())
    }

    /// Bundle -> a .tar file on THIS computer
    pub fn pack_to_file(&self, o: &PackOpts, out: &Path) -> Result<(), String> {
        let mut child = self.pack_child(o)?;
        let err = child.stderr.take().unwrap();
        let s = self.sink.clone();
        let t = std::thread::spawn(move || crate::target::pump_reader(err, &s));
        let tmp = out.with_extension("tar.part");
        let mut f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let mut so = child.stdout.take().unwrap();
        let n = crate::target::copy_progress(&mut so, &mut f, &self.sink).map_err(|e| e.to_string())?;
        let st = child.wait().map_err(|e| e.to_string())?;
        let _ = t.join();
        drop(f);
        if !st.success() || n == 0 {
            let _ = std::fs::remove_file(&tmp);
            return Err("packing failed (see messages above)".into());
        }
        std::fs::rename(&tmp, out).map_err(|e| e.to_string())?;
        self.log(&format!("packed {} ({:.2} GB)", out.display(), n as f64 / 1e9));
        self.log("on any Linux server: tar -xf THIS.tar && ./winebox-bundle/load.sh   (or use Load bundle in winebox)");
        Ok(())
    }

    fn load_script(&self, o: &LoadOpts) -> String {
        let mut flags = vec![if o.start { "--start" } else { "--no-start" }.to_string()];
        if o.build {
            flags.push("--build".into());
        }
        for a in &o.replace {
            flags.push(format!("--replace {}", sq(a)));
        }
        for a in &o.settings {
            flags.push(format!("--settings {}", sq(a)));
        }
        format!(
            "I=.incoming-$$; rm -rf \"$I\"; mkdir -p \"$I\"; trap 'rm -rf \"$B/$I\"' EXIT\n\
             echo 'receiving bundle...'; tar -x -C \"$I\"\n\
             [ -f \"$I/winebox-bundle/load.sh\" ] || {{ echo 'that is not a winebox bundle'; exit 1; }}\n\
             bash \"$I/winebox-bundle/load.sh\" --dir \"$B\" {} 2>&1 </dev/null\n",
            flags.join(" ")
        )
    }

    /// a bundle .tar on THIS computer -> unpacked + loaded on the Docker machine
    pub fn load_file(&self, file: &Path, o: &LoadOpts) -> Result<(), String> {
        let f = std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        self.log(&format!("loading {} into {} on {} ...", file.display(), self.base, self.target.label()));
        self.sh_stream(&self.load_script(o), Some(Box::new(f)))
    }

    /// Copy apps (and the image, if the other side's is different) straight to another machine.
    pub fn deploy(&self, to: &Ctx, o: &PackOpts, lo: &LoadOpts) -> Result<(), String> {
        let mut o = o.clone();
        let theirs = to.health();
        if !theirs.reachable {
            return Err(format!("can't reach {}: {}", to.target.label(), theirs.error));
        }
        if !theirs.docker || !theirs.docker_access {
            return Err(format!("{}: Docker isn't ready there ({}). Use Set up server on it first.", to.target.label(), theirs.summary()));
        }
        if theirs.image == "ok" && !o.no_image {
            self.log("the other side already has the current image: not sending it");
            o.no_image = true;
        }
        let mut child = self.pack_child(&o)?;
        let err = child.stderr.take().unwrap();
        let s = self.sink.clone();
        let t = std::thread::spawn(move || crate::target::pump_reader(err, &s));
        let so = child.stdout.take().unwrap();
        self.log(&format!("sending to {} ...", to.target.label()));
        let r = to.sh_stream(&to.load_script(lo), Some(Box::new(so)));
        let st = child.wait().map_err(|e| e.to_string())?;
        let _ = t.join();
        if !st.success() {
            return Err("packing on this side failed".into());
        }
        r
    }

    // ------------------------------------------------------------ screen / folders
    pub fn vnc_url(&self, name: &str) -> Result<(String, u16), String> {
        let env = self.app_env(name)?;
        let port: u16 = envfile::get_or(&env, "WB_VNC_PORT", "6080").parse().unwrap_or(6080);
        Ok((format!("http://localhost:{port}/"), port))
    }

    /// Open the app's screen in the browser; over SSH a tunnel is started (returned: keep it alive).
    pub fn open_screen(&self, name: &str) -> Result<Option<Child>, String> {
        let env = self.app_env(name)?;
        if envfile::get_or(&env, "VNC", "0") != "1" {
            return Err("this app has VNC=0 (no screen). Turn on 'Screen (VNC)' in its settings and restart it, or use Setup mode.".into());
        }
        let (url, port) = self.vnc_url(name)?;
        let tunnel = match &self.target {
            Target::Ssh { host, port: sp } => {
                let mut c = Target::ssh_base(host, *sp, false, true);
                c.args(["-N", "-o", "ExitOnForwardFailure=yes", "-L", &format!("{port}:127.0.0.1:{port}")]);
                c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                crate::target::no_window(&mut c);
                let ch = c.spawn().map_err(|e| e.to_string())?;
                std::thread::sleep(std::time::Duration::from_millis(1500));
                self.log(&format!("screen tunnel: localhost:{port} -> {host}"));
                Some(ch)
            }
            _ => None,
        };
        open::that(&url).map_err(|e| e.to_string())?;
        self.log(&format!("opened {url}"));
        Ok(tunnel)
    }

    /// Where an app's files are, as this computer can open them (None for SSH servers).
    pub fn local_path(&self, name: &str) -> Result<Option<String>, String> {
        let rel = format!("apps/{name}/data");
        match &self.target {
            Target::Local => Ok(Some(self.sh(&format!("mkdir -p {rel} && cd {rel} && pwd"))?.trim().to_string())),
            Target::Wsl { .. } => Ok(Some(self.sh(&format!("mkdir -p {rel} && wslpath -w \"$B/{rel}\""))?.trim().to_string())),
            Target::Ssh { .. } => Ok(None),
        }
    }

    pub fn remote_path(&self, name: &str) -> Result<String, String> {
        Ok(self.sh(&format!("mkdir -p apps/{name}/data && cd apps/{name}/data && pwd"))?.trim().to_string())
    }
}

/// sets COMPOSE_FILE/PUID/PGID for this host. The app runs as whoever OWNS the app folder, never root.
pub const DOTENV: &str = r#"F=compose.yml; [ -e /dev/ntsync ] && F=compose.yml:compose.ntsync.yml; U=$(stat -c %u .); G=$(stat -c %g .); if [ "$U" = 0 ]; then U=${SUDO_UID:-1000}; G=${SUDO_GID:-$U}; fi; printf 'COMPOSE_FILE=%s\nPUID=%s\nPGID=%s\n' "$F" "$U" "$G" > .env;"#;

fn yq(s: &str) -> String {
    serde_json::to_string(s).unwrap() // JSON strings are valid YAML scalars
}

fn parse_ports(spec: &str, bind: &str) -> Vec<String> {
    spec.split_whitespace()
        .map(|p| {
            let (p, proto) = match p.split_once('/') {
                Some((a, b)) => (a, format!("/{b}")),
                None => (p, String::new()),
            };
            let (h, c) = p.split_once(':').unwrap_or((p, p));
            format!("{bind}{h}:{c}{proto}")
        })
        .collect()
}

pub fn gen_compose(name: &str, env: &str, sink: &Sink) -> String {
    let g = |k: &str, d: &str| envfile::get_or(env, k, d);
    let stop_t: u64 = g("STOP_TIMEOUT", "100").parse().unwrap_or(100);
    let n_close = g("STOP_CLOSE_EXES", "").split_whitespace().count() as u64;
    let stop = stop_t * (1 + n_close) + 30;
    let mut ports = parse_ports(&g("WB_PORTS", ""), "");
    if g("VNC", "0") == "1" {
        let bind = g("WB_VNC_BIND", "127.0.0.1");
        if bind != "127.0.0.1" && bind != "localhost" && g("VNC_PASSWORD", "").is_empty() {
            sink("WARNING: the VNC screen is open to the network without VNC_PASSWORD");
        }
        ports.push(format!("{bind}:{}:6080", g("WB_VNC_PORT", "6080")));
    }
    let mut y = vec![
        format!("# generated by winebox from app.env - edit app.env, not this"),
        format!("name: wb-{name}"),
        "services:".into(),
        "  app:".into(),
        format!("    image: {IMAGE}"),
        format!("    container_name: wb-{name}"),
        "    env_file: app.env".into(),
        "    environment:".into(),
        "      PUID: ${PUID:-1000}".into(),
        "      PGID: ${PGID:-1000}".into(),
        "    volumes:".into(),
        "      - ./data:/data".into(),
        "    restart: unless-stopped".into(),
        format!("    stop_grace_period: {stop}s"),
        "    shm_size: 1g".into(),
        "    logging: {driver: json-file, options: {max-size: 10m, max-file: '3'}}".into(),
    ];
    if g("WB_MODE", "") == "setup" {
        y.push("    command: [\"setup\"]".into());
    }
    if !ports.is_empty() {
        y.push("    ports:".into());
        y.extend(ports.iter().map(|p| format!("      - {}", yq(p))));
    }
    if !g("WB_CPUS", "").is_empty() {
        y.push(format!("    cpus: {}", yq(&g("WB_CPUS", ""))));
    }
    if !g("WB_MEMORY", "").is_empty() {
        y.push(format!("    mem_limit: {}", yq(&g("WB_MEMORY", ""))));
    }
    if g("WB_SIDECAR", "0") == "1" {
        let cmd = g("WB_SIDECAR_CMD", "node index.js").replace('$', "$$");
        let mode = if g("WB_SIDECAR_DATA", "ro") == "ro" { "ro" } else { "rw" };
        y.extend([
            "  sidecar:".to_string(),
            format!("    image: {}", g("WB_SIDECAR_IMAGE", "node:lts-alpine")),
            format!("    container_name: wb-{name}-sidecar"),
            "    working_dir: /script".into(),
            "    user: ${PUID:-1000}:${PGID:-1000}".into(),
            "    environment: {HOME: /tmp, NODE_ENV: production, DATA_DIR: /data}".into(),
            "    volumes:".into(),
            "      - ./sidecar:/script".into(),
            format!("      - ./data:/data:{mode}"),
            format!("    command: [\"sh\", \"-c\", {}]", yq(&cmd)),
            "    restart: unless-stopped".into(),
            "    logging: {driver: json-file, options: {max-size: 10m, max-file: '3'}}".into(),
        ]);
        let sp = parse_ports(&g("WB_SIDECAR_PORTS", ""), "");
        if !sp.is_empty() {
            y.push("    ports:".into());
            y.extend(sp.iter().map(|p| format!("      - {}", yq(p))));
        }
    }
    y.join("\n") + "\n"
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn append_tree<W: std::io::Write>(b: &mut tar::Builder<W>, root: &Path, rel: &Path, sink: &Sink) -> Result<(), String> {
    let dir = root.join(rel);
    let mut entries: Vec<_> = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        let r = rel.join(&name);
        let ft = e.file_type().map_err(|e| e.to_string())?;
        // tar paths always use '/', also when sent from Windows
        let tar_path: String = r.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/");
        if ft.is_dir() {
            if name == "node_modules" || name == ".git" {
                continue;
            }
            b.append_dir(&tar_path, e.path()).map_err(|e| e.to_string())?;
            append_tree(b, root, &r, sink)?;
        } else if ft.is_file() {
            let mut f = std::fs::File::open(e.path()).map_err(|er| format!("{}: {er}", e.path().display()))?;
            b.append_file(&tar_path, &mut f).map_err(|e| e.to_string())?;
        } else if ft.is_symlink() {
            #[cfg(unix)]
            {
                let mut h = tar::Header::new_gnu();
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_size(0);
                h.set_mode(0o777);
                let tgt = std::fs::read_link(e.path()).map_err(|e| e.to_string())?;
                b.append_link(&mut h, &tar_path, tgt).map_err(|e| e.to_string())?;
            }
            #[cfg(not(unix))]
            sink(&format!("skipped link {tar_path}"));
        }
    }
    Ok(())
}
