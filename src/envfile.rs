//! app.env: KEY=value lines with comments. Edits keep comments and order.

pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some((k, val)) = l.split_once('=') {
            let mut val = val.trim().to_string();
            if val.len() >= 2 && (val.starts_with('"') && val.ends_with('"') || val.starts_with('\'') && val.ends_with('\'')) {
                val = val[1..val.len() - 1].to_string();
            }
            v.push((k.trim().to_string(), val));
        }
    }
    v
}

pub fn get(text: &str, key: &str) -> Option<String> {
    parse(text).into_iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
}

pub fn get_or(text: &str, key: &str, def: &str) -> String {
    get(text, key).filter(|v| !v.is_empty()).unwrap_or_else(|| def.to_string())
}

/// Set KEY=value: replaces the active line, else a commented-out `# KEY=` line, else appends.
pub fn set(text: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
    let active = |l: &str| l.trim_start().strip_prefix(key).is_some_and(|r| r.starts_with('='));
    let commented = |l: &str| {
        let t = l.trim_start();
        t.strip_prefix('#').map(|r| r.trim_start()).and_then(|r| r.strip_prefix(key)).is_some_and(|r| r.starts_with('='))
    };
    let line = format!("{key}={value}");
    if let Some(i) = lines.iter().position(|l| active(l)) {
        lines[i] = line;
    } else if let Some(i) = lines.iter().position(|l| commented(l)) {
        lines[i] = line;
    } else {
        lines.push(line);
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let t = "# hi\nEXE=a.exe\n# STEAM_APP=      # id\nVNC=0\n";
        assert_eq!(get(t, "EXE").unwrap(), "a.exe");
        let t2 = set(t, "STEAM_APP", "123");
        assert!(t2.contains("\nSTEAM_APP=123\n"));
        let t3 = set(&t2, "VNC", "1");
        assert_eq!(get(&t3, "VNC").unwrap(), "1");
        assert!(set(&t3, "NEW", "x").ends_with("NEW=x\n"));
        assert_eq!(get("A=\"q v\"\n", "A").unwrap(), "q v");
    }
}
