//! MCP tool definitions and implementations.
//!
//! Validation mirrors the web quick-log forms (`src/web/events.rs`) and the
//! timers in `src/web/timers.rs`, but in canonical units and with absolute
//! timestamps: `amount_ml`, `weight_g`, `height_mm`, `head_mm`,
//! `temperature_c`, and RFC 3339 `started_at`/`ended_at` values.

use chrono::{DateTime, NaiveDateTime, Utc};
use libsql::Connection;
use serde_json::{json, Map, Value};

use crate::auth::{self, CurrentUser};
use crate::db::{self, Child, Db, Event, NewEvent, NursingSession};
use crate::push;
use crate::domain::{
   self, age_days, day_bounds, local_date, local_dt, parse_date,
};
use crate::web::home::build_home_view;
use crate::web::insights::build_insights_view;
use crate::web::reports::build_reports_view;

fn nursing_session_event(
    user: &CurrentUser,
    child: &Child,
    session: &NursingSession,
    ended_at: Option<i64>,
    occurred_at: i64,
) -> Event {
    Event {
        id: 0,
        family_id: user.family_id,
        child_id: child.id,
        kind: "nursing".to_string(),
        started_at: session.started_at,
        ended_at,
        amount_ml: None,
        duration_minutes: None,
        left_minutes: Some((session.left_seconds + 59) / 60),
        right_minutes: Some((session.right_seconds + 59) / 60),
        label: None,
        dose: None,
        subtype: None,
        note: None,
        weight_g: None,
        height_mm: None,
        head_mm: None,
        temperature_c: None,
        created_by: user.id,
        created_at: occurred_at,
        created_by_name: session.created_by_name.clone(),
    }
}

async fn enqueue_mcp_nursing_started(
    db: &Db,
    user: &CurrentUser,
    child: &Child,
    session: &NursingSession,
    occurred_at: i64,
) {
    let event = nursing_session_event(user, child, session, None, occurred_at);
    let mut context = push::NotificationContext::for_event(
        &event,
        &child.name,
        push::ACTION_STARTED,
        push::SOURCE_MCP,
        None,
        occurred_at,
    );
    context.dedupe_seed = Some(format!("nursing:{}:{}", child.id, session.started_at));
    if let Err(err) = push::enqueue_context(db, &context).await {
        tracing::warn!(error = %err, "push MCP nursing-started enqueue failed");
    }
}

async fn cancel_mcp_nursing_started(db: &Db, child_id: i64, started_at: i64, reason: &str) {
    let needle = format!(":nursing:{child_id}:{started_at}:{}:", push::ACTION_STARTED);
    if let Err(err) = push::cancel_pending_for_dedupe_contains(db, &needle, reason).await {
        tracing::warn!(error = %err, "push cancellation failed");
    }
}

const READ_TOOLS: &[&str] = &[
    "get_family_profile",
    "list_children",
    "get_child",
    "get_dashboard",
    "get_sweetspot_prediction",
    "get_day_report",
    "get_insights",
    "list_events",
    "get_event",
    "get_latest_event",
    "get_timer_state",
    "list_family_caregivers",
    "get_event_distribution",
];

const WRITE_TOOLS: &[&str] = &[
    "create_child",
    "update_child",
    "log_sleep",
    "log_nursing",
    "log_bottle",
    "log_diaper",
    "log_pumping",
    "log_solids",
    "log_growth",
    "log_medicine",
    "log_vaccination",
    "log_temperature",
    "log_milestone",
    "log_activity",
    "update_event",
    "delete_event",
    "start_sleep_timer",
    "wake_sleep_timer",
    "start_nursing_timer",
    "switch_nursing_side",
    "finish_nursing_timer",
    "discard_nursing_timer",
    "update_user_name",
    "update_family_name",
    "update_units",
    "update_tracked_kinds",
];

pub fn tool_scope(name: &str) -> Option<&'static str> {
    if READ_TOOLS.contains(&name) {
        Some("read")
    } else if WRITE_TOOLS.contains(&name) {
        Some("write")
    } else {
        None
    }
}

/// Kinds visible to the family: every tracked kind plus imported activities,
/// matching `domain::TrackingFlags::contains`.
fn visible_event_kinds(user: &CurrentUser) -> Vec<String> {
    db::TRACKABLE_KINDS
        .iter()
        .filter(|kind| user.tracks(kind))
        .map(|kind| (*kind).to_string())
        .chain(std::iter::once("activity".to_string()))
        .collect()
}

fn child_prop() -> Value {
    json!({
        "type": "integer",
        "description": "Child profile id (see list_children). Omit when the family has exactly one child."
    })
}

fn utc_offset_prop() -> Value {
    json!({
        "type": "integer",
        "description": "Minutes east of UTC for local dates/times (e.g. -300 for US Eastern, 60 for Central Europe). Default 0 (UTC).",
        "default": 0
    })
}

fn started_prop() -> Value {
    json!({
        "type": "string",
        "description": "When it happened, as RFC 3339 with offset (e.g. 2026-12-24T09:30:00-05:00) or epoch seconds. Naive datetimes are read at utc_offset_minutes."
    })
}

fn note_prop() -> Value {
    json!({ "type": "string", "description": "Optional note (max 500 characters)." })
}

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn tool(
    name: &str,
    description: &str,
    input_schema: Value,
    read_only: bool,
    destructive: bool,
) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": false,
            "openWorldHint": false,
        },
    })
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        tool(
            "get_family_profile",
            "The signed-in caregiver, their family, units and tracked log kinds. The family invite code is never returned.",
            schema(json!({}), &[]),
            true,
            false,
        ),
        tool(
            "list_children",
            "List the family's child profiles with ages. Use this to find child_id values for other tools.",
            schema(json!({ "utc_offset_minutes": utc_offset_prop() }), &[]),
            true,
            false,
        ),
        tool(
            "get_child",
            "One child profile (name, birth date, age).",
            schema(
                json!({ "child_id": child_prop(), "utc_offset_minutes": utc_offset_prop() }),
                &["child_id"],
            ),
            true,
            false,
        ),
        tool(
            "get_dashboard",
            "Today at a glance for a child: SweetSpot sleep prediction, today's totals, latest log per kind, and recent logs.",
            schema(
                json!({ "child_id": child_prop(), "utc_offset_minutes": utc_offset_prop() }),
                &[],
            ),
            true,
            false,
        ),
        tool(
            "get_sweetspot_prediction",
            "SweetSpot-style prediction: when the next nap/bedtime window opens, or how long the current sleep has run.",
            schema(
                json!({ "child_id": child_prop(), "utc_offset_minutes": utc_offset_prop() }),
                &[],
            ),
            true,
            false,
        ),
        tool(
            "get_day_report",
            "A day's report: totals, 24-hour timeline lanes, every log that day, and the 7-day sleep chart ending that day.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "date": { "type": "string", "description": "Local date, YYYY-MM-DD." },
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["date"],
            ),
            true,
            false,
        ),
        tool(
            "get_insights",
            "Last-7-days insights: average sleep/naps/wake window, average bottle, diapers per day, age guidance, and recent milestones.",
            schema(
                json!({ "child_id": child_prop(), "utc_offset_minutes": utc_offset_prop() }),
                &[],
            ),
            true,
            false,
        ),
        tool(
            "list_events",
            "Search logs for a child, newest first. Filter by kind and/or started_at range.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "kind": { "type": "string", "description": "sleep, nursing, bottle, diaper, pumping, solids, growth, medicine, vaccination, temperature, milestone or activity." },
                    "from": { "type": "string", "description": "Earliest started_at (RFC 3339 or epoch seconds), inclusive." },
                    "to": { "type": "string", "description": "Latest started_at (RFC 3339 or epoch seconds), exclusive." },
                    "utc_offset_minutes": utc_offset_prop(),
                    "limit": { "type": "integer", "description": "Max results, 1-200. Default 50.", "default": 50 },
                    "offset": { "type": "integer", "description": "Skip this many results (paging). Default 0.", "default": 0 },
                }),
                &[],
            ),
            true,
            false,
        ),
        tool(
            "list_family_caregivers",
            "List all caregivers in the family with their names, roles and emails.",
            schema(
                json!({ "utc_offset_minutes": utc_offset_prop() }),
                &[],
            ),
            true,
            false,
        ),
        tool(
            "get_event",
            "One log entry by id, with canonical values and display summaries.",
            schema(
                json!({ "event_id": { "type": "integer" }, "utc_offset_minutes": utc_offset_prop() }),
                &["event_id"],
            ),
            true,
            false,
        ),
        tool(
            "get_latest_event",
            "The most recent log of one kind for a child (null if none yet).",
            schema(
                json!({
                    "child_id": child_prop(),
                    "kind": { "type": "string" },
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["kind"],
            ),
            true,
            false,
        ),
        tool(
            "get_event_distribution",
            "Get the count of events by kind for a child. Useful for analytics and insights.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &[],
            ),
            true,
            false,
        ),
        tool(
            "get_timer_state",
            "Live sleep and nursing timers currently running for a child.",
            schema(json!({ "child_id": child_prop() }), &[]),
            true,
            false,
        ),
        tool(
            "create_child",
            "Add a child profile to the family.",
            schema(
                json!({
                    "name": { "type": "string", "description": "Child's name (max 40 characters)." },
                    "birth_date": { "type": "string", "description": "Birth date, YYYY-MM-DD." },
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["name", "birth_date"],
            ),
            false,
            false,
        ),
        tool(
            "update_child",
            "Change a child profile's name and/or birth date. Give at least one of name or birth_date.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "name": { "type": "string", "description": "New name (max 40 characters)." },
                    "birth_date": { "type": "string", "description": "New birth date, YYYY-MM-DD." },
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &[],
            ),
            false,
            false,
        ),
        tool(
            "log_sleep",
            "Log a completed sleep (nap or night). ended_at is required; for a live timer use start_sleep_timer.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "ended_at": { "type": "string", "description": "Wake-up time, RFC 3339 with offset or epoch seconds. Must be after started_at, at most 24 hours later." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "ended_at"],
            ),
            false,
            false,
        ),
        tool(
            "log_nursing",
            "Log a nursing session from its total minutes per side.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "left_minutes": { "type": "integer", "description": "Whole minutes on the left side (max 600)." },
                    "right_minutes": { "type": "integer", "description": "Whole minutes on the right side (max 600). Give at least one side." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at"],
            ),
            false,
            false,
        ),
        tool(
            "log_bottle",
            "Log a bottle feed.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "amount_ml": { "type": "number", "description": "Bottle amount in millilitres (greater than 0, at most 2000). Canonical metric units regardless of family unit preference." },
                    "subtype": { "type": "string", "enum": ["breast_milk", "formula", "mixed"], "description": "Optional milk type." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "amount_ml"],
            ),
            false,
            false,
        ),
        tool(
            "log_diaper",
            "Log a diaper change.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "subtype": { "type": "string", "enum": ["wet", "dirty", "both"] },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "subtype"],
            ),
            false,
            false,
        ),
        tool(
            "log_pumping",
            "Log a pumping session. Give an amount, a duration, or both.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "amount_ml": { "type": "number", "description": "Pumped amount in millilitres (at most 2000)." },
                    "duration_minutes": { "type": "integer", "description": "Session length in minutes (1-240)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at"],
            ),
            false,
            false,
        ),
        tool(
            "log_solids",
            "Log a solids meal.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "label": { "type": "string", "description": "What the child ate (max 120 characters)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "label"],
            ),
            false,
            false,
        ),
        tool(
            "log_growth",
            "Log growth measurements. Give at least one of weight, height or head.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "weight_g": { "type": "integer", "description": "Weight in grams (500-60000)." },
                    "height_mm": { "type": "integer", "description": "Height/length in millimetres (200-1500)." },
                    "head_mm": { "type": "integer", "description": "Head circumference in millimetres (200-700)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at"],
            ),
            false,
            false,
        ),
        tool(
            "log_medicine",
            "Log a medicine dose.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "label": { "type": "string", "description": "Medicine name (max 80 characters)." },
                    "dose": { "type": "string", "description": "Optional dose text, e.g. '2.5 ml' (max 80 characters)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "label"],
            ),
            false,
            false,
        ),
        tool(
            "log_vaccination",
            "Log a vaccination with name and optional notes.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "label": { "type": "string", "description": "Vaccine name, e.g. 'DTaP' (max 80 characters)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "label"],
            ),
            false,
            false,
        ),
        tool(
            "log_temperature",
            "Log a temperature reading in degrees Celsius.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "temperature_c": { "type": "number", "description": "Temperature in °C (30-45)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "temperature_c"],
            ),
            false,
            false,
        ),
        tool(
            "log_milestone",
            "Log a milestone.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "label": { "type": "string", "description": "Milestone title (max 100 characters)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "label"],
            ),
            false,
            false,
        ),
        tool(
            "log_activity",
            "Log an activity or milestone event for a child.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": started_prop(),
                    "label": { "type": "string", "description": "Activity description (max 120 characters)." },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["started_at", "label"],
            ),
            false,
            false,
        ),
        tool(
            "update_event",
            "Edit an existing log entry. Only the fields you pass change; the entry is re-validated as a whole. The kind cannot change.",
            schema(
                json!({
                    "event_id": { "type": "integer" },
                    "started_at": started_prop(),
                    "ended_at": { "type": "string", "description": "Wake-up time for sleep. Pass null implicitly by omitting only for open sleep timers." },
                    "amount_ml": { "type": "number" },
                    "duration_minutes": { "type": "integer" },
                    "left_minutes": { "type": "integer" },
                    "right_minutes": { "type": "integer" },
                    "label": { "type": "string" },
                    "subtype": { "type": "string" },
                    "dose": { "type": "string" },
                    "weight_g": { "type": "integer" },
                    "height_mm": { "type": "integer" },
                    "head_mm": { "type": "integer" },
                    "temperature_c": { "type": "number" },
                    "note": note_prop(),
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &["event_id"],
            ),
            false,
            false,
        ),
        tool(
            "delete_event",
            "Delete one log entry permanently. Optionally filter by kind and/or child_id to delete multiple matching events.",
            schema(
                json!({
                    "event_id": { "type": "integer" },
                    "kind": { "type": "string" },
                    "child_id": { "type": "integer" },
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &[]
            ),
            false,
            true,
        ),
        tool(
            "start_sleep_timer",
            "Start the shared sleep timer for a child (idempotent: returns the already-running timer).",
            schema(
                json!({
                    "child_id": child_prop(),
                    "started_at": { "type": "string", "description": "Optional start time (RFC 3339 or epoch seconds). Defaults to now." },
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &[],
            ),
            false,
            false,
        ),
        tool(
            "wake_sleep_timer",
            "End the running sleep timer and save the sleep.",
            schema(json!({ "child_id": child_prop() }), &[]),
            false,
            false,
        ),
        tool(
            "start_nursing_timer",
            "Start the shared nursing timer (idempotent). Optionally name the side being nursed first.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "side": { "type": "string", "enum": ["left", "right"], "description": "Initially active side; omit to start paused." },
                    "started_at": { "type": "string", "description": "Optional start time. Defaults to now." },
                    "utc_offset_minutes": utc_offset_prop(),
                }),
                &[],
            ),
            false,
            false,
        ),
        tool(
            "switch_nursing_side",
            "Tap a side on the running nursing timer: switches to it, or pauses if it is already active.",
            schema(
                json!({
                    "child_id": child_prop(),
                    "side": { "type": "string", "enum": ["left", "right"] },
                }),
                &["side"],
            ),
            false,
            false,
        ),
        tool(
            "finish_nursing_timer",
            "Save the running nursing timer as a nursing log and clear the timer.",
            schema(
                json!({ "child_id": child_prop(), "note": note_prop() }),
                &[],
            ),
            false,
            false,
        ),
        tool(
            "discard_nursing_timer",
            "Discard the running nursing timer without saving.",
            schema(json!({ "child_id": child_prop() }), &[]),
            false,
            false,
        ),
        tool(
            "update_user_name",
            "Change the signed-in caregiver's display name.",
            schema(json!({ "name": { "type": "string", "maxLength": 60 } }), &["name"]),
            false,
            false,
        ),
        tool(
            "update_family_name",
            "Change the family name.",
            schema(json!({ "name": { "type": "string", "maxLength": 60 } }), &["name"]),
            false,
            false,
        ),
        tool(
            "update_units",
            "Set the family's unit system: imperial (oz/lb/in/°F) or metric (ml/kg/cm/°C). Stored values stay canonical metric.",
            schema(
                json!({ "units": { "type": "string", "enum": ["imperial", "metric"] } }),
                &["units"],
            ),
            false,
            false,
        ),
        tool(
            "update_tracked_kinds",
            "Replace the family's tracked log kinds. Kinds: sleep, nursing, bottle, diaper, pumping, solids, growth, medicine, vaccination, temperature, milestone. Turning sleep or nursing off cancels running timers; existing logs are kept.",
            schema(
                json!({
                    "kinds": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "The full new list of tracked kinds (may be empty).",
                    }
                }),
                &["kinds"],
            ),
            false,
            false,
        ),
    ]
}

// ---------------------------------------------------------------------------
// Argument helpers
// ---------------------------------------------------------------------------

struct Args<'a> {
    map: &'a Map<String, Value>,
}

impl<'a> Args<'a> {
    fn present(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    fn is_null(&self, key: &str) -> bool {
        self.map.get(key).is_some_and(Value::is_null)
    }

    fn string(&self, key: &str) -> Result<Option<String>, String> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(format!("{key} must be a string.")),
        }
    }

    fn required_string(&self, key: &str) -> Result<String, String> {
        self.string(key)?
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("{key} is required."))
    }

    fn number(&self, key: &str) -> Result<Option<f64>, String> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(number)) => number
                .as_f64()
                .filter(|value| value.is_finite())
                .map(Some)
                .ok_or_else(|| format!("{key} must be a number.")),
            Some(Value::String(text)) => text
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(Some)
                .ok_or_else(|| format!("{key} must be a number.")),
            Some(_) => Err(format!("{key} must be a number.")),
        }
    }

    fn integer(&self, key: &str) -> Result<Option<i64>, String> {
        self.number(key).map(|value| value.map(|v| v.round() as i64))
    }

    fn required_integer(&self, key: &str) -> Result<i64, String> {
        self.integer(key)?
            .ok_or_else(|| format!("{key} is required."))
    }

    /// Minutes east of UTC as supplied by the caller (e.g. -300 US Eastern).
    fn utc_offset_east(&self) -> Result<i64, String> {
        let value = self.integer("utc_offset_minutes")?.unwrap_or(0);
        if !(-840..=840).contains(&value) {
            return Err("utc_offset_minutes must be between -840 and 840.".to_string());
        }
        Ok(value)
    }
}

fn parse_time_value(value: &Value, utc_offset_east: i64) -> Result<i64, String> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|v| v.round() as i64))
            .ok_or_else(|| "Invalid timestamp.".to_string()),
        Value::String(text) => {
            let text = text.trim();
            if let Ok(epoch) = text.parse::<i64>() {
                return Ok(epoch);
            }
            if let Ok(parsed) = DateTime::parse_from_rfc3339(text) {
                return Ok(parsed.timestamp());
            }
            for format in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S"] {
                if let Ok(naive) = NaiveDateTime::parse_from_str(text, format) {
                    return Ok(naive.and_utc().timestamp() - utc_offset_east * 60);
                }
            }
            Err(format!("Invalid time: {text:?}. Use RFC 3339 with an offset."))
        }
        _ => Err("Invalid timestamp.".to_string()),
    }
}

fn time_arg(
    args: &Args<'_>,
    key: &str,
    utc_offset_east: i64,
) -> Result<Option<i64>, String> {
    match args.map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(parse_time_value(value, utc_offset_east)?)),
    }
}

fn rfc3339_utc(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

fn clean_label(raw: Option<&str>, name: &str, max: usize) -> Result<Option<String>, String> {
    let Some(text) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() > max {
        return Err(format!("{name} must be {max} characters or fewer."));
    }
    Ok(Some(compact))
}

fn clean_note(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(text) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > 500 {
        return Err("Note must be 500 characters or fewer.".to_string());
    }
    Ok(Some(text.to_string()))
}

fn tracker_off(kind: &str) -> String {
    format!(
        "{} tracking is turned off. Turn it on with update_tracked_kinds to log one.",
        kind
    )
}

// ---------------------------------------------------------------------------
// Serialization
// ---------------------------------------------------------------------------

fn child_json(child: &Child, js_offset: i32, now: i64) -> Value {
    let today = local_date(now, js_offset);
    json!({
        "id": child.id,
        "name": child.name,
        "birth_date": child.birth_date,
        "age_days": age_days(&child.birth_date, today),
        "age_label": domain::age_label(&child.birth_date, today),
        "sleep_goal_day_minutes": child.sleep_goal_day_minutes,
        "sleep_goal_night_minutes": child.sleep_goal_night_minutes,
        "wake_window_override_minutes": child.wake_window_override_minutes,
    })
}

fn event_json(event: &Event, user: &CurrentUser, js_offset: i32, now: i64) -> Value {
    let metric = user.is_metric();
    let view = domain::event_view(event, js_offset, now, metric, None, None);
    let opt_text = |value: Option<i64>, f: &dyn Fn(i64) -> String| value.map(f);
    json!({
        "id": event.id,
        "kind": event.kind,
        "child_id": event.child_id,
        "started_at": rfc3339_utc(event.started_at),
        "started_at_local": local_dt(event.started_at, js_offset).to_rfc3339(),
        "ended_at": event.ended_at.map(rfc3339_utc),
        "ended_at_local": event.ended_at.map(|end| local_dt(end, js_offset).to_rfc3339()),
        "duration_seconds": event.ended_at.map(|end| (end - event.started_at).max(0)),
        "amount_ml": event.amount_ml,
        "amount_display": opt_text(event.amount_ml, &|ml| domain::volume_ml_text(ml, metric)),
        "duration_minutes": event.duration_minutes,
        "left_minutes": event.left_minutes,
        "right_minutes": event.right_minutes,
        "subtype": event.subtype,
        "label": event.label,
        "dose": event.dose,
        "note": event.note,
        "weight_g": event.weight_g,
        "weight_display": opt_text(event.weight_g, &|g| domain::weight_text(g, metric)),
        "height_mm": event.height_mm,
        "height_display": opt_text(event.height_mm, &|mm| domain::length_text(mm, metric)),
        "head_mm": event.head_mm,
        "head_display": opt_text(event.head_mm, &|mm| domain::length_text(mm, metric)),
        "temperature_c": event.temperature_c,
        "temperature_display": event.temperature_c.map(|c| domain::temperature_text(c, metric)),
        "title": view.title,
        "summary": view.summary,
        "when": view.when_label,
        "created_by": event.created_by_name,
        "created_at": rfc3339_utc(event.created_at),
    })
}

fn profile_json(user: &CurrentUser) -> Value {
    json!({
        "user": { "id": user.id, "name": user.name, "email": user.email },
        "family": {
            "id": user.family_id,
            "name": user.family_name,
            "units": user.units,
            "tracked_kinds": user.tracked_kinds,
        },
    })
}

fn event_text(event: &Event, user: &CurrentUser, js_offset: i32, now: i64) -> String {
    let view = domain::event_view(event, js_offset, now, user.is_metric(), None, None);
    format!("{}: {} ({})", view.title, view.summary, view.when_label)
}

async fn reload_user(db: &Db, user: &CurrentUser) -> Result<CurrentUser, String> {
    let conn = db.conn().map_err(|_| "database unavailable".to_string())?;
    auth::load_user_by_id_conn(&conn, user.id)
        .await?
        .ok_or_else(|| "User no longer exists.".to_string())
}

async fn resolve_child(
    conn: &Connection,
    user: &CurrentUser,
    args: &Args<'_>,
) -> Result<Child, String> {
    if let Some(child_id) = args.integer("child_id")? {
        return db::get_accessible_child(conn, user.family_id, user.id, &user.role, child_id)
            .await
            .map_err(|_| "database error".to_string())?
            .ok_or_else(|| format!("Child {child_id} not found in this family."));
    }
    let children = db::list_accessible_children(conn, user.family_id, user.id, &user.role)
        .await
        .map_err(|_| "database error".to_string())?;
    match children.len() {
        0 => Err("This family has no child profiles yet. Use create_child first.".to_string()),
        1 => Ok(children.into_iter().next().unwrap()),
        _ => {
            let listing = children
                .iter()
                .map(|child| format!("{}={}", child.id, child.name))
                .collect::<Vec<_>>()
                .join(", ");
            Err(format!(
                "child_id is required (family has more than one child): {listing}."
            ))
        }
    }
}

fn birth_earliest(child: &Child, utc_offset_east: i64) -> Result<i64, String> {
    let date = parse_date(&child.birth_date)
        .ok_or_else(|| "Child birth date is invalid.".to_string())?;
    Ok(day_bounds(date, -(utc_offset_east as i32)).0)
}

// ---------------------------------------------------------------------------
// Event validation (mirrors src/web/events.rs build_event, canonical units)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct EventInput {
    kind: String,
    started_at: i64,
    ended_at: Option<i64>,
    amount_ml: Option<i64>,
    duration_minutes: Option<i64>,
    left_minutes: Option<i64>,
    right_minutes: Option<i64>,
    label: Option<String>,
    subtype: Option<String>,
    dose: Option<String>,
    note: Option<String>,
    weight_g: Option<i64>,
    height_mm: Option<i64>,
    head_mm: Option<i64>,
    temperature_c: Option<f64>,
}

fn build_validated(
    input: EventInput,
    user: &CurrentUser,
    child: &Child,
    now: i64,
    utc_offset_east: i64,
    require_sleep_end: bool,
) -> Result<NewEvent, String> {
    let earliest = birth_earliest(child, utc_offset_east)?;
    let kind = input.kind.as_str();
    let mut out = NewEvent {
        family_id: user.family_id,
        child_id: child.id,
        kind: kind.to_string(),
        created_by: user.id,
        created_at: now,
        ..Default::default()
    };
    let check_at = |at: i64| -> Result<(), String> {
        if at < earliest {
            return Err("Time cannot be before the birth date.".to_string());
        }
        if at > now + 300 {
            return Err("Time cannot be in the future.".to_string());
        }
        Ok(())
    };
    match kind {
        "sleep" => {
            check_at(input.started_at)?;
            match input.ended_at {
                Some(end) => {
                    if end > now + 300 {
                        return Err("Wake-up time cannot be in the future.".to_string());
                    }
                    if end <= input.started_at {
                        return Err("Wake-up time must be after the sleep start time.".to_string());
                    }
                    if end - input.started_at > 24 * 3600 {
                        return Err(
                            "A sleep longer than 24 hours looks wrong. Check the times.".to_string(),
                        );
                    }
                }
                None if require_sleep_end => {
                    return Err("ended_at is required for a completed sleep.".to_string())
                }
                None => {}
            }
            out.started_at = input.started_at;
            out.ended_at = input.ended_at;
        }
        "nursing" => {
            check_at(input.started_at)?;
            let left = input.left_minutes.unwrap_or(0);
            let right = input.right_minutes.unwrap_or(0);
            if left < 0 || right < 0 {
                return Err("Nursing minutes cannot be negative.".to_string());
            }
            if left <= 0 && right <= 0 {
                return Err("Add left or right minutes.".to_string());
            }
            if left > 600 || right > 600 {
                return Err("Nursing time must be 600 minutes or less per side.".to_string());
            }
            let ended_at = input.started_at + (left + right) * 60;
            if ended_at > now + 300 {
                return Err("Nursing end time cannot be in the future.".to_string());
            }
            out.started_at = input.started_at;
            out.ended_at = Some(ended_at);
            out.left_minutes = Some(left);
            out.right_minutes = Some(right);
        }
        "bottle" => {
            check_at(input.started_at)?;
            let amount = input
                .amount_ml
                .ok_or_else(|| "amount_ml is required.".to_string())?;
            if amount <= 0 {
                return Err("Enter an amount greater than zero.".to_string());
            }
            if amount > 2000 {
                return Err("That bottle amount looks too large. Check the amount.".to_string());
            }
            let subtype = match input.subtype.as_deref() {
                Some("breast_milk") => Some("breast_milk".to_string()),
                Some("formula") => Some("formula".to_string()),
                Some("mixed") => Some("mixed".to_string()),
                None => None,
                Some(_) => return Err("subtype must be breast_milk, formula or mixed.".to_string()),
            };
            out.started_at = input.started_at;
            out.amount_ml = Some(amount);
            out.subtype = subtype;
        }
        "diaper" => {
            check_at(input.started_at)?;
            let subtype = match input.subtype.as_deref() {
                Some("wet") => "wet",
                Some("dirty") => "dirty",
                Some("both") => "both",
                _ => return Err("subtype must be wet, dirty, or both.".to_string()),
            };
            out.started_at = input.started_at;
            out.subtype = Some(subtype.to_string());
        }
        "pumping" => {
            check_at(input.started_at)?;
            if input.amount_ml.is_none() && input.duration_minutes.is_none() {
                return Err("Add an amount or a duration.".to_string());
            }
            if let Some(amount) = input.amount_ml {
                if amount <= 0 {
                    return Err("Enter an amount greater than zero.".to_string());
                }
                if amount > 2000 {
                    return Err("That pumping amount looks too large. Check the amount.".to_string());
                }
                out.amount_ml = Some(amount);
            }
            if let Some(duration) = input.duration_minutes {
                if duration == 0 || duration > 240 {
                    return Err("Pumping duration must be between 1 and 240 minutes.".to_string());
                }
                out.duration_minutes = Some(duration);
            }
            out.started_at = input.started_at;
        }
        "solids" => {
            check_at(input.started_at)?;
            out.started_at = input.started_at;
            out.label = Some(
                clean_label(input.label.as_deref(), "Foods", 120)?
                    .ok_or_else(|| "label (what your child ate) is required.".to_string())?,
            );
        }
        "growth" => {
            check_at(input.started_at)?;
            if input.weight_g.is_none() && input.height_mm.is_none() && input.head_mm.is_none() {
                return Err("Add at least one measurement.".to_string());
            }
            if let Some(grams) = input.weight_g {
                if !(500..=60_000).contains(&grams) {
                    return Err("Weight must be between 500 and 60000 grams.".to_string());
                }
                out.weight_g = Some(grams);
            }
            if let Some(mm) = input.height_mm {
                if !(200..=1500).contains(&mm) {
                    return Err("Height must be between 200 and 1500 millimetres.".to_string());
                }
                out.height_mm = Some(mm);
            }
            if let Some(mm) = input.head_mm {
                if !(200..=700).contains(&mm) {
                    return Err("Head measurement must be between 200 and 700 millimetres.".to_string());
                }
                out.head_mm = Some(mm);
            }
            out.started_at = input.started_at;
        }
        "medicine" => {
            check_at(input.started_at)?;
            out.started_at = input.started_at;
            out.label = Some(
                clean_label(input.label.as_deref(), "Medicine name", 80)?
                    .ok_or_else(|| "label (medicine name) is required.".to_string())?,
            );
            out.dose = clean_label(input.dose.as_deref(), "Dose", 80)?;
        }
        "vaccination" => {
            check_at(input.started_at)?;
            out.started_at = input.started_at;
            out.label = Some(
                clean_label(input.label.as_deref(), "Vaccine name", 80)?
                    .ok_or_else(|| "label (vaccine name) is required.".to_string())?,
            );
        }
        "temperature" => {
            check_at(input.started_at)?;
            let value = input
                .temperature_c
                .ok_or_else(|| "temperature_c is required.".to_string())?;
            if !(30.0..=45.0).contains(&value) {
                return Err("Temperature must be between 30 and 45 °C.".to_string());
            }
            out.started_at = input.started_at;
            out.temperature_c = Some(value);
        }
        "milestone" => {
            check_at(input.started_at)?;
            out.started_at = input.started_at;
            out.label = Some(
                clean_label(input.label.as_deref(), "Milestone", 100)?
                    .ok_or_else(|| "label (milestone title) is required.".to_string())?,
            );
        }
        "activity" => {
            check_at(input.started_at)?;
            out.started_at = input.started_at;
            out.label = clean_label(input.label.as_deref(), "Activity", 120)?;
            let subtype = input
                .subtype
                .as_deref()
                .unwrap_or("")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ' ' || *c == '-')
                .collect::<String>()
                .trim()
                .to_string();
            if !subtype.is_empty() {
                out.subtype = Some(subtype);
            }
        }
        _ => return Err("Unknown log type.".to_string()),
    }
    out.note = clean_note(input.note.as_deref())?;
    Ok(out)
}

fn input_from_args(args: &Args<'_>, kind: &str, utc_offset_east: i64) -> Result<EventInput, String> {
    let started_at = time_arg(args, "started_at", utc_offset_east)?
        .ok_or_else(|| "started_at is required.".to_string())?;
    Ok(EventInput {
        kind: kind.to_string(),
        started_at,
        ended_at: time_arg(args, "ended_at", utc_offset_east)?,
        amount_ml: args.integer("amount_ml")?,
        duration_minutes: args.integer("duration_minutes")?,
        left_minutes: args.integer("left_minutes")?,
        right_minutes: args.integer("right_minutes")?,
        label: args.string("label")?,
        subtype: args.string("subtype")?,
        dose: args.string("dose")?,
        note: args.string("note")?,
        weight_g: args.integer("weight_g")?,
        height_mm: args.integer("height_mm")?,
        head_mm: args.integer("head_mm")?,
        temperature_c: args.number("temperature_c")?,
    })
}

fn input_from_event(event: &Event) -> EventInput {
    EventInput {
        kind: event.kind.clone(),
        started_at: event.started_at,
        ended_at: event.ended_at,
        amount_ml: event.amount_ml,
        duration_minutes: event.duration_minutes,
        left_minutes: event.left_minutes,
        right_minutes: event.right_minutes,
        label: event.label.clone(),
        subtype: event.subtype.clone(),
        dose: event.dose.clone(),
        note: event.note.clone(),
        weight_g: event.weight_g,
        height_mm: event.height_mm,
        head_mm: event.head_mm,
        temperature_c: event.temperature_c,
    }
}

// ---------------------------------------------------------------------------
// Timers
// ---------------------------------------------------------------------------

async fn timer_state_json(
    conn: &Connection,
    user: &CurrentUser,
    child: &Child,
) -> Result<Value, String> {
    let now = auth::now_ts();
    let sleep = if user.tracks("sleep") {
        match db::active_sleep(conn, user.family_id, child.id)
            .await
            .map_err(|_| "database error".to_string())?
        {
            Some(event) => json!({
                "event_id": event.id,
                "started_at": rfc3339_utc(event.started_at),
                "elapsed_seconds": (now - event.started_at).max(0),
                "started_by": event.created_by_name,
            }),
            None => Value::Null,
        }
    } else {
        Value::Null
    };
    let nursing = if user.tracks("nursing") {
        match db::active_nursing(conn, user.family_id, child.id)
            .await
            .map_err(|_| "database error".to_string())?
        {
            Some(session) => json!({
                "started_at": rfc3339_utc(session.started_at),
                "left_seconds": session.left_seconds.max(0),
                "right_seconds": session.right_seconds.max(0),
                "active_side": session.active_side,
                "side_since": session.side_since.map(rfc3339_utc),
                "started_by": session.created_by_name,
            }),
            None => Value::Null,
        }
    } else {
        Value::Null
    };
    Ok(json!({
        "child_id": child.id,
        "child_name": child.name,
        "server_now": rfc3339_utc(now),
        "sleep": sleep,
        "nursing": nursing,
    }))
}

// ---------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------

pub async fn call_tool(
    db: &Db,
    user: &CurrentUser,
    name: &str,
    arguments: Value,
) -> Result<(String, Value), String> {
    let empty = json!({});
    let arguments = if arguments.is_null() { &empty } else { &arguments };
    let Some(map) = arguments.as_object() else {
        return Err("Tool arguments must be an object.".to_string());
    };
    let args = Args { map };
    let now = auth::now_ts();
    let utc_off = args.utc_offset_east()?;
    let js_off = -(utc_off as i32);
    let conn = db.conn().map_err(|_| "database unavailable".to_string())?;

    match name {
        // --- profile -----------------------------------------------------
        "get_family_profile" => Ok((
            format!(
                "{} · {} · units: {}",
                user.name, user.family_name, user.units
            ),
            profile_json(user),
        )),

        "list_family_caregivers" => {
            let members = db::list_members(&conn, user.family_id)
                .await
                .map_err(|_| "database error".to_string())?;
            Ok((
                if members.is_empty() {
                    "This family has no caregivers yet.".to_string()
                } else {
                    format!("Family has {} caregivers.", members.len())
                },
                json!({
                    "caregivers": members.iter().map(|m| {
                        json!({
                            "id": m.id,
                            "name": m.name,
                            "role": m.role,
                            "role_label": crate::auth::role_label(&m.role),
                            "email": m.email,
                        })
                    }).collect::<Vec<_>>(),
                }),
            ))
        },

        // --- children ----------------------------------------------------
        "list_children" => {
            let children = db::list_accessible_children(&conn, user.family_id, user.id, &user.role)
                .await
                .map_err(|_| "database error".to_string())?;
            let text = if children.is_empty() {
                "This family has no child profiles yet.".to_string()
            } else {
                children
                    .iter()
                    .map(|c| {
                        format!(
                            "{} (id {}, born {}, {})",
                            c.name,
                            c.id,
                            c.birth_date,
                            domain::age_label(&c.birth_date, local_date(now, js_off))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            Ok((
                text,
                json!({
                    "children": children.iter().map(|c| child_json(c, js_off, now)).collect::<Vec<_>>()
                }),
            ))
        }
        "get_child" => {
            let child = resolve_child(&conn, user, &args).await?;
            Ok((
                format!(
                    "{} (id {}, born {}, {})",
                    child.name,
                    child.id,
                    child.birth_date,
                    domain::age_label(&child.birth_date, local_date(now, js_off))
                ),
                child_json(&child, js_off, now),
            ))
        }
        "create_child" => {
            let raw_name = args.required_string("name")?;
            let name = raw_name.split_whitespace().collect::<Vec<_>>().join(" ");
            if name.is_empty() {
                return Err("Enter your child's name.".to_string());
            }
            if name.chars().count() > 40 {
                return Err("Name must be 40 characters or fewer.".to_string());
            }
            let birth_raw = args.required_string("birth_date")?;
            let today = local_date(now, js_off);
            let Some(date) = parse_date(&birth_raw) else {
                return Err("birth_date must be YYYY-MM-DD.".to_string());
            };
            if date > today {
                return Err("Birth date cannot be in the future.".to_string());
            }
            let floor = chrono::NaiveDate::from_ymd_opt(1990, 1, 1).unwrap();
            if date < floor {
                return Err("Birth date looks wrong.".to_string());
            }
            let child_id = db::create_child(&conn, user.family_id, &name, &birth_raw, now)
                .await
                .map_err(|_| "database error".to_string())?;
            let child = db::get_accessible_child(&conn, user.family_id, user.id, &user.role, child_id)
                .await
                .map_err(|_| "database error".to_string())?
                .ok_or_else(|| "Could not load the new child.".to_string())?;
            Ok((
                format!("Added child {} (id {}).", child.name, child.id),
                child_json(&child, js_off, now),
            ))
        }
        "update_child" => {
            let child = resolve_child(&conn, user, &args).await?;
            let name = match args.string("name")? {
                Some(raw) => {
                    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                    if name.is_empty() {
                        return Err("Enter your child's name.".to_string());
                    }
                    if name.chars().count() > 40 {
                        return Err("Name must be 40 characters or fewer.".to_string());
                    }
                    Some(name)
                }
                None => None,
            };
            let birth_date = match args.string("birth_date")? {
                Some(raw) => {
                    let today = local_date(now, js_off);
                    let Some(date) = parse_date(&raw) else {
                        return Err("birth_date must be YYYY-MM-DD.".to_string());
                    };
                    if date > today {
                        return Err("Birth date cannot be in the future.".to_string());
                    }
                    let floor = chrono::NaiveDate::from_ymd_opt(1990, 1, 1).unwrap();
                    if date < floor {
                        return Err("Birth date looks wrong.".to_string());
                    }
                    Some(date.format("%Y-%m-%d").to_string())
                }
                None => None,
            };
            if name.is_none() && birth_date.is_none() {
                return Err("Give at least one of name or birth_date to change.".to_string());
            }
            let new_name = name.unwrap_or_else(|| child.name.clone());
            let new_birth = birth_date.unwrap_or_else(|| child.birth_date.clone());
            let changed = db::update_child(&conn, user.family_id, child.id, &new_name, &new_birth)
                .await
                .map_err(|_| "database error".to_string())?;
            if !changed {
                return Err(format!("Child {} not found.", child.id));
            }
            let updated = db::get_accessible_child(&conn, user.family_id, user.id, &user.role, child.id)
                .await
                .map_err(|_| "database error".to_string())?
                .ok_or_else(|| format!("Child {} not found.", child.id))?;
            Ok((
                format!("Updated child {} (id {}).", updated.name, updated.id),
                child_json(&updated, js_off, now),
            ))
        }

        // --- dashboard / reports / insights ------------------------------
        "get_dashboard" => {
            let child = resolve_child(&conn, user, &args).await?;
            let view = build_home_view(&conn, user, &child, js_off, now)
                .await
                .map_err(|_| "database error".to_string())?;
            let sweetspot_text = if user.tracks("sleep") {
                format!("SweetSpot: {} — {}.", view.sweetspot.headline, view.sweetspot.subline)
            } else {
                "SweetSpot is off because sleep tracking is turned off.".to_string()
            };
            let text = format!(
                "{} today: sleep {}, feeds {}, diapers {}, pumping {}. {} Recent: {}.",
                child.name,
                view.today.sleep,
                view.today.feeds,
                view.today.diapers,
                view.today.pumping,
                sweetspot_text,
                view.recent
                    .iter()
                    .map(|r| format!("{} {}", r.title, r.summary))
                    .collect::<Vec<_>>()
                    .join("; ")
            );
            Ok((text, serde_json::to_value(&view).unwrap_or_else(|_| json!({}))))
        }
        "get_sweetspot_prediction" => {
            if !user.tracks("sleep") {
                return Err(
                    "Sleep tracking is turned off. Turn it on with update_tracked_kinds to see a prediction."
                        .to_string(),
                );
            }
            let child = resolve_child(&conn, user, &args).await?;
            let active = db::active_sleep(&conn, user.family_id, child.id)
                .await
                .map_err(|_| "database error".to_string())?;
            let recent_sleeps = db::recent_sleeps(&conn, user.family_id, child.id, now - 14 * 86400)
                .await
                .map_err(|_| "database error".to_string())?;
            let today = local_date(now, js_off);
            let days = age_days(&child.birth_date, today);
            let spot = domain::sweetspot_with_window(
                days,
                &recent_sleeps,
                active.as_ref(),
                now,
                js_off,
                child.wake_window_override_minutes,
            );
            let mut value = serde_json::to_value(&spot).unwrap_or_else(|_| json!({}));
            if let Some(obj) = value.as_object_mut() {
                obj.insert("child_id".into(), json!(child.id));
                obj.insert("child_name".into(), json!(child.name));
                obj.insert("age_days".into(), json!(days));
                obj.insert("age_label".into(), json!(domain::age_label(&child.birth_date, today)));
            }
            let text = format!(
                "{}: {} {} {}",
                child.name, spot.headline, spot.subline, spot.detail
            );
            Ok((text, value))
        }
        "get_day_report" => {
            let child = resolve_child(&conn, user, &args).await?;
            let date_raw = args.required_string("date")?;
            let Some(date) = parse_date(&date_raw) else {
                return Err("date must be YYYY-MM-DD.".to_string());
            };
            let view = build_reports_view(&conn, user, &child, date, js_off, now)
                .await
                .map_err(|_| "database error".to_string())?;
            let text = format!(
                "{} on {}: sleep {}, feeds {}, diapers {}, pumping {}. {} logs.",
                child.name,
                view.date_label,
                view.summary.sleep,
                view.summary.feeds,
                view.summary.diapers,
                view.summary.pumping,
                view.logs.len()
            );
            Ok((text, serde_json::to_value(&view).unwrap_or_else(|_| json!({}))))
        }
        "get_insights" => {
            let child = resolve_child(&conn, user, &args).await?;
            let view = build_insights_view(&conn, user, &child, js_off, now)
                .await
                .map_err(|_| "database error".to_string())?;
            let cards = view
                .cards
                .iter()
                .map(|c| format!("{} {} ({})", c.label, c.value, c.hint))
                .collect::<Vec<_>>()
                .join("; ");
            let text = format!(
                "{} ({}): {}. Guidance: {} Sleep: {} Feeding: {} Play: {}",
                child.name,
                view.age_label,
                cards,
                view.guidance.title,
                view.guidance.sleep,
                view.guidance.feeding,
                view.guidance.play
            );
            Ok((text, serde_json::to_value(&view).unwrap_or_else(|_| json!({}))))
        }

        // --- events: read -------------------------------------------------
        "get_event_distribution" => {
            let child = resolve_child(&conn, user, &args).await?;
            args.utc_offset_east()?;
            let conn = db.conn().map_err(|_| "database unavailable".to_string())?;
            let events = db::events_for_child(&conn, user.family_id, child.id)
                .await
                .map_err(|_| "database error".to_string())?;
            let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for event in &events {
                let count = counts.entry(event.kind.clone()).or_insert(0);
                *count += 1;
            }
            let total: usize = counts.values().sum();
            let text = if total == 0 {
                "No events logged for this child yet.".to_string()
            } else {
                format!(
                    "Total events: {}. Distribution: {}",
                    total,
                    counts
                        .iter()
                        .map(|(kind, count)| format!("{} {} ({}%)", kind, count, (*count as f64 / total as f64 * 100.0).round()))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let structured = json!({
                "child_id": child.id,
                "total_events": total,
                "distribution": counts,
            });
            Ok((text, structured))
        }
        "list_events" => {
            let child = resolve_child(&conn, user, &args).await?;
            let kind = args.string("kind")?;
            if let Some(kind) = kind.as_deref() {
                if !matches!(
                    kind,
                    "sleep"
                        | "nursing"
                        | "bottle"
                        | "diaper"
                        | "pumping"
                        | "solids"
                        | "growth"
                        | "medicine"
                        | "vaccination"
                        | "temperature"
                        | "milestone"
                        | "activity"
                ) {
                    return Err(format!("Unknown kind: {kind}."));
                }
                if kind != "activity" && !user.tracks(kind) {
                    return Err(tracker_off(kind));
                }
            }
            let from = time_arg(&args, "from", utc_off)?;
            let to = time_arg(&args, "to", utc_off)?;
            let limit = args.integer("limit")?.unwrap_or(50).clamp(1, 200);
            let offset = args.integer("offset")?.unwrap_or(0).max(0);
            let allowed_kinds = if kind.is_none() {
                Some(visible_event_kinds(user))
            } else {
                None
            };
            let events = db::list_events_filtered(
                &conn,
                user.family_id,
                child.id,
                kind.as_deref(),
                allowed_kinds.as_deref(),
                from,
                to,
                limit,
                offset,
            )
            .await
            .map_err(|_| "database error".to_string())?;
            let text = if events.is_empty() {
                format!("No logs found for {}.", child.name)
            } else {
                events
                    .iter()
                    .map(|e| format!("#{} {}", e.id, event_text(e, user, js_off, now)))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Ok((
                text,
                json!({
                    "child_id": child.id,
                    "events": events.iter().map(|e| event_json(e, user, js_off, now)).collect::<Vec<_>>(),
                }),
            ))
        }
        "get_event" => {
            let event_id = args.required_integer("event_id")?;
            let event = db::get_event(&conn, user.family_id, event_id)
                .await
                .map_err(|_| "database error".to_string())?
                .ok_or_else(|| format!("Log entry {event_id} not found."))?;
            match db::user_can_access_child(&conn, user.family_id, user.id, &user.role, event.child_id).await {
                Ok(true) => {}
                Ok(false) => return Err(format!("Log entry {event_id} not found.")),
                Err(_) => return Err("database error".to_string()),
            }
            if event.kind != "activity" && !user.tracks(&event.kind) {
                return Err(tracker_off(&event.kind));
            }
            Ok((
                event_text(&event, user, js_off, now),
                event_json(&event, user, js_off, now),
            ))
        }
        "get_latest_event" => {
            let child = resolve_child(&conn, user, &args).await?;
            let kind = args.required_string("kind")?;
            if !matches!(
                kind.as_str(),
                "sleep"
                    | "nursing"
                    | "bottle"
                    | "diaper"
                    | "pumping"
                    | "solids"
                    | "growth"
                    | "medicine"
                    | "vaccination"
                    | "temperature"
                    | "milestone"
                    | "activity"
            ) {
                return Err(format!("Unknown kind: {kind}."));
            }
            if kind != "activity" && !user.tracks(&kind) {
                return Err(tracker_off(&kind));
            }
            let event = db::latest_by_kind(&conn, user.family_id, child.id, &kind)
                .await
                .map_err(|_| "database error".to_string())?;
            match event {
                Some(event) => Ok((
                    event_text(&event, user, js_off, now),
                    json!({ "event": event_json(&event, user, js_off, now) }),
                )),
                None => Ok((
                    format!("No {kind} logged for {} yet.", child.name),
                    json!({ "event": null }),
                )),
            }
        }

        // --- events: write ------------------------------------------------
        "log_sleep" | "log_nursing" | "log_bottle" | "log_diaper" | "log_pumping"
        | "log_solids" | "log_growth" | "log_medicine" | "log_vaccination" | "log_temperature"
        | "log_milestone" | "log_activity" => {
            let kind = name.strip_prefix("log_").unwrap();
            if !user.tracks(kind) {
                return Err(tracker_off(kind));
            }
            let child = resolve_child(&conn, user, &args).await?;
            let input = input_from_args(&args, kind, utc_off)?;
            let new_event =
                build_validated(input, user, &child, now, utc_off, kind == "sleep")?;
            let event_id = db::insert_event(&conn, &new_event)
                .await
                .map_err(|_| "database error".to_string())?;
            let event = db::get_event(&conn, user.family_id, event_id)
                .await
                .map_err(|_| "database error".to_string())?
                .ok_or_else(|| "Could not load the saved entry.".to_string())?;
            push::enqueue_for_event(
                db,
                &event,
                &child.name,
                push::ACTION_CREATED,
                push::SOURCE_MCP,
                None,
                now,
            )
            .await;
            Ok((
                format!("Logged {}.", event_text(&event, user, js_off, now)),
                event_json(&event, user, js_off, now),
            ))
        }
        "update_event" => {
            let event_id = args.required_integer("event_id")?;
            let existing = db::get_event(&conn, user.family_id, event_id)
                .await
                .map_err(|_| "database error".to_string())?
                .ok_or_else(|| format!("Log entry {event_id} not found."))?;
            let child = db::get_accessible_child(&conn, user.family_id, user.id, &user.role, existing.child_id)
                .await
                .map_err(|_| "database error".to_string())?
                .ok_or_else(|| "That child profile no longer exists.".to_string())?;
            let mut input = input_from_event(&existing);
            if args.present("started_at") && !args.is_null("started_at") {
                input.started_at = time_arg(&args, "started_at", utc_off)?
                    .ok_or_else(|| "Invalid started_at.".to_string())?;
            }
            if args.present("ended_at") {
                input.ended_at = if args.is_null("ended_at") {
                    None
                } else {
                    time_arg(&args, "ended_at", utc_off)?
                };
            }
            for (key, apply) in [
                ("amount_ml", 0),
                ("duration_minutes", 1),
                ("left_minutes", 2),
                ("right_minutes", 3),
                ("weight_g", 4),
                ("height_mm", 5),
                ("head_mm", 6),
            ] {
                if args.present(key) {
                    let value = args.integer(key)?;
                    match apply {
                        0 => input.amount_ml = value,
                        1 => input.duration_minutes = value,
                        2 => input.left_minutes = value,
                        3 => input.right_minutes = value,
                        4 => input.weight_g = value,
                        5 => input.height_mm = value,
                        _ => input.head_mm = value,
                    }
                }
            }
            if args.present("temperature_c") {
                input.temperature_c = args.number("temperature_c")?;
            }
            for key in ["label", "subtype", "dose", "note"] {
                if args.present(key) {
                    let value = args.string(key)?;
                    match key {
                        "label" => input.label = value,
                        "subtype" => input.subtype = value,
                        "dose" => input.dose = value,
                        _ => input.note = value,
                    }
                }
            }
            let require_sleep_end = existing.ended_at.is_some();
            let new_event = build_validated(input, user, &child, now, utc_off, require_sleep_end)?;
            let changed = db::update_event(&conn, user.family_id, event_id, &new_event)
                .await
                .map_err(|_| "database error".to_string())?;
            if !changed {
                return Err(format!("Log entry {event_id} not found."));
            }
            let event = db::get_event(&conn, user.family_id, event_id)
                .await
                .map_err(|_| "database error".to_string())?
                .ok_or_else(|| "Could not load the updated entry.".to_string())?;
            push::cancel_for_event(db, user.family_id, event_id, "superseded by edit").await;
            push::enqueue_for_event(
                db,
                &event,
                &child.name,
                push::ACTION_UPDATED,
                push::SOURCE_MCP,
                None,
                now,
            )
            .await;
            Ok((
                format!("Updated {}.", event_text(&event, user, js_off, now)),
                event_json(&event, user, js_off, now),
            ))
        }
        "delete_event" => {
            let event_id = args.integer("event_id")?;
            let kind = args.string("kind")?;
            let child_id = args.integer("child_id")?;

            // Validate that at least one filter is provided
            if event_id.is_none() && (kind.is_none() || child_id.is_none()) {
                return Err("Either event_id, or both kind and child_id must be provided.".to_string());
            }

            // If event_id is provided, delete by ID (existing behavior)
            if let Some(eid) = event_id {
                let existing = db::get_event(&conn, user.family_id, eid)
                    .await
                    .map_err(|_| "database error".to_string())?;
                let existing_child = match &existing {
                    Some(event) => db::get_accessible_child(&conn, user.family_id, user.id, &user.role, event.child_id)
                        .await
                        .map_err(|_| "database error".to_string())?,
                    None => None,
                };
                if existing.is_some() && existing_child.is_none() {
                    return Err(format!("Log entry {eid} not found."));
                }
                let deleted = db::delete_event(&conn, user.family_id, eid)
                    .await
                    .map_err(|_| "database error".to_string())?;
                if !deleted {
                    return Err(format!("Log entry {eid} not found."));
                }
                push::cancel_for_event(db, user.family_id, eid, "superseded by delete").await;
                if let (Some(existing), Some(child)) = (&existing, &existing_child) {
                    push::enqueue_for_event(
                        db,
                        existing,
                        &child.name,
                        push::ACTION_DELETED,
                        push::SOURCE_MCP,
                        None,
                        now,
                    )
                    .await;
                }
                Ok((
                    format!("Deleted log entry {eid}."),
                    json!({ "deleted": true, "event_id": eid }),
                ))
            } else {
                // Delete by kind and child_id filter
                let kind = kind.unwrap();
                let child_id = child_id.unwrap();

                // Verify the child belongs to this family
                let child = db::get_accessible_child(&conn, user.family_id, user.id, &user.role, child_id)
                    .await
                    .map_err(|_| "database error".to_string())?
                    .ok_or_else(|| format!("Child {child_id} not found in this family."))?;

                // Find all events for this child
                let all_events = db::events_for_child(&conn, user.family_id, child_id)
                    .await
                    .map_err(|_| "database error".to_string())?;

                let matching_events: Vec<_> = all_events
                    .iter()
                    .filter(|e| e.kind == kind)
                    .collect();

                if matching_events.is_empty() {
                    return Err(format!("No events of kind '{kind}' found for child {child_id}."));
                }

                let mut deleted_count = 0;
                for event in &matching_events {
                    let del = db::delete_event(&conn, user.family_id, event.id)
                        .await
                        .map_err(|_| "database error".to_string())?;
                    if del {
                        deleted_count += 1;
                    }
                    push::cancel_for_event(db, user.family_id, event.id, "superseded by delete").await;
                }

                // Enqueue DELETE notifications for each deleted event
                for event in &matching_events {
                    if let Some(c) = db::get_accessible_child(&conn, user.family_id, user.id, &user.role, event.child_id)
                        .await
                        .map_err(|_| "database error".to_string())?
                    {
                        push::enqueue_for_event(
                            db,
                            event,
                            &c.name,
                            push::ACTION_DELETED,
                            push::SOURCE_MCP,
                            None,
                            now,
                        )
                        .await;
                    }
                }

                Ok((
                    format!("Deleted {} events of kind '{}' for child {}.", deleted_count, kind, child.name),
                    json!({ "deleted": deleted_count > 0, "kind": kind, "child_id": child_id, "deleted_count": deleted_count }),
                ))
            }
        }

        // --- timers --------------------------------------------------------
        "get_timer_state" => {
            let child = resolve_child(&conn, user, &args).await?;
            let value = timer_state_json(&conn, user, &child).await?;
            let text = format!("{value}");
            Ok((text, value))
        }
        "start_sleep_timer" => {
            if !user.tracks("sleep") {
                return Err(tracker_off("sleep"));
            }
            let child = resolve_child(&conn, user, &args).await?;
            let started_at = match time_arg(&args, "started_at", utc_off)? {
                Some(ts) => {
                    if ts < birth_earliest(&child, utc_off)? {
                        return Err(
                            "Sleep time cannot be before the birth date.".to_string()
                        );
                    }
                    if ts > now + 300 {
                        return Err("Sleep start time cannot be in the future.".to_string());
                    }
                    ts
                }
                None => now,
            };
            let started_event = db::start_sleep(&conn, user.family_id, child.id, user.id, started_at, now)
                .await
                .map_err(|_| "database error".to_string())?;
            push::enqueue_for_event(
                db,
                &started_event,
                &child.name,
                push::ACTION_STARTED,
                push::SOURCE_MCP,
                None,
                now,
            )
            .await;
            let value = timer_state_json(&conn, user, &child).await?;
            Ok(("Sleep timer running.".to_string(), value))
        }
        "wake_sleep_timer" => {
            let child = resolve_child(&conn, user, &args).await?;
            let before = db::active_sleep(&conn, user.family_id, child.id)
                .await
                .ok()
                .flatten();
            let outcome = db::wake_sleep(&conn, user.family_id, child.id, now)
                .await
                .map_err(|_| "database error".to_string())?;
            if matches!(outcome, db::SleepWakeOutcome::Woke) {
                if let Some(event) = &before {
                    push::cancel_for_event(db, user.family_id, event.id, "sleep timer finished").await;
                }
                if let Some(mut event) = before.clone() {
                    event.ended_at = Some(now);
                    push::enqueue_for_event(
                        db,
                        &event,
                        &child.name,
                        push::ACTION_FINISHED,
                        push::SOURCE_MCP,
                        None,
                        now,
                    )
                    .await;
                }
            } else if matches!(outcome, db::SleepWakeOutcome::Discarded) {
                if let Some(event) = &before {
                    push::cancel_for_event(db, user.family_id, event.id, "sleep timer discarded").await;
                }
            }
            let text = match outcome {
                db::SleepWakeOutcome::Woke => "Wake-up logged.".to_string(),
                db::SleepWakeOutcome::Discarded => {
                    "That was under a second, so the sleep was discarded as a double-tap."
                        .to_string()
                }
                db::SleepWakeOutcome::TooLong => {
                    return Err(
                        "A sleep longer than 24 hours looks wrong. Check the times.".to_string()
                    )
                }
                db::SleepWakeOutcome::EndedBeforeStart => {
                    return Err(
                        "Wake-up time must be after the sleep start time.".to_string()
                    )
                }
                db::SleepWakeOutcome::None => "No sleep timer was running.".to_string(),
            };
            let value = timer_state_json(&conn, user, &child).await?;
            Ok((text, value))
        }
        "start_nursing_timer" => {
            if !user.tracks("nursing") {
                return Err(tracker_off("nursing"));
            }
            let child = resolve_child(&conn, user, &args).await?;
            let side = args.string("side")?;
            if let Some(side) = side.as_deref() {
                if side != "left" && side != "right" {
                    return Err("side must be left or right.".to_string());
                }
            }
            let started_at = match time_arg(&args, "started_at", utc_off)? {
                Some(ts) => {
                    if ts < birth_earliest(&child, utc_off)? {
                        return Err(
                            "Nursing time cannot be before the birth date.".to_string()
                        );
                    }
                    ts.min(now)
                }
                None => now,
            };
            let side_since = if side.is_some() { Some(started_at) } else { None };
            let session = db::start_nursing(
                &conn,
                user.family_id,
                child.id,
                user.id,
                side.as_deref(),
                started_at,
                0,
                0,
                side_since,
                now,
            )
            .await
            .map_err(|_| "database error".to_string())?;
            enqueue_mcp_nursing_started(db, user, &child, &session, now).await;
            let value = timer_state_json(&conn, user, &child).await?;
            Ok(("Nursing timer running.".to_string(), value))
        }
        "switch_nursing_side" => {
            let child = resolve_child(&conn, user, &args).await?;
            let side = args.required_string("side")?;
            if side != "left" && side != "right" {
                return Err("side must be left or right.".to_string());
            }
            let session = db::toggle_nursing_side(&conn, user.family_id, child.id, &side, now)
                .await
                .map_err(|_| "database error".to_string())?;
            if session.is_none() {
                return Err("No nursing timer is running.".to_string());
            }
            let value = timer_state_json(&conn, user, &child).await?;
            Ok((format!("Nursing side: {side}."), value))
        }
        "finish_nursing_timer" => {
            if !user.tracks("nursing") {
                return Err(tracker_off("nursing"));
            }
            let child = resolve_child(&conn, user, &args).await?;
            let note = clean_note(args.string("note")?.as_deref())?;
            let before = db::active_nursing(&conn, user.family_id, child.id)
                .await
                .ok()
                .flatten();
            let outcome = db::finish_nursing(&conn, user.family_id, child.id, user.id, now, note)
                .await
                .map_err(|_| "database error".to_string())?;
            if let db::NursingFinishOutcome::Saved(event_id) = &outcome {
                if let Some(session) = &before {
                    cancel_mcp_nursing_started(db, child.id, session.started_at, "nursing timer finished").await;
                }
                if let Ok(Some(saved)) = db::get_event(&conn, user.family_id, *event_id).await {
                    push::enqueue_for_event(
                        db,
                        &saved,
                        &child.name,
                        push::ACTION_FINISHED,
                        push::SOURCE_MCP,
                        None,
                        now,
                    )
                    .await;
                }
            } else if matches!(outcome, db::NursingFinishOutcome::Empty) {
                if let Some(session) = &before {
                    cancel_mcp_nursing_started(db, child.id, session.started_at, "nursing timer empty").await;
                }
            }
            let text = match outcome {
                db::NursingFinishOutcome::Saved(_) => "Nursing logged.".to_string(),
                db::NursingFinishOutcome::Empty => {
                    "That nursing session was empty, so it was not saved.".to_string()
                }
                db::NursingFinishOutcome::TooLong => {
                    return Err(
                        "Nursing time must be 600 minutes or less per side.".to_string()
                    )
                }
                db::NursingFinishOutcome::SpanTooLong => {
                    return Err(
                        "A nursing session longer than 24 hours looks wrong. Check the times."
                            .to_string(),
                    )
                }
                db::NursingFinishOutcome::EndedBeforeStart => {
                    return Err(
                        "Nursing end time must be after the start time.".to_string()
                    )
                }
                db::NursingFinishOutcome::None => {
                    "No nursing timer was running; it may already be saved.".to_string()
                }
            };
            let value = timer_state_json(&conn, user, &child).await?;
            Ok((text, value))
        }
        "discard_nursing_timer" => {
            let child = resolve_child(&conn, user, &args).await?;
            let before = db::active_nursing(&conn, user.family_id, child.id)
                .await
                .ok()
                .flatten();
            let discarded = db::delete_nursing_for_child(&conn, user.family_id, child.id)
                .await
                .map_err(|_| "database error".to_string())?;
            if discarded {
                if let Some(session) = &before {
                    cancel_mcp_nursing_started(db, child.id, session.started_at, "nursing timer discarded").await;
                }
            }
            let text = if discarded {
                "Nursing timer discarded.".to_string()
            } else {
                "No nursing timer was running.".to_string()
            };
            let value = timer_state_json(&conn, user, &child).await?;
            Ok((text, value))
        }

        // --- settings ------------------------------------------------------
        "update_user_name" => {
            let name = args.required_string("name")?;
            auth::update_user_name(db, user, &name).await?;
            let updated = reload_user(db, user).await?;
            Ok((
                format!("Your name is now {}.", updated.name),
                profile_json(&updated),
            ))
        }
        "update_family_name" => {
            let name = args.required_string("name")?;
            auth::update_family_name(db, user, &name).await?;
            let updated = reload_user(db, user).await?;
            Ok((
                format!("Family name is now {}.", updated.family_name),
                profile_json(&updated),
            ))
        }
        "update_units" => {
            let units = args.required_string("units")?;
            auth::update_units(db, user, &units).await?;
            let updated = reload_user(db, user).await?;
            Ok((
                format!("Units set to {}.", updated.units),
                profile_json(&updated),
            ))
        }
        "update_tracked_kinds" => {
            let Some(items) = args.map.get("kinds").and_then(Value::as_array) else {
                return Err("kinds must be an array of strings.".to_string());
            };
            let mut kinds = Vec::new();
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err("kinds must be an array of strings.".to_string());
                };
                kinds.push(text.to_string());
            }
            let stored = auth::update_tracked_kinds(db, user, &kinds).await?;
            // Mirror the web settings handler: turning a kind off cancels
            // timers for sleep/nursing and drops pending push deliveries for
            // that kind so no hidden notifications are sent.
            let now_kinds = db::parse_tracked_kinds(&stored);
            let disabled: Vec<String> = user
                .tracked_kinds
                .iter()
                .filter(|kind| !now_kinds.iter().any(|on| on == *kind))
                .cloned()
                .collect();
            let sleep_off = disabled.iter().any(|k| k == "sleep");
            let nursing_off = disabled.iter().any(|k| k == "nursing");
            if !disabled.is_empty() {
                for kind in &disabled {
                    let reason = format!("{kind} tracker disabled");
                    let _ = push::cancel_pending_for_kind(&conn, user.family_id, kind, &reason).await;
                }
                if sleep_off || nursing_off {
                    if let Ok(children) = db::list_accessible_children(&conn, user.family_id, user.id, &user.role).await {
                        for child in &children {
                            if sleep_off {
                                if let Ok(Some(active)) =
                                    db::active_sleep(&conn, user.family_id, child.id).await
                                {
                                    push::cancel_for_event(
                                        db,
                                        user.family_id,
                                        active.id,
                                        "sleep tracker disabled",
                                    )
                                    .await;
                                }
                                let _ = db::delete_open_sleeps(&conn, user.family_id, child.id).await;
                            }
                            if nursing_off {
                                if let Ok(Some(session)) =
                                    db::active_nursing(&conn, user.family_id, child.id).await
                                {
                                    let needle = format!(
                                        ":nursing:{}:{}:{}",
                                        child.id,
                                        session.started_at,
                                        push::ACTION_STARTED
                                    );
                                    let _ = push::cancel_pending_for_dedupe_contains(
                                        db,
                                        &needle,
                                        "nursing tracker disabled",
                                    )
                                    .await;
                                }
                                let _ =
                                    db::delete_nursing_for_child(&conn, user.family_id, child.id).await;
                            }
                        }
                    }
                }
            }
            let updated = reload_user(db, user).await?;
            Ok((
                format!(
                    "Tracked kinds updated: {}.",
                    if updated.tracked_kinds.is_empty() {
                        "none".to_string()
                    } else {
                        updated.tracked_kinds.join(", ")
                    }
                ),
                profile_json(&updated),
            ))
        }

        _ => Err(format!("Unknown tool: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_parsing_handles_offsets_epochs_and_naive() {
        // 2026-12-24T09:30 at UTC-5 == 14:30Z.
        let naive = parse_time_value(&json!("2026-12-24T09:30"), -300).unwrap();
        let rfc = parse_time_value(&json!("2026-12-24T09:30:00-05:00"), 0).unwrap();
        assert_eq!(naive, rfc);
        assert_eq!(parse_time_value(&json!(1_700_000_000), 0).unwrap(), 1_700_000_000);
        assert_eq!(parse_time_value(&json!("1700000000"), 0).unwrap(), 1_700_000_000);
        assert!(parse_time_value(&json!("not a time"), 0).is_err());
    }

    #[test]
    fn invalid_utc_offset_is_rejected() {
        let valid = json!({ "utc_offset_minutes": -300 });
        let args = Args { map: valid.as_object().unwrap() };
        assert_eq!(args.utc_offset_east().unwrap(), -300);
        let out_of_range = json!({ "utc_offset_minutes": 900 });
        let args = Args { map: out_of_range.as_object().unwrap() };
        assert!(args.utc_offset_east().is_err());
        let wrong_type = json!({ "utc_offset_minutes": "north" });
        let args = Args { map: wrong_type.as_object().unwrap() };
        assert!(args.utc_offset_east().is_err());
    }

    #[test]
    fn visible_kinds_include_tracked_and_activity_only() {
        let user = CurrentUser {
            id: 1,
            family_id: 2,
            name: "A".to_string(),
            email: "a@example.com".to_string(),
            role: crate::auth::ROLE_OWNER.to_string(),
            family_name: "F".to_string(),
            invite_code: "ABCD-EFGH".to_string(),
            units: "metric".to_string(),
            tracked_kinds: vec!["sleep".to_string(), "bottle".to_string()],
            day_start_hour: 0,
            initial: "A".to_string(),
        };
        let kinds = visible_event_kinds(&user);
        assert!(kinds.iter().any(|kind| kind == "sleep"));
        assert!(kinds.iter().any(|kind| kind == "bottle"));
        assert!(kinds.iter().any(|kind| kind == "activity"));
        assert!(!kinds.iter().any(|kind| kind == "diaper"));
        assert!(!kinds.iter().any(|kind| kind == "milestone"));
    }

    #[test]
    fn every_definition_has_a_scope() {
        for definition in tool_definitions() {
            let name = definition["name"].as_str().unwrap();
            assert!(tool_scope(name).is_some(), "{name} missing a scope");
            assert_eq!(definition["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn activity_subtype_is_preserved() {
        let user = CurrentUser {
            id: 1,
            family_id: 2,
            name: "A".to_string(),
            email: "a@example.com".to_string(),
            role: crate::auth::ROLE_OWNER.to_string(),
            family_name: "F".to_string(),
            invite_code: "ABCD-EFGH".to_string(),
            units: "metric".to_string(),
            tracked_kinds: crate::db::default_tracked_kinds(),
            day_start_hour: 0,
            initial: "A".to_string(),
        };
        let child = Child {
            id: 10,
            family_id: 2,
            name: "B".to_string(),
            birth_date: "2025-01-01".to_string(),
            sleep_goal_day_minutes: None,
            sleep_goal_night_minutes: None,
            wake_window_override_minutes: None,
            sex: None,
            avatar_data_url: None,
            feed_interval_minutes: None,
            feed_goal_ml: None,
            medicine_interval_minutes: None,
        };
        let input = EventInput {
            kind: "activity".to_string(),
            started_at: 1_767_312_000,
            ended_at: None,
            amount_ml: None,
            duration_minutes: None,
            left_minutes: None,
            right_minutes: None,
            label: Some("Floor play".to_string()),
            subtype: Some("tummy_time".to_string()),
            dose: None,
            note: None,
            weight_g: None,
            height_mm: None,
            head_mm: None,
            temperature_c: None,
        };
        let out = build_validated(input, &user, &child, 1_767_312_100, 0, false).unwrap();
        assert_eq!(out.subtype.as_deref(), Some("tummy_time"));
        assert_eq!(out.label.as_deref(), Some("Floor play"));
    }

    #[test]
    fn activity_empty_subtype_is_not_stored() {
        let user = CurrentUser {
            id: 1,
            family_id: 2,
            name: "A".to_string(),
            email: "a@example.com".to_string(),
            role: crate::auth::ROLE_OWNER.to_string(),
            family_name: "F".to_string(),
            invite_code: "ABCD-EFGH".to_string(),
            units: "metric".to_string(),
            tracked_kinds: crate::db::default_tracked_kinds(),
            day_start_hour: 0,
            initial: "A".to_string(),
        };
        let child = Child {
            id: 10,
            family_id: 2,
            name: "B".to_string(),
            birth_date: "2025-01-01".to_string(),
            sleep_goal_day_minutes: None,
            sleep_goal_night_minutes: None,
            wake_window_override_minutes: None,
            sex: None,
            avatar_data_url: None,
            feed_interval_minutes: None,
            feed_goal_ml: None,
            medicine_interval_minutes: None,
        };
        let input = EventInput {
            kind: "activity".to_string(),
            started_at: 1_767_312_000,
            ended_at: None,
            amount_ml: None,
            duration_minutes: None,
            left_minutes: None,
            right_minutes: None,
            label: Some("Bath".to_string()),
            subtype: Some("   ".to_string()),
            dose: None,
            note: None,
            weight_g: None,
            height_mm: None,
            head_mm: None,
            temperature_c: None,
        };
        let out = build_validated(input, &user, &child, 1_767_312_100, 0, false).unwrap();
        assert_eq!(out.subtype, None);
    }
}
