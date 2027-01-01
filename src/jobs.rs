//! Background jobs: one Tokio worker task that polls the `jobs` table.
//!
//! Jobs are stored in the database, so a job queued before a restart runs
//! again after the next start. Every job must be safe to run more than once.

use std::time::Duration;

use libsql::Connection;
use serde::{Deserialize, Serialize};

use crate::i18n;
use crate::auth;
use crate::db::{self, Child, Db, Job};
use crate::importer;
use crate::web;

pub const IMPORT_JOB_KIND: &str = "import_huckleberry";
const POLL_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize)]
struct ImportPayload {
    csv_text: String,
    tz_offset: i32,
    #[serde(default = "default_import_format")]
    format: String,
}

fn default_import_format() -> String {
    "huckleberry".to_string()
}

/// Encode the data an import job needs. The family, user and child are job
/// columns; only the CSV text, time zone and source format go in the payload.
pub fn import_payload(csv_text: &str, tz_offset: i32, format: &str) -> Result<String, String> {
    serde_json::to_string(&ImportPayload {
        csv_text: csv_text.to_string(),
        tz_offset,
        format: format.to_string(),
    })
    .map_err(|err| format!("could not encode import job: {err}"))
}

/// Starts the background worker. It runs until the process stops.
pub fn spawn_worker(db: Db) {
    tokio::spawn(async move {
        match db.conn() {
            Ok(conn) => {
                if let Err(err) = db::reset_running_jobs(&conn).await {
                    tracing::warn!(error = %err, "jobs: could not reset interrupted jobs");
                }
            }
            Err(err) => tracing::warn!(error = %err, "jobs: worker could not open the database"),
        }
        loop {
            let worked = match run_once(&db).await {
                Ok(worked) => worked,
                Err(err) => {
                    tracing::error!(error = %err, "jobs: worker pass failed");
                    false
                }
            };
            if !worked {
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        }
    });
}

/// Claims and runs one job. Returns `true` when a job was handled.
async fn run_once(db: &Db) -> Result<bool, String> {
    let conn = db.conn().map_err(|err| format!("database: {err}"))?;
    let Some(job) = db::claim_next_job(&conn, auth::now_ts())
        .await
        .map_err(|err| format!("database: {err}"))?
    else {
        return Ok(false);
    };
    tracing::info!(job = job.id, kind = %job.kind, attempt = job.attempts, "jobs: start");
    let outcome = execute(&conn, &job).await;
    let now = auth::now_ts();
    match outcome {
        Ok(message) => {
            if let Err(err) = db::finish_job(&conn, job.id, "done", Some(&message), None, now).await
            {
                tracing::error!(job = job.id, error = %err, "jobs: could not save the result");
            }
            tracing::info!(job = job.id, "jobs: done");
        }
        Err(message) => {
            if let Err(err) =
                db::finish_job(&conn, job.id, "failed", None, Some(&message), now).await
            {
                tracing::error!(job = job.id, error = %err, "jobs: could not save the error");
            }
            tracing::error!(job = job.id, error = %message, "jobs: failed");
        }
    }
    Ok(true)
}

async fn execute(conn: &Connection, job: &Job) -> Result<String, String> {
    match job.kind.as_str() {
        IMPORT_JOB_KIND => run_import_job(conn, job).await,
        other => Err(format!("Unknown job kind: {other}")),
    }
}

async fn run_import_job(conn: &Connection, job: &Job) -> Result<String, String> {
    let payload: ImportPayload = serde_json::from_str(&job.payload)
        .map_err(|err| format!("Import data is invalid: {err}"))?;
    let child = db::get_child(conn, job.family_id, job.child_id)
        .await
        .map_err(|err| format!("database: {err}"))?
        .ok_or_else(|| i18n::tr("import.that_child_profile_no_longer_exists_the_import_was_not_run"))?;
    let now = auth::now_ts();
    let prepared = prepare_import_for_child(
        conn,
        job.family_id,
        job.user_id,
        &child,
        &payload.csv_text,
        payload.tz_offset,
        &payload.format,
        now,
    )
    .await?;
    let imported_count = prepared.events.len() as i64;
    insert_prepared_import(conn, job.family_id, job.child_id, &prepared).await?;
    let actor_name = crate::auth::load_user_by_id_conn(conn, job.user_id)
        .await
        .ok()
        .flatten()
        .map(|user| user.name)
        .unwrap_or_else(|| "Caregiver".into());
    crate::push::enqueue_import_summary(
        conn,
        job.family_id,
        child.id,
        &child.name,
        job.user_id,
        &actor_name,
        imported_count,
        now,
    )
    .await;
    Ok(prepared.report.summary(&child.name, payload.tz_offset))
}

pub async fn prepare_import_for_child(
    conn: &Connection,
    family_id: i64,
    user_id: i64,
    child: &Child,
    text: &str,
    offset: i32,
    format: &str,
    now: i64,
) -> Result<importer::PreparedImport, String> {
    let earliest_ts = web::birth_start_ts(child, offset)?;
    let existing = db::events_for_child(conn, family_id, child.id)
        .await
        .map_err(|err| format!("database: {err}"))?;
    let tracked_kinds = db::get_family_tracked_kinds(conn, family_id)
        .await
        .map_err(|err| format!("database: {err}"))?;
    let ctx = importer::ImportContext {
        family_id,
        child_id: child.id,
        created_by: user_id,
        created_at: now,
        now,
        offset,
        earliest_ts,
        tracked_kinds,
    };
    let format = importer::ImportFormat::parse(format)?;
    importer::prepare_import_with_format(text, format, &ctx, &existing)
}

pub async fn insert_prepared_import(
    conn: &Connection,
    family_id: i64,
    child_id: i64,
    prepared: &importer::PreparedImport,
) -> Result<(), String> {
    let total = prepared.events.len();
    let mut inserted = 0usize;
    for event in &prepared.events {
        // The child can be deleted while a queued import is running. Re-check so
        // we don't insert orphaned events for a removed profile.
        if db::get_child(conn, family_id, child_id)
            .await
            .map_err(|err| format!("database: {err}"))?
            .is_none()
        {
            return Err(i18n::trf(
                "import.import_stopped_after_inserted_of_total_entries_because_the_child_fec5a5",
                &[("inserted", inserted.to_string()), ("total", total.to_string())],
            ));
        }
        if let Err(err) = db::insert_event(conn, event).await {
            tracing::error!(error = %err, inserted, "huckleberry import stopped");
            return Err(i18n::trf(
                "import.import_stopped_after_inserted_of_total_entries_because_of_a_database_93e28c",
                &[("inserted", inserted.to_string()), ("total", total.to_string())],
            ));
        }
        inserted += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::importer::{ImportReport, PreparedImport};

    #[tokio::test]
    async fn insert_prepared_import_aborts_when_child_was_deleted() {
        let path = format!(
            "file:/tmp/openberry-jobs-test-{}-{}.db",
            std::process::id(),
            crate::auth::now_ts()
        );
        let db = Db::connect(&path, "").await.expect("db");
        let conn = db.conn().expect("conn");
        let now = 1_700_000_000i64;

        conn.execute(
            "INSERT INTO families (id, name, invite_code, units, tracked_kinds, created_at) VALUES (1, 'F', 'code', 'imperial', ?1, ?2)",
            libsql::params![crate::db::DEFAULT_TRACKED_KINDS, now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, family_id, name, email, password_hash, created_at) VALUES (1, 1, 'U', 'u@example.com', 'x', ?1)",
            [now],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO children (id, family_id, name, birth_date, created_at) VALUES (10, 1, 'A', '2025-01-01', ?1)",
            [now],
        )
        .await
        .unwrap();

        let prepared = PreparedImport {
            events: vec![crate::db::NewEvent {
                family_id: 1,
                child_id: 10,
                kind: "diaper".to_string(),
                started_at: now - 60,
                subtype: Some("wet".to_string()),
                created_by: 1,
                created_at: now,
                ..Default::default()
            }],
            report: ImportReport::default(),
        };

        // Simulate the child being deleted after the job was queued.
        conn.execute("DELETE FROM children WHERE id = 10", ()).await.unwrap();

        let err = insert_prepared_import(&conn, 1, 10, &prepared)
            .await
            .unwrap_err();
        assert!(err.contains("child profile no longer exists"));

        let count = {
            let mut rows = conn.query("SELECT COUNT(*) FROM events", ()).await.unwrap();
            let row = rows.next().await.unwrap().unwrap();
            row.get::<i64>(0).unwrap()
        };
        assert_eq!(count, 0);
    }
}
