//! Where Docker runs: this Linux PC, a Linux server over SSH, or WSL on Windows.
//! Everything winebox does on the server is a bash script run through one of these.

use base64::Engine;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Target {
    /// Docker on this (Linux) machine
    Local,
    /// Docker on a Linux server, reached with the `ssh` command (OpenSSH; built into Windows 10+)
    Ssh {
        host: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
    },
    /// Docker inside WSL2 on Windows
    Wsl {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        distro: Option<String>,
    },
}

pub type Sink = Arc<dyn Fn(&str) + Send + Sync>;

pub fn print_sink() -> Sink {
    Arc::new(|l: &str| println!("{l}"))
}

/// single-quote for bash
pub fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Target::Local => "this PC".into(),
            Target::Ssh { host, port } => match port {
                Some(p) => format!("{host}:{p}"),
                None => host.clone(),
            },
            Target::Wsl { distro } => format!("WSL{}", distro.as_ref().map(|d| format!(" ({d})")).unwrap_or_default()),
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Target::Ssh { .. })
    }

    pub fn ssh_base(host: &str, port: Option<u16>, tty: bool, batch: bool) -> Command {
        let mut c = Command::new("ssh");
        if tty {
            c.arg("-t");
        }
        if batch {
            // never sit waiting for a password nobody can type (GUI); keys only
            c.args(["-o", "BatchMode=yes"]);
        }
        c.args(["-o", "ServerAliveInterval=30", "-o", "StrictHostKeyChecking=accept-new"]);
        let key = crate::sshkey::key_path();
        if key.exists() {
            c.arg("-i").arg(key); // plus whatever the user's own ssh config/agent offers
        }
        if let Some(p) = port {
            c.args(["-p", &p.to_string()]);
        }
        c.arg(host);
        c
    }

    /// Build the process that runs `script` with bash on the server.
    pub fn command(&self, script: &str, tty: bool) -> Command {
        // the script travels base64-encoded: survives ssh, cmd.exe and wsl.exe quoting untouched
        let wrapped = format!("eval \"$(echo {} | base64 -d)\"", b64(script));
        match self {
            Target::Local => {
                let mut c = Command::new("bash");
                c.arg("-c").arg(script);
                c
            }
            Target::Ssh { host, port } => {
                let mut c = Self::ssh_base(host, *port, tty, !tty && !interactive_terminal());
                c.arg(format!("bash -c {}", sq(&wrapped)));
                c
            }
            Target::Wsl { distro } => {
                let mut c = Command::new("wsl");
                if let Some(d) = distro {
                    c.args(["-d", d]);
                }
                c.args(["-e", "bash", "-c", &wrapped]);
                c
            }
        }
    }

    /// Run and capture everything (small queries).
    pub fn run(&self, script: &str) -> Result<String, String> {
        let mut c = self.command(script, false);
        c.stdin(Stdio::null());
        no_window(&mut c);
        let out = c.output().map_err(|e| format!("can't start {}: {e}", self.tool_name()))?;
        let so = String::from_utf8_lossy(&out.stdout).to_string();
        if out.status.success() {
            Ok(so)
        } else {
            let se = String::from_utf8_lossy(&out.stderr).to_string();
            Err(format!("{}{}", se.trim(), if se.trim().is_empty() { so.trim().to_string() } else { String::new() }))
        }
    }

    /// Run with `input` on stdin, capture output (small file writes).
    pub fn run_with_input(&self, script: &str, input: Vec<u8>) -> Result<(), String> {
        let mut c = self.command(script, false);
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        no_window(&mut c);
        let mut ch = c.spawn().map_err(|e| format!("can't start {}: {e}", self.tool_name()))?;
        let mut si = ch.stdin.take().unwrap();
        let t = std::thread::spawn(move || {
            let _ = si.write_all(&input);
        });
        let out = ch.wait_with_output().map_err(|e| e.to_string())?;
        let _ = t.join();
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    pub fn ok(&self, script: &str) -> bool {
        self.run(script).is_ok()
    }

    fn tool_name(&self) -> &'static str {
        match self {
            Target::Local => "bash",
            Target::Ssh { .. } => "ssh (install OpenSSH client)",
            Target::Wsl { .. } => "wsl",
        }
    }

    /// Run, sending every output line (stdout+stderr) to `sink`. Optional data piped to stdin.
    pub fn stream(&self, script: &str, input: Option<Box<dyn Read + Send>>, sink: &Sink) -> Result<(), String> {
        let child = self.spawn(script, input.is_some())?;
        self.finish(child, input, sink)
    }

    pub fn spawn(&self, script: &str, with_stdin: bool) -> Result<Child, String> {
        let mut c = self.command(script, false);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        c.stdin(if with_stdin { Stdio::piped() } else { Stdio::null() });
        no_window(&mut c);
        c.spawn().map_err(|e| format!("can't start {}: {e}", self.tool_name()))
    }

    pub fn finish(&self, mut child: Child, input: Option<Box<dyn Read + Send>>, sink: &Sink) -> Result<(), String> {
        let feeder = input.map(|mut r| {
            let mut stdin = child.stdin.take().unwrap();
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut r, &mut stdin);
            })
        });
        let st = pump(&mut child, sink);
        if let Some(f) = feeder {
            let _ = f.join();
        }
        match st {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("failed (exit {})", s.code().unwrap_or(-1))),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Run with the user's terminal attached (shell, steam login, password prompts).
    pub fn interactive(&self, script: &str) -> Result<(), String> {
        let mut c = self.command(script, true);
        let st = c.status().map_err(|e| e.to_string())?;
        if st.success() { Ok(()) } else { Err(format!("exit {}", st.code().unwrap_or(-1))) }
    }

    /// Run a script whose stdout is raw bytes (a tar, an image) and write them to `out`.
    pub fn download(&self, script: &str, out: &mut dyn Write, sink: &Sink) -> Result<u64, String> {
        let mut c = self.command(script, false);
        c.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
        no_window(&mut c);
        let mut child = c.spawn().map_err(|e| e.to_string())?;
        let err = child.stderr.take().unwrap();
        let s2 = sink.clone();
        let t = std::thread::spawn(move || {
            for l in BufReader::new(err).lines().map_while(Result::ok) {
                s2(&l);
            }
        });
        let mut so = child.stdout.take().unwrap();
        let n = copy_progress(&mut so, out, sink).map_err(|e| e.to_string())?;
        let st = child.wait().map_err(|e| e.to_string())?;
        let _ = t.join();
        if st.success() { Ok(n) } else { Err(format!("failed (exit {})", st.code().unwrap_or(-1))) }
    }
}

pub fn copy_progress(r: &mut dyn Read, w: &mut dyn Write, sink: &Sink) -> std::io::Result<u64> {
    let mut buf = vec![0u8; 1 << 20];
    let mut n: u64 = 0;
    let mut next = 256u64 << 20;
    loop {
        let k = r.read(&mut buf)?;
        if k == 0 {
            break;
        }
        w.write_all(&buf[..k])?;
        n += k as u64;
        if n >= next {
            sink(&format!("  ... {} MB", n >> 20));
            next += 256 << 20;
        }
    }
    w.flush()?;
    Ok(n)
}

/// Read stdout+stderr lines of a child into the sink, then wait for it.
pub fn pump(child: &mut Child, sink: &Sink) -> std::io::Result<ExitStatus> {
    let out = child.stdout.take();
    let err = child.stderr.take();
    let s1 = sink.clone();
    let s2 = sink.clone();
    let t1 = out.map(|o| std::thread::spawn(move || read_lines(o, &s1)));
    let t2 = err.map(|e| std::thread::spawn(move || read_lines(e, &s2)));
    if let Some(t) = t1 {
        let _ = t.join();
    }
    if let Some(t) = t2 {
        let _ = t.join();
    }
    child.wait()
}

pub fn pump_reader(r: impl Read, sink: &Sink) {
    read_lines(r, sink)
}

fn read_lines(r: impl Read, sink: &Sink) {
    // treat \r as a line end too (progress bars from steamcmd/docker)
    let mut br = BufReader::new(r);
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match br.read(&mut byte) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if byte[0] == b'\n' || byte[0] == b'\r' {
                    if !buf.is_empty() {
                        sink(&strip_ansi(&String::from_utf8_lossy(&buf)));
                        buf.clear();
                    }
                } else {
                    buf.push(byte[0]);
                }
            }
        }
    }
    if !buf.is_empty() {
        sink(&strip_ansi(&String::from_utf8_lossy(&buf)));
    }
}

pub fn strip_ansi(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            match it.peek() {
                Some('[') => {
                    it.next();
                    for d in it.by_ref() {
                        if d.is_ascii_alphabetic() || d == '~' {
                            break;
                        }
                    }
                }
                // OSC (window title etc.): up to BEL or ESC backslash
                Some(']') => {
                    it.next();
                    while let Some(d) = it.next() {
                        if d == '\x07' || (d == '\x1b' && it.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                Some(_) => {
                    it.next();
                }
                None => {}
            }
        } else if c == '\r' {
        } else {
            o.push(c);
        }
    }
    o
}

pub fn interactive_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::env::var_os("WINEBOX_GUI").is_none()
}

#[cfg(windows)]
pub fn no_window(c: &mut Command) {
    use std::os::windows::process::CommandExt;
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up from the GUI
}
#[cfg(not(windows))]
pub fn no_window(_c: &mut Command) {}
