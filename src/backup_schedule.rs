//! Optional scheduled local backups for self-hosted deployments.
//!
//! When `OPENBERRY_BACKUP_DIR` is set, a background worker periodically writes a
//! full-family backup JSON file for each family into that directory. This is
//! intentionally local-only and env-configured (no UI, no external upload
//! credentials).
//!
//! Env vars:
//! - `OPENBERRY_BACKUP_DIR`: directory to write backup files into (enables feature)
//! - `OPENBERRY_BACKUP_INTERVAL_HOURS`: hours between runs (default: 24)
//! - `OPENBERRY_BACKUP_INTERVAL_MINUTES`: minutes between runs (overrides hours when set)
//! - `OPENBERRY_BACKUP_RETENTION`: number of backup files to keep per family (default: 7)

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::auth;
use crate::backup::{self, FamilyBackupInfo};
use crate::db::{self, Db};

pub const DEFAULT_INTERVAL_HOURS: u64 = 24;
pub const DEFAULT_RETENTION: usize = 7;

#[derive(Clone, Debug)]
pub struct BackupScheduleConfig {
    pub dir: PathBuf,
    pub interval: Duration,
    pub retention: usize,
}

pub fn config_from_env() -> Result<Option<BackupScheduleConfig>, String> {
    let dir = match std::env::var("OPENBERRY_BACKUP_DIR") {
        Ok(value) if !value.trim().is_empty() => PathBuf::from(value.trim()),
        _ => return Ok(None),
    };

    let interval = interval_from_env()?;
    let retention = retention_from_env()?;

    Ok(Some(BackupScheduleConfig {
        dir,
        interval,
        retention,
    }))
}

fn interval_from_env() -> Result<Duration, String> {
    if let Ok(raw) = std::env::var("OPENBERRY_BACKUP_INTERVAL_MINUTES") {
        if !raw.trim().is_empty() {
            let minutes: u64 = raw.trim().parse().map_err(|_| {
                "OPENBERRY_BACKUP_INTERVAL_MINUTES must be a positive whole number".to_string()
            })?;
            if minutes == 0 {
                return Err("OPENBERRY_BACKUP_INTERVAL_MINUTES must be greater than 0".to_string());
            }
            return Ok(Duration::from_secs(minutes.saturating_mul(60)));
        }
    }
    if let Ok(raw) = std::env::var("OPENBERRY_BACKUP_INTERVAL_HOURS") {
        if !raw.trim().is_empty() {
            let hours: u64 = raw.trim().parse().map_err(|_| {
                "OPENBERRY_BACKUP_INTERVAL_HOURS must be a positive whole number".to_string()
            })?;
            if hours == 0 {
                return Err("OPENBERRY_BACKUP_INTERVAL_HOURS must be greater than 0".to_string());
            }
            return Ok(Duration::from_secs(hours.saturating_mul(3600)));
        }
    }
    Ok(Duration::from_secs(DEFAULT_INTERVAL_HOURS * 3600))
}

fn retention_from_env() -> Result<usize, String> {
    match std::env::var("OPENBERRY_BACKUP_RETENTION") {
        Ok(raw) if !raw.trim().is_empty() => {
            let value: usize = raw.trim().parse().map_err(|_| {
                "OPENBERRY_BACKUP_RETENTION must be a positive whole number".to_string()
            })?;
            if value == 0 {
                return Err("OPENBERRY_BACKUP_RETENTION must be greater than 0".to_string());
            }
            Ok(value)
        }
        _ => Ok(DEFAULT_RETENTION),
    }
}

/// Returns the filename for a scheduled backup. The timestamp is UTC and
/// sortable so retention can keep the newest files by name.
pub fn backup_filename(family_id: i64, unix_ts: i64) -> String {
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(unix_ts, 0)
        .unwrap_or_else(|| chrono::DateTime::<chrono::Utc>::from_timestamp(0, 0).unwrap());
    let stamp = dt.format("%Y%m%dT%H%M%SZ");
    format!("openberry-backup-family-{family_id}-{stamp}.json")
}

pub fn is_backup_file_for_family(name: &str, family_id: i64) -> bool {
    let prefix = format!("openberry-backup-family-{family_id}-");
    name.starts_with(&prefix) && name.ends_with(".json")
}

/// Lists backup files for `family_id` in `dir`, sorted oldest-first by filename.
pub fn list_family_backups(dir: &Path, family_id: i64) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|err| format!("could not read backup directory {}: {err}", dir.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| format!("could not read backup directory entry: {err}"))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_backup_file_for_family(name, family_id) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Deletes oldest backup files for `family_id` so at most `retention` remain.
/// Returns the number of deleted files.
pub fn prune_family_backups(dir: &Path, family_id: i64, retention: usize) -> Result<usize, String> {
    if retention == 0 {
        return Err("retention must be greater than 0".to_string());
    }
    let files = list_family_backups(dir, family_id)?;
    if files.len() <= retention {
        return Ok(0);
    }
    let remove_count = files.len() - retention;
    let mut removed = 0;
    for path in files.into_iter().take(remove_count) {
        match std::fs::remove_file(&path) {
            Ok(()) => {
                removed += 1;
                tracing::info!(path = %path.display(), family_id, "scheduled backup: removed old backup");
            }
            Err(err) => {
                tracing::warn!(path = %path.display(), family_id, error = %err, "scheduled backup: could not remove old backup");
            }
        }
    }
    Ok(removed)
}

fn write_backup_file(dir: &Path, family_id: i64, json: &str, now: i64) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|err| {
        format!("could not create backup directory {}: {err}", dir.display())
    })?;
    let name = backup_filename(family_id, now);
    let final_path = dir.join(&name);
    let tmp_path = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    std::fs::write(&tmp_path, json.as_bytes()).map_err(|err| {
        format!("could not write backup file {}: {err}", tmp_path.display())
    })?;
    std::fs::rename(&tmp_path, &final_path).map_err(|err| {
        // Best-effort cleanup of temp file.
        let _ = std::fs::remove_file(&tmp_path);
        format!(
            "could not move backup file into place {}: {err}",
            final_path.display()
        )
    })?;
    Ok(final_path)
}

pub async fn run_once(db: &Db, config: &BackupScheduleConfig) -> Result<usize, String> {
    let conn = db.conn().map_err(|err| format!("database: {err}"))?;
    let families = db::list_families_for_backup(&conn)
        .await
        .map_err(|err| format!("database: {err}"))?;
    let now = auth::now_ts();
    let mut written = 0usize;
    for family in families {
        let family_id = family.id;
        let info = FamilyBackupInfo {
            id: family.id,
            name: family.name,
            units: family.units,
            tracked_kinds: family.tracked_kinds,
        };
        match backup::build_snapshot_for_family(&conn, &info).await {
            Ok(snapshot) => match serde_json::to_string_pretty(&snapshot) {
                Ok(json) => match write_backup_file(&config.dir, family_id, &json, now) {
                    Ok(path) => {
                        written += 1;
                        tracing::info!(
                            family_id,
                            path = %path.display(),
                            children = snapshot.children.len(),
                            "scheduled backup: wrote family backup"
                        );
                        if let Err(err) = prune_family_backups(&config.dir, family_id, config.retention) {
                            tracing::warn!(family_id, error = %err, "scheduled backup: retention cleanup failed");
                        }
                    }
                    Err(err) => {
                        tracing::error!(family_id, error = %err, "scheduled backup: failed to write backup");
                    }
                },
                Err(err) => {
                    tracing::error!(family_id, error = %err, "scheduled backup: failed to encode backup");
                }
            },
            Err(err) => {
                tracing::error!(family_id, error = %err, "scheduled backup: failed to build backup");
            }
        }
    }
    Ok(written)
}

/// Starts the scheduled backup worker if configured via env vars.
/// Returns true when a worker was started.
pub fn spawn_worker(db: Db) -> bool {
    let config = match config_from_env() {
        Ok(Some(config)) => config,
        Ok(None) => return false,
        Err(err) => {
            tracing::error!(error = %err, "scheduled backup: invalid configuration; worker not started");
            return false;
        }
    };

    tracing::info!(
        dir = %config.dir.display(),
        interval_secs = config.interval.as_secs(),
        retention = config.retention,
        "scheduled backup: enabled"
    );

    tokio::spawn(async move {
        loop {
            match run_once(&db, &config).await {
                Ok(count) => {
                    tracing::info!(families_backed_up = count, "scheduled backup: run complete");
                }
                Err(err) => {
                    tracing::error!(error = %err, "scheduled backup: run failed");
                }
            }
            tokio::time::sleep(config.interval).await;
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_filename_is_sortable_and_scoped() {
        let name = backup_filename(42, 1_700_000_000);
        assert!(name.starts_with("openberry-backup-family-42-"));
        assert!(name.ends_with(".json"));
        assert!(is_backup_file_for_family(&name, 42));
        assert!(!is_backup_file_for_family(&name, 43));
        assert!(!is_backup_file_for_family("notes.txt", 42));
    }

    #[test]
    fn prune_family_backups_keeps_newest() {
        let base = std::path::PathBuf::from("/tmp/opencode");
        let dir = base.join(format!(
            "openberry-backup-test-{}-{}",
            std::process::id(),
            auth::now_ts()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for ts in [100, 200, 300, 400] {
            let path = dir.join(backup_filename(7, ts));
            std::fs::write(&path, "{}").unwrap();
        }
        // Another family's file must not be touched.
        let other = dir.join(backup_filename(8, 50));
        std::fs::write(&other, "{}").unwrap();

        let removed = prune_family_backups(&dir, 7, 2).unwrap();
        assert_eq!(removed, 2);
        let remaining = list_family_backups(&dir, 7).unwrap();
        assert_eq!(remaining.len(), 2);
        let names: Vec<String> = remaining
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(names.iter().any(|n| n.contains("19700101T000500Z"))); // ts 300
        assert!(names.iter().any(|n| n.contains("19700101T000640Z"))); // ts 400
        assert!(other.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
