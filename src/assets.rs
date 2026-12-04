//! Files that ship inside the winebox binary: the Docker image recipe, app templates, scripts.

pub const IMAGE_FILES: &[(&str, &str, u32)] = &[
    ("Dockerfile", include_str!("../assets/image/Dockerfile"), 0o644),
    ("entrypoint.sh", include_str!("../assets/image/entrypoint.sh"), 0o755),
    ("wb-run.sh", include_str!("../assets/image/wb-run.sh"), 0o755),
    ("healthcheck.sh", include_str!("../assets/image/healthcheck.sh"), 0o755),
    ("wb-se-newworld", include_str!("../assets/image/wb-se-newworld"), 0o755),
];

pub const TEMPLATES: &[(&str, &str)] = &[
    ("generic", include_str!("../assets/templates/generic.env")),
    ("space-engineers-torch", include_str!("../assets/templates/space-engineers-torch.env")),
    ("space-engineers", include_str!("../assets/templates/space-engineers.env")),
    ("farming-simulator-25", include_str!("../assets/templates/farming-simulator-25.env")),
    ("empyrion", include_str!("../assets/templates/empyrion.env")),
    ("medieval-engineers", include_str!("../assets/templates/medieval-engineers.env")),
    ("astroneer", include_str!("../assets/templates/astroneer.env")),
    ("v-rising", include_str!("../assets/templates/v-rising.env")),
    ("enshrouded", include_str!("../assets/templates/enshrouded.env")),
    ("sons-of-the-forest", include_str!("../assets/templates/sons-of-the-forest.env")),
    ("ark-survival-ascended", include_str!("../assets/templates/ark-survival-ascended.env")),
    ("icarus", include_str!("../assets/templates/icarus.env")),
    ("abiotic-factor", include_str!("../assets/templates/abiotic-factor.env")),
    ("stormworks", include_str!("../assets/templates/stormworks.env")),
];

/// native runtime (no Docker): installed into <winebox>/runtime/bin on the machine
pub const NATIVE_FILES: &[(&str, &str)] = &[
    ("wb-native", include_str!("../assets/native/wb-native")),
    ("wb-run.sh", include_str!("../assets/image/wb-run.sh")),
    ("wb-se-newworld", include_str!("../assets/image/wb-se-newworld")),
];

pub const LOAD_SH: &str = include_str!("../assets/load.sh");
pub const INSTALL_SH: &str = include_str!("../assets/install.sh");
pub const README: &str = include_str!("../README.md");

pub fn template(name: &str) -> Option<&'static str> {
    TEMPLATES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

/// first comment line of a template = its description
pub fn template_desc(t: &str) -> String {
    t.lines().next().unwrap_or("").trim_start_matches(['#', ' ']).to_string()
}

/// Fingerprint of the image recipe, stored as a label: tells when the image needs a rebuild.
pub fn image_hash() -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for (n, c, _) in IMAGE_FILES {
        for b in n.bytes().chain(c.bytes()) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    format!("{h:016x}")
}
