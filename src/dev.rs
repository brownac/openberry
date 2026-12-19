//! Development hot reload.
//!
//! Enabled with `DEV_RELOAD=1` (see `make dev`). In this mode:
//! - templates and static assets are read from disk on every request
//! - changes to `templates/` and `static/` tell open browsers to reload
//! - changes to `src/` or `Cargo.toml` trigger `cargo build` and a process restart
//!
//! Browsers poll `/__dev/version`, which includes a per-process start stamp,
//! so a restart also looks like a version change and reloads the page.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RELOAD_SCRIPT: &str = r#"
(function () {
  var current = null;
  function poll() {
    fetch("/__dev/version", { cache: "no-store" })
      .then(function (response) { return response.text(); })
      .then(function (version) {
        if (current === null) {
          current = version;
        } else if (version !== current) {
          location.reload();
          return;
        }
        setTimeout(poll, 500);
      })
      .catch(function () { setTimeout(poll, 500); });
  }
  setTimeout(poll, 300);
})();
"#;

/// A cheap change detector for a set of files: newest modified time and total size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    newest: SystemTime,
    total_len: u64,
}

pub fn enabled() -> bool {
    std::env::var("DEV_RELOAD")
        .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"))
        .unwrap_or(false)
}

pub fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

static VERSION: AtomicU64 = AtomicU64::new(0);
static START_STAMP: OnceLock<u64> = OnceLock::new();

fn start_stamp() -> u64 {
    *START_STAMP.get_or_init(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(1)
    })
}

/// Identifies the current process and the number of frontend reloads it has seen.
pub fn version() -> String {
    format!(
        "{:x}.{:x}",
        start_stamp(),
        VERSION.load(Ordering::SeqCst)
    )
}

pub fn bump_version() {
    VERSION.fetch_add(1, Ordering::SeqCst);
}

/// Adds the reload poller to a full HTML page.
pub fn inject_reload_script(html: String) -> String {
    let Some(index) = html.rfind("</body>") else {
        return html;
    };
    let tag = format!("<script>{RELOAD_SCRIPT}</script>");
    let mut out = String::with_capacity(html.len() + tag.len());
    out.push_str(&html[..index]);
    out.push_str(&tag);
    out.push_str(&html[index..]);
    out
}

/// Reads a file from `static/` on disk.
pub fn read_static(relative: &str) -> std::io::Result<Vec<u8>> {
    std::fs::read(manifest_dir().join("static").join(relative))
}

fn stamp_files(dirs: &[PathBuf]) -> Stamp {
    let mut newest = UNIX_EPOCH;
    let mut total_len = 0u64;
    let mut stack: Vec<PathBuf> = dirs.to_vec();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total_len = total_len.saturating_add(meta.len());
                if let Ok(modified) = meta.modified() {
                    if modified > newest {
                        newest = modified;
                    }
                }
            }
        }
    }
    Stamp {
        newest,
        total_len,
    }
}

/// Signature of every file in `templates/`: newest modified time and total size.
pub fn templates_signature() -> (SystemTime, u64) {
    let stamp = stamp_files(&[manifest_dir().join("templates")]);
    (stamp.newest, stamp.total_len)
}

type Signature = Vec<(String, SystemTime, u64)>;

fn signature(root: &Path, dirs: &[&str], extra_files: &[&str]) -> Signature {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.iter().map(|dir| root.join(dir)).collect();
    for file in extra_files {
        stack.push(root.join(file));
    }
    while let Some(path) = stack.pop() {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    stack.push(entry.path());
                }
            }
        } else if meta.is_file() {
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            let name = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            out.push((name, modified, meta.len()));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Starts the background file watcher. Call once at startup in dev mode.
pub fn spawn_watcher() {
    let spawned = std::thread::Builder::new()
        .name("dev-reload".to_string())
        .spawn(watch_loop);
    if let Err(err) = spawned {
        tracing::warn!(error = %err, "could not start dev file watcher");
    }
}

fn watch_loop() {
    let root = manifest_dir();
    let mut frontend = signature(&root, &["templates", "static"], &[]);
    let mut backend = signature(&root, &["src"], &["Cargo.toml", "Cargo.lock"]);
    tracing::info!("dev hot reload active (templates, static, src)");
    loop {
        std::thread::sleep(Duration::from_millis(400));

        let next_frontend = signature(&root, &["templates", "static"], &[]);
        if next_frontend != frontend {
            frontend = next_frontend;
            bump_version();
            tracing::info!("dev: frontend changed, reloading browsers");
        }

        let next_backend = signature(&root, &["src"], &["Cargo.toml", "Cargo.lock"]);
        if next_backend != backend {
            // Wait for writes to settle before building.
            backend = next_backend;
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let settled = signature(&root, &["src"], &["Cargo.toml", "Cargo.lock"]);
                if settled == backend {
                    break;
                }
                backend = settled;
            }
            rebuild_and_restart();
        }
    }
}

fn rebuild_and_restart() {
    let Ok(exe) = std::env::current_exe() else {
        tracing::error!("dev: cannot find current executable");
        return;
    };
    let release = exe
        .components()
        .any(|component| component.as_os_str() == "release");
    tracing::info!(release, "dev: backend changed, running cargo build");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut build = Command::new(cargo);
    build.arg("build");
    if release {
        build.arg("--release");
    }
    build.current_dir(manifest_dir());
    match build.status() {
        Ok(status) if status.success() => {
            tracing::info!("dev: build ok, restarting");
            bump_version();
            std::thread::sleep(Duration::from_millis(150));
            restart(&exe);
        }
        Ok(status) => {
            tracing::error!(%status, "dev: build failed, keeping the old server");
        }
        Err(err) => {
            tracing::error!(error = %err, "dev: could not run cargo build");
        }
    }
}

fn restart(exe: &Path) -> ! {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = Command::new(exe).args(&args).exec();
        tracing::error!(error = %err, "dev: restart failed");
    }
    #[cfg(not(unix))]
    {
        match Command::new(exe).args(&args).spawn() {
            Ok(_) => std::process::exit(0),
            Err(err) => tracing::error!(error = %err, "dev: restart failed"),
        }
    }
    std::process::exit(1);
}
