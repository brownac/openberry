//! Background jobs: one Tokio worker task that polls the `jobs` table.
//!
//! Jobs are stored in the database, so a job queued before a restart runs
//! again after the next start. Every job must be safe to run more than once.

use std::time::Duration;

use libsql::Connection;
use serde::{Deserialize, Serialize};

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
}

/// Encode the data an import job needs. The family, user and child are job
/// columns; only the CSV text and time zone go in the payload.
pub fn import_payload(csv_text: &str, tz_offset: i32) -> Result<String, String> {
    serde_json::to_string(&ImportPayload {
        csv_text: csv_text.to_string(),
        tz_offset,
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
        .ok_or_else(|| "That child profile no longer exists. The import was not run.".to_string())?;
    let now = auth::now_ts();
    let prepared = prepare_import_for_child(
        conn,
        job.family_id,
        job.user_id,
        &child,
        &payload.csv_text,
        payload.tz_offset,
        now,
    )
    .await?;
    let imported_count = prepared.events.len() as i64;
    insert_prepared_import(conn, &prepared).await?;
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
    importer::prepare_import(text, &ctx, &existing)
}

pub async fn insert_prepared_import(
    conn: &Connection,
    prepared: &importer::PreparedImport,
) -> Result<(), String> {
    let total = prepared.events.len();
    let mut inserted = 0usize;
    for event in &prepared.events {
        if let Err(err) = db::insert_event(conn, event).await {
            tracing::error!(error = %err, inserted, "huckleberry import stopped");
            return Err(format!(
                "Import stopped after {inserted} of {total} entries because of a database error. \
                 Uploading the same file again is safe: entries already imported are skipped."
            ));
        }
        inserted += 1;
    }
    Ok(())
}
