export type NursingSide = "left" | "right";

export interface SleepState {
  startedAt: number;
  endedAt: number | null;
  startedByName?: string;
  synced?: boolean;
}

export interface NursingState {
  startedAt: number;
  leftMs: number;
  rightMs: number;
  activeSide: NursingSide | null;
  sideSince: number | null;
  endedAt: number | null;
  legacy?: boolean;
  startedByName?: string;
  synced?: boolean;
}

export interface ServerTimerState {
  child_id: number | string;
  sleep?: {
    started_at: number | string;
    started_by?: string;
  } | null;
  nursing?: {
    started_at: number | string;
    active_side?: string;
    side_since?: number | string;
    left_seconds?: number | string;
    right_seconds?: number | string;
    started_by?: string;
  } | null;
  toast?: string;
}

export interface TimerError extends Error {
  timerMessage?: string;
}

export interface NavCacheEntry {
  html: string;
  at: number;
}

export interface PushResult {
  status: number;
  ok: boolean;
  json: any;
}

export interface PushRule {
  kind: string | null;
  action: string | null;
  enabled: boolean;
  delay_minutes: number;
}

export interface PushPrefs {
  device_id: string;
  enabled: boolean;
  notify_others: boolean;
  notify_self_other_devices: boolean;
  notify_origin_device: boolean;
  notify_external_self: boolean;
  notify_import_summary: boolean;
  child_ids: number[];
  detail_level: string;
  show_child_name: boolean;
  show_actor_name: boolean;
  show_details: boolean;
  show_free_text: boolean;
  time_style: string;
  badge_mode: string;
  quiet_start: string | null;
  quiet_end: string | null;
  quiet_mode: string;
  tz_offset_minutes: number;
  daily_recap_enabled: boolean;
  daily_recap_time: string | null;
  weekly_digest_enabled: boolean;
  weekly_digest_day: number;
  weekly_digest_time: string | null;
  rules: PushRule[];
}

export interface PushSubscriptionPrefs {
  id?: string | number;
  enabled?: boolean;
  notify_others?: boolean;
  notify_self_other_devices?: boolean;
  notify_origin_device?: boolean;
  notify_external_self?: boolean;
  notify_import_summary?: boolean;
  show_child_name?: boolean;
  show_actor_name?: boolean;
  show_details?: boolean;
  show_free_text?: boolean;
  detail_level?: string;
  time_style?: string;
  badge_mode?: string;
  quiet_mode?: string;
  quiet_start_minutes?: number | null;
  quiet_end_minutes?: number | null;
  daily_recap_enabled?: boolean;
  daily_recap_time_minutes?: number | null;
  weekly_digest_enabled?: boolean;
  weekly_digest_day?: number;
  weekly_digest_time_minutes?: number | null;
  child_ids?: number[];
  rules?: PushRule[];
}
