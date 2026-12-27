import { showToast } from "./ui";

// ---------------------------------------------------------------- Offline log queue
// Creating a log while offline saves the form in localStorage. When the
// browser comes back online (or on the next page load) each entry is posted
// with its client_key, and the server returns the existing event if the same
// key arrives twice, so retries never create duplicate logs.
interface QueuedLog {
  id: string;
  kind: string;
  label: string;
  body: string;
  createdAt: number;
  status: "pending" | "synced" | "failed";
  error?: string;
}

interface PendingSubmission {
  body: URLSearchParams;
  kind: string;
}

const QUEUE_KEY = "openberry:offline-queue";
const SYNCED_VISIBLE_MS = 4000;
const pendingSubmissions = new Map<HTMLFormElement, PendingSubmission>();
const cleanupTimers = new Map<string, number>();
let syncing = false;

const KIND_LABELS: Record<string, string> = {
  sleep: "Sleep",
  nursing: "Nursing",
  bottle: "Bottle",
  diaper: "Diaper",
  pumping: "Pumping",
  solids: "Solids",
  growth: "Growth",
  medicine: "Medicine",
  temperature: "Temperature",
  milestone: "Milestone",
  activity: "Activity",
};

const newClientKey = (): string => {
  if (window.crypto && typeof window.crypto.randomUUID === "function") {
    return window.crypto.randomUUID();
  }
  return "q-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 14);
};

const loadQueue = (): QueuedLog[] => {
  try {
    const raw = window.localStorage.getItem(QUEUE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (item): item is QueuedLog =>
        !!item &&
        typeof item === "object" &&
        typeof (item as QueuedLog).id === "string" &&
        typeof (item as QueuedLog).body === "string" &&
        ["pending", "synced", "failed"].includes((item as QueuedLog).status)
    );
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

const renderQueue = (): void => {
  const container = document.getElementById("offline-queue");
  if (!container) return;
  const items = loadQueue();
  if (!items.length) {
    container.hidden = true;
    container.textContent = "";
    return;
  }
  container.hidden = false;
  container.textContent = "";
  const heading = document.createElement("div");
  heading.className = "offline-queue-head";
  const pending = items.filter((item) => item.status === "pending").length;
  heading.textContent = pending
    ? `Offline logs · ${pending} waiting to sync`
    : "Offline logs";
  container.appendChild(heading);
  items.forEach((item) => {
    if (item.status === "synced") scheduleSyncedCleanup(item.id);
    const row = document.createElement("div");
    row.className = "offline-queue-item";
    const label = document.createElement("span");
    label.className = "offline-queue-label";
    label.textContent = item.label;
    row.appendChild(label);
    const status = document.createElement("span");
    status.className = "offline-queue-status status-" + item.status;
    status.textContent =
      item.status === "pending"
        ? "Waiting to sync"
        : item.status === "synced"
          ? "Synced"
          : "Failed to sync";
    row.appendChild(status);
    if (item.status === "failed") {
      if (item.error) row.title = item.error;
      const actions = document.createElement("span");
      actions.className = "offline-queue-actions";
      const retry = document.createElement("button");
      retry.type = "button";
      retry.className = "btn btn-ghost btn-small";
      retry.setAttribute("data-queue-retry", item.id);
      retry.textContent = "Retry";
      actions.appendChild(retry);
      const discard = document.createElement("button");
      discard.type = "button";
      discard.className = "btn btn-ghost btn-small";
      discard.setAttribute("data-queue-discard", item.id);
      discard.textContent = "Discard";
      actions.appendChild(discard);
      row.appendChild(actions);
    }
    container.appendChild(row);
  });
};

const closeLogDialog = (form: HTMLFormElement): void => {
  const dialog = form.closest("dialog") as HTMLDialogElement | null;
  if (dialog && typeof dialog.close === "function") dialog.close();
  form.reset();
  form.querySelectorAll(".form-error").forEach((slot) => {
    slot.textContent = "";
  });
};

const enqueueSubmission = (submission: PendingSubmission): void => {
  if (!submission.body.get("client_key")) {
    submission.body.set("client_key", newClientKey());
  }
  const kind = submission.kind || submission.body.get("kind") || "log";
  const items = loadQueue();
  items.push({
    id: newClientKey(),
    kind,
    label: KIND_LABELS[kind] || "Log entry",
    body: submission.body.toString(),
    createdAt: Date.now(),
    status: "pending",
  });
  saveQueue(items);
  renderQueue();
};

const logFormFor = (elt: EventTarget | null): HTMLFormElement | null => {
  if (!(elt instanceof Element)) return null;
  const form = elt instanceof HTMLFormElement ? elt : elt.closest("form");
  if (!(form instanceof HTMLFormElement)) return null;
  const post = form.getAttribute("hx-post") || "";
  return post === "/events" ? form : null;
};

document.body.addEventListener("htmx:configRequest", (event) => {
  const detail = (event as CustomEvent).detail;
  const form = logFormFor(detail && detail.elt);
  if (!form) return;
  const params =
    detail.parameters && typeof detail.parameters === "object" ? detail.parameters : {};
  const key = newClientKey();
  params.client_key = key;
  const body = new URLSearchParams();
  Object.keys(params).forEach((name) => {
    const value = params[name];
    if (value !== null && value !== undefined) body.append(name, String(value));
  });
  if (!body.get("client_key")) body.set("client_key", key);
  pendingSubmissions.set(form, {
    body,
    kind: body.get("kind") || "log",
  });
});

document.body.addEventListener("htmx:beforeRequest", (event) => {
  const detail = (event as CustomEvent).detail;
  const form = logFormFor(detail && detail.elt);
  if (!form || navigator.onLine !== false) return;
  event.preventDefault();
  const submission = pendingSubmissions.get(form);
  pendingSubmissions.delete(form);
  if (!submission) return;
  enqueueSubmission(submission);
  closeLogDialog(form);
  showToast("Saved offline. It will sync when you reconnect.");
});

document.body.addEventListener("htmx:sendError", (event) => {
  const detail = (event as CustomEvent).detail;
  const form = logFormFor(detail && detail.elt);
  if (!form) return;
  const submission = pendingSubmissions.get(form);
  pendingSubmissions.delete(form);
  if (!submission) return;
  enqueueSubmission(submission);
  closeLogDialog(form);
  showToast("Connection lost. Saved offline and will sync later.");
});

const clearPending = (event: Event): void => {
  const detail = (event as CustomEvent).detail;
  const form = logFormFor(detail && detail.elt);
  if (form) pendingSubmissions.delete(form);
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
  return "The server rejected this log.";
};

const syncQueue = async (includeFailed = false): Promise<void> => {
  if (syncing || navigator.onLine === false) return;
  const work = loadQueue().filter(
    (item) => item.status === "pending" || (includeFailed && item.status === "failed")
  );
  if (!work.length) return;
  syncing = true;
  let syncedCount = 0;
  for (const item of work) {
    const live = loadQueue().find((entry) => entry.id === item.id);
    if (!live) continue;
    try {
      const response = await fetch("/events", {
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
      } else if (response.status < 500) {
        current.status = "failed";
        current.error = errorFromResponse(await response.text());
      } else {
        // Server trouble: keep it pending and retry on the next online event.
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
      syncedCount === 1
        ? "Offline log synced."
        : `${syncedCount} offline logs synced.`
    );
    if (window.location.pathname === "/app" && !document.querySelector("dialog[open]")) {
      window.location.reload();
    }
  }
};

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
    saveQueue(loadQueue().filter((item) => item.id !== id));
    renderQueue();
  }
});

window.addEventListener("online", () => {
  void syncQueue(false);
});

renderQueue();
if (navigator.onLine !== false) void syncQueue(false);
