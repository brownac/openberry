use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDateTime;

use crate::db::{Event, NewEvent};
use crate::domain::local_date;

/// Maximum accepted upload size for a Huckleberry CSV export.
pub const MAX_IMPORT_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ImportContext {
    pub family_id: i64,
    pub child_id: i64,
    pub created_by: i64,
    pub created_at: i64,
    pub now: i64,
    /// JS-style UTC offset in minutes (UTC-5 -> 300), as used elsewhere in the app.
    pub offset: i32,
    /// Events starting before this timestamp are skipped (the child's birth date).
    pub earliest_ts: i64,
    /// Kinds the family currently tracks. New logs of a disabled kind are
    /// refused (skipped) during import, matching web and MCP behavior.
    pub tracked_kinds: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    pub imported: usize,
    pub duplicates: usize,
    pub skipped: usize,
    pub total_rows: usize,
    pub by_kind: BTreeMap<String, usize>,
    pub skip_reasons: BTreeMap<String, usize>,
    pub first_ts: Option<i64>,
    pub last_ts: Option<i64>,
}

impl ImportReport {
    /// Per-kind counts in a stable, presentation-friendly order.
    pub fn kind_counts(&self) -> Vec<(String, usize)> {
        let labels: [(&str, &str); 11] = [
            ("sleep", "sleep"),
            ("nursing", "nursing"),
            ("bottle", "bottles"),
            ("diaper", "diapers"),
            ("pumping", "pumping"),
            ("solids", "solids"),
            ("growth", "growth"),
            ("medicine", "medicine"),
            ("temperature", "temperature"),
            ("milestone", "milestones"),
            ("activity", "activities"),
        ];
        let mut counts = Vec::new();
        for (kind, label) in labels {
            if let Some(count) = self.by_kind.get(kind) {
                counts.push((label.to_string(), *count));
            }
        }
        for (kind, count) in &self.by_kind {
            if !labels.iter().any(|(known, _)| known == kind) {
                counts.push((kind.clone(), *count));
            }
        }
        counts
    }

    pub fn date_range_label(&self, offset: i32) -> String {
        match (self.first_ts, self.last_ts) {
            (Some(first), Some(last)) => {
                let first = local_date(first, offset).format("%b %-d, %Y");
                let last = local_date(last, offset).format("%b %-d, %Y");
                if first.to_string() == last.to_string() {
                    format!("{first}")
                } else {
                    format!("{first} – {last}")
                }
            }
            _ => String::new(),
        }
    }

    pub fn summary(&self, child_name: &str, offset: i32) -> String {
        let mut out = if self.imported > 0 {
            let parts: Vec<String> = self
                .kind_counts()
                .iter()
                .map(|(label, count)| format!("{count} {label}"))
                .collect();
            format!(
                "Imported {} {} for {}: {}.",
                self.imported,
                if self.imported == 1 {
                    "entry"
                } else {
                    "entries"
                },
                child_name,
                parts.join(", ")
            )
        } else {
            format!("No new entries were imported for {child_name}.")
        };
        let range = self.date_range_label(offset);
        if !range.is_empty() {
            if range.contains('–') {
                out.push_str(&format!(" Dates: {range}."));
            } else {
                out.push_str(&format!(" Date: {range}."));
            }
        }
        if self.duplicates > 0 {
            out.push_str(&format!(
                " {} duplicate{} already present and skipped.",
                self.duplicates,
                if self.duplicates == 1 { "" } else { "s" }
            ));
        }
        if self.skipped > 0 {
            let reasons: Vec<String> = self
                .skip_reasons
                .iter()
                .map(|(reason, count)| format!("{reason}: {count}"))
                .collect();
            out.push_str(&format!(
                " {} row{} skipped ({}).",
                self.skipped,
                if self.skipped == 1 { "" } else { "s" },
                reasons.join(", ")
            ));
        }
        out
    }
}

pub struct PreparedImport {
    pub events: Vec<NewEvent>,
    pub report: ImportReport,
}

#[derive(Default, Clone, Debug)]
struct Row {
    typ: String,
    start: String,
    end: String,
    duration: String,
    start_condition: String,
    start_location: String,
    end_condition: String,
    notes: String,
}

impl Row {
    fn details(&self) -> [&str; 3] {
        [
            self.start_condition.as_str(),
            self.start_location.as_str(),
            self.end_condition.as_str(),
        ]
    }
}

/// Parse a Huckleberry CSV export into events for one child.
///
/// The export has one row per entry and the columns `Type, Start, End,
/// Duration, Start Condition, Start Location, End Condition, Notes`
/// (sometimes a trailing `Logged By`). The detail columns mean different
/// things depending on `Type`, so each type is decoded separately below.
/// Times in the file are naive local wall-clock times; they are read in the
/// offset supplied in the context. Rows that are already present in the
/// database (by an exact fingerprint match, counted as a multiset) are
/// reported as duplicates and left out, so re-importing a file is safe.
pub fn prepare_import(
    text: &str,
    ctx: &ImportContext,
    existing: &[Event],
) -> Result<PreparedImport, String> {
    let records = parse_csv(text);
    let Some(header) = records.first() else {
        return Err("That file is empty. Choose the CSV exported from Huckleberry.".to_string());
    };
    let columns = header_columns(header);
    if !columns.contains_key("type") || !columns.contains_key("start") {
        return Err(
            "This does not look like a Huckleberry CSV export. Expected columns: \
             Type, Start, End, Duration, Start Condition, Start Location, End Condition, Notes."
                .to_string(),
        );
    }
    if records.len() < 2 {
        return Err("This CSV has a header but no entries to import.".to_string());
    }

    let mut report = ImportReport::default();
    let mut drafts: Vec<NewEvent> = Vec::new();

    for record in records.iter().skip(1) {
        if record.iter().all(|field| field.trim().is_empty()) {
            continue;
        }
        report.total_rows += 1;
        let row = row_from_record(record, &columns);
        match convert_row(&row, ctx) {
            Ok(events) => {
                for event in events {
                    // Imported activities predate tracker choices; keep them
                    // even when the family has not enabled the activity tracker.
                    if crate::db::TRACKABLE_KINDS.contains(&event.kind.as_str())
                        && event.kind != "activity"
                        && !ctx.tracked_kinds.iter().any(|k| k == &event.kind)
                    {
                        report.skipped += 1;
                        *report
                            .skip_reasons
                            .entry("tracker turned off".to_string())
                            .or_insert(0) += 1;
                    } else {
                        drafts.push(event);
                    }
                }
            }
            Err(reason) => {
                report.skipped += 1;
                *report.skip_reasons.entry(reason).or_insert(0) += 1;
            }
        }
    }

    drafts.sort_by_key(|event| event.started_at);

    let mut present: HashMap<String, usize> = HashMap::new();
    for event in existing {
        *present.entry(event_fingerprint(event)).or_insert(0) += 1;
    }

    let mut events = Vec::new();
    for draft in drafts {
        let key = new_event_fingerprint(&draft);
        if let Some(count) = present.get_mut(&key) {
            if *count > 0 {
                *count -= 1;
                report.duplicates += 1;
                continue;
            }
        }
        report.imported += 1;
        *report.by_kind.entry(draft.kind.clone()).or_insert(0) += 1;
        report.first_ts = Some(
            report
                .first_ts
                .map(|first| first.min(draft.started_at))
                .unwrap_or(draft.started_at),
        );
        report.last_ts = Some(
            report
                .last_ts
                .map(|last| last.max(draft.started_at))
                .unwrap_or(draft.started_at),
        );
        events.push(draft);
    }

    Ok(PreparedImport { events, report })
}

fn header_columns(header: &[String]) -> HashMap<String, usize> {
    let mut columns = HashMap::new();
    for (index, name) in header.iter().enumerate() {
        let normalized: String = name
            .trim()
            .trim_start_matches('\u{feff}')
            .to_lowercase()
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .collect();
        let key = match normalized.as_str() {
            "type" => "type",
            "start" | "starttime" | "startdatetime" => "start",
            "end" | "endtime" | "enddatetime" => "end",
            "duration" => "duration",
            "startcondition" => "start_condition",
            "startlocation" => "start_location",
            "endcondition" => "end_condition",
            "notes" | "note" => "notes",
            _ => continue,
        };
        columns.entry(key.to_string()).or_insert(index);
    }
    columns
}

fn row_from_record(record: &[String], columns: &HashMap<String, usize>) -> Row {
    let get = |key: &str| -> String {
        columns
            .get(key)
            .and_then(|index| record.get(*index))
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    };
    Row {
        typ: get("type"),
        start: get("start"),
        end: get("end"),
        duration: get("duration"),
        start_condition: get("start_condition"),
        start_location: get("start_location"),
        end_condition: get("end_condition"),
        notes: get("notes"),
    }
}

fn normalize_type(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn base_event(ctx: &ImportContext, kind: &str, started_at: i64) -> NewEvent {
    NewEvent {
        family_id: ctx.family_id,
        child_id: ctx.child_id,
        kind: kind.to_string(),
        started_at,
        created_by: ctx.created_by,
        created_at: ctx.created_at,
        ..Default::default()
    }
}

fn convert_row(row: &Row, ctx: &ImportContext) -> Result<Vec<NewEvent>, String> {
    let typ = normalize_type(&row.typ);
    if typ.is_empty() {
        return Err("missing type".to_string());
    }
    if [
        "profile",
        "child",
        "account",
        "settings",
        "sleep plan",
        "sweetspot settings",
    ]
    .contains(&typ.as_str())
    {
        return Err(format!("unsupported type ({})", row.typ.trim()));
    }
    if row.start.trim().is_empty() {
        return Err("missing start time".to_string());
    }
    let Some(start) = parse_csv_datetime(&row.start, ctx.offset) else {
        return Err("invalid start time".to_string());
    };
    if start < ctx.earliest_ts {
        return Err("before birth date".to_string());
    }
    if start > ctx.now + 300 {
        return Err("in the future".to_string());
    }

    let end = parse_csv_datetime(&row.end, ctx.offset);
    let duration_secs = parse_duration_secs(&row.duration);

    if typ == "sleep" {
        return convert_sleep(row, ctx, start, end, duration_secs);
    }
    if typ.contains("pump") {
        return convert_pump(row, ctx, start, end, duration_secs);
    }
    if typ.contains("diaper") || typ.contains("nappy") {
        return Ok(vec![convert_diaper(row, ctx, start, false)]);
    }
    if typ.contains("potty") {
        return Ok(vec![convert_diaper(row, ctx, start, true)]);
    }
    if typ.contains("growth") {
        return convert_growth(row, ctx, start);
    }
    if typ.contains("meds") || typ.contains("medicine") || typ.contains("medication") {
        return convert_medicine(row, ctx, start);
    }
    if typ.contains("temperature") || typ == "temp" {
        return convert_temperature(row, ctx, start);
    }
    if typ.contains("milestone") {
        return convert_milestone(row, ctx, start);
    }
    if typ.contains("solid") || typ == "food" || typ.contains("first food") {
        return convert_solids(row, ctx, start);
    }
    if typ.contains("combo") {
        return convert_combo(row, ctx, start, end, duration_secs);
    }
    if typ.contains("bottle") {
        return convert_bottle(row, ctx, start);
    }
    if typ.contains("breast") || typ.contains("nursing") {
        return convert_nursing(row, ctx, start, end, duration_secs);
    }
    if typ.contains("feed") {
        // A bare "Feed" row: the detail columns say which kind it was.
        let location = row.start_location.to_lowercase();
        let (left, right, has_sides) = parse_side_durations(&row.details());
        let has_volume = first_volume(&[
            row.end_condition.as_str(),
            row.start_condition.as_str(),
            row.start_location.as_str(),
        ])
        .is_some()
            || !unit_volumes_in(&row.duration).is_empty();
        if location.contains("bottle") || (has_volume && !has_sides) {
            return convert_bottle(row, ctx, start);
        }
        if location.contains("breast") || has_sides {
            return convert_nursing(row, ctx, start, end, duration_secs);
        }
        let _ = (left, right);
        return Err("feed without breast or bottle details".to_string());
    }

    // Anything else (tummy time, bath, play, ...) is kept as an activity.
    Ok(convert_activity(row, ctx, start, end, duration_secs))
}

fn convert_sleep(
    row: &Row,
    ctx: &ImportContext,
    start: i64,
    end: Option<i64>,
    duration_secs: Option<i64>,
) -> Result<Vec<NewEvent>, String> {
    let ended = end
        .filter(|value| *value > start)
        .or_else(|| duration_secs.filter(|secs| *secs > 0).map(|secs| start + secs));
    let Some(ended) = ended else {
        if end.is_some() {
            return Err("end not after start".to_string());
        }
        return Err("sleep without an end time".to_string());
    };
    if ended - start > 24 * 3600 {
        return Err("sleep longer than 24 hours".to_string());
    }
    if ended > ctx.now + 300 {
        return Err("in the future".to_string());
    }
    let mut event = base_event(ctx, "sleep", start);
    event.ended_at = Some(ended);
    let extras = [
        labelled("Start condition", &row.start_condition),
        labelled("Location", &row.start_location),
        labelled("End condition", &row.end_condition),
    ];
    event.note = make_note(
        &row.notes,
        &extras.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    Ok(vec![event])
}

fn convert_nursing(
    row: &Row,
    ctx: &ImportContext,
    start: i64,
    end: Option<i64>,
    duration_secs: Option<i64>,
) -> Result<Vec<NewEvent>, String> {
    let (left, right, _found) = parse_side_durations(&[
        row.start_condition.as_str(),
        row.end_condition.as_str(),
        row.start_location.as_str(),
        row.duration.as_str(),
    ]);
    if left > 600 || right > 600 {
        return Err("nursing side over 600 minutes".to_string());
    }
    let side_secs = (left + right) * 60;
    let ended = end
        .filter(|value| *value > start)
        .or_else(|| {
            if end.is_some() {
                // An End at or before Start is unusable; fall back to the timers.
                if side_secs > 0 {
                    Some(start + side_secs)
                } else {
                    None
                }
            } else if side_secs > 0 {
                Some(start + side_secs)
            } else {
                duration_secs
                    .filter(|secs| *secs > 0)
                    .map(|secs| start + secs)
            }
        });
    if end.is_some() && ended.is_none() {
        return Err("end not after start".to_string());
    }
    if let Some(value) = ended {
        if value > ctx.now + 300 {
            return Err("in the future".to_string());
        }
    }
    let mut event = base_event(ctx, "nursing", start);
    event.ended_at = ended;
    event.left_minutes = Some(left);
    event.right_minutes = Some(right);
    event.note = make_note(&row.notes, &[]);
    Ok(vec![event])
}

fn convert_bottle(
    row: &Row,
    ctx: &ImportContext,
    start: i64,
) -> Result<Vec<NewEvent>, String> {
    let amount = first_volume(&[
        row.end_condition.as_str(),
        row.start_condition.as_str(),
        row.start_location.as_str(),
    ])
    .or_else(|| unit_volumes_in(&row.duration).first().copied());
    let Some(amount_ml) = amount else {
        return Err("bottle without an amount".to_string());
    };
    if amount_ml <= 0 {
        return Err("bottle amount out of range".to_string());
    }
    if amount_ml > 2000 {
        return Err("bottle amount out of range".to_string());
    }
    let condition = row.start_condition.to_lowercase();
    let (subtype, mut extras) = if condition.contains("formula") {
        (Some("formula".to_string()), Vec::new())
    } else if condition.contains("breast milk") || condition.contains("breastmilk") {
        (Some("breast_milk".to_string()), Vec::new())
    } else if condition.contains("mixed") {
        (Some("mixed".to_string()), Vec::new())
    } else if !row.start_condition.trim().is_empty()
        && first_volume(&[row.start_condition.as_str()]).is_none()
    {
        (
            None,
            vec![format!("Milk: {}", collapse(&row.start_condition))],
        )
    } else {
        (None, Vec::new())
    };
    extras.retain(|extra| !extra.is_empty());
    let mut event = base_event(ctx, "bottle", start);
    event.amount_ml = Some(amount_ml);
    event.subtype = subtype;
    event.note = make_note(&row.notes, &extras.iter().map(String::as_str).collect::<Vec<_>>());
    Ok(vec![event])
}

fn convert_combo(
    row: &Row,
    ctx: &ImportContext,
    start: i64,
    end: Option<i64>,
    duration_secs: Option<i64>,
) -> Result<Vec<NewEvent>, String> {
    let mut events = convert_nursing(row, ctx, start, end, duration_secs)?;
    events.extend(convert_bottle(row, ctx, start)?);
    Ok(events)
}

fn convert_diaper(row: &Row, ctx: &ImportContext, start: i64, potty: bool) -> NewEvent {
    let haystack = format!(
        "{} {} {}",
        row.end_condition.to_lowercase(),
        row.start_condition.to_lowercase(),
        row.start_location.to_lowercase()
    );
    let has_pee = haystack.contains("pee") || haystack.contains("wet");
    let has_poo = haystack.contains("poo") || haystack.contains("dirty") || haystack.contains("stool");
    let subtype = if haystack.contains("both") || (has_pee && has_poo) {
        Some("both")
    } else if has_pee {
        Some("wet")
    } else if has_poo {
        Some("dirty")
    } else {
        None
    };

    let mut extras: Vec<String> = Vec::new();
    if potty {
        extras.push("Potty".to_string());
    }
    let color = row.duration.trim();
    if !color.is_empty()
        && parse_duration_secs(color).is_none()
        && pure_number(color).is_none()
    {
        extras.push(format!("Color: {}", collapse(color)));
    }
    if let Some(size) = find_size_word(&[
        row.end_condition.as_str(),
        row.start_condition.as_str(),
        row.start_location.as_str(),
    ]) {
        extras.push(format!("Size: {size}"));
    }

    let mut event = base_event(ctx, "diaper", start);
    event.subtype = subtype.map(str::to_string);
    event.note = make_note(&row.notes, &extras.iter().map(String::as_str).collect::<Vec<_>>());
    event
}

fn convert_pump(
    row: &Row,
    ctx: &ImportContext,
    start: i64,
    end: Option<i64>,
    duration_secs: Option<i64>,
) -> Result<Vec<NewEvent>, String> {
    let mut volumes: Vec<i64> = Vec::new();
    for field in [
        row.start_condition.as_str(),
        row.end_condition.as_str(),
        row.start_location.as_str(),
    ] {
        volumes.extend(volumes_in(field));
    }
    // The Duration column may carry a total amount, but a bare number there
    // is a duration in minutes, not a volume.
    volumes.extend(unit_volumes_in(&row.duration));
    // Left + right amounts (and sometimes a total) are written across the
    // condition columns; the session total is what this app stores.
    let amount_ml = pump_total_ml(&volumes);
    let duration_minutes = duration_secs
        .filter(|secs| *secs > 0)
        .or_else(|| end.filter(|value| *value > start).map(|value| value - start))
        .map(|secs| (secs + 59) / 60)
        .filter(|minutes| (1..=240).contains(minutes));

    if amount_ml.is_none() && duration_minutes.is_none() {
        return Err("pump without an amount or duration".to_string());
    }
    if let Some(amount) = amount_ml {
        if amount <= 0 || amount > 2000 {
            return Err("pump amount out of range".to_string());
        }
    }
    let mut event = base_event(ctx, "pumping", start);
    event.amount_ml = amount_ml;
    event.duration_minutes = duration_minutes;
    event.note = make_note(&row.notes, &[]);
    Ok(vec![event])
}

fn pump_total_ml(volumes: &[i64]) -> Option<i64> {
    match volumes.len() {
        0 => None,
        1 => Some(volumes[0]),
        2 => Some(volumes[0] + volumes[1]),
        _ => {
            let largest = *volumes.iter().max().unwrap();
            let rest: i64 = volumes.iter().sum::<i64>() - largest;
            let tolerance = (largest / 50).max(2);
            if (largest - rest).abs() <= tolerance {
                Some(largest)
            } else {
                Some(volumes.iter().sum())
            }
        }
    }
}

fn convert_growth(row: &Row, ctx: &ImportContext, start: i64) -> Result<Vec<NewEvent>, String> {
    // Weight sits in Start Condition, length in Start Location and head
    // circumference in End Condition; fall back to any unit-bearing value
    // elsewhere in the detail columns.
    let weight_g = weight_in_field(&row.start_condition, true)
        .filter(|grams| (500..=60_000).contains(grams))
        .or_else(|| {
            row.details()
                .iter()
                .find_map(|field| weight_in_field(field, false))
                .filter(|grams| (500..=60_000).contains(grams))
        });
    let height_mm = length_in_field(&row.start_location, true)
        .filter(|mm| (200..=1500).contains(mm))
        .or_else(|| {
            [row.start_condition.as_str(), row.start_location.as_str()]
                .iter()
                .find_map(|field| length_in_field(field, false))
                .filter(|mm| (200..=1500).contains(mm))
        });
    let head_mm = length_in_field(&row.end_condition, true)
        .filter(|mm| (200..=700).contains(mm))
        .or_else(|| {
            length_in_field(&row.end_condition, false)
                .filter(|mm| (200..=700).contains(mm))
        });

    if weight_g.is_none() && height_mm.is_none() && head_mm.is_none() {
        return Err("growth without a valid measurement".to_string());
    }
    let mut event = base_event(ctx, "growth", start);
    event.weight_g = weight_g;
    event.height_mm = height_mm;
    event.head_mm = head_mm;
    event.note = make_note(&row.notes, &[]);
    Ok(vec![event])
}

fn convert_medicine(row: &Row, ctx: &ImportContext, start: i64) -> Result<Vec<NewEvent>, String> {
    let dose_raw = collapse(&row.start_condition);
    let (label_raw, label_from_dose) = if !row.start_location.trim().is_empty() {
        (collapse(&row.start_location), false)
    } else if !row.end_condition.trim().is_empty() {
        (collapse(&row.end_condition), false)
    } else {
        (dose_raw.clone(), true)
    };
    if label_raw.is_empty() {
        return Err("medicine without a name".to_string());
    }
    let mut event = base_event(ctx, "medicine", start);
    event.label = Some(truncate_chars(&label_raw, 80));
    event.dose = if label_from_dose || dose_raw.is_empty() {
        None
    } else {
        Some(truncate_chars(&dose_raw, 80))
    };
    event.note = make_note(&row.notes, &[]);
    Ok(vec![event])
}

fn convert_temperature(row: &Row, ctx: &ImportContext, start: i64) -> Result<Vec<NewEvent>, String> {
    let fields = [
        row.end_condition.as_str(),
        row.start_condition.as_str(),
        row.start_location.as_str(),
        row.duration.as_str(),
    ];
    let Some(celsius) = parse_temperature(&fields) else {
        return Err("temperature without a reading".to_string());
    };
    if !(30.0..=45.0).contains(&celsius) {
        return Err("temperature out of range".to_string());
    }
    let mut event = base_event(ctx, "temperature", start);
    event.temperature_c = Some(celsius);
    event.note = make_note(&row.notes, &[]);
    Ok(vec![event])
}

fn convert_solids(row: &Row, ctx: &ImportContext, start: i64) -> Result<Vec<NewEvent>, String> {
    let candidates = [
        row.start_condition.as_str(),
        row.start_location.as_str(),
        row.end_condition.as_str(),
    ];
    let label_field = candidates
        .iter()
        .find(|field| !field.trim().is_empty())
        .copied();
    let (label_raw, note_from) = match label_field {
        Some(field) => (collapse(field), row.notes.clone()),
        None if !row.notes.trim().is_empty() => (collapse(&row.notes), String::new()),
        None => return Err("solids without a food".to_string()),
    };
    let mut extras: Vec<String> = row
        .details()
        .iter()
        .filter(|field| Some(**field) != label_field && !field.trim().is_empty())
        .map(|field| collapse(field))
        .filter(|field| !field.is_empty())
        .collect();
    extras.retain(|extra| extra != &label_raw);
    let mut event = base_event(ctx, "solids", start);
    event.label = Some(truncate_chars(&label_raw, 120));
    event.note = make_note(&note_from, &extras.iter().map(String::as_str).collect::<Vec<_>>());
    Ok(vec![event])
}

fn convert_milestone(row: &Row, ctx: &ImportContext, start: i64) -> Result<Vec<NewEvent>, String> {
    let candidates = [
        row.start_location.as_str(),
        row.start_condition.as_str(),
        row.end_condition.as_str(),
    ];
    let found = candidates.iter().find(|field| !field.trim().is_empty()).copied();
    let (label_raw, note_from) = match found {
        Some(field) => (collapse(field), row.notes.clone()),
        None if !row.notes.trim().is_empty() => (collapse(&row.notes), String::new()),
        None => return Err("milestone without a title".to_string()),
    };
    let mut event = base_event(ctx, "milestone", start);
    event.label = Some(truncate_chars(&label_raw, 100));
    event.note = make_note(&note_from, &[]);
    Ok(vec![event])
}

fn convert_activity(
    row: &Row,
    ctx: &ImportContext,
    start: i64,
    end: Option<i64>,
    duration_secs: Option<i64>,
) -> Vec<NewEvent> {
    let typ = normalize_type(&row.typ);
    let label_raw = if typ == "activity" {
        row.details()
            .iter()
            .find(|field| !field.trim().is_empty())
            .map(|field| collapse(field))
            .unwrap_or_else(|| collapse(&row.typ))
    } else {
        collapse(&row.typ)
    };
    let mut extras: Vec<String> = row
        .details()
        .iter()
        .filter(|field| !field.trim().is_empty())
        .map(|field| collapse(field))
        .filter(|field| !field.is_empty())
        .collect();
    extras.retain(|extra| extra.to_lowercase() != label_raw.to_lowercase());
    let ended = end
        .filter(|value| *value > start)
        .or_else(|| duration_secs.filter(|secs| *secs > 0).map(|secs| start + secs));
    let mut event = base_event(ctx, "activity", start);
    event.label = Some(truncate_chars(&label_raw, 120));
    event.ended_at = ended.filter(|value| *value <= ctx.now + 300);
    event.note = make_note(&row.notes, &extras.iter().map(String::as_str).collect::<Vec<_>>());
    vec![event]
}

fn labelled(name: &str, value: &str) -> String {
    let value = collapse(value);
    if value.is_empty() {
        String::new()
    } else {
        format!("{name}: {value}")
    }
}

fn collapse(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn make_note(notes: &str, extras: &[&str]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let notes = collapse(notes);
    if !notes.is_empty() {
        parts.push(notes);
    }
    for extra in extras {
        let extra = collapse(extra);
        if !extra.is_empty() && !parts.contains(&extra) {
            parts.push(extra);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(truncate_chars(&parts.join(" · "), 500))
    }
}

fn find_size_word(fields: &[&str]) -> Option<String> {
    for field in fields {
        let lower = field.to_lowercase();
        if let Some(pos) = lower.find("size") {
            let rest = lower[pos + 4..].trim_start();
            let token: String = rest
                .chars()
                .take_while(|ch| ch.is_alphanumeric())
                .collect();
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Fingerprints (duplicate detection)
// ---------------------------------------------------------------------------

fn fingerprint_parts(
    kind: &str,
    started_at: i64,
    ended_at: Option<i64>,
    amount_ml: Option<i64>,
    duration_minutes: Option<i64>,
    left_minutes: Option<i64>,
    right_minutes: Option<i64>,
    label: Option<&str>,
    dose: Option<&str>,
    subtype: Option<&str>,
    weight_g: Option<i64>,
    height_mm: Option<i64>,
    head_mm: Option<i64>,
    temperature_c: Option<f64>,
) -> String {
    let temp_milli = temperature_c.map(|temp| (temp * 1000.0).round() as i64);
    format!(
        "{kind}|{started_at}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}",
        ended_at,
        amount_ml,
        duration_minutes,
        left_minutes,
        right_minutes,
        label.unwrap_or(""),
        dose.unwrap_or(""),
        subtype.unwrap_or(""),
        weight_g,
        height_mm,
        head_mm,
        temp_milli,
    )
}

fn event_fingerprint(event: &Event) -> String {
    fingerprint_parts(
        &event.kind,
        event.started_at,
        event.ended_at,
        event.amount_ml,
        event.duration_minutes,
        event.left_minutes,
        event.right_minutes,
        event.label.as_deref(),
        event.dose.as_deref(),
        event.subtype.as_deref(),
        event.weight_g,
        event.height_mm,
        event.head_mm,
        event.temperature_c,
    )
}

fn new_event_fingerprint(event: &NewEvent) -> String {
    fingerprint_parts(
        &event.kind,
        event.started_at,
        event.ended_at,
        event.amount_ml,
        event.duration_minutes,
        event.left_minutes,
        event.right_minutes,
        event.label.as_deref(),
        event.dose.as_deref(),
        event.subtype.as_deref(),
        event.weight_g,
        event.height_mm,
        event.head_mm,
        event.temperature_c,
    )
}

// ---------------------------------------------------------------------------
// CSV parsing (RFC 4180 style: quoted fields, doubled quotes, CRLF/LF)
// ---------------------------------------------------------------------------

pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    let mut field_started = false;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() && !field_started => {
                in_quotes = true;
                field_started = true;
            }
            ',' => {
                record.push(std::mem::take(&mut field));
                field_started = false;
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                record.push(std::mem::take(&mut field));
                field_started = false;
                records.push(std::mem::take(&mut record));
            }
            '\n' => {
                record.push(std::mem::take(&mut field));
                field_started = false;
                records.push(std::mem::take(&mut record));
            }
            _ => {
                field.push(ch);
                field_started = true;
            }
        }
    }
    if field_started || !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records
}

// ---------------------------------------------------------------------------
// Datetimes, durations and measurements
// ---------------------------------------------------------------------------

pub fn parse_csv_datetime(raw: &str, offset: i32) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    // Fully qualified timestamps (with Z or a numeric offset) carry their zone.
    let rfc_candidate = raw.replace(' ', "T");
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(&rfc_candidate) {
        return Some(parsed.timestamp());
    }
    let upper_suffix = raw
        .replace(" am", " AM")
        .replace(" pm", " PM")
        .replace("/am", "/AM")
        .replace("/pm", "/PM");
    const FORMATS: &[&str] = &[
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
        "%m/%d/%Y %H:%M:%S",
        "%m/%d/%Y %H:%M",
        "%m/%d/%Y %I:%M:%S %p",
        "%m/%d/%Y %I:%M %p",
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M",
        "%d/%m/%Y %I:%M:%S %p",
        "%d/%m/%Y %I:%M %p",
    ];
    for format in FORMATS {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&upper_suffix, format) {
            return Some(naive.and_utc().timestamp() + offset as i64 * 60);
        }
    }
    for format in ["%Y-%m-%d", "%Y/%m/%d", "%m/%d/%Y", "%d/%m/%Y"] {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(&upper_suffix, format) {
            let naive = date.and_hms_opt(0, 0, 0)?;
            return Some(naive.and_utc().timestamp() + offset as i64 * 60);
        }
    }
    None
}

#[derive(Clone, Debug)]
struct NumToken {
    value: f64,
    unit: String,
    start: usize,
    end: usize,
}

/// Scan a string for numbers and the unit word that follows each one.
/// Positions are character indices.
fn scan_number_tokens(text: &str) -> Vec<NumToken> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let starts_number = chars[i].is_ascii_digit()
            || (chars[i] == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit());
        if !starts_number {
            i += 1;
            continue;
        }
        let start = i;
        let mut value_text = String::new();
        let mut seen_separator = false;
        while i < chars.len() {
            let ch = chars[i];
            if ch.is_ascii_digit() {
                value_text.push(ch);
                i += 1;
            } else if (ch == '.' || ch == ',')
                && !seen_separator
                && i + 1 < chars.len()
                && chars[i + 1].is_ascii_digit()
            {
                // A comma followed by exactly three digits is a thousands
                // separator (1,200); anything else is a decimal comma.
                let thousands = ch == ','
                    && i + 3 < chars.len()
                    && chars[i + 1].is_ascii_digit()
                    && chars[i + 2].is_ascii_digit()
                    && chars[i + 3].is_ascii_digit()
                    && (i + 4 >= chars.len() || !chars[i + 4].is_ascii_digit());
                if !thousands {
                    value_text.push('.');
                    seen_separator = true;
                }
                i += 1;
            } else {
                break;
            }
        }
        let Ok(value) = value_text.parse::<f64>() else {
            continue;
        };
        let mut unit_start = i;
        while unit_start < chars.len() && chars[unit_start] == ' ' {
            unit_start += 1;
        }
        let mut unit_end = unit_start;
        while unit_end < chars.len()
            && (chars[unit_end].is_alphabetic() || chars[unit_end] == '.' || chars[unit_end] == '°')
        {
            unit_end += 1;
        }
        let unit: String = chars[unit_start..unit_end]
            .iter()
            .collect::<String>()
            .trim_end_matches('.')
            .to_lowercase()
            .replace('.', "");
        tokens.push(NumToken {
            value,
            unit,
            start,
            end: i,
        });
        i = unit_start.max(i + 1);
        if unit_end > i {
            i = unit_end;
        }
    }
    tokens
}

fn pure_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed
        .chars()
        .all(|ch| ch.is_ascii_digit() || ch == '.' || ch == ',' || ch == '-')
    {
        return None;
    }
    let normalized: String = trimmed.chars().map(|ch| if ch == ',' { '.' } else { ch }).collect();
    normalized.parse::<f64>().ok()
}

fn parse_duration_secs(text: &str) -> Option<i64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains(':') {
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() == 2 || parts.len() == 3 {
            let mut nums = Vec::new();
            let mut ok = true;
            for part in &parts {
                match part.trim().parse::<f64>() {
                    Ok(value) if value >= 0.0 => nums.push(value),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                let secs = if nums.len() == 2 {
                    nums[0] * 3600.0 + nums[1] * 60.0
                } else {
                    nums[0] * 3600.0 + nums[1] * 60.0 + nums[2]
                };
                return Some(secs.round() as i64);
            }
        }
        return None;
    }
    let tokens = scan_number_tokens(trimmed);
    let mut total = 0.0f64;
    let mut found = false;
    for token in &tokens {
        let factor = match token.unit.as_str() {
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            _ => continue,
        };
        total += token.value * factor;
        found = true;
    }
    if found {
        return Some(total.round() as i64);
    }
    pure_number(trimmed).map(|value| (value * 60.0).round() as i64)
}

fn volume_ml_for_token(token: &NumToken) -> Option<i64> {
    let ml = match token.unit.as_str() {
        "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => token.value,
        "oz" | "floz" | "ounce" | "ounces" | "fluidounce" | "fluidounces" => {
            token.value * 29.573_529_562_5
        }
        "l" | "liter" | "liters" | "litre" | "litres" => token.value * 1000.0,
        _ => return None,
    };
    let ml = ml.round();
    if ml >= 0.0 {
        Some(ml as i64)
    } else {
        None
    }
}

fn volumes_in(text: &str) -> Vec<i64> {
    let mut volumes: Vec<i64> = scan_number_tokens(text)
        .iter()
        .filter_map(volume_ml_for_token)
        .collect();
    if volumes.is_empty() {
        if let Some(value) = pure_number(text) {
            if value >= 30.0 {
                volumes.push(value.round() as i64);
            } else if value > 0.0 {
                volumes.push((value * 29.573_529_562_5).round() as i64);
            }
        }
    }
    volumes
}

fn unit_volumes_in(text: &str) -> Vec<i64> {
    scan_number_tokens(text)
        .iter()
        .filter_map(volume_ml_for_token)
        .collect()
}

fn first_volume(fields: &[&str]) -> Option<i64> {
    for field in fields {
        if let Some(volume) = volumes_in(field).first() {
            return Some(*volume);
        }
    }
    None
}

/// Parse nursing side timers like `00:07R` / `00:06L`, `7 min left` or `8R`.
/// Returns (left minutes, right minutes, anything found).
fn parse_side_durations(fields: &[&str]) -> (i64, i64, bool) {
    let mut left: i64 = 0;
    let mut right: i64 = 0;
    let mut found = false;

    for field in fields {
        let chars: Vec<char> = field.chars().collect();
        let lower: String = field.to_lowercase();
        let mut i = 0;
        while i < chars.len() {
            if !chars[i].is_ascii_digit() {
                i += 1;
                continue;
            }
            // Colon time token, e.g. 00:07 or 00:07:30.
            let mut j = i;
            let mut segments: Vec<i64> = Vec::new();
            let mut valid = true;
            loop {
                let seg_start = j;
                let mut value: i64 = 0;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    value = value * 10 + (chars[j] as i64 - '0' as i64);
                    j += 1;
                }
                if j == seg_start {
                    valid = false;
                    break;
                }
                segments.push(value);
                if j < chars.len() && chars[j] == ':' && segments.len() < 3 {
                    j += 1;
                    continue;
                }
                break;
            }
            if valid && segments.len() >= 2 {
                let secs = if segments.len() == 2 {
                    segments[0] * 3600 + segments[1] * 60
                } else {
                    segments[0] * 3600 + segments[1] * 60 + segments[2]
                };
                let mut k = j;
                while k < chars.len() && chars[k] == ' ' {
                    k += 1;
                }
                let side = if k < chars.len()
                    && (chars[k] == 'L' || chars[k] == 'R' || chars[k] == 'l' || chars[k] == 'r')
                    && (k + 1 >= chars.len() || !chars[k + 1].is_alphabetic())
                {
                    Some(chars[k].to_ascii_lowercase())
                } else if word_at(&lower, k, "left") {
                    Some('l')
                } else if word_at(&lower, k, "right") {
                    Some('r')
                } else {
                    None
                };
                if let Some(side) = side {
                    let minutes = if secs > 0 { (secs + 59) / 60 } else { 0 };
                    if side == 'l' {
                        left += minutes;
                    } else {
                        right += minutes;
                    }
                    found = true;
                    i = k + 1;
                    continue;
                }
            }
            i += 1;
        }

        // "7 min left" / "left: 7 min" style tokens. Tokens that are part of
        // a colon time already handled above (00:07R) are skipped here.
        for token in scan_number_tokens(field) {
            let part_of_colon_time = (token.start > 0 && chars[token.start - 1] == ':')
                || (token.end < chars.len() && chars[token.end] == ':');
            if part_of_colon_time {
                continue;
            }
            if token.unit == "l" || token.unit == "r" {
                // Bare "7R" / "8L" (a litre bottle of 7+ is not a thing).
                let minutes = token.value.ceil() as i64;
                if minutes > 0 {
                    if token.unit == "l" {
                        left += minutes;
                    } else {
                        right += minutes;
                    }
                    found = true;
                }
                continue;
            }
            let minutes = match token.unit.as_str() {
                "m" | "min" | "mins" | "minute" | "minutes" => token.value.ceil() as i64,
                "h" | "hr" | "hrs" | "hour" | "hours" => (token.value * 60.0).ceil() as i64,
                "" => token.value.ceil() as i64,
                _ => continue,
            };
            if minutes <= 0 {
                continue;
            }
            let side = if word_near(&lower, token.start, token.end, "left") {
                Some('l')
            } else if word_near(&lower, token.start, token.end, "right") {
                Some('r')
            } else {
                None
            };
            if let Some(side) = side {
                if side == 'l' {
                    left += minutes;
                } else {
                    right += minutes;
                }
                found = true;
            }
        }
    }
    (left, right, found)
}

fn word_at(lower: &str, char_pos: usize, word: &str) -> bool {
    // `lower` is indexed by bytes here; side tokens are ASCII in practice,
    // and callers pass a char index from a token inside the same string.
    let byte_pos = lower
        .char_indices()
        .nth(char_pos)
        .map(|(index, _)| index)
        .unwrap_or(lower.len());
    lower[byte_pos..].starts_with(word)
}

fn word_near(lower: &str, token_start: usize, token_end: usize, word: &str) -> bool {
    let chars: Vec<char> = lower.chars().collect();
    let window_start = token_start.saturating_sub(24);
    let window_end = (token_end + 24).min(chars.len());
    let window: String = chars[window_start..window_end].iter().collect();
    // Word boundaries on both sides.
    let mut start = 0;
    while let Some(pos) = window[start..].find(word) {
        let pos = start + pos;
        let before_ok = pos == 0
            || !window[..pos]
                .chars()
                .last()
                .map(|ch| ch.is_alphabetic())
                .unwrap_or(false);
        let after_index = pos + word.len();
        let after_ok = after_index >= window.len()
            || !window[after_index..]
                .chars()
                .next()
                .map(|ch| ch.is_alphabetic())
                .unwrap_or(false);
        if before_ok && after_ok {
            return true;
        }
        start = pos + word.len();
    }
    false
}

fn weight_in_field(field: &str, allow_bare: bool) -> Option<i64> {
    let tokens = scan_number_tokens(field);
    let mut total = 0.0f64;
    let mut found = false;
    for token in &tokens {
        let grams = match token.unit.as_str() {
            "kg" | "kgs" | "kilogram" | "kilograms" | "kilogramme" | "kilogrammes" => {
                token.value * 1000.0
            }
            "g" | "gram" | "grams" | "gramme" | "grammes" => token.value,
            "lb" | "lbs" | "pound" | "pounds" => token.value * 453.592_37,
            "oz" | "ounce" | "ounces" => token.value * 28.349_523_125,
            _ => continue,
        };
        total += grams;
        found = true;
    }
    if found {
        let grams = total.round() as i64;
        return if grams > 0 { Some(grams) } else { None };
    }
    if allow_bare {
        let value = pure_number(field)?;
        if value >= 100.0 {
            Some(value.round() as i64)
        } else if value > 0.0 {
            Some((value * 453.592_37).round() as i64)
        } else {
            None
        }
    } else {
        None
    }
}

fn length_in_field(field: &str, allow_bare: bool) -> Option<i64> {
    let tokens = scan_number_tokens(field);
    let mut total = 0.0f64;
    let mut found = false;
    for token in &tokens {
        let mm = match token.unit.as_str() {
            "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => token.value,
            "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => {
                token.value * 10.0
            }
            "m" | "meter" | "meters" | "metre" | "metres" => token.value * 1000.0,
            "in" | "inch" | "inches" => token.value * 25.4,
            "ft" | "foot" | "feet" => token.value * 304.8,
            _ => continue,
        };
        total += mm;
        found = true;
    }
    if found {
        let mm = total.round() as i64;
        return if mm > 0 { Some(mm) } else { None };
    }
    if allow_bare {
        let value = pure_number(field)?;
        if value >= 100.0 {
            Some(value.round() as i64)
        } else if value > 0.0 {
            Some((value * 10.0).round() as i64)
        } else {
            None
        }
    } else {
        None
    }
}

fn parse_temperature(fields: &[&str]) -> Option<f64> {
    for field in fields {
        for token in scan_number_tokens(field) {
            let lower = field.to_lowercase();
            let chars: Vec<char> = lower.chars().collect();
            let mut k = token.end;
            while k < chars.len() && chars[k] == ' ' {
                k += 1;
            }
            let tail: String = chars[k..].iter().collect();
            let after_degree = tail.strip_prefix('°').unwrap_or("");
            let fahrenheit = token.unit == "°f"
                || token.unit == "f"
                || after_degree.starts_with('f')
                || tail.starts_with("fahrenheit")
                || tail.starts_with("degf");
            let celsius = token.unit == "°c"
                || token.unit == "c"
                || after_degree.starts_with('c')
                || tail.starts_with("celsius")
                || tail.starts_with("centigrade")
                || tail.starts_with("degc");
            if fahrenheit && !celsius {
                return Some((token.value - 32.0) * 5.0 / 9.0);
            }
            if celsius && !fahrenheit {
                return Some(token.value);
            }
        }
        if let Some(value) = pure_number(field) {
            if (30.0..=45.0).contains(&value) {
                return Some(value);
            }
            if (86.0..=113.0).contains(&value) {
                return Some((value - 32.0) * 5.0 / 9.0);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(offset: i32) -> ImportContext {
        ImportContext {
            family_id: 1,
            child_id: 2,
            created_by: 3,
            created_at: 1_800_000_000,
            now: 1_800_000_000,
            offset,
            earliest_ts: 0,
            tracked_kinds: crate::db::default_tracked_kinds(),
        }
    }

    const HEADER: &str =
        "Type,Start,End,Duration,Start Condition,Start Location,End Condition,Notes\n";

    fn import(csv: &str) -> PreparedImport {
        prepare_import(csv, &ctx(300), &[]).unwrap()
    }

    #[test]
    fn csv_parser_handles_quotes_commas_and_newlines() {
        let records = parse_csv("a,\"b,c\",\"x\"\"y\"\r\n1,\"line1\nline2\",3\n");
        assert_eq!(records.len(), 2);
        assert_eq!(records[0], vec!["a", "b,c", "x\"y"]);
        assert_eq!(records[1], vec!["1", "line1\nline2", "3"]);
    }

    #[test]
    fn imports_each_huckleberry_type() {
        let csv = format!(
            "{HEADER}\
             Sleep,2026-01-05 19:32,2026-01-06 06:12,10:40,Rocked to sleep,Crib,Woke on own,\"dim room, white noise\"\n\
             \"Feed, breast\",2026-01-05 08:00,2026-01-05 08:13,00:13,00:07R,Breast,00:06L,\n\
             \"Feed, bottle\",2026-01-05 12:00,,,Formula,Bottle,4.5oz,\n\
             Diaper,2026-01-05 09:15,,Yellow,,,Pee,\n\
             Pump,2026-01-05 10:00,2026-01-05 10:15,00:15,100ml,,120ml,\n\
             Growth,2026-01-05 11:00,,,17.94lbs,2.38ft,13.5in,\n\
             Meds,2026-01-05 07:00,,,2.5ml,Tylenol,,\n\
             Solids,2026-01-05 18:00,,,Avocado,,,\n\
             Temperature,2026-01-05 20:00,,,99.1°F,,,\n\
             \"Tummy Time\",2026-01-05 15:00,2026-01-05 15:10,00:10,,,,\n"
        );
        let prepared = import(&csv);
        assert_eq!(prepared.report.imported, 10, "{:?}", prepared.report.skip_reasons);
        let by_kind = |kind: &str| prepared.events.iter().find(|e| e.kind == kind).unwrap();

        let sleep = by_kind("sleep");
        assert_eq!(sleep.ended_at.unwrap() - sleep.started_at, 10 * 3600 + 40 * 60);
        assert!(sleep.note.as_deref().unwrap().contains("dim room, white noise"));
        assert!(sleep.note.as_deref().unwrap().contains("Crib"));

        let nursing = by_kind("nursing");
        assert_eq!(nursing.right_minutes, Some(7));
        assert_eq!(nursing.left_minutes, Some(6));

        let bottle = by_kind("bottle");
        assert_eq!(bottle.amount_ml, Some(133));
        assert_eq!(bottle.subtype.as_deref(), Some("formula"));

        let diaper = by_kind("diaper");
        assert_eq!(diaper.subtype.as_deref(), Some("wet"));
        assert_eq!(diaper.note.as_deref(), Some("Color: Yellow"));

        let pump = by_kind("pumping");
        assert_eq!(pump.amount_ml, Some(220));
        assert_eq!(pump.duration_minutes, Some(15));

        let growth = by_kind("growth");
        assert_eq!(growth.weight_g, Some(8137));
        assert_eq!(growth.height_mm, Some(725));
        assert_eq!(growth.head_mm, Some(343));

        let medicine = by_kind("medicine");
        assert_eq!(medicine.label.as_deref(), Some("Tylenol"));
        assert_eq!(medicine.dose.as_deref(), Some("2.5ml"));

        assert_eq!(by_kind("solids").label.as_deref(), Some("Avocado"));
        let temp = by_kind("temperature").temperature_c.unwrap();
        assert!((temp - 37.28).abs() < 0.01, "{temp}");
        assert_eq!(by_kind("activity").label.as_deref(), Some("Tummy Time"));
    }

    #[test]
    fn times_are_read_as_local_wall_clock() {
        // UTC-5: JS getTimezoneOffset() is +300. 19:32 local = 00:32 UTC next day.
        let prepared = import(&format!(
            "{HEADER}Diaper,2026-01-05 19:32,,,Wet,,,,\n"
        ));
        let event = &prepared.events[0];
        assert_eq!(format_local_via_domain(event.started_at), "2026-01-05");
        assert_eq!(event.started_at, 1_767_659_520);
    }

    fn format_local_via_domain(ts: i64) -> String {
        crate::domain::local_dt(ts, 300).format("%Y-%m-%d").to_string()
    }

    #[test]
    fn sleep_without_end_uses_duration_and_bad_rows_are_counted() {
        let csv = format!(
            "{HEADER}\
             Sleep,2026-01-05 13:00,,01:30,,,,\n\
             Sleep,2026-01-05 20:00,,,,,,\n\
             \"Feed, bottle\",2026-01-05 12:00,,,Formula,Bottle,,\n\
             Diaper,not-a-time,,,Wet,,,,\n"
        );
        let prepared = import(&csv);
        assert_eq!(prepared.report.imported, 1);
        assert_eq!(prepared.events[0].ended_at.unwrap() - prepared.events[0].started_at, 5400);
        assert_eq!(prepared.report.skipped, 3);
        assert_eq!(prepared.report.skip_reasons.get("sleep without an end time"), Some(&1));
        assert_eq!(prepared.report.skip_reasons.get("bottle without an amount"), Some(&1));
        assert_eq!(prepared.report.skip_reasons.get("invalid start time"), Some(&1));
    }

    #[test]
    fn duplicate_rows_are_skipped_as_a_multiset() {
        let csv = format!(
            "{HEADER}\
             Diaper,2026-01-05 09:15,,,Wet,,,,\n\
             Diaper,2026-01-05 09:15,,,Wet,,,,\n"
        );
        let first = import(&csv);
        assert_eq!(first.report.imported, 2);

        let existing: Vec<Event> = first
            .events
            .iter()
            .cloned()
            .map(|new| Event {
                id: 0,
                family_id: new.family_id,
                child_id: new.child_id,
                kind: new.kind,
                started_at: new.started_at,
                ended_at: new.ended_at,
                amount_ml: new.amount_ml,
                duration_minutes: new.duration_minutes,
                left_minutes: new.left_minutes,
                right_minutes: new.right_minutes,
                label: new.label,
                dose: new.dose,
                subtype: new.subtype,
                note: new.note,
                weight_g: new.weight_g,
                height_mm: new.height_mm,
                head_mm: new.head_mm,
                temperature_c: new.temperature_c,
                created_by: new.created_by,
                created_at: new.created_at,
                created_by_name: String::new(),
            })
            .collect();
        // One copy already in the DB: only the second identical row is new.
        let second = prepare_import(&csv, &ctx(300), &existing[..1]).unwrap();
        assert_eq!(second.report.imported, 1);
        assert_eq!(second.report.duplicates, 1);
        let third = prepare_import(&csv, &ctx(300), &existing).unwrap();
        assert_eq!(third.report.imported, 0);
        assert_eq!(third.report.duplicates, 2);
    }

    #[test]
    fn rejects_non_huckleberry_files() {
        assert!(prepare_import("a,b,c\n1,2,3\n", &ctx(0), &[]).is_err());
        assert!(prepare_import("", &ctx(0), &[]).is_err());
        assert!(prepare_import(HEADER, &ctx(0), &[]).is_err());
    }

    #[test]
    fn rows_before_birth_and_in_the_future_are_skipped() {
        let mut context = ctx(0);
        context.earliest_ts = parse_csv_datetime("2026-01-01 00:00", 0).unwrap();
        context.now = parse_csv_datetime("2026-02-01 00:00", 0).unwrap();
        let csv = format!(
            "{HEADER}\
             Diaper,2025-12-31 23:00,,,Wet,,,,\n\
             Diaper,2026-03-01 09:00,,,Wet,,,,\n\
             Diaper,2026-01-15 09:00,,,Wet,,,,\n"
        );
        let prepared = prepare_import(&csv, &context, &[]).unwrap();
        assert_eq!(prepared.report.imported, 1);
        assert_eq!(prepared.report.skip_reasons.get("before birth date"), Some(&1));
        assert_eq!(prepared.report.skip_reasons.get("in the future"), Some(&1));
    }

    #[test]
    fn import_rejects_zero_bottle_amount() {
        let prepared = import(&format!(
            "{HEADER}Bottle,2026-01-05 09:00,2026-01-05 09:10,00:10:00,Formula,0ml,,\n"
        ));
        assert_eq!(prepared.report.imported, 0);
        assert_eq!(prepared.report.skipped, 1);
        assert_eq!(
            prepared.report.skip_reasons.get("bottle amount out of range"),
            Some(&1)
        );
    }

    #[test]
    fn import_rejects_zero_pump_amount() {
        let prepared = import(&format!(
            "{HEADER}Pump,2026-01-05 10:00,2026-01-05 10:20,00:20,0ml,,,\n"
        ));
        assert_eq!(prepared.report.imported, 0);
        assert_eq!(prepared.report.skipped, 1);
        assert_eq!(
            prepared.report.skip_reasons.get("pump amount out of range"),
            Some(&1)
        );
    }

    #[test]
    fn pump_total_amount_is_not_double_counted() {
        let prepared = import(&format!(
            "{HEADER}Pump,2026-01-05 10:00,2026-01-05 10:20,00:20,100ml,220ml,120ml,\n"
        ));
        assert_eq!(prepared.events[0].amount_ml, Some(220));

        // A bare Duration is minutes, not a volume.
        let prepared = import(&format!(
            "{HEADER}Pump,2026-01-05 10:00,,15,,,,\n"
        ));
        assert_eq!(prepared.events[0].amount_ml, None);
        assert_eq!(prepared.events[0].duration_minutes, Some(15));
    }

    #[test]
    fn potty_rows_are_kept_as_diapers_with_a_potty_note() {
        let prepared = import(&format!(
            "{HEADER}Potty,2026-01-05 09:15,,,Pee,,,,\n"
        ));
        assert_eq!(prepared.report.imported, 1);
        let event = &prepared.events[0];
        assert_eq!(event.kind, "diaper");
        assert_eq!(event.subtype.as_deref(), Some("wet"));
        assert_eq!(event.note.as_deref(), Some("Potty"));
    }

    #[test]
    fn summary_mentions_counts_and_duplicate_skips() {
        let prepared = import(&format!(
            "{HEADER}Diaper,2026-01-05 09:15,,,Wet,,,,\nDiaper,2026-01-05 09:15,,,Wet,,,,\n"
        ));
        let text = prepared.report.summary("Berry", 300);
        assert!(text.contains("Imported 2 entries for Berry: 2 diapers"), "{text}");
        assert!(text.contains("Jan 5, 2026"), "{text}");
    }

    #[test]
    fn import_skips_kinds_the_family_turned_off() {
        let csv = format!(
            "{HEADER}Sleep,2026-03-10 22:00:00,2026-03-11 05:00:00,7:00:00,,,,\nBottle,2026-03-11 06:00:00,2026-03-11 06:10:00,00:10:00,Formula,120ml,,\n"
        );
        let mut context = ctx(300);
        context.tracked_kinds = vec!["sleep".to_string()]; // bottle turned off
        let prepared = prepare_import(&csv, &context, &[]).expect("parse");
        assert_eq!(prepared.report.imported, 1);
        assert_eq!(prepared.report.skipped, 1);
        assert_eq!(prepared.events.len(), 1);
        assert_eq!(prepared.events[0].kind, "sleep");
        assert_eq!(
            prepared.report.skip_reasons.get("tracker turned off"),
            Some(&1)
        );
    }

    #[test]
    fn import_allows_activity_even_when_not_a_tracked_kind() {
        let csv = format!(
            "{HEADER}Tummy time,2026-03-11 09:00:00,2026-03-11 09:10:00,00:10:00,,,,\n"
        );
        let mut context = ctx(300);
        context.tracked_kinds = vec!["sleep".to_string()]; // everything else off
        let prepared = prepare_import(&csv, &context, &[]).expect("parse");
        assert_eq!(prepared.report.imported, 1);
        assert_eq!(prepared.events[0].kind, "activity");
    }
}
