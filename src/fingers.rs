use std::path::Path;

pub const RULES: &str = "zestlogin-fingerprint";

const MODULE: &str = "pam_fprintd.so";
const OWN: &str = "/etc/pam.d";
const INSTALLED: &str = "/usr/lib/pam.d";
const MODULES: [&str; 5] = [
    "/usr/lib/security",
    "/usr/lib64/security",
    "/lib/security",
    "/lib/x86_64-linux-gnu/security",
    "/usr/lib/x86_64-linux-gnu/security",
];

pub fn are_read() -> bool {
    let has = |folder: &str, name: &str| Path::new(folder).join(name).is_file();
    has(OWN, RULES) || (has(INSTALLED, RULES) && MODULES.iter().any(|folder| has(folder, MODULE)))
}
