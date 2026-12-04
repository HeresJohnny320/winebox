//! The window. Every action runs in a background thread; output lands in the Activity panel.

use crate::assets;
use crate::config::{self, Config, Place};
use crate::core::{AppInfo, Ctx, Health, LoadOpts, PackOpts, Source};
use crate::envfile;
use crate::target::{Sink, Target};
use eframe::egui::{self, Color32, RichText};
use std::process::Child;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub fn run() -> Result<(), String> {
    std::env::set_var("WINEBOX_GUI", "1"); // ssh: never wait on a password prompt nobody sees
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1180.0, 800.0]).with_min_inner_size([800.0, 500.0]).with_title("winebox"),
        ..Default::default()
    };
    eframe::run_native("winebox", opts, Box::new(|cc| Ok(Box::new(App::new(cc))))).map_err(|e| e.to_string())
}

enum Msg {
    Apps(u64, Result<Vec<AppInfo>, String>),
    Health(u64, Health),
    Env(String, Result<String, String>),
    Backups(Vec<String>),
}

#[derive(PartialEq, Clone, Copy)]
enum SrcKind {
    Exe,
    Folder,
    ServerFolder,
    Nothing,
}

#[derive(PartialEq, Clone, Copy)]
enum Bottom {
    Activity,
    AppLog,
}

struct Dialogs {
    new_app: bool,
    new_name: String,
    new_template: String,
    new_kind: SrcKind,
    new_path: String,
    new_ports: String,
    new_runtime: String,

    place: bool,
    place_name: String,
    place_kind: usize, // 0 ssh, 1 wsl, 2 local
    place_host: String,
    place_port: String,
    place_base: String,
    place_pw: String,

    host_setup: bool,
    sudo_pw: String,
    setup_docker: bool,
    setup_native: bool,

    steam: bool,
    steam_user: String,
    steam_pw: String,
    steam_guard: String,

    pack: bool,
    pack_all: bool,
    pack_no_data: bool,
    pack_no_image: bool,

    load: bool,
    load_path: String,
    load_start: bool,
    load_replace: bool,

    deploy: bool,
    deploy_to: usize,
    deploy_no_data: bool,
    deploy_replace: bool,
    deploy_start: bool,

    restore: bool,
    backups: Vec<String>,

    delete: bool,
    winetricks: bool,
    wt_verbs: String,
    upload: bool,
    upload_to: String,
}

impl Default for Dialogs {
    fn default() -> Self {
        Dialogs {
            new_app: false,
            new_name: String::new(),
            new_template: "generic".into(),
            new_kind: SrcKind::Exe,
            new_path: String::new(),
            new_ports: String::new(),
            new_runtime: "docker".into(),
            place: false,
            place_name: String::new(),
            place_kind: 0,
            place_host: String::new(),
            place_port: String::new(),
            place_base: config::default_base(),
            place_pw: String::new(),
            host_setup: false,
            sudo_pw: String::new(),
            setup_docker: true,
            setup_native: false,
            steam: false,
            steam_user: String::new(),
            steam_pw: String::new(),
            steam_guard: String::new(),
            pack: false,
            pack_all: false,
            pack_no_data: false,
            pack_no_image: false,
            load: false,
            load_path: String::new(),
            load_start: true,
            load_replace: false,
            deploy: false,
            deploy_to: 0,
            deploy_no_data: false,
            deploy_replace: false,
            deploy_start: true,
            restore: false,
            backups: vec![],
            delete: false,
            winetricks: false,
            wt_verbs: "dotnet48".into(),
            upload: false,
            upload_to: "data/app".into(),
        }
    }
}

struct App {
    cfg: Config,
    gen: u64, // bumps when the place changes: late answers from the old place are dropped
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    activity: Arc<Mutex<Vec<String>>>,
    applog: Arc<Mutex<Vec<String>>>,
    log_child: Arc<Mutex<Option<Child>>>,
    log_for: Option<String>,
    busy: Arc<AtomicUsize>,
    task: Arc<Mutex<String>>,
    health: Option<Health>,
    apps: Vec<AppInfo>,
    apps_err: Option<String>,
    sel: Option<String>,
    env_text: String,
    env_orig: String,
    env_for: Option<String>,
    raw: bool,
    bottom: Bottom,
    last_refresh: Instant,
    refreshing: bool,
    tunnels: Vec<Child>,
    dlg: Dialogs,
    ctx_egui: egui::Context,
}

fn push(buf: &Arc<Mutex<Vec<String>>>, l: &str) {
    let mut b = buf.lock().unwrap();
    b.push(l.to_string());
    let n = b.len();
    if n > 6000 {
        b.drain(0..n - 5000);
    }
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let (tx, rx) = channel();
        let mut s = App {
            cfg: Config::load(),
            gen: 0,
            tx,
            rx,
            activity: Arc::new(Mutex::new(vec![])),
            applog: Arc::new(Mutex::new(vec![])),
            log_child: Arc::new(Mutex::new(None)),
            log_for: None,
            busy: Arc::new(AtomicUsize::new(0)),
            task: Arc::new(Mutex::new(String::new())),
            health: None,
            apps: vec![],
            apps_err: None,
            sel: None,
            env_text: String::new(),
            env_orig: String::new(),
            env_for: None,
            raw: false,
            bottom: Bottom::Activity,
            last_refresh: Instant::now() - Duration::from_secs(60),
            refreshing: false,
            tunnels: vec![],
            dlg: Dialogs::default(),
            ctx_egui: cc.egui_ctx.clone(),
        };
        if s.cfg.places.is_empty() {
            s.dlg.place = true;
            s.say("Welcome! First add the Linux machine that runs Docker (a server over SSH, or WSL on this PC).");
        } else {
            s.check_health();
        }
        s
    }

    fn say(&self, l: &str) {
        push(&self.activity, l);
    }

    fn sink(&self) -> Sink {
        let buf = self.activity.clone();
        let c = self.ctx_egui.clone();
        Arc::new(move |l: &str| {
            push(&buf, l);
            c.request_repaint();
        })
    }

    fn ctx(&self) -> Option<Ctx> {
        self.cfg.current().map(|p| Ctx::new(p.target.clone(), &p.base, self.sink()))
    }

    fn place(&self) -> Option<Place> {
        self.cfg.current().cloned()
    }

    /// run something in the background, report OK/error in Activity, refresh after
    fn run(&mut self, label: &str, f: impl FnOnce(&Ctx) -> Result<(), String> + Send + 'static) {
        let Some(ctx) = self.ctx() else { return };
        let busy = self.busy.clone();
        let task = self.task.clone();
        let label = label.to_string();
        let egui_ctx = self.ctx_egui.clone();
        self.bottom = Bottom::Activity;
        busy.fetch_add(1, Ordering::SeqCst);
        *task.lock().unwrap() = label.clone();
        ctx.log(&format!("▶ {label}"));
        std::thread::spawn(move || {
            let r = f(&ctx);
            match r {
                Ok(()) => ctx.log(&format!("✔ {label}: done")),
                Err(e) => ctx.log(&format!("✖ {label}: {e}")),
            }
            busy.fetch_sub(1, Ordering::SeqCst);
            egui_ctx.request_repaint();
        });
        self.last_refresh = Instant::now() - Duration::from_secs(4); // refresh soon
    }

    fn refresh(&mut self) {
        if self.refreshing {
            return;
        }
        let Some(ctx) = self.ctx() else { return };
        self.refreshing = true;
        self.last_refresh = Instant::now();
        let tx = self.tx.clone();
        let g = self.gen;
        let c = self.ctx_egui.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Apps(g, ctx.list_apps()));
            c.request_repaint();
        });
    }

    fn check_health(&mut self) {
        let Some(ctx) = self.ctx() else { return };
        let tx = self.tx.clone();
        let g = self.gen;
        let c = self.ctx_egui.clone();
        self.health = None;
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Health(g, ctx.health()));
            c.request_repaint();
        });
        self.refresh();
    }

    fn load_env(&mut self, name: &str) {
        let Some(ctx) = self.ctx() else { return };
        let tx = self.tx.clone();
        let n = name.to_string();
        let c = self.ctx_egui.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Env(n.clone(), ctx.app_env(&n)));
            c.request_repaint();
        });
    }

    fn switch_place(&mut self, i: usize) {
        self.cfg.current = i;
        self.cfg.save();
        self.gen += 1;
        self.apps.clear();
        self.sel = None;
        self.env_for = None;
        self.stop_follow();
        self.refreshing = false;
        self.check_health();
    }

    fn select(&mut self, name: &str) {
        if self.sel.as_deref() == Some(name) {
            return;
        }
        self.sel = Some(name.to_string());
        self.env_for = None;
        self.load_env(name);
        if self.bottom == Bottom::AppLog {
            self.follow(name);
        }
    }

    fn stop_follow(&mut self) {
        if let Some(mut c) = self.log_child.lock().unwrap().take() {
            let _ = c.kill();
        }
        self.log_for = None;
    }

    fn follow(&mut self, name: &str) {
        self.stop_follow();
        let Some(ctx) = self.ctx() else { return };
        self.applog.lock().unwrap().clear();
        let mut child = match ctx.logs_child(name, 400, true) {
            Ok(c) => c,
            Err(e) => {
                push(&self.applog, &e);
                return;
            }
        };
        let out = child.stdout.take();
        let err = child.stderr.take();
        *self.log_child.lock().unwrap() = Some(child);
        self.log_for = Some(name.to_string());
        for r in [out.map(|o| Box::new(o) as Box<dyn std::io::Read + Send>), err.map(|e| Box::new(e) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
            let buf = self.applog.clone();
            let c = self.ctx_egui.clone();
            let sink: Sink = Arc::new(move |l: &str| {
                push(&buf, l);
                c.request_repaint();
            });
            std::thread::spawn(move || crate::target::pump_reader(r, &sink));
        }
    }

    fn selected(&self) -> Option<&AppInfo> {
        self.sel.as_ref().and_then(|s| self.apps.iter().find(|a| &a.name == s))
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Apps(g, r) if g == self.gen => {
                    self.refreshing = false;
                    match r {
                        Ok(a) => {
                            self.apps = a;
                            self.apps_err = None;
                            if self.sel.is_none() {
                                if let Some(f) = self.apps.first().map(|a| a.name.clone()) {
                                    self.select(&f);
                                }
                            }
                        }
                        Err(e) => self.apps_err = Some(e),
                    }
                }
                Msg::Apps(..) => {}
                Msg::Health(g, h) if g == self.gen => {
                    if h.reachable && h.needs_setup() {
                        self.say("This machine needs a one-time setup (Docker / access / ntsync): click 'Set up server'.");
                    }
                    self.health = Some(h)
                }
                Msg::Health(..) => {}
                Msg::Env(n, r) => {
                    if self.sel.as_deref() == Some(&n) {
                        match r {
                            Ok(t) => {
                                self.env_text = t.clone();
                                self.env_orig = t;
                                self.env_for = Some(n);
                            }
                            Err(e) => self.say(&format!("can't read settings of {n}: {e}")),
                        }
                    }
                }
                Msg::Backups(b) => {
                    self.dlg.backups = b;
                    self.dlg.restore = true;
                }
            }
        }
        let busy = self.busy.load(Ordering::SeqCst) > 0;
        if self.last_refresh.elapsed() > Duration::from_secs(if busy { 3 } else { 6 }) {
            self.refresh();
        }
        ctx.request_repaint_after(Duration::from_secs(2));

        self.top_bar(ctx, busy);
        self.bottom_panel(ctx);
        self.app_list(ctx);
        egui::CentralPanel::default().show(ctx, |ui| self.app_panel(ui));
        self.dialogs(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_follow();
        for t in &mut self.tunnels {
            let _ = t.kill();
        }
    }
}

/// a coloured status dot (drawn: the built-in font has no ● glyph)
fn dot(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 5.0, c);
}

fn state_color(s: &str) -> Color32 {
    match s {
        "running" => Color32::from_rgb(80, 200, 120),
        "stopped" => Color32::GRAY,
        "crash-looping" | "running (unhealthy)" => Color32::from_rgb(230, 80, 80),
        _ => Color32::from_rgb(230, 180, 60),
    }
}

impl App {
    fn top_bar(&mut self, ctx: &egui::Context, busy: bool) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("winebox");
                ui.separator();
                ui.label("Server:");
                let cur = self.cfg.current().map(|p| format!("{} ({})", p.name, p.target.label())).unwrap_or("none".into());
                let mut pick = None;
                egui::ComboBox::from_id_salt("place").selected_text(cur).width(260.0).show_ui(ui, |ui| {
                    for (i, p) in self.cfg.places.iter().enumerate() {
                        if ui.selectable_label(i == self.cfg.current, format!("{} ({})", p.name, p.target.label())).clicked() {
                            pick = Some(i);
                        }
                    }
                });
                if let Some(i) = pick {
                    self.switch_place(i);
                }
                if ui.button("➕ Add").on_hover_text("add a server (SSH), WSL, or this PC").clicked() {
                    self.dlg = Dialogs { place: true, ..Dialogs::default() };
                }
                if self.cfg.current().is_some() {
                    if ui.button("🗑").on_hover_text("forget this machine (nothing on it is deleted)").clicked() {
                        let i = self.cfg.current;
                        self.cfg.places.remove(i);
                        self.switch_place(0);
                    }
                    if ui.button("⟳ Check").clicked() {
                        self.check_health();
                    }
                    if ui.button("🛠 Set up server").on_hover_text("Docker and/or the native runtime (Wine straight on the machine), ntsync (asks the sudo password)").clicked() {
                        self.dlg.host_setup = true;
                        if let Some(h) = &self.health {
                            self.dlg.setup_docker = !h.docker_ok() || h.needs_setup() && !h.native_ok;
                            self.dlg.setup_native = !h.native_ok && h.docker_ok();
                        }
                    }
                    if self.cfg.advanced && ui.button("🧱 Rebuild image").on_hover_text("build the Docker Wine image again (after a winebox update). Apps keep their data.").clicked() {
                        self.run("build image", |c| c.build_image(false));
                    }
                    ui.separator();
                    if ui.button("📦 Pack…").on_hover_text("apps + image in one .tar file on this computer").clicked() {
                        self.dlg.pack = true;
                    }
                    if ui.button("📥 Load bundle…").clicked() {
                        self.dlg.load = true;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.toggle_value(&mut self.cfg.advanced, "⚙ Advanced").on_hover_text("show every setting and tool").changed() {
                        self.cfg.save();
                    }
                });
                if busy {
                    ui.separator();
                    ui.spinner();
                    ui.label(self.task.lock().unwrap().clone());
                }
            });
            ui.horizontal(|ui| match &self.health {
                None if self.cfg.current().is_some() => {
                    ui.spinner();
                    ui.label("checking…");
                }
                None => {}
                Some(h) => {
                    let col = if !h.reachable || !h.docker || !h.docker_access { Color32::from_rgb(230, 80, 80) } else if h.needs_setup() || h.image != "ok" { Color32::from_rgb(230, 180, 60) } else { Color32::from_rgb(80, 200, 120) };
                    dot(ui, col);
                    ui.label(h.summary());
                    if h.reachable {
                        ui.weak(format!(" · {} on {} · {}", h.user, h.kernel, h.base_abs));
                    }
                }
            });
            ui.add_space(2.0);
        });
    }

    fn bottom_panel(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("bottom").resizable(true).default_height(240.0).min_height(80.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.bottom, Bottom::Activity, "Activity");
                let before = self.bottom;
                ui.selectable_value(&mut self.bottom, Bottom::AppLog, format!("App log{}", self.sel.as_ref().map(|s| format!(" ({s})")).unwrap_or_default()));
                if self.bottom == Bottom::AppLog && (before != Bottom::AppLog || self.log_for != self.sel) {
                    if let Some(s) = self.sel.clone() {
                        self.follow(&s);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Clear").clicked() {
                        match self.bottom {
                            Bottom::Activity => self.activity.lock().unwrap().clear(),
                            Bottom::AppLog => self.applog.lock().unwrap().clear(),
                        }
                    }
                    if ui.small_button("Copy").clicked() {
                        let t = match self.bottom {
                            Bottom::Activity => self.activity.lock().unwrap().join("\n"),
                            Bottom::AppLog => self.applog.lock().unwrap().join("\n"),
                        };
                        ui.ctx().copy_text(t);
                    }
                });
            });
            ui.separator();
            let lines = match self.bottom {
                Bottom::Activity => self.activity.lock().unwrap().clone(),
                Bottom::AppLog => self.applog.lock().unwrap().clone(),
            };
            let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
            egui::ScrollArea::both().stick_to_bottom(true).auto_shrink([false, false]).show_rows(ui, row_h, lines.len(), |ui, range| {
                for l in &lines[range] {
                    let col = if l.starts_with('✖') || l.contains("ERROR") || l.contains("failed") { Color32::from_rgb(240, 110, 110) } else if l.starts_with('✔') { Color32::from_rgb(110, 210, 140) } else if l.starts_with('▶') || l.starts_with("[winebox]") { Color32::from_rgb(140, 180, 255) } else { ui.visuals().text_color() };
                    ui.label(RichText::new(l).monospace().color(col));
                }
            });
        });
    }

    fn app_list(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("apps").resizable(true).default_width(230.0).show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.strong("Apps");
                if ui.add_enabled(self.cfg.current().is_some(), egui::Button::new("➕ New app")).clicked() {
                    let keep_t = self.dlg.new_template.clone();
                    self.dlg.new_app = true;
                    self.dlg.new_name.clear();
                    self.dlg.new_path.clear();
                    self.dlg.new_template = keep_t;
                    self.dlg.new_runtime = self.health.as_ref().map(|h| h.default_runtime()).unwrap_or("docker").to_string();
                }
            });
            ui.separator();
            if let Some(e) = &self.apps_err {
                ui.colored_label(Color32::from_rgb(230, 80, 80), e);
            }
            let mut pick = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                for a in &self.apps {
                    let st = a.short_state();
                    let sel = self.sel.as_deref() == Some(&a.name);
                    ui.horizontal(|ui| {
                        dot(ui, state_color(&st));
                        if ui.selectable_label(sel, RichText::new(&a.name).strong()).clicked() {
                            pick = Some(a.name.clone());
                        }
                        ui.weak(&st);
                    });
                }
                if self.apps.is_empty() && self.apps_err.is_none() && self.cfg.current().is_some() {
                    ui.weak("no apps yet. ➕ New app: pick a template\n(Space Engineers + Torch, Farming Sim...)\nor any .exe/folder from this PC.");
                }
            });
            if let Some(p) = pick {
                self.select(&p);
            }
        });
    }

    fn app_panel(&mut self, ui: &mut egui::Ui) {
        let Some(app) = self.selected().cloned() else {
            self.welcome(ui);
            return;
        };
        let adv = self.cfg.advanced;
        let name = app.name.clone();
        let native = app.runtime() == "native";
        ui.horizontal(|ui| {
            ui.heading(&name);
            ui.label(RichText::new(if native { " native " } else { " docker " }).small().background_color(ui.visuals().faint_bg_color))
                .on_hover_text(if native { "runs with Wine straight on the machine (no Docker)" } else { "runs in a Docker container" });
            let st = app.short_state();
            dot(ui, state_color(&st));
            ui.label(RichText::new(&st).strong());
            if adv {
                ui.weak(&app.status);
            }
        });
        ui.add_space(2.0);
        // ---- main actions (always)
        ui.horizontal_wrapped(|ui| {
            let n = name.clone();
            if ui.add(egui::Button::new(RichText::new("▶ Start").strong())).clicked() {
                self.run(&format!("start {n}"), move |c| c.up(&n));
            }
            let n = name.clone();
            if ui.button("⏹ Stop").on_hover_text("closes the program so it saves, waits, then stops").clicked() {
                self.run(&format!("stop {n}"), move |c| c.down(&n));
            }
            let n = name.clone();
            if ui.button("🔄 Restart").clicked() {
                self.run(&format!("restart {n}"), move |c| c.restart(&n));
            }
            if ui.button("🖥 Open screen").on_hover_text("the app's desktop in your browser (password filled in for you)").clicked() {
                if let Some(c) = self.ctx() {
                    match c.open_screen(&name) {
                        Ok(Some(t)) => self.tunnels.push(t),
                        Ok(None) => {}
                        Err(e) => self.say(&format!("✖ {e}")),
                    }
                }
            }
            if ui.button("📜 Logs").clicked() {
                self.bottom = Bottom::AppLog;
                self.follow(&name);
            }
            if ui.button("⌨ Console").on_hover_text(if native { "live console in a terminal (tmux): type commands into the server. Leave with Ctrl+B then D" } else { "live output in a terminal" }).clicked() {
                if let Some(p) = self.place() {
                    match open_terminal(&p.name, &["console", &name]) {
                        Ok(()) => self.say("console opened in a terminal window (leave: Ctrl+B then D)"),
                        Err(e) => self.say(&format!("✖ {e}")),
                    }
                }
            }
            let n = name.clone();
            if ui.button("⬆ Update").on_hover_text("stop (saves) -> download the newest version (Steam / download) -> start").clicked() {
                self.run(&format!("update {n}"), move |c| c.update_now(&n));
            }
        });
        // ---- files + safety
        ui.horizontal_wrapped(|ui| {
            if ui.button("📂 Files").on_hover_text("open the app's folder").clicked() {
                if let Some(c) = self.ctx() {
                    match c.local_path(&name) {
                        Ok(Some(p)) => {
                            let _ = open::that(&p);
                            self.say(&format!("opened {p}"));
                        }
                        Ok(None) => {
                            let p = c.remote_path(&name).unwrap_or_default();
                            if let Target::Ssh { host, .. } = &c.target {
                                let url = format!("sftp://{host}{p}");
                                ui.ctx().copy_text(url.clone());
                                self.say(&format!("on the server: {p}  (copied {url}: paste into WinSCP/FileZilla/your file manager; or use Upload / Backup here)"));
                            }
                        }
                        Err(e) => self.say(&format!("✖ {e}")),
                    }
                }
            }
            if ui.button("⬆ Upload folder…").on_hover_text("copy a folder from this computer into the app (a world, mods, the program)").clicked() {
                self.dlg.upload = true;
            }
            let n = name.clone();
            if ui.button("💾 Backup").on_hover_text("full backup on that machine (backups/)").clicked() {
                self.run(&format!("backup {n}"), move |c| c.backup(&n, false).map(|_| ()));
            }
            if ui.button("💾⬇ Saves to this PC…").on_hover_text("settings + saves (no game files) downloaded here").clicked() {
                let n = name.clone();
                if let Some(dir) = rfd::FileDialog::new().set_title("Folder for the backup").pick_folder() {
                    self.run(&format!("download saves of {n}"), move |c| {
                        let f = c.backup(&n, true)?;
                        c.fetch(&f, &dir.join(f.rsplit('/').next().unwrap()))
                    });
                }
            }
            if ui.button("♻ Restore…").clicked() {
                if let Some(c) = self.ctx() {
                    let tx = self.tx.clone();
                    let n = name.clone();
                    std::thread::spawn(move || {
                        let b = c.list_backups().unwrap_or_default().into_iter().filter(|b| b.rsplit('/').next().unwrap_or("").starts_with(&format!("{n}-"))).collect();
                        let _ = tx.send(Msg::Backups(b));
                    });
                }
            }
            let login = app.get("STEAM_LOGIN");
            if !app.get("STEAM_APP").is_empty() && (adv || !(login.is_empty() || login == "anonymous")) {
                if ui.button("🔑 Steam login…").on_hover_text("paid games: log steamcmd into your Steam account once").clicked() {
                    self.dlg.steam = true;
                }
            }
            if ui.button(RichText::new("🗑 Delete").color(Color32::from_rgb(230, 100, 100))).clicked() {
                self.dlg.delete = true;
            }
        });
        // ---- advanced tools
        if adv {
            ui.horizontal_wrapped(|ui| {
                ui.weak("advanced:");
                let setup_on = envfile::get(&app.env, "WB_MODE").as_deref() == Some("setup");
                let n = name.clone();
                if ui.button(if setup_on { "🔧 Leave setup mode" } else { "🔧 Setup mode" }).on_hover_text("screen WITHOUT the program: for installers or first-time configuring").clicked() {
                    self.run(&format!("setup mode {n}"), move |c| c.setup_mode(&n, !setup_on));
                }
                let n = name.clone();
                if ui.button("🔎 Check for update").on_hover_text("only checks (Steam build / download / official version page)").clicked() {
                    self.run(&format!("check update {n}"), move |c| c.check_update(&n));
                }
                if ui.button("🚚 Copy to another machine…").clicked() {
                    self.dlg.deploy = true;
                }
                if ui.button("🍷 Winetricks…").clicked() {
                    self.dlg.winetricks = true;
                }
                if ui.button("🐚 Shell").on_hover_text("a terminal inside the app (Wine environment)").clicked() {
                    if let Some(p) = self.place() {
                        if let Err(e) = open_terminal(&p.name, &["shell", &name]) {
                            self.say(&format!("✖ {e}"));
                        }
                    }
                }
            });
        }
        ui.separator();

        // ---------------- settings
        if self.env_for.as_deref() != Some(name.as_str()) {
            ui.spinner();
            return;
        }
        let dirty = self.env_text != self.env_orig;
        ui.horizontal(|ui| {
            ui.strong("Settings");
            if adv {
                ui.checkbox(&mut self.raw, "edit app.env directly");
            }
            if dirty {
                ui.colored_label(Color32::from_rgb(230, 180, 60), "unsaved");
            }
            let n = name.clone();
            if ui.add_enabled(dirty, egui::Button::new("💾 Save")).clicked() {
                let t = self.env_text.clone();
                self.env_orig = t.clone();
                self.run(&format!("save settings of {n}"), move |c| {
                    c.save_env(&n, &t)?;
                    c.apply(&n)
                });
            }
            let n = name.clone();
            if ui.add_enabled(dirty, egui::Button::new("💾 Save + restart")).on_hover_text("most settings only apply after a restart").clicked() {
                let t = self.env_text.clone();
                self.env_orig = t.clone();
                self.run(&format!("save + restart {n}"), move |c| {
                    c.save_env(&n, &t)?;
                    c.restart(&n)
                });
            }
            if ui.add_enabled(dirty, egui::Button::new("Undo")).clicked() {
                self.env_text = self.env_orig.clone();
            }
        });
        egui::ScrollArea::vertical().id_salt("settings").show(ui, |ui| {
            if adv && self.raw {
                ui.add(egui::TextEdit::multiline(&mut self.env_text).code_editor().desired_width(f32::INFINITY).desired_rows(30));
            } else {
                self.settings_form(ui, adv);
            }
        });
    }

    /// shown when there is no app yet / none selected
    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.heading("Run Windows game servers on Linux");
            ui.add_space(10.0);
            let h = self.health.clone();
            let step = |ui: &mut egui::Ui, done: bool, text: &str| {
                ui.label(RichText::new(format!("{} {text}", if done { "✔" } else { "○" })).size(16.0).color(if done { Color32::from_rgb(80, 200, 120) } else { ui.visuals().text_color() }));
            };
            step(ui, self.cfg.current().is_some(), "1. Add the machine that runs the servers (➕ Add at the top)");
            step(ui, h.as_ref().is_some_and(|h| h.docker_ok() || h.native_ok), "2. Set it up once (🛠 Set up server): Docker, or Native without Docker");
            step(ui, !self.apps.is_empty(), "3. Make an app (➕ New app): pick a game template or any .exe");
            step(ui, self.apps.iter().any(|a| a.running()), "4. ▶ Start it, watch 📜 Logs, open 🖥 the screen");
            ui.add_space(14.0);
            if self.cfg.current().is_some() && ui.button(RichText::new("➕ New app").size(18.0)).clicked() {
                self.dlg.new_app = true;
                self.dlg.new_runtime = self.health.as_ref().map(|h| h.default_runtime()).unwrap_or("docker").to_string();
            }
            if !self.apps.is_empty() {
                ui.weak("or pick an app on the left");
            }
        });
    }

    fn settings_form(&mut self, ui: &mut egui::Ui, adv: bool) {
        // (key, label, hint, simple) - simple ones show in Simple mode, all in Advanced
        const FIELDS: &[(&str, &str, &str, bool)] = &[
            ("WORLD_NAME", "World name", "Space Engineers: name of the world made on first start", true),
            ("NEW_WORLD", "New world from", "scenario for the first world: Star System, Earth Planet, Empty World, ...", true),
            ("MAX_PLAYERS", "Max players", "for a new world", true),
            ("EXE", "Program (.exe)", "path inside the app's data/app folder, e.g. Torch.Server.exe or bin/Server.exe", true),
            ("ARGS", "Arguments", "command-line arguments for the program", true),
            ("WB_PORTS", "Ports", "game ports opened to the network, e.g. \"27016/udp 8080\"", true),
            ("VNC_PASSWORD", "Screen password", "password for the browser screen (first 8 characters count)", true),
            ("STEAM_APP", "Steam app id", "steamcmd downloads/updates the WINDOWS version of this app id into data/app", false),
            ("STEAM_LOGIN", "Steam login", "anonymous for free servers; your username for paid ones (use Steam login… once)", false),
            ("STEAM_UPDATE", "Steam update", "start = check for updates on every start, never = install once", false),
            ("DOWNLOAD_URL", "Download URL", "zip/7z/tar/exe downloaded + unpacked into data/app (e.g. Torch)", false),
            ("DOWNLOAD_UPDATE", "Download update", "start = get a new build on every start when the server has one, never = keep", false),
            ("UPDATE_NOTICE_URL", "Version page", "official page that shows the newest version (only tells you)", false),
            ("UPDATE_WARN_CMD", "Before update", "command run before an automatic update stops the server (e.g. a chat warning)", false),
            ("WINETRICKS", "Winetricks", "extra Windows parts installed once, e.g. dotnet48 vcrun2019 d3dcompiler_47", false),
            ("LINK_DIRS", "Linked folders", "keep saves outside Wine: users/{USER}/AppData/Roaming/Game=/data/saves;...", false),
            ("SAVE_DIRS", "Save folders", "folders in data/ kept by 'Saves to this PC'", false),
            ("STOP_TIMEOUT", "Stop wait (s)", "how long to wait for the program to save + close", false),
            ("STOP_CLOSE_EXES", "Close first", "other .exe names to close (and wait for) before the main one", false),
            ("STOP_CMD", "Stop command", "optional command for a clean save + exit", false),
            ("PRESTART_CMD", "Before start", "command run before the program starts", false),
            ("WB_VNC_PORT", "Screen port", "browser port for the screen", false),
            ("WB_VNC_BIND", "Screen open to", "127.0.0.1 = only this machine (use Open screen); 0.0.0.0 = your network (set a password!)", false),
            ("SCREEN", "Screen size", "virtual screen, e.g. 1280x720x24", false),
            ("WB_CPUS", "CPU limit", "e.g. 4 (empty = no limit)", false),
            ("WB_MEMORY", "RAM limit", "e.g. 8g (empty = no limit)", false),
            ("WB_SIDECAR_PORTS", "Helper ports", "ports for the helper (Node.js API etc.)", false),
        ];
        let mut t = self.env_text.clone();
        egui::Grid::new("form").num_columns(2).spacing([12.0, 6.0]).striped(true).show(ui, |ui| {
            ui.label("Runs with").on_hover_text("Docker or native (Wine straight on the machine). Stop the app before switching; its files stay the same.");
            let mut rt = envfile::get_or(&t, "WB_RUNTIME", "docker");
            ui.horizontal(|ui| {
                let a = ui.radio_value(&mut rt, "docker".to_string(), "Docker").changed();
                let b = ui.radio_value(&mut rt, "native".to_string(), "Native (no Docker, Linux)").changed();
                if a || b {
                    t = envfile::set(&t, "WB_RUNTIME", &rt);
                }
            });
            ui.end_row();

            ui.label("Auto update").on_hover_text("check for a new version; if there is one: stop (saves), update, start");
            let mut au = envfile::get_or(&t, "AUTO_UPDATE", "off");
            let before = au.clone();
            egui::ComboBox::from_id_salt("au")
                .selected_text(match au.as_str() {
                    "off" => "off".to_string(),
                    "daily@05:00" => "every night at 5:00".to_string(),
                    "every:6h" => "every 6 hours".to_string(),
                    "every:1h" => "every hour".to_string(),
                    o => o.to_string(),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut au, "off".to_string(), "off");
                    ui.selectable_value(&mut au, "daily@05:00".to_string(), "every night at 5:00");
                    ui.selectable_value(&mut au, "every:6h".to_string(), "every 6 hours");
                    ui.selectable_value(&mut au, "every:1h".to_string(), "every hour");
                });
            if au != before {
                t = envfile::set(&t, "AUTO_UPDATE", &au);
            }
            ui.end_row();

            let mut bools = vec![("VNC", "Screen (VNC)", "a virtual desktop you can open in the browser (Open screen)")];
            if adv {
                bools.push(("WB_SIDECAR", "Helper", "runs your Node.js (etc.) script from the app's sidecar/ folder next to it"));
            }
            for (key, label, hint) in bools {
                ui.label(label).on_hover_text(hint);
                let mut on = envfile::get_or(&t, key, "0") == "1";
                if ui.checkbox(&mut on, "").on_hover_text(hint).changed() {
                    t = envfile::set(&t, key, if on { "1" } else { "0" });
                }
                ui.end_row();
            }
            for (key, label, hint, simple) in FIELDS {
                if !adv && !*simple {
                    continue;
                }
                // template-specific fields only when the app has them
                if matches!(*key, "WORLD_NAME" | "NEW_WORLD" | "MAX_PLAYERS") && envfile::get(&t, key).is_none() {
                    continue;
                }
                ui.label(*label).on_hover_text(*hint);
                let mut v = envfile::get(&t, key).unwrap_or_default();
                if ui.add(egui::TextEdit::singleline(&mut v).desired_width(f32::INFINITY).hint_text(*hint)).on_hover_text(format!("{key}: {hint}")).changed() {
                    t = envfile::set(&t, key, &v);
                }
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        if adv {
            ui.weak("Everything else (with comments explaining each setting): tick 'edit app.env directly'.");
        } else {
            ui.weak("More settings (Steam, downloads, Wine parts, limits...): switch on Advanced at the top.");
        }
        self.env_text = t;
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let sel = self.sel.clone().unwrap_or_default();

        // ---- add a machine
        if self.dlg.place {
            let mut open = true;
            let mut save = None;
            egui::Window::new("Add a machine").open(&mut open).collapsible(false).default_width(460.0).show(ctx, |ui| {
                ui.label("Where should the Windows programs run? Always a Linux machine: a server (your Proxmox LXC/VM, a NAS, a PC) over SSH, WSL on this Windows PC, or this Linux PC.");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.dlg.place_kind, 0, "Linux server (SSH)");
                    ui.radio_value(&mut self.dlg.place_kind, 1, "WSL on this PC");
                    ui.add_enabled_ui(cfg!(target_os = "linux"), |ui| ui.radio_value(&mut self.dlg.place_kind, 2, "this Linux PC"));
                });
                egui::Grid::new("pl").num_columns(2).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut self.dlg.place_name).on_hover_text("anything, e.g. gameserver");
                    ui.end_row();
                    if self.dlg.place_kind == 0 {
                        ui.label("user@address");
                        ui.add(egui::TextEdit::singleline(&mut self.dlg.place_host).hint_text("john@192.168.1.50"));
                        ui.end_row();
                        ui.label("SSH port");
                        ui.add(egui::TextEdit::singleline(&mut self.dlg.place_port).hint_text("22"));
                        ui.end_row();
                        ui.label("Password (once)");
                        ui.add(egui::TextEdit::singleline(&mut self.dlg.place_pw).password(true).hint_text("only to install a login key; not stored"));
                        ui.end_row();
                    }
                    if self.dlg.place_kind == 1 {
                        ui.label("WSL distro");
                        ui.add(egui::TextEdit::singleline(&mut self.dlg.place_host).hint_text("empty = default"));
                        ui.end_row();
                    }
                    ui.label("winebox folder");
                    ui.text_edit_singleline(&mut self.dlg.place_base);
                    ui.end_row();
                });
                if self.dlg.place_kind == 1 {
                    ui.weak("WSL needs Docker installed inside the distro (Set up server does it). WSL's kernel may lack ntsync: works, a bit slower.");
                }
                if ui.button("Save").clicked() {
                    let t = match self.dlg.place_kind {
                        0 => Target::Ssh { host: self.dlg.place_host.trim().to_string(), port: self.dlg.place_port.trim().parse().ok() },
                        1 => Target::Wsl { distro: Some(self.dlg.place_host.trim().to_string()).filter(|s| !s.is_empty()) },
                        _ => Target::Local,
                    };
                    let name = if self.dlg.place_name.trim().is_empty() { t.label() } else { self.dlg.place_name.trim().to_string() };
                    save = Some(Place { name, target: t, base: self.dlg.place_base.trim().to_string() });
                }
            });
            if let Some(p) = save {
                let pw = std::mem::take(&mut self.dlg.place_pw);
                let i = self.cfg.add(p.clone());
                self.switch_place(i);
                self.dlg.place = false;
                if let Target::Ssh { host, port } = p.target.clone() {
                    if host.is_empty() {
                        self.say("✖ enter user@address");
                    } else {
                        let sink = self.sink();
                        let busy = self.busy.clone();
                        busy.fetch_add(1, Ordering::SeqCst);
                        *self.task.lock().unwrap() = "SSH key".into();
                        let tx = self.tx.clone();
                        let g = self.gen;
                        let place = p.clone();
                        std::thread::spawn(move || {
                            let r = crate::sshkey::setup(&host, port, if pw.is_empty() { None } else { Some(&pw) }, &sink);
                            if let Err(e) = r {
                                sink(&format!("✖ {e}"));
                                sink("If this keeps failing, open a terminal and run:  winebox-cli ssh-setup user@address   (asks the password there)");
                            }
                            let c = Ctx::new(place.target, &place.base, sink);
                            let _ = tx.send(Msg::Health(g, c.health()));
                            let _ = tx.send(Msg::Apps(g, c.list_apps()));
                            busy.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                }
            } else if !open {
                self.dlg.place = false;
            }
        }

        // ---- host setup
        if self.dlg.host_setup {
            let mut open = true;
            let mut go = false;
            egui::Window::new("Set up server").open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label("How should apps run on this machine? You can have both and choose per app.");
                ui.checkbox(&mut self.dlg.setup_docker, "Docker: installs Docker if missing and gives your user access");
                ui.checkbox(&mut self.dlg.setup_native, "Native (no Docker): Wine 11 + tools straight on this Linux machine (your LXC/VM/bare metal); apps become system services. ~10 min");
                ui.weak("Both turn on ntsync (fast Windows thread sync) when the kernel has it. TrueNAS: use Docker (its system can't take packages).");
                ui.horizontal(|ui| {
                    ui.label("sudo password:");
                    ui.add(egui::TextEdit::singleline(&mut self.dlg.sudo_pw).password(true));
                });
                ui.weak("sent to sudo on that machine only; not stored");
                go = ui.button("Run setup").clicked();
            });
            if go {
                let pw = std::mem::take(&mut self.dlg.sudo_pw);
                self.dlg.host_setup = false;
                let (d, n) = (self.dlg.setup_docker, self.dlg.setup_native);
                self.run("set up server", move |c| {
                    if d {
                        c.host_setup(Some(pw.clone()))?;
                    }
                    if n {
                        c.native_setup(Some(pw))?;
                    }
                    Ok(())
                });
                self.last_refresh = Instant::now();
                let tx = self.tx.clone();
                let g = self.gen;
                if let Some(c) = self.ctx() {
                    // re-check the machine once the setup has had time to finish
                    let busy = self.busy.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(3));
                        while busy.load(Ordering::SeqCst) > 0 {
                            std::thread::sleep(Duration::from_secs(2));
                        }
                        let _ = tx.send(Msg::Health(g, c.health()));
                    });
                }
            } else if !open {
                self.dlg.host_setup = false;
            }
        }

        // ---- new app
        if self.dlg.new_app {
            let mut open = true;
            let mut go = false;
            let remote = self.place().map(|p| !matches!(p.target, Target::Local)).unwrap_or(false);
            egui::Window::new("New app").open(&mut open).collapsible(false).default_width(520.0).show(ctx, |ui| {
                egui::Grid::new("na").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut self.dlg.new_name).hint_text("lowercase, e.g. se-torch"));
                    ui.end_row();
                    ui.label("Template");
                    egui::ComboBox::from_id_salt("tpl").selected_text(nice_template(&self.dlg.new_template)).width(300.0).show_ui(ui, |ui| {
                        for (n, t) in assets::TEMPLATES {
                            ui.selectable_value(&mut self.dlg.new_template, n.to_string(), nice_template(n)).on_hover_text(assets::template_desc(t));
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.weak(assets::template(&self.dlg.new_template).map(assets::template_desc).unwrap_or_default());
                    ui.end_row();
                    ui.label("Program files");
                    ui.vertical(|ui| {
                        ui.radio_value(&mut self.dlg.new_kind, SrcKind::Exe, "an .exe on this computer (its whole folder is copied)");
                        ui.radio_value(&mut self.dlg.new_kind, SrcKind::Folder, "a folder on this computer");
                        ui.radio_value(&mut self.dlg.new_kind, SrcKind::ServerFolder, "a folder already on the server");
                        ui.radio_value(&mut self.dlg.new_kind, SrcKind::Nothing, "nothing: the template downloads it (Steam / URL)");
                    });
                    ui.end_row();
                    if self.dlg.new_kind != SrcKind::Nothing {
                        ui.label("Path");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.dlg.new_path).desired_width(300.0));
                            if self.dlg.new_kind != SrcKind::ServerFolder && ui.button("Browse…").clicked() {
                                let p = if self.dlg.new_kind == SrcKind::Exe { rfd::FileDialog::new().add_filter("Windows program", &["exe", "bat", "msi"]).pick_file() } else { rfd::FileDialog::new().pick_folder() };
                                if let Some(p) = p {
                                    self.dlg.new_path = p.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                    }
                    ui.label("Ports");
                    ui.add(egui::TextEdit::singleline(&mut self.dlg.new_ports).hint_text("empty = template's; e.g. 27016/udp 8080"));
                    ui.end_row();
                    ui.label("Runs with");
                    let (dok, nok) = self.health.as_ref().map(|h| (h.docker_ok(), h.native_ok)).unwrap_or((true, false));
                    ui.vertical(|ui| {
                        ui.radio_value(&mut self.dlg.new_runtime, "docker".to_string(), format!("Docker (isolated, easy to move){}", if dok { "" } else { "  - not set up here yet" }));
                        ui.radio_value(&mut self.dlg.new_runtime, "native".to_string(), format!("Native: Wine straight on the machine, no Docker (Linux only){}", if nok { "" } else { "  - not set up here yet" }));
                    });
                    ui.end_row();
                });
                if remote && matches!(self.dlg.new_kind, SrcKind::Exe | SrcKind::Folder) {
                    ui.weak("the folder is copied to the server over the network");
                }
                go = ui.button("Create").clicked();
            });
            if go {
                let name = self.dlg.new_name.trim().to_lowercase();
                if !crate::core::valid_name(&name) {
                    self.say("✖ name: lowercase letters, digits, - and _ (e.g. se-torch)");
                } else {
                    let path = self.dlg.new_path.trim().to_string();
                    let src = match self.dlg.new_kind {
                        SrcKind::Exe => Source::LocalExe(path.into()),
                        SrcKind::Folder => Source::LocalFolder(path.into()),
                        SrcKind::ServerFolder => Source::ServerFolder(path),
                        SrcKind::Nothing => Source::None,
                    };
                    let tpl = self.dlg.new_template.clone();
                    let ports = self.dlg.new_ports.clone();
                    let rt = self.dlg.new_runtime.clone();
                    let n = name.clone();
                    self.run(&format!("create {name}"), move |c| c.new_app(&n, &tpl, src, Some(&ports), &rt));
                    self.sel = Some(name.clone());
                    self.env_for = None;
                    self.dlg.new_app = false;
                    // settings load once the app exists
                    let Some(c) = self.ctx() else { return };
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        for _ in 0..600 {
                            std::thread::sleep(Duration::from_secs(1));
                            if let Ok(t) = c.app_env(&name) {
                                let _ = tx.send(Msg::Env(name, Ok(t)));
                                break;
                            }
                        }
                    });
                }
            } else if !open {
                self.dlg.new_app = false;
            }
        }

        // ---- steam
        if self.dlg.steam {
            let mut open = true;
            let mut go = false;
            egui::Window::new(format!("Steam login for {sel}")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label("Only needed for paid games (free servers use anonymous). Logged in once, remembered in the app's data.");
                egui::Grid::new("st").num_columns(2).show(ui, |ui| {
                    ui.label("Username");
                    ui.text_edit_singleline(&mut self.dlg.steam_user);
                    ui.end_row();
                    ui.label("Password");
                    ui.add(egui::TextEdit::singleline(&mut self.dlg.steam_pw).password(true));
                    ui.end_row();
                    ui.label("Steam Guard code");
                    ui.add(egui::TextEdit::singleline(&mut self.dlg.steam_guard).hint_text("leave empty first; Steam emails/pushes one, then run again with it"));
                    ui.end_row();
                });
                go = ui.button("Log in").clicked();
            });
            if go {
                let (u, p, g) = (self.dlg.steam_user.clone(), std::mem::take(&mut self.dlg.steam_pw), std::mem::take(&mut self.dlg.steam_guard));
                let n = sel.clone();
                self.dlg.steam = false;
                self.run(&format!("steam login {n}"), move |c| c.steam_login(&n, &u, &p, &g));
            } else if !open {
                self.dlg.steam = false;
            }
        }

        // ---- pack
        if self.dlg.pack {
            let mut open = true;
            let mut go = false;
            egui::Window::new("Pack to a .tar").open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label("Makes ONE file with the apps (settings, game files, saves) and the image. Copy it anywhere, then Load bundle there (or on the server: tar -xf FILE && ./winebox-bundle/load.sh).");
                ui.radio_value(&mut self.dlg.pack_all, false, format!("only the selected app ({sel})"));
                ui.radio_value(&mut self.dlg.pack_all, true, "all apps");
                ui.checkbox(&mut self.dlg.pack_no_data, "settings only (no game files / saves)");
                ui.checkbox(&mut self.dlg.pack_no_image, "leave the image out (1.5 GB smaller; the other side builds it, ~10 min)");
                ui.weak("Tip: stop the app first for a 100% clean copy of its saves.");
                go = ui.button("Choose where to save…").clicked();
            });
            if go {
                let apps = if self.dlg.pack_all || sel.is_empty() { vec![] } else { vec![sel.clone()] };
                let tag = if apps.is_empty() { "all".to_string() } else { apps.join("-") };
                let fname = format!("winebox-bundle-{tag}-{}.tar", crate::today());
                if let Some(out) = rfd::FileDialog::new().set_directory(crate::default_out_dir()).set_file_name(&fname).save_file() {
                    let o = PackOpts { apps, no_data: self.dlg.pack_no_data, no_image: self.dlg.pack_no_image };
                    self.dlg.pack = false;
                    self.run("pack", move |c| c.pack_to_file(&o, &out));
                }
            } else if !open {
                self.dlg.pack = false;
            }
        }

        // ---- load
        if self.dlg.load {
            let mut open = true;
            let mut go = false;
            egui::Window::new("Load a bundle").open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label(format!("Puts a winebox-bundle .tar from this computer onto {}.", self.place().map(|p| p.name).unwrap_or_default()));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.dlg.load_path).desired_width(320.0));
                    if ui.button("Browse…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("winebox bundle", &["tar"]).pick_file() {
                            self.dlg.load_path = p.display().to_string();
                        }
                    }
                });
                ui.checkbox(&mut self.dlg.load_start, "start the apps afterwards");
                ui.checkbox(&mut self.dlg.load_replace, "REPLACE apps that already exist there (their copy is backed up first)");
                ui.weak("Without that, apps already there keep their saves + settings; only new apps are added.");
                go = ui.button("Load").clicked();
            });
            if go {
                let path = std::path::PathBuf::from(self.dlg.load_path.trim());
                let start = self.dlg.load_start;
                let replace_all = self.dlg.load_replace;
                self.dlg.load = false;
                self.run("load bundle", move |c| {
                    let replace = if replace_all { bundle_apps(&path)? } else { vec![] };
                    c.load_file(&path, &LoadOpts { start, replace, settings: vec![], build: false })
                });
            } else if !open {
                self.dlg.load = false;
            }
        }

        // ---- deploy
        if self.dlg.deploy {
            let mut open = true;
            let mut go = false;
            egui::Window::new(format!("Copy {sel} to another machine")).open(&mut open).collapsible(false).show(ctx, |ui| {
                let names: Vec<String> = self.cfg.places.iter().map(|p| format!("{} ({})", p.name, p.target.label())).collect();
                if self.dlg.deploy_to >= names.len() {
                    self.dlg.deploy_to = 0;
                }
                egui::ComboBox::from_label("to").selected_text(names.get(self.dlg.deploy_to).cloned().unwrap_or_default()).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        if i != self.cfg.current {
                            ui.selectable_value(&mut self.dlg.deploy_to, i, n);
                        }
                    }
                });
                ui.checkbox(&mut self.dlg.deploy_no_data, "settings only (no game files / saves)");
                ui.checkbox(&mut self.dlg.deploy_replace, "REPLACE the copy there (backed up there first). Off = theirs is kept if it exists");
                ui.checkbox(&mut self.dlg.deploy_start, "start it there");
                ui.weak("Goes straight from this machine to the other one; the image is only sent if theirs is different.");
                go = ui.add_enabled(self.dlg.deploy_to != self.cfg.current && self.cfg.places.len() > 1, egui::Button::new("Copy")).clicked();
            });
            if go {
                let to = self.cfg.places[self.dlg.deploy_to].clone();
                let sink = self.sink();
                let o = PackOpts { apps: vec![sel.clone()], no_data: self.dlg.deploy_no_data, no_image: false };
                let lo = LoadOpts { start: self.dlg.deploy_start, replace: if self.dlg.deploy_replace { vec![sel.clone()] } else { vec![] }, settings: vec![], build: false };
                self.dlg.deploy = false;
                self.run(&format!("copy {sel} to {}", to.name), move |c| c.deploy(&Ctx::new(to.target, &to.base, sink), &o, &lo));
            } else if !open {
                self.dlg.deploy = false;
            }
        }

        // ---- restore
        if self.dlg.restore {
            let mut open = true;
            let mut pick = None;
            let mut upload = false;
            egui::Window::new(format!("Restore {sel}")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label("The current copy is backed up first, then replaced.");
                if self.dlg.backups.is_empty() {
                    ui.weak("no backups of this app on the server");
                }
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for b in &self.dlg.backups {
                        if ui.button(b).clicked() {
                            pick = Some(b.clone());
                        }
                    }
                });
                upload = ui.button("…or a backup file from this computer").clicked();
            });
            let n = sel.clone();
            if let Some(b) = pick {
                self.dlg.restore = false;
                self.run(&format!("restore {n}"), move |c| c.restore(&b, Some(&n)));
            } else if upload {
                if let Some(p) = rfd::FileDialog::new().add_filter("backup", &["gz"]).pick_file() {
                    self.dlg.restore = false;
                    self.run(&format!("restore {n}"), move |c| {
                        let rel = format!("backups/{}", p.file_name().unwrap().to_string_lossy());
                        c.send(&p, &rel)?;
                        c.restore(&rel, Some(&n))
                    });
                }
            } else if !open {
                self.dlg.restore = false;
            }
        }

        // ---- winetricks
        if self.dlg.winetricks {
            let mut open = true;
            let mut go = false;
            egui::Window::new(format!("Winetricks for {sel}")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label("Install extra Windows parts now (space separated):");
                ui.text_edit_singleline(&mut self.dlg.wt_verbs);
                ui.weak("e.g. dotnet48  dotnetdesktop8  vcrun2019  d3dcompiler_47. To install them automatically on fresh copies, put them in the Winetricks setting instead.");
                go = ui.button("Install").clicked();
            });
            if go {
                let (n, v) = (sel.clone(), self.dlg.wt_verbs.clone());
                self.dlg.winetricks = false;
                self.run(&format!("winetricks {v}"), move |c| c.winetricks(&n, &v));
            } else if !open {
                self.dlg.winetricks = false;
            }
        }

        // ---- upload
        if self.dlg.upload {
            let mut open = true;
            let mut go = false;
            egui::Window::new(format!("Upload into {sel}")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("into");
                    ui.text_edit_singleline(&mut self.dlg.upload_to);
                });
                ui.weak("data/app = program files, data/instance or data/saves = saves (depends on the template). Existing files with the same name are overwritten. Stop the app first.");
                go = ui.button("Choose folder…").clicked();
            });
            if go {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    let (n, to) = (sel.clone(), self.dlg.upload_to.trim().trim_matches('/').to_string());
                    self.dlg.upload = false;
                    self.run(&format!("upload into {n}/{to}"), move |c| c.upload_dir(&p, &format!("apps/{n}/{to}")));
                }
            } else if !open {
                self.dlg.upload = false;
            }
        }

        // ---- delete
        if self.dlg.delete {
            let mut open = true;
            let mut what = 0;
            egui::Window::new(format!("Delete {sel}?")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label("Stops it and deletes its folder (game files, saves, settings).");
                if ui.button("Delete (keep a full backup in backups/)").clicked() {
                    what = 1;
                }
                if ui.button(RichText::new("Delete with NO backup").color(Color32::from_rgb(230, 100, 100))).clicked() {
                    what = 2;
                }
            });
            if what > 0 {
                let n = sel.clone();
                self.dlg.delete = false;
                self.sel = None;
                self.stop_follow();
                self.run(&format!("delete {n}"), move |c| c.delete_app(&n, what == 1));
            } else if !open {
                self.dlg.delete = false;
            }
        }
    }
}

fn nice_template(n: &str) -> &str {
    match n {
        "generic" => "Any program (.exe)",
        "space-engineers-torch" => "Space Engineers + Torch",
        "space-engineers" => "Space Engineers (vanilla)",
        "farming-simulator-25" => "Farming Simulator 25",
        "empyrion" => "Empyrion - Galactic Survival",
        "medieval-engineers" => "Medieval Engineers",
        "astroneer" => "ASTRONEER",
        "v-rising" => "V Rising",
        "enshrouded" => "Enshrouded",
        "sons-of-the-forest" => "Sons Of The Forest",
        "ark-survival-ascended" => "ARK: Survival Ascended",
        "icarus" => "Icarus",
        "abiotic-factor" => "Abiotic Factor",
        "stormworks" => "Stormworks",
        o => o,
    }
}

/// open a terminal window running `winebox --on PLACE <args>` (console, shell)
fn open_terminal(place: &str, args: &[&str]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        // winebox-cli.exe (console build) sits next to winebox.exe
        let cli = exe.with_file_name("winebox-cli.exe");
        let prog = if cli.exists() { cli } else { exe };
        let mut c = std::process::Command::new("cmd");
        c.args(["/c", "start", "winebox"]).arg(prog).args(["--on", place]).args(args);
        c.spawn().map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let mut cmd: Vec<String> = vec![exe.display().to_string(), "--on".into(), place.into()];
        cmd.extend(args.iter().map(|s| s.to_string()));
        for (term, flag) in [("x-terminal-emulator", "-e"), ("gnome-terminal", "--"), ("ptyxis", "--"), ("konsole", "-e"), ("xfce4-terminal", "-x"), ("kitty", ""), ("alacritty", "-e"), ("foot", ""), ("xterm", "-e")] {
            let mut c = std::process::Command::new(term);
            if !flag.is_empty() {
                c.arg(flag);
            }
            c.args(&cmd).env_remove("WINEBOX_GUI");
            if c.spawn().is_ok() {
                return Ok(());
            }
        }
        Err(format!("no terminal program found. Run this in a terminal: {}", cmd.join(" ")))
    }
}

/// app names inside a bundle .tar on this computer
fn bundle_apps(p: &std::path::Path) -> Result<Vec<String>, String> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut a = tar::Archive::new(f);
    // seekable: skips over the big files instead of reading them
    let mut v = vec![];
    for e in a.entries_with_seek().map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        let path = e.path().map_err(|e| e.to_string())?.to_string_lossy().to_string();
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() >= 4 && parts[1] == "apps" && parts[3] == "app.env" && !v.contains(&parts[2].to_string()) {
            v.push(parts[2].to_string());
        }
    }
    Ok(v)
}
