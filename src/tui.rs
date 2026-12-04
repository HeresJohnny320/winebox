//! Terminal UI: same actions as the window, works over SSH / in a console.

use crate::assets;
use crate::config::Config;
use crate::core::{AppInfo, Ctx, Health, Source};
use crate::envfile;
use crate::target::Sink;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use std::process::Child;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

enum Msg {
    Apps(u64, Result<Vec<AppInfo>, String>),
    Health(u64, Health),
}

enum Mode {
    Normal,
    Input { prompt: String, buf: String, then: InputNext },
    Confirm { prompt: String, then: ConfirmNext },
    Help,
}

enum InputNext {
    NewName,
    NewTemplate(String),
    NewExe(String, String),
    Winetricks(String),
    SetKey(String),
}

enum ConfirmNext {
    Delete(String),
}

struct T {
    cfg: Config,
    ctx: Ctx,
    gen: u64,
    out: Arc<Mutex<Vec<String>>>,
    busy: Arc<AtomicUsize>,
    apps: Vec<AppInfo>,
    err: Option<String>,
    health: Option<Health>,
    list: ListState,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    last: Instant,
    refreshing: bool,
    follow: Option<Child>,
    following: Option<String>,
    mode: Mode,
    tunnels: Vec<Child>,
    scroll_back: usize,
}

fn push(b: &Arc<Mutex<Vec<String>>>, l: &str) {
    let mut v = b.lock().unwrap();
    v.push(l.to_string());
    let n = v.len();
    if n > 5000 {
        v.drain(0..n - 4000);
    }
}

pub fn run(on: Option<&str>, dir: Option<&str>) -> Result<(), String> {
    let cfg = Config::load();
    let place = crate::place_for(&cfg, on, dir)?;
    let out = Arc::new(Mutex::new(vec![]));
    let o2 = out.clone();
    let sink: Sink = Arc::new(move |l: &str| push(&o2, l));
    let (tx, rx) = channel();
    let mut t = T {
        cfg,
        ctx: Ctx::new(place.target, &place.base, sink),
        gen: 0,
        out,
        busy: Arc::new(AtomicUsize::new(0)),
        apps: vec![],
        err: None,
        health: None,
        list: ListState::default(),
        tx,
        rx,
        last: Instant::now() - Duration::from_secs(60),
        refreshing: false,
        follow: None,
        following: None,
        mode: Mode::Normal,
        tunnels: vec![],
        scroll_back: 0,
    };
    std::env::set_var("WINEBOX_GUI", "1"); // keep ssh from prompting inside the UI
    t.check();
    let mut term = ratatui::init();
    let r = t.event_loop(&mut term);
    ratatui::restore();
    t.stop_follow();
    for c in &mut t.tunnels {
        let _ = c.kill();
    }
    r
}

impl T {
    fn say(&self, l: &str) {
        push(&self.out, l);
    }

    fn check(&mut self) {
        let (c, tx, g) = (self.ctx.clone(), self.tx.clone(), self.gen);
        self.health = None;
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Health(g, c.health()));
        });
        self.refresh();
    }

    fn refresh(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.last = Instant::now();
        let (c, tx, g) = (self.ctx.clone(), self.tx.clone(), self.gen);
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Apps(g, c.list_apps()));
        });
    }

    fn sel(&self) -> Option<String> {
        self.list.selected().and_then(|i| self.apps.get(i)).map(|a| a.name.clone())
    }

    fn run(&mut self, label: &str, f: impl FnOnce(&Ctx) -> Result<(), String> + Send + 'static) {
        let c = self.ctx.clone();
        let busy = self.busy.clone();
        let label = label.to_string();
        busy.fetch_add(1, Ordering::SeqCst);
        self.stop_follow();
        self.scroll_back = 0;
        c.log(&format!("▶ {label}"));
        std::thread::spawn(move || {
            match f(&c) {
                Ok(()) => c.log(&format!("✔ {label}: done")),
                Err(e) => c.log(&format!("✖ {label}: {e}")),
            }
            busy.fetch_sub(1, Ordering::SeqCst);
        });
        self.last = Instant::now() - Duration::from_secs(4);
    }

    fn stop_follow(&mut self) {
        if let Some(mut c) = self.follow.take() {
            let _ = c.kill();
            self.say("── stopped following logs");
        }
        self.following = None;
    }

    fn start_follow(&mut self, name: &str) {
        self.stop_follow();
        match self.ctx.logs_child(name, 200, true) {
            Ok(mut ch) => {
                self.say(&format!("── logs of {name} (l again to stop)"));
                for r in [ch.stdout.take().map(|o| Box::new(o) as Box<dyn std::io::Read + Send>), ch.stderr.take().map(|e| Box::new(e) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
                    let o = self.out.clone();
                    let s: Sink = Arc::new(move |l: &str| push(&o, l));
                    std::thread::spawn(move || crate::target::pump_reader(r, &s));
                }
                self.follow = Some(ch);
                self.following = Some(name.to_string());
            }
            Err(e) => self.say(&format!("✖ {e}")),
        }
    }

    fn next_place(&mut self) {
        if self.cfg.places.len() < 2 {
            self.say("only one machine saved (add more: winebox place-add NAME user@host, or in the window)");
            return;
        }
        self.cfg.current = (self.cfg.current + 1) % self.cfg.places.len();
        self.cfg.save();
        let p = self.cfg.current().unwrap().clone();
        self.ctx = Ctx::new(p.target, &p.base, self.ctx.sink.clone());
        self.gen += 1;
        self.apps.clear();
        self.refreshing = false;
        self.stop_follow();
        self.say(&format!("── now on {}", p.name));
        self.check();
    }

    fn event_loop(&mut self, term: &mut ratatui::DefaultTerminal) -> Result<(), String> {
        loop {
            while let Ok(m) = self.rx.try_recv() {
                match m {
                    Msg::Apps(g, r) if g == self.gen => {
                        self.refreshing = false;
                        match r {
                            Ok(a) => {
                                self.apps = a;
                                self.err = None;
                                if self.list.selected().is_none_or(|i| i >= self.apps.len()) {
                                    self.list.select(if self.apps.is_empty() { None } else { Some(0) });
                                }
                            }
                            Err(e) => self.err = Some(e),
                        }
                    }
                    Msg::Health(g, h) if g == self.gen => self.health = Some(h),
                    _ => {}
                }
            }
            if self.last.elapsed() > Duration::from_secs(5) {
                self.refresh();
            }
            term.draw(|f| self.draw(f)).map_err(|e| e.to_string())?;
            if !event::poll(Duration::from_millis(250)).map_err(|e| e.to_string())? {
                continue;
            }
            let Event::Key(k) = event::read().map_err(|e| e.to_string())? else { continue };
            if k.kind != KeyEventKind::Press {
                continue;
            }
            match std::mem::replace(&mut self.mode, Mode::Normal) {
                Mode::Help => {}
                Mode::Confirm { prompt, then } => {
                    if matches!(k.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                        match then {
                            ConfirmNext::Delete(n) => {
                                let n2 = n.clone();
                                self.run(&format!("delete {n}"), move |c| c.delete_app(&n2, true));
                            }
                        }
                    } else if !matches!(k.code, KeyCode::Char('n') | KeyCode::Esc) {
                        self.mode = Mode::Confirm { prompt, then };
                    }
                }
                Mode::Input { prompt, mut buf, then } => match k.code {
                    KeyCode::Esc => {}
                    KeyCode::Enter => self.input_done(then, buf.trim().to_string()),
                    KeyCode::Backspace => {
                        buf.pop();
                        self.mode = Mode::Input { prompt, buf, then };
                    }
                    KeyCode::Char(c) => {
                        buf.push(c);
                        self.mode = Mode::Input { prompt, buf, then };
                    }
                    _ => self.mode = Mode::Input { prompt, buf, then },
                },
                Mode::Normal => {
                    if self.key(k.code, k.modifiers, term)? {
                        return Ok(());
                    }
                }
            }
        }
    }

    fn input_done(&mut self, then: InputNext, v: String) {
        match then {
            InputNext::NewName => {
                if !crate::core::valid_name(&v) {
                    self.say("✖ name: lowercase letters, digits, - and _");
                    return;
                }
                let names: Vec<&str> = assets::TEMPLATES.iter().map(|(n, _)| *n).collect();
                self.mode = Mode::Input { prompt: format!("template ({}):", names.join(", ")), buf: "generic".into(), then: InputNext::NewTemplate(v) };
            }
            InputNext::NewTemplate(name) => {
                if assets::template(&v).is_none() {
                    self.say(&format!("✖ no template '{v}'"));
                    return;
                }
                self.mode = Mode::Input { prompt: "program: path of an .exe or folder on THIS computer, server:/path for one on the server, or empty (template downloads it):".into(), buf: String::new(), then: InputNext::NewExe(name, v) };
            }
            InputNext::NewExe(name, tpl) => {
                let src = if v.is_empty() {
                    Source::None
                } else if let Some(s) = v.strip_prefix("server:") {
                    Source::ServerFolder(s.to_string())
                } else if std::path::Path::new(&v).is_dir() {
                    Source::LocalFolder(v.into())
                } else {
                    Source::LocalExe(v.into())
                };
                let n = name.clone();
                let rt = self.health.as_ref().map(|h| h.default_runtime()).unwrap_or("docker");
                self.run(&format!("create {name} ({rt})"), move |c| c.new_app(&n, &tpl, src, None, rt));
            }
            InputNext::Winetricks(name) => {
                if !v.is_empty() {
                    self.run(&format!("winetricks {v}"), move |c| c.winetricks(&name, &v));
                }
            }
            InputNext::SetKey(name) => {
                if let Some((k, val)) = v.split_once('=') {
                    let (k, val) = (k.trim().to_string(), val.to_string());
                    self.run(&format!("set {k} for {name}"), move |c| {
                        c.set_env(&name, &k, &val)?;
                        c.apply(&name)
                    });
                } else if !v.is_empty() {
                    self.say("✖ use KEY=value");
                }
            }
        }
    }

    /// returns true to quit
    fn key(&mut self, code: KeyCode, m: KeyModifiers, term: &mut ratatui::DefaultTerminal) -> Result<bool, String> {
        let sel = self.sel();
        let need = |s: &Option<String>| s.clone();
        match code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(true),
            KeyCode::Char('c') if m.contains(KeyModifiers::CONTROL) => return Ok(true),
            KeyCode::Char('?') | KeyCode::Char('h') => self.mode = Mode::Help,
            KeyCode::Down | KeyCode::Char('j') => {
                if !self.apps.is_empty() {
                    let i = self.list.selected().map(|i| (i + 1).min(self.apps.len() - 1)).unwrap_or(0);
                    self.list.select(Some(i));
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let i = self.list.selected().map(|i| i.saturating_sub(1)).unwrap_or(0);
                self.list.select(Some(i));
            }
            KeyCode::PageUp => self.scroll_back += 10,
            KeyCode::PageDown => self.scroll_back = self.scroll_back.saturating_sub(10),
            KeyCode::Char('p') => self.next_place(),
            KeyCode::Char('R') => self.check(),
            KeyCode::Char('n') => self.mode = Mode::Input { prompt: "new app name:".into(), buf: String::new(), then: InputNext::NewName },
            KeyCode::Char('B') => self.run("build image", |c| c.build_image(false)),
            _ => {
                let Some(n) = need(&sel) else {
                    self.say("no app selected (n = new app)");
                    return Ok(false);
                };
                let n2 = n.clone();
                match code {
                    KeyCode::Char('s') | KeyCode::Enter => self.run(&format!("start {n}"), move |c| c.up(&n2)),
                    KeyCode::Char('x') => self.run(&format!("stop {n}"), move |c| c.down(&n2)),
                    KeyCode::Char('r') => self.run(&format!("restart {n}"), move |c| c.restart(&n2)),
                    KeyCode::Char('b') => self.run(&format!("backup {n}"), move |c| c.backup(&n2, false).map(|_| ())),
                    KeyCode::Char('u') => self.run(&format!("update {n}"), move |c| c.update_now(&n2)),
                    KeyCode::Char('U') => self.run(&format!("check update {n}"), move |c| c.check_update(&n2)),
                    KeyCode::Char('c') => {
                        self.stop_follow();
                        ratatui::restore();
                        let r = self.ctx.console(&n);
                        *term = ratatui::init();
                        if let Err(e) = r {
                            self.say(&format!("console: {e}"));
                        }
                    }
                    KeyCode::Char('l') => {
                        if self.following.as_deref() == Some(n.as_str()) {
                            self.stop_follow()
                        } else {
                            self.scroll_back = 0;
                            self.start_follow(&n)
                        }
                    }
                    KeyCode::Char('S') => {
                        let on = self.apps.iter().find(|a| a.name == n).map(|a| a.get("WB_MODE") != "setup").unwrap_or(true);
                        self.run(&format!("setup mode {n}"), move |c| c.setup_mode(&n2, on));
                    }
                    KeyCode::Char('v') => match self.ctx.open_screen(&n) {
                        Ok(Some(t)) => self.tunnels.push(t),
                        Ok(None) => {}
                        Err(e) => self.say(&format!("✖ {e}")),
                    },
                    KeyCode::Char('w') => self.mode = Mode::Input { prompt: "winetricks verbs (e.g. dotnet48 vcrun2019):".into(), buf: String::new(), then: InputNext::Winetricks(n) },
                    KeyCode::Char('=') => self.mode = Mode::Input { prompt: "set KEY=value (e.g. VNC=1):".into(), buf: String::new(), then: InputNext::SetKey(n) },
                    KeyCode::Char('d') => self.mode = Mode::Confirm { prompt: format!("delete {n}? a full backup is kept in backups/  [y/n]"), then: ConfirmNext::Delete(n) },
                    KeyCode::Char('e') => {
                        // leave the UI, edit app.env in $EDITOR, come back
                        self.stop_follow();
                        ratatui::restore();
                        let r = edit_env(&self.ctx, &n);
                        *term = ratatui::init();
                        match r {
                            Ok(true) => self.say(&format!("saved settings of {n} (r = restart to use them)")),
                            Ok(false) => self.say("no changes"),
                            Err(e) => self.say(&format!("✖ {e}")),
                        }
                    }
                    KeyCode::Char('t') => {
                        self.stop_follow();
                        ratatui::restore();
                        println!("shell in {n} (exit to come back)");
                        let r = self.ctx.exec_interactive(&n, "shell", &[]);
                        *term = ratatui::init();
                        if let Err(e) = r {
                            self.say(&format!("shell: {e}"));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(false)
    }

    fn draw(&mut self, f: &mut ratatui::Frame) {
        let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(2), Constraint::Min(5), Constraint::Length(1)]).split(f.area());
        let busy = self.busy.load(Ordering::SeqCst) > 0;
        let place = self.cfg.current().map(|p| format!("{} ({})", p.name, p.target.label())).unwrap_or_else(|| self.ctx.target.label());
        let h = self.health.as_ref().map(|h| h.summary()).unwrap_or_else(|| "checking…".into());
        let top = vec![
            Line::from(vec![Span::styled(" winebox ", Style::default().fg(Color::Black).bg(Color::Magenta).add_modifier(Modifier::BOLD)), Span::raw(format!("  on {place}")), Span::styled(if busy { "   ⏳ working…" } else { "" }, Style::default().fg(Color::Yellow))]),
            Line::from(Span::styled(format!(" {h}"), Style::default().fg(Color::Gray))),
        ];
        f.render_widget(Paragraph::new(top), rows[0]);

        let cols = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Length(34), Constraint::Min(30)]).split(rows[1]);
        let items: Vec<ListItem> = self
            .apps
            .iter()
            .map(|a| {
                let st = a.short_state();
                let col = match st.as_str() {
                    "running" => Color::Green,
                    "stopped" => Color::DarkGray,
                    "crash-looping" | "running (unhealthy)" => Color::Red,
                    _ => Color::Yellow,
                };
                ListItem::new(Line::from(vec![Span::styled("● ", Style::default().fg(col)), Span::raw(format!("{:16} ", a.name)), Span::styled(st, Style::default().fg(col))]))
            })
            .collect();
        let title = if let Some(e) = &self.err { format!(" apps: {e} ") } else { " apps ".into() };
        let list = List::new(items).block(Block::default().borders(Borders::ALL).title(title)).highlight_style(Style::default().add_modifier(Modifier::REVERSED));
        f.render_stateful_widget(list, cols[0], &mut self.list);

        let right = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(9), Constraint::Min(3)]).split(cols[1]);
        let info: Vec<Line> = match self.sel().and_then(|n| self.apps.iter().find(|a| a.name == n)) {
            None => vec![Line::from("no app selected   n = new app")],
            Some(a) => {
                let g = |k: &str| envfile::get(&a.env, k).unwrap_or_default();
                vec![
                    Line::from(vec![Span::styled(a.name.clone(), Style::default().add_modifier(Modifier::BOLD)), Span::raw(format!("   [{}]  {}", a.runtime(), a.status))]),
                    Line::from(format!("program: {}  {}", g("EXE"), g("ARGS"))),
                    Line::from(format!("ports:   {}", g("WB_PORTS"))),
                    Line::from(format!("files:   {}{}", if g("STEAM_APP").is_empty() { String::new() } else { format!("steam {} ", g("STEAM_APP")) }, g("DOWNLOAD_URL"))),
                    Line::from(format!("screen:  {}   setup mode: {}", if g("VNC") == "1" { format!("on (port {}, v = open)", g("WB_VNC_PORT")) } else { "off".into() }, if g("WB_MODE") == "setup" { "ON" } else { "off" })),
                    Line::from(format!("extras:  winetricks [{}]  links [{}]", g("WINETRICKS"), g("LINK_DIRS"))),
                ]
            }
        };
        f.render_widget(Paragraph::new(info).block(Block::default().borders(Borders::ALL).title(" app ")).wrap(Wrap { trim: true }), right[0]);

        let out = self.out.lock().unwrap();
        let hgt = right[1].height.saturating_sub(2) as usize;
        let end = out.len().saturating_sub(self.scroll_back);
        let start = end.saturating_sub(hgt);
        let lines: Vec<Line> = out[start..end]
            .iter()
            .map(|l| {
                let st = if l.starts_with('✖') || l.contains("ERROR") { Style::default().fg(Color::Red) } else if l.starts_with('✔') { Style::default().fg(Color::Green) } else if l.starts_with('▶') || l.starts_with("──") { Style::default().fg(Color::Cyan) } else { Style::default() };
                Line::from(Span::styled(l.clone(), st))
            })
            .collect();
        let t = match &self.following {
            Some(n) => format!(" logs: {n} (live) "),
            None => " output (PgUp/PgDn) ".into(),
        };
        f.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(t)), right[1]);
        drop(out);

        let bar = match &self.mode {
            Mode::Input { prompt, buf, .. } => Line::from(vec![Span::styled(format!(" {prompt} "), Style::default().fg(Color::Yellow)), Span::raw(format!("{buf}█"))]),
            Mode::Confirm { prompt, .. } => Line::from(Span::styled(format!(" {prompt}"), Style::default().fg(Color::Red))),
            _ => Line::from(Span::styled(" s start  x stop  r restart  l logs  c console  v screen  u update  e edit  b backup  n new  d delete  p machine  ? help (more)  q quit", Style::default().fg(Color::DarkGray))),
        };
        f.render_widget(Paragraph::new(bar), rows[2]);

        if matches!(self.mode, Mode::Help) {
            let a = f.area();
            let r = ratatui::layout::Rect { x: a.width / 8, y: a.height / 8, width: a.width * 3 / 4, height: a.height * 3 / 4 };
            let txt = "↑/↓ pick an app       Enter/s start      x stop (lets it save)    r restart\n\
                l follow its log       c live console (native: tmux, leave with Ctrl+B then D)\n\
                v open its screen in the browser (needs VNC=1)\n\
                u update now (stop, saves, download newest, start)    U only check for an update\n\
                S setup mode on/off (screen without the program: installers, first config)\n\
                e edit app.env in your editor     = set one KEY=value\n\
                b backup (into backups/ on the server)\n\
                w winetricks (extra Windows parts)    t shell inside the app\n\
                n new app (name, template, .exe/folder)    d delete (keeps a backup)\n\
                p next saved machine    R re-check machine    B rebuild Docker image\n\
                = WB_RUNTIME=native / docker switches how an app runs (stop it first)\n\
                PgUp/PgDn scroll output    q quit\n\n\
                Packing, loading bundles, copying to another machine, Steam login:\n\
                use the window (winebox) or the commands (winebox --help).\n\n\
                any key to close";
            f.render_widget(ratatui::widgets::Clear, r);
            f.render_widget(Paragraph::new(txt).block(Block::default().borders(Borders::ALL).title(" help ")).wrap(Wrap { trim: false }), r);
        }
    }
}

fn edit_env(ctx: &Ctx, name: &str) -> Result<bool, String> {
    let t = ctx.app_env(name)?;
    let tmp = std::env::temp_dir().join(format!("winebox-{name}-app.env"));
    std::fs::write(&tmp, &t).map_err(|e| e.to_string())?;
    let ed = std::env::var("EDITOR").unwrap_or_else(|_| if cfg!(windows) { "notepad".into() } else { "nano".into() });
    std::process::Command::new(ed).arg(&tmp).status().map_err(|e| e.to_string())?;
    let n = std::fs::read_to_string(&tmp).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&tmp);
    if n == t {
        return Ok(false);
    }
    ctx.save_env(name, &n)?;
    ctx.apply(name)?;
    Ok(true)
}
