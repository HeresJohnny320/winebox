//! Passwordless SSH: make a key if there is none, put it on the server (password asked once).

use crate::target::{Sink, Target};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub fn key_path() -> PathBuf {
    // its own key: doesn't change how the user's other ssh logins behave
    dirs::home_dir().unwrap_or_default().join(".ssh").join("winebox_ed25519")
}

pub fn ensure_key(sink: &Sink) -> Result<String, String> {
    let k = key_path();
    let pubk = k.with_extension("pub");
    if !pubk.exists() {
        let _ = std::fs::create_dir_all(k.parent().unwrap());
        sink(&format!("making an SSH key: {}", k.display()));
        let mut c = Command::new("ssh-keygen");
        c.args(["-t", "ed25519", "-q", "-N", "", "-C", "winebox", "-f"]).arg(&k);
        crate::target::no_window(&mut c);
        let st = c.status().map_err(|e| format!("ssh-keygen not found ({e}). On Windows: Settings > Apps > Optional features > OpenSSH Client"))?;
        if !st.success() {
            return Err("ssh-keygen failed".into());
        }
    }
    std::fs::read_to_string(&pubk).map(|s| s.trim().to_string()).map_err(|e| e.to_string())
}

/// password None = ssh asks in the terminal
pub fn setup(host: &str, port: Option<u16>, password: Option<&str>, sink: &Sink) -> Result<(), String> {
    let key = ensure_key(sink)?;
    // already works?
    let t = Target::Ssh { host: host.to_string(), port };
    let mut probe = Target::ssh_base(host, port, false, true);
    probe.arg("true").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::target::no_window(&mut probe);
    if probe.status().map(|s| s.success()).unwrap_or(false) {
        sink(&format!("{}: key login already works", t.label()));
        return Ok(());
    }
    sink(&format!("copying your key to {} ...", t.label()));
    let mut c = Target::ssh_base(host, port, false, false);
    c.args(["-o", "PreferredAuthentications=password,keyboard-interactive", "-o", "NumberOfPasswordPrompts=1"]);
    c.arg("umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && k=$(cat) && (grep -qxF \"$k\" ~/.ssh/authorized_keys || echo \"$k\" >> ~/.ssh/authorized_keys)");
    c.stdin(Stdio::piped());
    if let Some(pw) = password {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        c.env("SSH_ASKPASS", me).env("SSH_ASKPASS_REQUIRE", "force").env("WINEBOX_ASKPASS_PW", pw);
        c.env("DISPLAY", std::env::var("DISPLAY").unwrap_or(":0".into()));
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::target::no_window(&mut c);
    }
    let mut ch = c.spawn().map_err(|e| format!("can't run ssh: {e}"))?;
    ch.stdin.take().unwrap().write_all(format!("{key}\n").as_bytes()).map_err(|e| e.to_string())?;
    let out = ch.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        return Err(format!("couldn't log in to {} with that password. {}", t.label(), e.trim()));
    }
    let mut probe = Target::ssh_base(host, port, false, true);
    probe.arg("true").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::target::no_window(&mut probe);
    if probe.status().map(|s| s.success()).unwrap_or(false) {
        sink("done: winebox can now log in without a password");
        Ok(())
    } else {
        Err("the key was copied but key login still fails (server may not allow keys)".into())
    }
}
