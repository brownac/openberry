import { showToast } from "./ui";
import { locale, t, tn } from "./i18n";

// ---------------------------------------------------------------- Offline action queue
// Creating a log while offline saves the form in localStorage. When the
// browser comes back online (or on the next page load) each entry is posted
// with its client_key, and the server returns the existing event if the same
// key arrives twice, so retries never create duplicate logs.
//
// Edits and deletes are queued too. Replays are FIFO. A delete queued for an
// event collapses any queued edit for that same event. An edit queued for an
// event replaces an earlier queued edit (last-write-wins). Deleting an unsynced
// queued create is a local discard (the queue panel exposes Discard). Conflicts
// are handled safely: a delete replay that 404s is treated as done (the log is
// already gone); an edit replay that 404s is marked failed so the user can see it.
type QueueAction = "create" | "update" | "delete";
type QueueStatus = "pending" | "synced" | "failed";

interface QueuedLog {
  id: string;
  action: QueueAction;
  kind: string;
  label: string;
  url: string;
  method: "POST";
  body: string;
  createdAt: number;
  status: QueueStatus;
  error?: string;
  eventId?: number;
  clientKey?: string;
}

interface PendingSubmission {
  action: QueueAction;
  url: string;
  body: URLSearchParams;
  kind: string;
  label: string;
  eventId?: number;
}

const QUEUE_KEY = "openberry:offline-queue";
const SYNCED_VISIBLE_MS = 4000;
const pendingSubmissions = new Map<HTMLFormElement, PendingSubmission>();
const cleanupTimers = new Map<string, number>();
let syncing = false;

const KIND_LABELS: Record<string, string> = {
  sleep: "tracker.sleep",
  nursing: "tracker.nursing",
  bottle: "tracker.bottle",
  diaper: "tracker.diaper",
  pumping: "tracker.pumping",
  solids: "tracker.solids",
  growth: "tracker.growth",
  medicine: "tracker.medicine",
  vaccination: "tracker.vaccination",
  temperature: "tracker.temperature",
  milestone: "tracker.milestone",
  activity: "tracker.activity",
};

const actionVerb = (action: QueueAction): string => {
  if (action === "update") return t("offline.edit");
  if (action === "delete") return t("offline.delete");
  return t("common.log");
};

const newClientKey = (): string => {
  if (window.crypto && typeof window.crypto.randomUUID === "function") {
    return window.crypto.randomUUID();
  }
  return "q-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 14);
};

const asAction = (value: unknown): QueueAction => {
  return value === "update" || value === "delete" ? value : "create";
};

const asStatus = (value: unknown): QueueStatus => {
  return value === "synced" || value === "failed" ? value : "pending";
};

const loadQueue = (): QueuedLog[] => {
  try {
    const raw = window.localStorage.getItem(QUEUE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const out: QueuedLog[] = [];
    parsed.forEach((item) => {
      if (!item || typeof item !== "object") return;
      const rec = item as Record<string, unknown>;
      if (typeof rec.id !== "string") return;
      // Backward compat: v1 entries were create-only and had only body/kind/label/status.
      const action = asAction(rec.action);
      const url =
        typeof rec.url === "string" && rec.url.startsWith("/events")
          ? rec.url
          : "/events";
      const body = typeof rec.body === "string" ? rec.body : "";
      if (!body && action === "create") return;
      const kind = typeof rec.kind === "string" && rec.kind ? rec.kind : "log";
      const label =
        typeof rec.label === "string" && rec.label
          ? rec.label
          : t(KIND_LABELS[kind] || "offline.log_entry");
      const eventId =
        typeof rec.eventId === "number" && Number.isFinite(rec.eventId)
          ? rec.eventId
          : undefined;
      const clientKey = typeof rec.clientKey === "string" ? rec.clientKey : undefined;
      out.push({
        id: rec.id,
        action,
        kind,
        label,
        url,
        method: "POST",
        body,
        createdAt: typeof rec.createdAt === "number" ? rec.createdAt : Date.now(),
        status: asStatus(rec.status),
        error: typeof rec.error === "string" ? rec.error : undefined,
        eventId,
        clientKey,
      });
    });
    return out;
  } catch (error) {
    return [];
  }
};

const saveQueue = (items: QueuedLog[]): void => {
  try {
    if (!items.length) window.localStorage.removeItem(QUEUE_KEY);
    else window.localStorage.setItem(QUEUE_KEY, JSON.stringify(items));
  } catch (error) {}
};

const scheduleSyncedCleanup = (id: string): void => {
  if (cleanupTimers.has(id)) return;
  const timer = window.setTimeout(() => {
    cleanupTimers.delete(id);
    saveQueue(loadQueue().filter((item) => item.id !== id));
    renderQueue();
  }, SYNCED_VISIBLE_MS);
  cleanupTimers.set(id, timer);
};

const displayLabel = (item: QueuedLog): string => {
  const base = item.label || t(KIND_LABELS[item.kind] || "offline.log_entry");
  if (item.action === "create") return base;
  const label = locale.toLowerCase().startsWith("en") ? base.toLowerCase() : base;
  return t("offline.verb_label", { verb: actionVerb(item.action), label });
};

const statusText = (item: QueuedLog): string => {
  if (item.status === "pending") {
    if (item.action === "delete") return t("offline.delete_waiting_to_sync");
    if (item.action === "update") return t("offline.edit_waiting_to_sync");
    return t("offline.waiting_to_sync");
  }
  if (item.status === "synced") {
    if (item.action === "delete") return t("push.action_deleted");
    if (item.action === "update") return t("offline.edit_synced");
    return t("offline.synced");
  }
  if (item.action === "delete") return t("offline.delete_failed");
  if (item.action === "update") return t("offline.edit_failed");
  return t("offline.failed_to_sync");
};

const renderQueue = (): void => {
  const container = document.getElementById("offline-queue");
  if (!container) return;
  const items = loadQueue();
  if (!items.length) {
    container.hidden = true;
    container.textContent = "";
    syncRowStates();
    return;
  }
  container.hidden = false;
  container.textContent = "";
  const heading = document.createElement("div");
  heading.className = "offline-queue-head";
  const pending = items.filter((item) => item.status === "pending").length;
  const pendingLabel = tn("offline.1_change_waiting_to_sync", pending);
  heading.textContent = pending
    ? t("offline.offline_changes_pending", { pending: pendingLabel })
    : t("offline.offline_changes");
  container.appendChild(heading);
  items.forEach((item) => {
    if (item.status === "synced") scheduleSyncedCleanup(item.id);
    const row = document.createElement("div");
    row.className = "offline-queue-item";
    row.setAttribute("data-queue-item", item.id);
    row.setAttribute("data-queue-action", item.action);
    const label = document.createElement("span");
    label.className = "offline-queue-label";
    label.textContent = displayLabel(item);
    row.appendChild(label);
    const status = document.createElement("span");
    status.className = "offline-queue-status status-" + item.status;
    status.textContent = statusText(item);
    row.appendChild(status);
    if (item.status !== "synced") {
      if (item.error) row.title = item.error;
      const actions = document.createElement("span");
      actions.className = "offline-queue-actions";
      if (item.status === "failed") {
        const retry = document.createElement("button");
        retry.type = "button";
        retry.className = "btn btn-ghost btn-small";
        retry.setAttribute("data-queue-retry", item.id);
        retry.textContent = t("offline.retry");
        actions.appendChild(retry);
      }
      const discard = document.createElement("button");
      discard.type = "button";
      discard.className = "btn btn-ghost btn-small";
      discard.setAttribute("data-queue-discard", item.id);
      discard.textContent = t("common.discard");
      actions.appendChild(discard);
      row.appendChild(actions);
    }
    container.appendChild(row);
  });
  syncRowStates();
};

const parseEventId = (url: string): number | undefined => {
  const match = url.match(/^\/events\/(\d+)(?:\/delete)?(?:\?|$)/);
  if (!match) return undefined;
  const id = Number(match[1]);
  return Number.isFinite(id) && id > 0 ? id : undefined;
};

const kindFromEventRow = (eventId: number): string => {
  const row = rowForEvent(eventId);
  if (!row) return "log";
  const badge = row.querySelector<HTMLElement>(".log-badge");
  if (!badge) return "log";
  const classes = Array.from(badge.classList);
  const found = classes.find((name) => name.startsWith("badge-") && name !== "log-badge");
  if (!found) return "log";
  return found.replace(/^badge-/, "") || "log";
};

const labelFromEventRow = (eventId: number): string => {
  const row = rowForEvent(eventId);
  if (!row) return t("offline.log_entry");
  const strong = row.querySelector("strong");
  const text = strong?.textContent?.trim();
  return text || t("offline.log_entry");
};

const rowForEvent = (eventId: number): HTMLElement | null => {
  const byId = document.getElementById(`log-${eventId}`);
  if (byId) return byId;
  const edit = document.querySelector<HTMLElement>(`[hx-get^="/events/${eventId}/edit"]`);
  if (edit) {
    const row = edit.closest<HTMLElement>(".recent-item, .log-row, li");
    if (row) return row;
  }
  const del = document.querySelector<HTMLElement>(`form[hx-post^="/events/${eventId}/delete"]`);
  if (del) {
    const row = del.closest<HTMLElement>(".recent-item, .log-row, li");
    if (row) return row;
  }
  return null;
};

const syncRowStates = (): void => {
  const items = loadQueue().filter((item) => item.status !== "synced");
  document.querySelectorAll<HTMLElement>("[data-offline-pending]").forEach((el) => {
    el.removeAttribute("data-offline-pending");
    el.removeAttribute("data-offline-pending-label");
    el.classList.remove("is-offline-pending");
    el.querySelectorAll<HTMLElement>(".log-actions button[disabled], .log-actions input[disabled]").forEach((btn) => {
      btn.removeAttribute("disabled");
    });
  });
  // Remove any injected markers we added.
  document.querySelectorAll<HTMLElement>(".offline-row-marker").forEach((el) => el.remove());

  items.forEach((item) => {
    if (!item.eventId) return;
    const row = rowForEvent(item.eventId);
    if (!row) return;
    if (item.action === "delete") {
      row.setAttribute("data-offline-pending", "delete");
      row.classList.add("is-offline-pending");
      row.querySelectorAll<HTMLElement>(".log-actions button, .log-actions a, .log-actions input").forEach((el) => {
        el.setAttribute("disabled", "true");
      });
      addRowMarker(row, t("offline.delete_waiting_to_sync"));
    } else if (item.action === "update") {
      // Don't override a delete marker.
      if (row.getAttribute("data-offline-pending") === "delete") return;
      row.setAttribute("data-offline-pending", "update");
      row.classList.add("is-offline-pending");
      addRowMarker(row, t("offline.edit_waiting_to_sync"));
    }
  });
};

const addRowMarker = (row: HTMLElement, text: string): void => {
  if (row.querySelector(".offline-row-marker")) return;
  const copy = row.querySelector(".recent-copy, .log-copy");
  if (!copy) return;
  const marker = document.createElement("small");
  marker.className = "offline-row-marker offline-queue-status status-pending";
  marker.textContent = text;
  copy.appendChild(marker);
};

const closeLogDialog = (form: HTMLFormElement): void => {
  const dialog = form.closest("dialog") as HTMLDialogElement | null;
  if (dialog && typeof dialog.close === "function") dialog.close();
  form.reset();
  form.querySelectorAll(".form-error").forEach((slot) => {
    slot.textContent = "";
  });
};

const closeEditDialog = (): void => {
  const dialog = document.getElementById("edit-dialog") as HTMLDialogElement | null;
  if (dialog && typeof dialog.close === "function") dialog.close();
};

const formActionUrl = (form: HTMLFormElement): string => {
  const post = form.getAttribute("hx-post") || "";
  if (post) return post;
  return form.getAttribute("action") || "";
};

type ClassifiedForm = { action: QueueAction; url: string; eventId?: number };

const classifyForm = (form: HTMLFormElement): ClassifiedForm | null => {
  const url = formActionUrl(form);
  if (!url.startsWith("/events")) return null;
  if (url === "/events") return { action: "create", url };
  const deleteMatch = url.match(/^\/events\/(\d+)\/delete(?:\?|$)/);
  if (deleteMatch) {
    return { action: "delete", url, eventId: Number(deleteMatch[1]) };
  }
  const updateMatch = url.match(/^\/events\/(\d+)(?:\?|$)/);
  if (updateMatch) {
    return { action: "update", url, eventId: Number(updateMatch[1]) };
  }
  return null;
};

const logFormFor = (elt: EventTarget | null): { form: HTMLFormElement; info: ClassifiedForm } | null => {
  if (!(elt instanceof Element)) return null;
  const form = elt instanceof HTMLFormElement ? elt : elt.closest("form");
  if (!(form instanceof HTMLFormElement)) return null;
  const info = classifyForm(form);
  if (!info) return null;
  return { form, info };
};

const submissionLabel = (form: HTMLFormElement, info: ClassifiedForm, kind: string): string => {
  if (info.action === "create") return t(KIND_LABELS[kind] || "offline.log_entry");
  if (info.eventId) {
    const fromRow = labelFromEventRow(info.eventId);
    if (fromRow && fromRow !== t("offline.log_entry")) return fromRow;
  }
  if (info.action === "update") {
    const heading = form.querySelector<HTMLElement>("#edit-event-title");
    const text = heading?.textContent?.replace(/^Edit\s+/i, "").trim();
    if (text) return text.charAt(0).toUpperCase() + text.slice(1);
  }
  return t(KIND_LABELS[kind] || "offline.log_entry");
};

const enqueueSubmission = (submission: PendingSubmission): void => {
  const items = loadQueue();

  if (submission.action === "delete" && submission.eventId) {
    // Collapse: delete supersedes any queued edit for the same event.
    const remaining = items.filter(
      (item) => !(item.eventId === submission.eventId && item.action === "update" && item.status !== "synced")
    );
    // Avoid duplicate delete.
    if (remaining.some((item) => item.eventId === submission.eventId && item.action === "delete" && item.status !== "synced")) {
      saveQueue(remaining);
      renderQueue();
      return;
    }
    items.length = 0;
    remaining.forEach((item) => items.push(item));
  }

  if (submission.action === "update" && submission.eventId) {
    // If a delete is already queued, do nothing.
    if (items.some((item) => item.eventId === submission.eventId && item.action === "delete" && item.status !== "synced")) {
      return;
    }
    // Collapse: last-write-wins for queued edits.
    const existing = items.find(
      (item) => item.eventId === submission.eventId && item.action === "update" && item.status !== "synced"
    );
    if (existing) {
      existing.body = submission.body.toString();
      existing.status = "pending";
      existing.error = undefined;
      existing.createdAt = Date.now();
      existing.label = submission.label;
      existing.url = submission.url;
      saveQueue(items);
      renderQueue();
      return;
    }
  }

  const entry: QueuedLog = {
    id: newClientKey(),
    action: submission.action,
    kind: submission.kind,
    label: submission.label,
    url: submission.url,
    method: "POST",
    body: submission.body.toString(),
    createdAt: Date.now(),
    status: "pending",
    eventId: submission.eventId,
  };
  if (submission.action === "create") {
    const clientKey = submission.body.get("client_key") || undefined;
    if (clientKey) entry.clientKey = clientKey;
  }
  items.push(entry);
  saveQueue(items);
  renderQueue();
};

document.body.addEventListener("htmx:configRequest", (event) => {
  const detail = (event as CustomEvent).detail;
  const found = logFormFor(detail && detail.elt);
  if (!found) return;
  const { form, info } = found;
  const params =
    detail.parameters && typeof detail.parameters === "object" ? detail.parameters : {};
  const body = new URLSearchParams();
  Object.keys(params).forEach((name) => {
    const value = (params as Record<string, unknown>)[name];
    if (value !== null && value !== undefined) body.append(name, String(value));
  });

  if (info.action === "create") {
    const key = newClientKey();
    (params as Record<string, unknown>).client_key = key;
    if (!body.get("client_key")) body.set("client_key", key);
  }

  const kind =
    body.get("kind") ||
    (info.eventId ? kindFromEventRow(info.eventId) : "log") ||
    "log";
  pendingSubmissions.set(form, {
    action: info.action,
    url: info.url,
    body,
    kind,
    label: submissionLabel(form, info, kind),
    eventId: info.eventId,
  });
});

const optimisticApply = (submission: PendingSubmission): void => {
  if (submission.action === "delete" && submission.eventId) {
    const row = rowForEvent(submission.eventId);
    if (row) {
      row.classList.add("is-offline-pending");
      row.setAttribute("data-offline-pending", "delete");
      row.querySelectorAll<HTMLElement>(".log-actions button, .log-actions a, .log-actions input").forEach((el) => {
        el.setAttribute("disabled", "true");
      });
      addRowMarker(row, t("offline.delete_waiting_to_sync"));
    }
  }
  if (submission.action === "update" && submission.eventId) {
    const row = rowForEvent(submission.eventId);
    if (row) {
      row.classList.add("is-offline-pending");
      row.setAttribute("data-offline-pending", "update");
      addRowMarker(row, t("offline.edit_waiting_to_sync"));
    }
  }
};

document.body.addEventListener("htmx:beforeRequest", (event) => {
  const detail = (event as CustomEvent).detail;
  const found = logFormFor(detail && detail.elt);
  if (!found || navigator.onLine !== false) return;
  event.preventDefault();
  const { form, info } = found;
  const submission = pendingSubmissions.get(form);
  pendingSubmissions.delete(form);
  if (!submission) return;
  enqueueSubmission(submission);
  optimisticApply(submission);
  if (info.action === "create") {
    closeLogDialog(form);
    showToast(t("offline.saved_offline_it_will_sync_when_you_reconnect"));
  } else if (info.action === "update") {
    closeEditDialog();
    showToast(t("offline.edit_saved_offline_it_will_sync_when_you_reconnect"));
  } else {
    showToast(t("offline.delete_saved_offline_it_will_sync_when_you_reconnect"));
  }
});

document.body.addEventListener("htmx:sendError", (event) => {
  const detail = (event as CustomEvent).detail;
  const found = logFormFor(detail && detail.elt);
  if (!found) return;
  const { form, info } = found;
  const submission = pendingSubmissions.get(form);
  pendingSubmissions.delete(form);
  if (!submission) return;
  enqueueSubmission(submission);
  optimisticApply(submission);
  if (info.action === "create") {
    closeLogDialog(form);
    showToast(t("offline.connection_lost_saved_offline_and_will_sync_later"));
  } else if (info.action === "update") {
    closeEditDialog();
    showToast(t("offline.connection_lost_edit_saved_offline_and_will_sync_later"));
  } else {
    showToast(t("offline.connection_lost_delete_saved_offline_and_will_sync_later"));
  }
});

const clearPending = (event: Event): void => {
  const detail = (event as CustomEvent).detail;
  const found = logFormFor(detail && detail.elt);
  if (found) pendingSubmissions.delete(found.form);
};
document.body.addEventListener("htmx:afterRequest", clearPending);
document.body.addEventListener("htmx:responseError", clearPending);

const errorFromResponse = (text: string): string => {
  try {
    const doc = new DOMParser().parseFromString(text, "text/html");
    const slot = doc.querySelector(".form-error");
    if (slot && slot.textContent && slot.textContent.trim()) {
      return slot.textContent.trim();
    }
  } catch (error) {}
  return t("offline.the_server_rejected_this_change");
};

const syncQueue = async (includeFailed = false): Promise<void> => {
  if (syncing || navigator.onLine === false) return;
  const work = loadQueue().filter(
    (item) => item.status === "pending" || (includeFailed && item.status === "failed")
  );
  if (!work.length) return;
  syncing = true;
  let syncedCount = 0;
  let hadDelete = false;
  for (const item of work) {
    const live = loadQueue().find((entry) => entry.id === item.id);
    if (!live || (live.status !== "pending" && !(includeFailed && live.status === "failed"))) continue;
    // If a delete for this event was queued after this update, skip the update.
    if (item.action === "update" && item.eventId) {
      const currentQueue = loadQueue();
      const superseded = currentQueue.some(
        (other) => other.id !== item.id && other.eventId === item.eventId && other.action === "delete" && other.status !== "synced"
      );
      if (superseded) {
        const items = loadQueue().filter((entry) => entry.id !== item.id);
        saveQueue(items);
        renderQueue();
        continue;
      }
    }
    try {
      const response = await fetch(item.url || "/events", {
        method: "POST",
        headers: {
          "HX-Request": "true",
          "Content-Type": "application/x-www-form-urlencoded;charset=UTF-8",
        },
        body: item.body,
        credentials: "same-origin",
      });
      const items = loadQueue();
      const current = items.find((entry) => entry.id === item.id);
      if (!current) continue;

      if (response.ok) {
        current.status = "synced";
        delete current.error;
        syncedCount += 1;
        if (current.action === "delete") hadDelete = true;
      } else if (response.status === 404 && (item.action === "delete" || item.action === "update")) {
        // Delete 404: already gone, desired state reached.
        if (item.action === "delete") {
          current.status = "synced";
          delete current.error;
          syncedCount += 1;
          hadDelete = true;
        } else {
          // Edit 404: the log was removed elsewhere.
          current.status = "failed";
          current.error = t("offline.this_log_no_longer_exists_discard_this_edit");
        }
      } else if (response.status < 500) {
        current.status = "failed";
        current.error = errorFromResponse(await response.text());
      } else {
        // Server trouble: keep it pending and retry on the next online event.
        saveQueue(items);
        renderQueue();
        break;
      }
      saveQueue(items);
      renderQueue();
    } catch (error) {
      break;
    }
  }
  syncing = false;
  renderQueue();
  if (syncedCount > 0) {
    showToast(
      tn("offline.offline_change_synced", syncedCount)
    );
    const path = window.location.pathname;
    const safeToReload =
      (path === "/app" || path === "/reports" || path === "/insights") &&
      !document.querySelector("dialog[open]");
    if (safeToReload) {
      window.location.reload();
    } else if (hadDelete) {
      // If we can't safely reload, at least unmark deleted rows.
      syncRowStates();
    }
  }
};

// Fallback for plain (non-htmx) POST forms to /events/* when offline.
document.addEventListener("submit", (event) => {
  const form = event.target;
  if (!(form instanceof HTMLFormElement)) return;
  if (form.getAttribute("hx-post") || form.getAttribute("hx-delete") || form.getAttribute("hx-put")) return;
  const method = (form.getAttribute("method") || "get").toLowerCase();
  if (method !== "post") return;
  const action = form.getAttribute("action") || "";
  if (!action.startsWith("/events/")) return;
  const deleteMatch = action.match(/^\/events\/(\d+)\/delete(?:\?|$)/);
  const updateMatch = action.match(/^\/events\/(\d+)(?:\?|$)/);
  let info: ClassifiedForm | null = null;
  if (deleteMatch) info = { action: "delete", url: action, eventId: Number(deleteMatch[1]) };
  else if (updateMatch) info = { action: "update", url: action, eventId: Number(updateMatch[1]) };
  if (!info) return;
  if (navigator.onLine !== false) return;
  event.preventDefault();
  const fd = new FormData(form);
  const body = new URLSearchParams();
  fd.forEach((value, key) => {
    if (typeof value === "string") body.append(key, value);
  });
  const kind = info.eventId ? kindFromEventRow(info.eventId) : "log";
  const submission: PendingSubmission = {
    action: info.action,
    url: info.url,
    body,
    kind,
    label: info.eventId ? labelFromEventRow(info.eventId) : t(KIND_LABELS[kind] || "offline.log_entry"),
    eventId: info.eventId,
  };
  enqueueSubmission(submission);
  optimisticApply(submission);
  if (info.action === "delete") {
    showToast(t("offline.delete_saved_offline_it_will_sync_when_you_reconnect"));
    // For the plain insights delete form, send the user back to insights context.
    const row = info.eventId ? rowForEvent(info.eventId) : null;
    if (row) {
      row.classList.add("is-offline-pending");
    } else {
      // No row on this page (insights uses a full form) - navigate back after queueing.
      const next = new URL(action, window.location.origin).searchParams.get("next") || "/insights";
      window.location.assign(next);
    }
  } else {
    showToast(t("offline.edit_saved_offline_it_will_sync_when_you_reconnect"));
  }
});

document.addEventListener("click", (event) => {
  const el = event.target instanceof Element ? event.target : null;
  if (!el) return;
  const retry = el.closest<HTMLElement>("[data-queue-retry]");
  if (retry) {
    const id = retry.getAttribute("data-queue-retry");
    const items = loadQueue().map((item) =>
      item.id === id ? { ...item, status: "pending" as const, error: undefined } : item
    );
    saveQueue(items);
    renderQueue();
    void syncQueue(false);
    return;
  }
  const discard = el.closest<HTMLElement>("[data-queue-discard]");
  if (discard) {
    const id = discard.getAttribute("data-queue-discard");
    const items = loadQueue();
    const target = items.find((item) => item.id === id);
    // Discarding a pending create is a local collapse (never synced) - this is the safe choice.
    saveQueue(items.filter((item) => item.id !== id));
    renderQueue();
    // If we discarded a pending delete, restore row interactivity.
    if (target && target.eventId) syncRowStates();
  }
});

// When the user comes back online, replay. Also re-apply row markers after
// htmx swaps (e.g. after a navigation/swap refreshes the list).
window.addEventListener("online", () => {
  void syncQueue(false);
});

document.body.addEventListener("htmx:afterSwap", () => {
  syncRowStates();
});
document.body.addEventListener("htmx:load", () => {
  syncRowStates();
});

renderQueue();
if (navigator.onLine !== false) void syncQueue(false);
