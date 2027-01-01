//! Sets `OPENBERRY_VERSION` for the binary at compile time.
//!
//! Format: `<Cargo.toml version>` plus `+g<short commit>` when the commit is
//! known, for example `2026.12.30-1605Z+gf409c04`. The commit comes from
//! `OPENBERRY_GIT_SHA` (Docker builds) or `git rev-parse` (local builds).
//! Without either (a source tarball), only the Cargo.toml version is used.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=OPENBERRY_GIT_SHA");
    if Path::new(".git/HEAD").exists() {
        println!("cargo:rerun-if-changed=.git/HEAD");
    }

    let pkg_version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let sha = std::env::var("OPENBERRY_GIT_SHA")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(git_sha);

    let version = match sha {
        Some(sha) => {
            let short: String = sha.chars().take(7).collect();
            format!("{pkg_version}+g{short}")
        }
        None => pkg_version,
    };
    println!("cargo:rustc-env=OPENBERRY_VERSION={version}");
    emit_embedded_locales();
}

/// Embed every PO file in `locales/` so forkers can add a locale by adding a
/// file, without changing Rust code. The runtime also reads an external
/// locales directory for self-hosters.
fn emit_embedded_locales() {
    let dir = Path::new("locales");
    println!("cargo:rerun-if-changed=locales");
    let mut files: Vec<(String, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("po") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let id = stem.trim().replace('_', "-").to_ascii_lowercase();
            if id.is_empty() {
                continue;
            }
            let absolute = std::fs::canonicalize(&path).unwrap_or(path);
            files.push((id, absolute.display().to_string()));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut source = String::from("pub const EMBEDDED_LOCALES: &[(&str, &str)] = &[\n");
    for (id, path) in files {
        println!("cargo:rerun-if-changed={path}");
        let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(
            source,
            "    (\"{}\", include_str!(\"{}\")),",
            id, escaped
        );
    }
    source.push_str("];\n");

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let out = Path::new(&out_dir);
    std::fs::write(out.join("embedded_locales.rs"), source).expect("write embedded_locales.rs");
}

fn git_sha() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let sha = String::from_utf8(output.stdout).ok()?;
    let sha = sha.trim();
    (!sha.is_empty()).then(|| sha.to_string())
}
