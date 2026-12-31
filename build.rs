//! Sets `OPENBERRY_VERSION` for the binary at compile time.
//!
//! Format: `<Cargo.toml version>` plus `+g<short commit>` when the commit is
//! known, for example `2026.12.30-1605Z+gf409c04`. The commit comes from
//! `OPENBERRY_GIT_SHA` (Docker builds) or `git rev-parse` (local builds).
//! Without either (a source tarball), only the Cargo.toml version is used.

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
