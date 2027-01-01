import { showToast } from "./ui";
import { t } from "./i18n";
import {
  extractErrorMessage,
  pad,
  postTimerForm,
  postTimerJson,
  readJson,
  readToastHeader,
  writeJson
} from "./util";
import type { NursingSide, NursingState, ServerTimerState, SleepState, TimerError } from "./types";
import { clearNavCache, loadFragment, renderContent } from "./nav";

// ---------------------------------------------------------------- Local timers
const clockString = (totalSeconds: number): string => {
  const seconds = Math.max(0, Math.floor(totalSeconds));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const secs = seconds % 60;
  return pad(hours) + ":" + pad(minutes) + ":" + pad(secs);
}

const formatClockTime = (ms: number): string => {
  const date = new Date(ms);
  const hours = date.getHours();
  const minutes = date.getMinutes();
  const suffix = hours >= 12 ? "PM" : "AM";
  let hour12 = hours % 12;
  if (hour12 === 0) hour12 = 12;
  return hour12 + ":" + pad(minutes) + " " + suffix;
}

// Timers are shared: the server owns the live state (an open sleep event
// and the nursing session row), so any device in the family can start,
// pause or finish a timer another device began. localStorage mirrors the
// last server state for display and ticking; polls keep it current.
const sleepKey = (childId: string): string => {
  return "hb_timer_sleep_" + childId;
}

const nursingKey = (childId: string): string => {
  return "hb_timer_nursing_" + childId;
}

const loadSleep = (childId: string): SleepState | null => {
  const state = readJson(sleepKey(childId));
  if (!state || !isFinite(state.startedAt)) return null;
  const endedAt = Number(state.endedAt);
  return {
    startedAt: Number(state.startedAt),
    endedAt: endedAt > 0 ? endedAt : null,
    startedByName: typeof state.startedByName === "string" ? state.startedByName : "",
    synced: !!state.synced
  };
}

const saveSleep = (childId: string, state: SleepState | null): void => {
  writeJson(sleepKey(childId), state);
}

const loadNursing = (childId: string): NursingState | null => {
  const state = readJson(nursingKey(childId));
  if (!state || !isFinite(state.startedAt)) return null;
  const side: NursingSide | null =
    state.activeSide === "left" || state.activeSide === "right" ? state.activeSide : null;
  const since = Number(state.sideSince);
  const endedAt = Number(state.endedAt);
  return {
    startedAt: Number(state.startedAt),
    leftMs: Math.max(0, Number(state.leftMs) || 0),
    rightMs: Math.max(0, Number(state.rightMs) || 0),
    activeSide: side,
    sideSince: side && since > 0 ? since : null,
    endedAt: endedAt > 0 ? endedAt : null,
    legacy: !!state.legacy,
    startedByName: typeof state.startedByName === "string" ? state.startedByName : "",
    synced: !!state.synced
  };
}

const saveNursing = (childId: string, state: NursingState | null): void => {
  writeJson(nursingKey(childId), state);
}

const nursingTotals = (state: NursingState, nowMs: number): { leftMs: number; rightMs: number } => {
  let leftMs = state.leftMs;
  let rightMs = state.rightMs;
  if (state.activeSide && state.sideSince) {
    const elapsed = Math.max(0, nowMs - state.sideSince);
    if (state.activeSide === "left") leftMs += elapsed;
    else rightMs += elapsed;
  }
  return { leftMs: Math.max(0, leftMs), rightMs: Math.max(0, rightMs) };
}

const homeContainer = (): HTMLElement | null => {
  return document.getElementById("home-content");
}

const currentChildId = (): string | null => {
  const container = homeContainer();
  if (!container) return null;
  const raw = container.getAttribute("data-child-id");
  return raw ? raw : null;
}

const setVisible = (element: Element | null, visible: boolean): void => {
  if (element) (element as HTMLElement).hidden = !visible;
}

// The home page carries the server's timer state in data attributes;
// mirror it locally (server wins) unless a finish from the older
// local-only flow is still waiting to be retried.
const seedTimersFromServer = (container: HTMLElement, childId: string): void => {
  const sleepStart = Number(container.getAttribute("data-timer-sleep-start") || "0");
  if (sleepStart > 0) {
    const localSleep = loadSleep(childId);
    if (!localSleep || !localSleep.endedAt) {
      saveSleep(childId, {
        startedAt: sleepStart * 1000,
        endedAt: null,
        startedByName: container.getAttribute("data-timer-sleep-by") || "",
        synced: true
      });
    }
  }
  const nursingStart = Number(container.getAttribute("data-timer-nursing-start") || "0");
  if (nursingStart > 0) {
    const localNursing = loadNursing(childId);
    if (!localNursing || !localNursing.endedAt) {
      const side = container.getAttribute("data-timer-nursing-side") || "";
      const since = Number(container.getAttribute("data-timer-nursing-since") || "0");
      saveNursing(childId, {
        startedAt: nursingStart * 1000,
        leftMs: Number(container.getAttribute("data-timer-nursing-left") || "0") * 1000,
        rightMs: Number(container.getAttribute("data-timer-nursing-right") || "0") * 1000,
        activeSide: side === "left" || side === "right" ? side : null,
        sideSince: since > 0 ? since * 1000 : null,
        endedAt: null,
        legacy: false,
        startedByName: container.getAttribute("data-timer-nursing-by") || "",
        synced: true
      });
    }
  }
}

const syncSleepTile = (container: HTMLElement, childId: string): void => {
  const idle = container.querySelector("[data-sleep-idle]");
  const active = container.querySelector("[data-sleep-active]");
  const timer = container.querySelector<HTMLElement>("[data-sleep-elapsed]");
  const startedLabel = container.querySelector("[data-sleep-started]");
  const actionLabel = container.querySelector("[data-sleep-action-label]");
  const state = loadSleep(childId);
  if (!state) {
    setVisible(idle, true);
    setVisible(active, false);
    setVisible(timer, false);
    return;
  }
  setVisible(idle, false);
  setVisible(active, true);
  setVisible(timer, true);
  if (startedLabel) {
    let startedText = t("timers.started_time", { time: formatClockTime(state.startedAt) });
    if (state.startedByName) startedText += t("timers.by_name", { name: state.startedByName });
    startedLabel.textContent = startedText;
  }
  if (actionLabel) actionLabel.textContent = state.endedAt ? t("common.save_sleep") : t("common.wake_up");
  const endMs = state.endedAt || Date.now();
  if (timer) timer.textContent = clockString((Math.max(0, endMs - state.startedAt)) / 1000);
}

const updateNursingTexts = (container: HTMLElement, state: NursingState): void => {
  const totals = nursingTotals(state, Date.now());
  const leftEl = container.querySelector<HTMLElement>('[data-nursing-side="left"]');
  const rightEl = container.querySelector<HTMLElement>('[data-nursing-side="right"]');
  if (leftEl) leftEl.textContent = clockString(totals.leftMs / 1000);
  if (rightEl) rightEl.textContent = clockString(totals.rightMs / 1000);
  ["left", "right"].forEach((side) => {
    const other = side === "left" ? "right" : "left";
    const button = container.querySelector<HTMLButtonElement>(
      '[data-nursing-side-button="' + side + '"]'
    );
    const hint = container.querySelector<HTMLElement>('[data-nursing-hint="' + side + '"]');
    if (button) {
      button.classList.toggle("is-active", state.activeSide === side);
      button.disabled = !!state.endedAt;
    }
    if (hint) {
      if (state.endedAt) hint.textContent = t("timers.session_ended");
      else if (state.activeSide === side) hint.textContent = t("common.tap_to_pause");
      else if (state.activeSide === other)
        hint.textContent = t("timers.switch_to_side", {
          side: t(side === "left" ? "timers.side_left" : "timers.side_right"),
        });
      else
        hint.textContent = t("timers.resume_side", {
          side: t(side === "left" ? "timers.side_left" : "timers.side_right"),
        });
    }
  });
  const summary = container.querySelector("[data-nursing-summary]");
  if (summary) {
    let nursingStartedText = t("timers.started_time", { time: formatClockTime(state.startedAt) });
    if (state.startedByName) nursingStartedText += t("timers.by_name", { name: state.startedByName });
    summary.textContent = nursingStartedText;
  }
}

const syncNursingTile = (container: HTMLElement, childId: string): void => {
  const idle = container.querySelector("[data-nursing-idle]");
  const active = container.querySelector("[data-nursing-active]");
  const summary = container.querySelector("[data-nursing-summary]");
  const state = loadNursing(childId);
  if (!state) {
    setVisible(idle, true);
    setVisible(active, false);
    setVisible(summary, false);
    return;
  }
  setVisible(idle, false);
  setVisible(active, true);
  setVisible(summary, true);
  updateNursingTexts(container, state);
}

const renderTimersFromLocal = (container: HTMLElement, childId: string): void => {
  syncSleepTile(container, childId);
  syncNursingTile(container, childId);
}

export const syncHomeTimers = (): void => {
  const container = homeContainer();
  if (!container) return;
  const childId = currentChildId();
  if (!childId) return;
  seedTimersFromServer(container, childId);
  renderTimersFromLocal(container, childId);
  pollTimerState(false);
}

const tickTimers = (): void => {
  pollTimerState(false);
  const container = homeContainer();
  if (!container) return;
  const childId = currentChildId();
  if (!childId) return;
  const sleep = loadSleep(childId);
  if (sleep && !sleep.endedAt) {
    const timer = container.querySelector<HTMLElement>("[data-sleep-elapsed]");
    if (timer) timer.textContent = clockString((Date.now() - sleep.startedAt) / 1000);
  }
  const nursing = loadNursing(childId);
  if (nursing && !nursing.endedAt) updateNursingTexts(container, nursing);
}

const applyHomeHtml = (html: string): void => {
  const container = homeContainer();
  if (!container || !html) return;
  if (typeof clearNavCache === "function") clearNavCache();
  const holder = document.createElement("div");
  holder.innerHTML = html;
  const next = holder.firstElementChild;
  if (!next) return;
  container.replaceWith(next);
  if (window.htmx && typeof window.htmx.process === "function") {
    window.htmx.process(next);
  }
  syncHomeTimers();
}

const finishTimerRequest = (response: Response, clearFn?: () => void): Promise<void> => {
  if (!response.ok) {
    return response.text().then((text) => {
      const message = extractErrorMessage(text);
      const error = new Error(message) as TimerError;
      error.timerMessage = message;
      throw error;
    });
  }
  const redirect = response.headers.get("HX-Redirect");
  const toast = readToastHeader(response);
  return response.text().then((html) => {
    if (redirect) {
      window.location.href = redirect;
      return;
    }
    if (clearFn) clearFn();
    applyHomeHtml(html);
    if (toast) showToast(toast);
  });
}

// ------------------------------------------------------- Shared timer sync
let timerActionBusy = false;
let timerPollInFlight = false;
let lastTimerPollAt = 0;
let adoptedLocalTimers = false;
const TIMER_POLL_MS = 5000;

export const refreshHomeAfterTimerFinish = (): void => {
  if (window.location.pathname !== "/app") return;
  if (typeof loadFragment !== "function" || typeof renderContent !== "function") return;
  clearNavCache();
  loadFragment("/app")
    .then((html) => {
      if (window.location.pathname === "/app") renderContent(html, false);
    })
    .catch(() => {});
}

// Mirrors a server timer state into local storage and re-renders the
// tiles. A timer a pending legacy finish owns (endedAt set) is left
// alone; otherwise the server state always wins.
const applyTimerState = (state: ServerTimerState, opts?: { ownFinish?: boolean }): void => {
  opts = opts || {};
  const container = homeContainer();
  if (!container || !state) return;
  const childId = currentChildId();
  if (!childId || String(state.child_id) !== String(childId)) return;
  let disappeared = false;
  const prevSleep = loadSleep(childId);
  if (!prevSleep || !prevSleep.endedAt) {
    if (state.sleep) {
      saveSleep(childId, {
        startedAt: Number(state.sleep.started_at) * 1000,
        endedAt: null,
        startedByName: state.sleep.started_by || "",
        synced: true
      });
    } else {
      if (prevSleep) disappeared = true;
      saveSleep(childId, null);
    }
  }
  const prevNursing = loadNursing(childId);
  if (!prevNursing || !prevNursing.endedAt) {
    if (state.nursing) {
      const side = state.nursing.active_side;
      const since = Number(state.nursing.side_since);
      saveNursing(childId, {
        startedAt: Number(state.nursing.started_at) * 1000,
        leftMs: Math.max(0, Number(state.nursing.left_seconds) || 0) * 1000,
        rightMs: Math.max(0, Number(state.nursing.right_seconds) || 0) * 1000,
        activeSide: side === "left" || side === "right" ? side : null,
        sideSince: side && since > 0 ? since * 1000 : null,
        endedAt: null,
        legacy: false,
        startedByName: state.nursing.started_by || "",
        synced: true
      });
    } else {
      if (prevNursing) disappeared = true;
      saveNursing(childId, null);
    }
  }
  renderTimersFromLocal(container, childId);
  if (disappeared && !(opts && opts.ownFinish)) refreshHomeAfterTimerFinish();
}

// A timer started offline by the previous local-only version (never
// marked synced) is adopted into the shared state, once. Resolves to
// the state to apply, or "keep-local" when adoption failed.
const adoptUnsyncedTimers = (
  state: ServerTimerState
): Promise<ServerTimerState | "keep-local" | null> => {
  const childId = currentChildId();
  if (!childId || adoptedLocalTimers) return Promise.resolve(null);
  adoptedLocalTimers = true;
  const cid = childId;
  const localSleep = loadSleep(childId);
  const localNursing = loadNursing(childId);
  const adoptSleep = !!(localSleep && !localSleep.endedAt && !localSleep.synced && !state.sleep);
  const adoptNursing = !!(
    localNursing &&
    !localNursing.endedAt &&
    !localNursing.synced &&
    !state.nursing
  );
  if (!adoptSleep && !adoptNursing) return Promise.resolve(null);
  let chain: Promise<ServerTimerState | "keep-local"> = Promise.resolve(state);
  if (adoptSleep) {
    const sleepToAdopt = localSleep as SleepState;
    chain = chain.then((current) => {
      if (current === "keep-local") return current;
      const again = loadSleep(cid);
      if (!again || again.startedAt !== sleepToAdopt.startedAt || again.endedAt) return current;
      return postTimerJson<ServerTimerState>("/timers/sleep/start", {
        started_ts: Math.floor(sleepToAdopt.startedAt / 1000)
      });
    });
  }
  if (adoptNursing) {
    const nursingToAdopt = localNursing as NursingState;
    chain = chain.then((current) => {
      if (current === "keep-local") return current;
      const again = loadNursing(cid);
      if (!again || again.startedAt !== nursingToAdopt.startedAt || again.endedAt) return current;
      return postTimerJson<ServerTimerState>("/timers/nursing/start", {
        side: nursingToAdopt.activeSide || "",
        started_ts: Math.floor(nursingToAdopt.startedAt / 1000),
        left_seconds: Math.floor(nursingToAdopt.leftMs / 1000),
        right_seconds: Math.floor(nursingToAdopt.rightMs / 1000),
        side_since: nursingToAdopt.sideSince
          ? Math.floor(nursingToAdopt.sideSince / 1000)
          : ""
      });
    });
  }
  return chain.catch(() => {
    return "keep-local" as const;
  });
}

const pollTimerState = (force: boolean): Promise<void> => {
  if (timerPollInFlight || navigator.onLine === false) return Promise.resolve();
  const childId = currentChildId();
  if (!childId) return Promise.resolve();
  const pollChildId = childId;
  const nowMs = Date.now();
  if (!force && nowMs - lastTimerPollAt < TIMER_POLL_MS) return Promise.resolve();
  timerPollInFlight = true;
  lastTimerPollAt = nowMs;
  return fetch("/timers/state", { credentials: "same-origin", cache: "no-store" })
    .then((response) => {
      if (!response.ok) throw new Error("timer poll failed");
      return response.json();
    })
    .then((state) => {
      const localSleep = loadSleep(pollChildId);
      const localNursing = loadNursing(pollChildId);
      if ((localSleep && localSleep.endedAt) || (localNursing && localNursing.endedAt)) {
        // An older offline finish is still being retried; const it land
        // before trusting the server state again.
        retryPendingTimers();
        return;
      }
      return adoptUnsyncedTimers(state).then((adopted) => {
        if (adopted === "keep-local") return;
        applyTimerState(adopted || state, {});
      });
    })
    .catch(() => {})
    .then(() => {
      timerPollInFlight = false;
    });
}

const runTimerAction = (
  requestFn: () => Promise<ServerTimerState>,
  opts?: { finish?: boolean }
): Promise<void> => {
  if (timerActionBusy) return Promise.resolve();
  timerActionBusy = true;
  return requestFn()
    .then((state) => {
      applyTimerState(state, { ownFinish: !!(opts && opts.finish) });
      if (state && state.toast) showToast(state.toast);
      if (opts && opts.finish) refreshHomeAfterTimerFinish();
    })
    .catch((error: any) => {
      if (error && error.timerMessage) showToast(error.timerMessage);
      else if (navigator.onLine === false) {
        showToast(t("timers.you_re_offline_timer_changes_need_a_connection_so_nothing_was_changed"));
      } else {
        showToast(t("timers.could_not_sync_the_timer_check_your_connection_and_try_again"));
      }
      pollTimerState(true);
    })
    .then(() => {
      timerActionBusy = false;
    });
}

const committingSleep: Record<string, boolean> = {};
const committingNursing: Record<string, boolean> = {};

const startSleep = (childId: string): void => {
  if (loadSleep(childId) || timerActionBusy) return;
  runTimerAction(() => {
    return postTimerJson<ServerTimerState>("/timers/sleep/start", {});
  });
}

const submitSleep = (childId: string): void => {
  if (committingSleep[childId] || timerActionBusy) return;
  const state = loadSleep(childId);
  if (!state) return;
  if (state.endedAt) {
    // A wake-up recorded offline by the previous version, still unsaved.
    submitSleepLegacy(childId);
    return;
  }
  runTimerAction(
    () => {
      return postTimerJson<ServerTimerState>("/timers/sleep/wake", {});
    },
    { finish: true }
  );
}

const submitSleepLegacy = (childId: string): void => {
  if (committingSleep[childId]) return;
  const state = loadSleep(childId);
  if (!state) return;
  if (!state.endedAt) {
    const nowMs = Date.now();
    if (nowMs - state.startedAt < 1000) {
      saveSleep(childId, null);
      syncHomeTimers();
      showToast(t("timers.that_was_a_double_tap_so_the_sleep_was_not_saved"));
      return;
    }
    state.endedAt = nowMs;
    saveSleep(childId, state);
    syncHomeTimers();
  }
  const startedAt = state.startedAt;
  const startedTs = Math.floor(startedAt / 1000);
  const endedTs = Math.max(startedTs + 1, Math.floor((state.endedAt as number) / 1000));
  committingSleep[childId] = true;
  postTimerForm("/events/sleep/commit", { started_ts: startedTs, ended_ts: endedTs })
    .then((response) => {
      return finishTimerRequest(response, () => {
        const current = loadSleep(childId);
        if (current && current.startedAt === startedAt) saveSleep(childId, null);
      });
    })
    .catch((error: any) => {
      if (error && error.timerMessage) showToast(error.timerMessage);
      else showToast(t("timers.could_not_save_the_sleep_check_your_connection_and_try_again"));
    })
    .then(() => {
      committingSleep[childId] = false;
    });
}

const startNursing = (childId: string, side: string | null): void => {
  if (loadNursing(childId) || timerActionBusy) return;
  runTimerAction(() => {
    return postTimerJson<ServerTimerState>("/timers/nursing/start", { side: side });
  });
}

const clickNursingSide = (childId: string, side: string | null): void => {
  const state = loadNursing(childId);
  if (!state || state.endedAt || timerActionBusy) return;
  runTimerAction(() => {
    return postTimerJson<ServerTimerState>("/timers/nursing/side", { side: side });
  });
}

const submitNursing = (childId: string): void => {
  if (committingNursing[childId] || timerActionBusy) return;
  const state = loadNursing(childId);
  if (!state) return;
  if (state.endedAt) {
    // A save recorded offline by the previous version, still unsaved.
    submitNursingLegacy(childId);
    return;
  }
  const container = homeContainer();
  const noteInput = container
    ? container.querySelector<HTMLInputElement>("[data-nursing-note]")
    : null;
  const note = noteInput ? noteInput.value : "";
  runTimerAction(
    () => {
      return postTimerJson<ServerTimerState>("/timers/nursing/save", { note: note });
    },
    { finish: true }
  );
}

const submitNursingLegacy = (childId: string): void => {
  if (committingNursing[childId]) return;
  let state = loadNursing(childId);
  if (!state) return;
  const container = homeContainer();
  if (!state.endedAt) {
    const nowMs = Date.now();
    const totals = nursingTotals(state, nowMs);
    state = {
      startedAt: state.startedAt,
      leftMs: totals.leftMs,
      rightMs: totals.rightMs,
      activeSide: null,
      sideSince: null,
      endedAt: nowMs,
      legacy: state.legacy
    };
    saveNursing(childId, state);
    syncHomeTimers();
  }
  const leftSeconds = Math.floor(state.leftMs / 1000);
  const rightSeconds = Math.floor(state.rightMs / 1000);
  if (leftSeconds + rightSeconds <= 0) {
    const legacy = state.legacy;
    saveNursing(childId, null);
    syncHomeTimers();
    if (legacy) {
      postTimerForm("/nursing/discard", {})
        .then((response) => {
          return finishTimerRequest(response);
        })
        .catch(() => {});
    }
    showToast(t("timers.that_nursing_session_was_empty_so_it_was_not_saved"));
    return;
  }
  const finalState = state;
  const startedTs = Math.floor(finalState.startedAt / 1000);
  const endedTs = Math.max(startedTs + 1, Math.floor((finalState.endedAt as number) / 1000));
  const noteInput = container
    ? container.querySelector<HTMLInputElement>("[data-nursing-note]")
    : null;
  const note = noteInput ? noteInput.value : "";
  committingNursing[childId] = true;
  postTimerForm("/nursing/save", {
    started_ts: startedTs,
    ended_ts: endedTs,
    left_seconds: leftSeconds,
    right_seconds: rightSeconds,
    note: note
  })
    .then((response) => {
      return finishTimerRequest(response, () => {
        const current = loadNursing(childId);
        if (
          current &&
          current.startedAt === finalState.startedAt &&
          current.endedAt === finalState.endedAt
        ) {
          saveNursing(childId, null);
        }
      });
    })
    .catch((error: any) => {
      if (error && error.timerMessage) showToast(error.timerMessage);
      else showToast(t("timers.could_not_save_nursing_check_your_connection_and_try_again"));
    })
    .then(() => {
      committingNursing[childId] = false;
    });
}

const discardNursing = (childId: string): void => {
  const state = loadNursing(childId);
  if (!state) return;
  if (!state.endedAt && state.synced) {
    runTimerAction(() => {
      return postTimerJson<ServerTimerState>("/timers/nursing/discard", {});
    });
    return;
  }
  saveNursing(childId, null);
  syncHomeTimers();
  showToast(t("timers.nursing_discarded"));
  if (state.legacy) {
    postTimerForm("/nursing/discard", {})
      .then((response) => {
        return finishTimerRequest(response);
      })
      .catch(() => {});
  }
}

const retryPendingTimers = (): void => {
  if (navigator.onLine === false) return;
  const childId = currentChildId();
  if (!childId) return;
  const sleep = loadSleep(childId);
  if (sleep && sleep.endedAt) submitSleep(childId);
  const nursing = loadNursing(childId);
  if (nursing && nursing.endedAt) submitNursing(childId);
}

document.addEventListener("click", (event) => {
  const childId = currentChildId();
  if (!childId) return;
  const el = event.target instanceof Element ? event.target : null;
  if (!el) return;
  const sleepStart = el.closest<HTMLElement>("[data-sleep-start]");
  if (sleepStart) {
    startSleep(childId);
    return;
  }
  const nursingStart = el.closest<HTMLElement>("[data-nursing-start]");
  if (nursingStart) {
    startNursing(childId, nursingStart.getAttribute("data-nursing-start"));
    return;
  }
  const sideButton = el.closest<HTMLElement>("[data-nursing-side-button]");
  if (sideButton) {
    clickNursingSide(childId, sideButton.getAttribute("data-nursing-side-button"));
  }
});

document.addEventListener("submit", (event) => {
  const form = event.target as HTMLFormElement | null;
  if (!form || !form.hasAttribute) return;
  const childId = currentChildId();
  if (!childId) return;
  if (form.hasAttribute("data-sleep-commit-form")) {
    event.preventDefault();
    submitSleep(childId);
    return;
  }
  if (form.hasAttribute("data-nursing-save-form")) {
    event.preventDefault();
    submitNursing(childId);
    return;
  }
  if (form.hasAttribute("data-nursing-discard-form")) {
    event.preventDefault();
    if (window.confirm(t("timers.discard_this_nursing_session"))) discardNursing(childId);
  }
});

window.addEventListener("online", retryPendingTimers);
window.addEventListener("storage", syncHomeTimers);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) pollTimerState(true);
});
window.addEventListener("focus", () => {
  pollTimerState(true);
});
document.body.addEventListener("htmx:afterSettle", syncHomeTimers);
syncHomeTimers();
window.setInterval(tickTimers, 1000);
window.setTimeout(retryPendingTimers, 0);
