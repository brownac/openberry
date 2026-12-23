(function () {
  "use strict";

  // ---------------------------------------------------------------- PWA setup
  if ("serviceWorker" in navigator) {
    window.addEventListener("load", function () {
      navigator.serviceWorker.register("/sw.js").catch(function (error) {
        console.warn("Service worker registration failed", error);
      });
    });
  }

  function updateOnline() {
    var offline = !navigator.onLine;
    var banner = document.getElementById("offline-banner");
    var pill = document.getElementById("offline-pill");
    if (banner) banner.hidden = !offline;
    if (pill) pill.hidden = !offline;
  }
  window.addEventListener("online", updateOnline);
  window.addEventListener("offline", updateOnline);
  updateOnline();

  // ---------------------------------------------------------------- Toast
  var toastTimer = null;
  function showToast(message) {
    var toast = document.getElementById("toast");
    if (!toast) return;
    toast.textContent = String(message || "");
    toast.classList.add("is-visible");
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(function () {
      toast.classList.remove("is-visible");
    }, 3200);
  }
  window.hbToast = showToast;

  document.body.addEventListener("hxToast", function (event) {
    var value = event.detail && typeof event.detail === "object" ? event.detail.value : event.detail;
    showToast(value || "Saved.");
  });

  document.body.addEventListener("hxCloseDialogs", function () {
    document.querySelectorAll("dialog[open]").forEach(function (dialog) {
      dialog.close();
    });
  });

  document.body.addEventListener("htmx:afterSwap", function (event) {
    var target = event.target;
    if (!target || target.id !== "edit-dialog") return;
    if (!target.querySelector("form")) return;
    if (typeof target.showModal === "function") {
      if (!target.open) target.showModal();
    } else if (!target.open) {
      target.setAttribute("open", "");
    }
  });

  document.addEventListener(
    "close",
    function (event) {
      if (event.target && event.target.id === "edit-dialog") {
        event.target.innerHTML = "";
      }
    },
    true
  );

  document.body.addEventListener("htmx:responseError", function () {
    showToast("Something went wrong. Try again.");
  });
  document.body.addEventListener("htmx:sendError", function () {
    showToast("You're offline. Reconnect and try again.");
  });
  document.body.addEventListener("htmx:beforeRequest", function (event) {
    var el = event.detail && event.detail.elt;
    if (el && el.closest) {
      var dialog = el.closest("dialog");
      if (dialog) {
        var slot = dialog.querySelector(".form-error");
        if (slot) slot.textContent = "";
      }
    }
  });

  // ---------------------------------------------------------------- Number inputs
  // Reject scientific notation, signs or decimals in whole-number fields
  // before the form submits. Values are kept so the user can correct them.
  function numberPattern(input) {
    return input.getAttribute("inputmode") === "numeric" ? /^[0-9]*$/ : /^[0-9]*\.?[0-9]*$/;
  }

  document.addEventListener("input", function (event) {
    var input = event.target;
    if (!input || input.tagName !== "INPUT" || input.type !== "number") return;
    if (input.value === "" || numberPattern(input).test(input.value)) {
      input.setCustomValidity("");
    } else {
      input.setCustomValidity(
        input.getAttribute("inputmode") === "numeric" ? "Enter a whole number." : "Enter a number."
      );
    }
  });

  // ---------------------------------------------------------------- Dialogs
  function pad(value) {
    return String(value).padStart(2, "0");
  }

  function localInputValue(date) {
    return (
      date.getFullYear() +
      "-" +
      pad(date.getMonth() + 1) +
      "-" +
      pad(date.getDate()) +
      "T" +
      pad(date.getHours()) +
      ":" +
      pad(date.getMinutes())
    );
  }

  function fillNow(scope) {
    var now = new Date();
    scope.querySelectorAll("input[data-now-input]").forEach(function (input) {
      var shift = parseInt(input.getAttribute("data-offset-minutes") || "0", 10);
      var value = new Date(now.getTime() + shift * 60000);
      input.value = localInputValue(value);
    });
  }

  document.addEventListener("click", function (event) {
    var opener = event.target.closest("[data-open-dialog]");
    if (opener) {
      var dialog = document.getElementById(opener.getAttribute("data-open-dialog"));
      if (dialog) {
        var form = dialog.querySelector("form");
        if (form) {
          form.querySelectorAll(".form-error").forEach(function (slot) {
            slot.textContent = "";
          });
          fillNow(form);
        }
        if (typeof dialog.showModal === "function") {
          dialog.showModal();
        } else {
          dialog.setAttribute("open", "");
        }
      }
      return;
    }

    var closer = event.target.closest("[data-close-dialog]");
    if (closer) {
      var open = closer.closest("dialog");
      if (open) open.close();
      return;
    }

    var picker = event.target.closest("[data-fill-target]");
    if (picker) {
      var target = document.querySelector(picker.getAttribute("data-fill-target"));
      if (target) {
        target.value = picker.getAttribute("data-fill-value") || "";
        target.focus();
        target.dispatchEvent(new Event("input", { bubbles: true }));
      }
      return;
    }

    var copy = event.target.closest("[data-copy]");
    if (copy) {
      var source = document.querySelector(copy.getAttribute("data-copy"));
      if (source) {
        var text = (source.textContent || "").trim();
        var notify = function () {
          showToast("Invite code copied.");
        };
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(notify).catch(function () {
            fallbackCopy(text, notify);
          });
        } else {
          fallbackCopy(text, notify);
        }
      }
    }
  });

  function fallbackCopy(text, done) {
    var area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    try {
      if (document.execCommand("copy")) done();
    } catch (error) {}
    document.body.removeChild(area);
  }

  // Close a dialog when the backdrop is clicked.
  document.addEventListener("click", function (event) {
    if (event.target && event.target.tagName === "DIALOG") {
      var rect = event.target.getBoundingClientRect();
      var inside =
        event.clientX >= rect.left &&
        event.clientX <= rect.right &&
        event.clientY >= rect.top &&
        event.clientY <= rect.bottom;
      if (!inside) event.target.close();
    }
  });

  // ---------------------------------------------------------------- Local timers
  function clockString(totalSeconds) {
    var seconds = Math.max(0, Math.floor(totalSeconds));
    var hours = Math.floor(seconds / 3600);
    var minutes = Math.floor((seconds % 3600) / 60);
    var secs = seconds % 60;
    return pad(hours) + ":" + pad(minutes) + ":" + pad(secs);
  }

  function formatClockTime(ms) {
    var date = new Date(ms);
    var hours = date.getHours();
    var minutes = date.getMinutes();
    var suffix = hours >= 12 ? "PM" : "AM";
    var hour12 = hours % 12;
    if (hour12 === 0) hour12 = 12;
    return hour12 + ":" + pad(minutes) + " " + suffix;
  }

  // Timers are shared: the server owns the live state (an open sleep event
  // and the nursing session row), so any device in the family can start,
  // pause or finish a timer another device began. localStorage mirrors the
  // last server state for display and ticking; polls keep it current.
  function readJson(key) {
    try {
      var raw = window.localStorage.getItem(key);
      if (!raw) return null;
      var value = JSON.parse(raw);
      return value && typeof value === "object" ? value : null;
    } catch (error) {
      return null;
    }
  }

  function writeJson(key, value) {
    try {
      if (value === null) window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, JSON.stringify(value));
    } catch (error) {}
  }

  function sleepKey(childId) {
    return "hb_timer_sleep_" + childId;
  }

  function nursingKey(childId) {
    return "hb_timer_nursing_" + childId;
  }

  function loadSleep(childId) {
    var state = readJson(sleepKey(childId));
    if (!state || !isFinite(state.startedAt)) return null;
    var endedAt = Number(state.endedAt);
    return {
      startedAt: Number(state.startedAt),
      endedAt: endedAt > 0 ? endedAt : null,
      startedByName: typeof state.startedByName === "string" ? state.startedByName : "",
      synced: !!state.synced
    };
  }

  function saveSleep(childId, state) {
    writeJson(sleepKey(childId), state);
  }

  function loadNursing(childId) {
    var state = readJson(nursingKey(childId));
    if (!state || !isFinite(state.startedAt)) return null;
    var side = state.activeSide === "left" || state.activeSide === "right" ? state.activeSide : null;
    var since = Number(state.sideSince);
    var endedAt = Number(state.endedAt);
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

  function saveNursing(childId, state) {
    writeJson(nursingKey(childId), state);
  }

  function nursingTotals(state, nowMs) {
    var leftMs = state.leftMs;
    var rightMs = state.rightMs;
    if (state.activeSide && state.sideSince) {
      var elapsed = Math.max(0, nowMs - state.sideSince);
      if (state.activeSide === "left") leftMs += elapsed;
      else rightMs += elapsed;
    }
    return { leftMs: Math.max(0, leftMs), rightMs: Math.max(0, rightMs) };
  }

  function homeContainer() {
    return document.getElementById("home-content");
  }

  function currentChildId() {
    var container = homeContainer();
    if (!container) return null;
    var raw = container.getAttribute("data-child-id");
    return raw ? raw : null;
  }

  function setVisible(element, visible) {
    if (element) element.hidden = !visible;
  }

  // The home page carries the server's timer state in data attributes;
  // mirror it locally (server wins) unless a finish from the older
  // local-only flow is still waiting to be retried.
  function seedTimersFromServer(container, childId) {
    var sleepStart = Number(container.getAttribute("data-timer-sleep-start") || "0");
    if (sleepStart > 0) {
      var localSleep = loadSleep(childId);
      if (!localSleep || !localSleep.endedAt) {
        saveSleep(childId, {
          startedAt: sleepStart * 1000,
          endedAt: null,
          startedByName: container.getAttribute("data-timer-sleep-by") || "",
          synced: true
        });
      }
    }
    var nursingStart = Number(container.getAttribute("data-timer-nursing-start") || "0");
    if (nursingStart > 0) {
      var localNursing = loadNursing(childId);
      if (!localNursing || !localNursing.endedAt) {
        var side = container.getAttribute("data-timer-nursing-side") || "";
        var since = Number(container.getAttribute("data-timer-nursing-since") || "0");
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

  function syncSleepTile(container, childId) {
    var idle = container.querySelector("[data-sleep-idle]");
    var active = container.querySelector("[data-sleep-active]");
    var timer = container.querySelector("[data-sleep-elapsed]");
    var startedLabel = container.querySelector("[data-sleep-started]");
    var actionLabel = container.querySelector("[data-sleep-action-label]");
    var state = loadSleep(childId);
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
      var startedText = "Started " + formatClockTime(state.startedAt);
      if (state.startedByName) startedText += " · by " + state.startedByName;
      startedLabel.textContent = startedText;
    }
    if (actionLabel) actionLabel.textContent = state.endedAt ? "Save sleep" : "Wake up";
    var endMs = state.endedAt || Date.now();
    timer.textContent = clockString((Math.max(0, endMs - state.startedAt)) / 1000);
  }

  function updateNursingTexts(container, state) {
    var totals = nursingTotals(state, Date.now());
    var leftEl = container.querySelector('[data-nursing-side="left"]');
    var rightEl = container.querySelector('[data-nursing-side="right"]');
    if (leftEl) leftEl.textContent = clockString(totals.leftMs / 1000);
    if (rightEl) rightEl.textContent = clockString(totals.rightMs / 1000);
    ["left", "right"].forEach(function (side) {
      var other = side === "left" ? "right" : "left";
      var button = container.querySelector('[data-nursing-side-button="' + side + '"]');
      var hint = container.querySelector('[data-nursing-hint="' + side + '"]');
      if (button) {
        button.classList.toggle("is-active", state.activeSide === side);
        button.disabled = !!state.endedAt;
      }
      if (hint) {
        if (state.endedAt) hint.textContent = "Session ended";
        else if (state.activeSide === side) hint.textContent = "Tap to pause";
        else if (state.activeSide === other) hint.textContent = "Switch to " + side;
        else hint.textContent = "Resume " + side;
      }
    });
    var summary = container.querySelector("[data-nursing-summary]");
    if (summary) {
      var nursingStartedText = "Started " + formatClockTime(state.startedAt);
      if (state.startedByName) nursingStartedText += " · by " + state.startedByName;
      summary.textContent = nursingStartedText;
    }
  }

  function syncNursingTile(container, childId) {
    var idle = container.querySelector("[data-nursing-idle]");
    var active = container.querySelector("[data-nursing-active]");
    var summary = container.querySelector("[data-nursing-summary]");
    var state = loadNursing(childId);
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

  function renderTimersFromLocal(container, childId) {
    syncSleepTile(container, childId);
    syncNursingTile(container, childId);
  }

  function syncHomeTimers() {
    var container = homeContainer();
    if (!container) return;
    var childId = currentChildId();
    if (!childId) return;
    seedTimersFromServer(container, childId);
    renderTimersFromLocal(container, childId);
    pollTimerState(false);
  }

  function tickTimers() {
    pollTimerState(false);
    var container = homeContainer();
    if (!container) return;
    var childId = currentChildId();
    if (!childId) return;
    var sleep = loadSleep(childId);
    if (sleep && !sleep.endedAt) {
      var timer = container.querySelector("[data-sleep-elapsed]");
      if (timer) timer.textContent = clockString((Date.now() - sleep.startedAt) / 1000);
    }
    var nursing = loadNursing(childId);
    if (nursing && !nursing.endedAt) updateNursingTexts(container, nursing);
  }

  function postTimerForm(url, data) {
    var params = new URLSearchParams();
    Object.keys(data).forEach(function (key) {
      var value = data[key];
      if (value === null || value === undefined) return;
      params.append(key, String(value));
    });
    return fetch(url, {
      method: "POST",
      headers: {
        "HX-Request": "true",
        "Content-Type": "application/x-www-form-urlencoded;charset=UTF-8"
      },
      body: params.toString(),
      credentials: "same-origin"
    });
  }

  function postTimerJson(url, data) {
    var params = new URLSearchParams();
    Object.keys(data).forEach(function (key) {
      var value = data[key];
      if (value === null || value === undefined) return;
      params.append(key, String(value));
    });
    return fetch(url, {
      method: "POST",
      headers: {
        "HX-Request": "true",
        "Content-Type": "application/x-www-form-urlencoded;charset=UTF-8"
      },
      body: params.toString(),
      credentials: "same-origin"
    }).then(function (response) {
      return response.text().then(function (text) {
        var parsed = null;
        try {
          parsed = JSON.parse(text);
        } catch (error) {}
        if (!response.ok) {
          var message = (parsed && parsed.error) || extractErrorMessage(text);
          var err = new Error(message);
          err.timerMessage = message;
          throw err;
        }
        if (!parsed) throw new Error("Something went wrong. Try again.");
        return parsed;
      });
    });
  }

  function readToastHeader(response) {
    var raw = response.headers.get("HX-Trigger");
    if (!raw) return "";
    try {
      var parsed = JSON.parse(raw);
      return parsed && parsed.hxToast ? String(parsed.hxToast) : "";
    } catch (error) {
      return "";
    }
  }

  function extractErrorMessage(text) {
    var value = (text || "").trim();
    if (!value || value.charAt(0) === "<" || value.length > 300) {
      return "Something went wrong. Try again.";
    }
    return value;
  }

  function applyHomeHtml(html) {
    var container = homeContainer();
    if (!container || !html) return;
    if (typeof clearNavCache === "function") clearNavCache();
    var holder = document.createElement("div");
    holder.innerHTML = html;
    var next = holder.firstElementChild;
    if (!next) return;
    container.replaceWith(next);
    if (window.htmx && typeof window.htmx.process === "function") {
      window.htmx.process(next);
    }
    syncHomeTimers();
  }

  function finishTimerRequest(response, clearFn) {
    if (!response.ok) {
      return response.text().then(function (text) {
        var message = extractErrorMessage(text);
        var error = new Error(message);
        error.timerMessage = message;
        throw error;
      });
    }
    var redirect = response.headers.get("HX-Redirect");
    var toast = readToastHeader(response);
    return response.text().then(function (html) {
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
  var timerActionBusy = false;
  var timerPollInFlight = false;
  var lastTimerPollAt = 0;
  var adoptedLocalTimers = false;
  var TIMER_POLL_MS = 5000;

  function refreshHomeAfterTimerFinish() {
    if (window.location.pathname !== "/app") return;
    if (typeof loadFragment !== "function" || typeof renderContent !== "function") return;
    clearNavCache();
    loadFragment("/app")
      .then(function (html) {
        if (window.location.pathname === "/app") renderContent(html, false);
      })
      .catch(function () {});
  }

  // Mirrors a server timer state into local storage and re-renders the
  // tiles. A timer a pending legacy finish owns (endedAt set) is left
  // alone; otherwise the server state always wins.
  function applyTimerState(state, opts) {
    opts = opts || {};
    var container = homeContainer();
    if (!container || !state) return;
    var childId = currentChildId();
    if (!childId || String(state.child_id) !== String(childId)) return;
    var disappeared = false;
    var prevSleep = loadSleep(childId);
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
    var prevNursing = loadNursing(childId);
    if (!prevNursing || !prevNursing.endedAt) {
      if (state.nursing) {
        var side = state.nursing.active_side;
        var since = Number(state.nursing.side_since);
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
    if (disappeared && !opts.ownFinish) refreshHomeAfterTimerFinish();
  }

  // A timer started offline by the previous local-only version (never
  // marked synced) is adopted into the shared state, once. Resolves to
  // the state to apply, or "keep-local" when adoption failed.
  function adoptUnsyncedTimers(state) {
    var childId = currentChildId();
    if (!childId || adoptedLocalTimers) return Promise.resolve(null);
    adoptedLocalTimers = true;
    var localSleep = loadSleep(childId);
    var localNursing = loadNursing(childId);
    var adoptSleep = !!(localSleep && !localSleep.endedAt && !localSleep.synced && !state.sleep);
    var adoptNursing = !!(
      localNursing &&
      !localNursing.endedAt &&
      !localNursing.synced &&
      !state.nursing
    );
    if (!adoptSleep && !adoptNursing) return Promise.resolve(null);
    var chain = Promise.resolve(state);
    if (adoptSleep) {
      chain = chain.then(function (current) {
        var again = loadSleep(childId);
        if (!again || again.startedAt !== localSleep.startedAt || again.endedAt) return current;
        return postTimerJson("/timers/sleep/start", {
          started_ts: Math.floor(localSleep.startedAt / 1000)
        });
      });
    }
    if (adoptNursing) {
      chain = chain.then(function (current) {
        var again = loadNursing(childId);
        if (!again || again.startedAt !== localNursing.startedAt || again.endedAt) return current;
        return postTimerJson("/timers/nursing/start", {
          side: localNursing.activeSide || "",
          started_ts: Math.floor(localNursing.startedAt / 1000),
          left_seconds: Math.floor(localNursing.leftMs / 1000),
          right_seconds: Math.floor(localNursing.rightMs / 1000),
          side_since: localNursing.sideSince ? Math.floor(localNursing.sideSince / 1000) : ""
        });
      });
    }
    return chain.catch(function () {
      return "keep-local";
    });
  }

  function pollTimerState(force) {
    if (timerPollInFlight || navigator.onLine === false) return Promise.resolve();
    var childId = currentChildId();
    if (!childId) return Promise.resolve();
    var nowMs = Date.now();
    if (!force && nowMs - lastTimerPollAt < TIMER_POLL_MS) return Promise.resolve();
    timerPollInFlight = true;
    lastTimerPollAt = nowMs;
    return fetch("/timers/state", { credentials: "same-origin", cache: "no-store" })
      .then(function (response) {
        if (!response.ok) throw new Error("timer poll failed");
        return response.json();
      })
      .then(function (state) {
        var localSleep = loadSleep(childId);
        var localNursing = loadNursing(childId);
        if ((localSleep && localSleep.endedAt) || (localNursing && localNursing.endedAt)) {
          // An older offline finish is still being retried; let it land
          // before trusting the server state again.
          retryPendingTimers();
          return;
        }
        return adoptUnsyncedTimers(state).then(function (adopted) {
          if (adopted === "keep-local") return;
          applyTimerState(adopted || state, {});
        });
      })
      .catch(function () {})
      .then(function () {
        timerPollInFlight = false;
      });
  }

  function runTimerAction(requestFn, opts) {
    if (timerActionBusy) return Promise.resolve();
    timerActionBusy = true;
    return requestFn()
      .then(function (state) {
        applyTimerState(state, { ownFinish: !!(opts && opts.finish) });
        if (state && state.toast) showToast(state.toast);
        if (opts && opts.finish) refreshHomeAfterTimerFinish();
      })
      .catch(function (error) {
        if (error && error.timerMessage) showToast(error.timerMessage);
        else if (navigator.onLine === false) {
          showToast("You're offline. Timer changes need a connection, so nothing was changed.");
        } else {
          showToast("Could not sync the timer. Check your connection and try again.");
        }
        pollTimerState(true);
      })
      .then(function () {
        timerActionBusy = false;
      });
  }

  var committingSleep = {};
  var committingNursing = {};

  function startSleep(childId) {
    if (loadSleep(childId) || timerActionBusy) return;
    runTimerAction(function () {
      return postTimerJson("/timers/sleep/start", {});
    });
  }

  function submitSleep(childId) {
    if (committingSleep[childId] || timerActionBusy) return;
    var state = loadSleep(childId);
    if (!state) return;
    if (state.endedAt) {
      // A wake-up recorded offline by the previous version, still unsaved.
      submitSleepLegacy(childId);
      return;
    }
    runTimerAction(function () {
      return postTimerJson("/timers/sleep/wake", {});
    }, { finish: true });
  }

  function submitSleepLegacy(childId) {
    if (committingSleep[childId]) return;
    var state = loadSleep(childId);
    if (!state) return;
    if (!state.endedAt) {
      var nowMs = Date.now();
      if (nowMs - state.startedAt < 1000) {
        saveSleep(childId, null);
        syncHomeTimers();
        showToast("That was a double-tap, so the sleep was not saved.");
        return;
      }
      state.endedAt = nowMs;
      saveSleep(childId, state);
      syncHomeTimers();
    }
    var startedTs = Math.floor(state.startedAt / 1000);
    var endedTs = Math.max(startedTs + 1, Math.floor(state.endedAt / 1000));
    committingSleep[childId] = true;
    postTimerForm("/events/sleep/commit", { started_ts: startedTs, ended_ts: endedTs })
      .then(function (response) {
        return finishTimerRequest(response, function () {
          var current = loadSleep(childId);
          if (current && current.startedAt === state.startedAt) saveSleep(childId, null);
        });
      })
      .catch(function (error) {
        if (error && error.timerMessage) showToast(error.timerMessage);
        else showToast("Could not save the sleep. Check your connection and try again.");
      })
      .then(function () {
        committingSleep[childId] = false;
      });
  }

  function startNursing(childId, side) {
    if (loadNursing(childId) || timerActionBusy) return;
    runTimerAction(function () {
      return postTimerJson("/timers/nursing/start", { side: side });
    });
  }

  function clickNursingSide(childId, side) {
    var state = loadNursing(childId);
    if (!state || state.endedAt || timerActionBusy) return;
    runTimerAction(function () {
      return postTimerJson("/timers/nursing/side", { side: side });
    });
  }

  function submitNursing(childId) {
    if (committingNursing[childId] || timerActionBusy) return;
    var state = loadNursing(childId);
    if (!state) return;
    if (state.endedAt) {
      // A save recorded offline by the previous version, still unsaved.
      submitNursingLegacy(childId);
      return;
    }
    var container = homeContainer();
    var noteInput = container ? container.querySelector("[data-nursing-note]") : null;
    var note = noteInput ? noteInput.value : "";
    runTimerAction(function () {
      return postTimerJson("/timers/nursing/save", { note: note });
    }, { finish: true });
  }

  function submitNursingLegacy(childId) {
    if (committingNursing[childId]) return;
    var state = loadNursing(childId);
    if (!state) return;
    var container = homeContainer();
    if (!state.endedAt) {
      var nowMs = Date.now();
      var totals = nursingTotals(state, nowMs);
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
    var leftSeconds = Math.floor(state.leftMs / 1000);
    var rightSeconds = Math.floor(state.rightMs / 1000);
    if (leftSeconds + rightSeconds <= 0) {
      var legacy = state.legacy;
      saveNursing(childId, null);
      syncHomeTimers();
      if (legacy) {
        postTimerForm("/nursing/discard", {})
          .then(function (response) {
            return finishTimerRequest(response);
          })
          .catch(function () {});
      }
      showToast("That nursing session was empty, so it was not saved.");
      return;
    }
    var startedTs = Math.floor(state.startedAt / 1000);
    var endedTs = Math.max(startedTs + 1, Math.floor(state.endedAt / 1000));
    var noteInput = container ? container.querySelector("[data-nursing-note]") : null;
    var note = noteInput ? noteInput.value : "";
    committingNursing[childId] = true;
    postTimerForm("/nursing/save", {
      started_ts: startedTs,
      ended_ts: endedTs,
      left_seconds: leftSeconds,
      right_seconds: rightSeconds,
      note: note
    })
      .then(function (response) {
        return finishTimerRequest(response, function () {
          var current = loadNursing(childId);
          if (current && current.startedAt === state.startedAt && current.endedAt === state.endedAt) {
            saveNursing(childId, null);
          }
        });
      })
      .catch(function (error) {
        if (error && error.timerMessage) showToast(error.timerMessage);
        else showToast("Could not save nursing. Check your connection and try again.");
      })
      .then(function () {
        committingNursing[childId] = false;
      });
  }

  function discardNursing(childId) {
    var state = loadNursing(childId);
    if (!state) return;
    if (!state.endedAt && state.synced) {
      runTimerAction(function () {
        return postTimerJson("/timers/nursing/discard", {});
      });
      return;
    }
    saveNursing(childId, null);
    syncHomeTimers();
    showToast("Nursing discarded.");
    if (state.legacy) {
      postTimerForm("/nursing/discard", {})
        .then(function (response) {
          return finishTimerRequest(response);
        })
        .catch(function () {});
    }
  }

  function retryPendingTimers() {
    if (navigator.onLine === false) return;
    var childId = currentChildId();
    if (!childId) return;
    var sleep = loadSleep(childId);
    if (sleep && sleep.endedAt) submitSleep(childId);
    var nursing = loadNursing(childId);
    if (nursing && nursing.endedAt) submitNursing(childId);
  }

  document.addEventListener("click", function (event) {
    var childId = currentChildId();
    if (!childId) return;
    var sleepStart = event.target.closest("[data-sleep-start]");
    if (sleepStart) {
      startSleep(childId);
      return;
    }
    var nursingStart = event.target.closest("[data-nursing-start]");
    if (nursingStart) {
      startNursing(childId, nursingStart.getAttribute("data-nursing-start"));
      return;
    }
    var sideButton = event.target.closest("[data-nursing-side-button]");
    if (sideButton) {
      clickNursingSide(childId, sideButton.getAttribute("data-nursing-side-button"));
    }
  });

  document.addEventListener("submit", function (event) {
    var form = event.target;
    if (!form || !form.hasAttribute) return;
    var childId = currentChildId();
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
      if (window.confirm("Discard this nursing session?")) discardNursing(childId);
    }
  });

  window.addEventListener("online", retryPendingTimers);
  window.addEventListener("storage", syncHomeTimers);
  document.addEventListener("visibilitychange", function () {
    if (!document.hidden) pollTimerState(true);
  });
  window.addEventListener("focus", function () {
    pollTimerState(true);
  });
  document.body.addEventListener("htmx:afterSettle", syncHomeTimers);
  syncHomeTimers();
  window.setInterval(tickTimers, 1000);
  window.setTimeout(retryPendingTimers, 0);

  // ------------------------------------------------------- App navigation
  // Tab taps navigate optimistically: the active tab, URL, title and a
  // skeleton update immediately, then the page fragment loads in the
  // background and replaces the skeleton. No full-page reload, so the
  // shell (CSS/JS/htmx/timers) stays put. Links keep their real hrefs,
  // so no-JS and modified clicks still do a normal navigation.
  var TAB_PATHS = {
    "/app": "home",
    "/reports": "reports",
    "/insights": "insights",
    "/settings": "settings"
  };
  var TAB_TITLES = {
    home: "Today",
    reports: "Reports",
    insights: "Insights",
    settings: "Settings"
  };
  var NAV_CACHE_TTL = 30000;
  var NAV_REVALIDATE_AFTER = 5000;
  var navCache = {};
  var navInflight = {};
  var navSeq = 0;
  var navRedirecting = false;

  function clearNavCache() {
    navCache = {};
    navInflight = {};
  }

  function appContent() {
    return document.getElementById("app-content");
  }

  function setActiveTab(tab) {
    document.querySelectorAll("[data-tab]").forEach(function (link) {
      var on = link.getAttribute("data-tab") === tab;
      link.classList.toggle("active", on);
      if (on) {
        link.setAttribute("aria-current", "page");
      } else {
        link.removeAttribute("aria-current");
      }
    });
  }

  function setNavLoading(loading) {
    var bar = document.getElementById("nav-progress");
    if (bar) bar.hidden = !loading;
    var main = appContent();
    if (main) {
      if (loading) main.setAttribute("aria-busy", "true");
      else main.removeAttribute("aria-busy");
    }
  }

  function extractFragment(html) {
    var startMarker = "<!--app-nav-start-->";
    var endMarker = "<!--app-nav-end-->";
    var start = html.indexOf(startMarker);
    var end = html.indexOf(endMarker);
    if (start !== -1 && end > start) {
      return html.slice(start + startMarker.length, end);
    }
    var doc = new DOMParser().parseFromString(html, "text/html");
    var main = doc.getElementById("app-content") || doc.querySelector("main.content");
    return main ? main.innerHTML : html;
  }

  function loadFragment(key) {
    if (navInflight[key]) return navInflight[key];
    var promise = fetch(key, {
      headers: { "X-App-Nav": "1", "HX-Request": "true" },
      credentials: "same-origin",
      cache: "no-store"
    })
      .then(function (response) {
        var redirect = response.headers.get("HX-Redirect");
        if (redirect) {
          navRedirecting = true;
          window.location.href = redirect;
          throw new Error("nav-redirect");
        }
        if (!response.ok) throw new Error("nav failed");
        return response.text();
      })
      .then(function (html) {
        var fragment = extractFragment(html);
        navCache[key] = { html: fragment, at: Date.now() };
        return fragment;
      });
    var tracked = promise.then(
      function (value) {
        if (navInflight[key] === tracked) delete navInflight[key];
        return value;
      },
      function (error) {
        if (navInflight[key] === tracked) delete navInflight[key];
        throw error;
      }
    );
    navInflight[key] = tracked;
    tracked.catch(function () {});
    return tracked;
  }

  function renderContent(html, focusMain) {
    var main = appContent();
    if (!main) return;
    main.innerHTML = html;
    main.removeAttribute("aria-busy");
    if (window.htmx && typeof window.htmx.process === "function") {
      window.htmx.process(main);
    }
    syncHomeTimers();
    if (focusMain) {
      try {
        main.focus({ preventScroll: true });
      } catch (error) {
        main.focus();
      }
    }
  }

  function skeletonHtml() {
    return (
      '<div class="nav-skeleton" aria-hidden="true">' +
      '<div class="sk-line sk-title"></div>' +
      '<div class="sk-card sk-hero"></div>' +
      '<div class="sk-grid"><div class="sk-card"></div><div class="sk-card"></div>' +
      '<div class="sk-card"></div><div class="sk-card"></div></div>' +
      '<div class="sk-card sk-tall"></div>' +
      "</div>"
    );
  }

  function navErrorHtml(key) {
    var escaped = key.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");
    return (
      '<div class="empty-card card"><h2>Couldn\'t load this page</h2>' +
      "<p>Check your connection and try again.</p>" +
      '<button type="button" class="btn btn-primary" data-nav-retry="' +
      escaped +
      '">Retry</button></div>'
    );
  }

  function scrollToHash(url) {
    if (!url.hash) return;
    var el = null;
    try {
      el = document.getElementById(decodeURIComponent(url.hash.slice(1)));
    } catch (error) {}
    if (el) el.scrollIntoView();
  }

  function navigateTo(target, push, force) {
    var url = null;
    try {
      url = new URL(target, window.location.href);
    } catch (error) {
      return false;
    }
    var tab = TAB_PATHS[url.pathname];
    var main = appContent();
    if (!tab || !main) return false;

    var seq = ++navSeq;
    // Optimistic: switch tab, title and URL before any data loads.
    setActiveTab(tab);
    document.title = TAB_TITLES[tab] + " · OpenBerry";
    if (push) {
      window.history.pushState({}, "", url.pathname + url.search + url.hash);
    }
    if (!url.hash) window.scrollTo(0, 0);

    var key = url.pathname + url.search;
    var cached = force ? null : navCache[key];
    var age = cached ? Date.now() - cached.at : Infinity;

    if (cached && age < NAV_CACHE_TTL) {
      // Recent enough to show instantly; refresh quietly if it is stale-ish.
      renderContent(cached.html, true);
      setNavLoading(false);
      scrollToHash(url);
      if (age >= NAV_REVALIDATE_AFTER) {
        loadFragment(key)
          .then(function (html) {
            if (seq !== navSeq || html === cached.html) return;
            renderContent(html, false);
            scrollToHash(url);
          })
          .catch(function () {
            if (seq === navSeq) setNavLoading(false);
          });
      }
      return true;
    }

    main.innerHTML = skeletonHtml();
    setNavLoading(true);
    loadFragment(key)
      .then(function (html) {
        if (seq !== navSeq) return;
        renderContent(html, true);
        setNavLoading(false);
        scrollToHash(url);
      })
      .catch(function () {
        if (seq !== navSeq || navRedirecting) return;
        setNavLoading(false);
        renderContent(navErrorHtml(key), false);
        showToast("Couldn't load that page. Check your connection and try again.");
      });
    return true;
  }

  function tabUrlFromLink(link) {
    if (!link || !link.href) return null;
    var url = null;
    try {
      url = new URL(link.href, window.location.href);
    } catch (error) {
      return null;
    }
    if (url.origin !== window.location.origin || !TAB_PATHS[url.pathname]) return null;
    if (!appContent()) return null;
    return url;
  }

  function closestTabUrl(target) {
    if (!target || typeof target.closest !== "function") return null;
    return tabUrlFromLink(target.closest("a[href]"));
  }

  function prefetchAllowed() {
    var conn = navigator.connection || navigator.mozConnection || navigator.webkitConnection;
    if (!conn) return true;
    if (conn.saveData) return false;
    if (conn.effectiveType && /2g/.test(conn.effectiveType)) return false;
    return true;
  }

  function prefetchTabLink(target) {
    if (!prefetchAllowed()) return;
    var url = closestTabUrl(target);
    if (!url) return;
    if (url.pathname === window.location.pathname && url.search === window.location.search) return;
    var key = url.pathname + url.search;
    var cached = navCache[key];
    if (cached && Date.now() - cached.at < NAV_CACHE_TTL) return;
    loadFragment(key).catch(function () {});
  }

  if (appContent()) {
    var initialTab = TAB_PATHS[window.location.pathname];
    if (initialTab) setActiveTab(initialTab);

    document.addEventListener("click", function (event) {
      var retry = event.target.closest ? event.target.closest("[data-nav-retry]") : null;
      if (retry) {
        event.preventDefault();
        navigateTo(retry.getAttribute("data-nav-retry"), false, true);
        return;
      }
      if (
        event.defaultPrevented ||
        event.button !== 0 ||
        event.metaKey ||
        event.ctrlKey ||
        event.shiftKey ||
        event.altKey
      ) {
        return;
      }
      var link = event.target.closest ? event.target.closest("a[href]") : null;
      if (!link || (link.target && link.target !== "_self") || link.hasAttribute("download")) {
        return;
      }
      var url = tabUrlFromLink(link);
      if (!url) return;
      // Same-page anchors (e.g. /insights#milestones-card) keep default behaviour.
      if (
        url.hash &&
        url.pathname === window.location.pathname &&
        url.search === window.location.search
      ) {
        return;
      }
      event.preventDefault();
      // Tapping the current tab just returns to the top.
      if (
        !url.hash &&
        url.pathname + url.search === window.location.pathname + window.location.search
      ) {
        window.scrollTo(0, 0);
        return;
      }
      navigateTo(url.pathname + url.search + url.hash, true, false);
    });

    // Start loading on intent (hover / press / focus), not just on tap.
    document.addEventListener("pointerover", function (event) {
      prefetchTabLink(event.target);
    });
    document.addEventListener("pointerdown", function (event) {
      prefetchTabLink(event.target);
    });
    document.addEventListener("focusin", function (event) {
      prefetchTabLink(event.target);
    });

    window.addEventListener("popstate", function () {
      var target =
        window.location.pathname + window.location.search + window.location.hash;
      if (!navigateTo(target, false, false)) window.location.href = target;
    });

    // A successful htmx mutation changes the data behind the tabs.
    document.body.addEventListener("htmx:afterRequest", function (event) {
      var xhr = event.detail && event.detail.xhr;
      if (xhr && xhr.status >= 200 && xhr.status < 300) clearNavCache();
    });
  }

  // ---------------------------------------------------------------- Install prompt
  var deferredInstall = null;
  window.addEventListener("beforeinstallprompt", function (event) {
    event.preventDefault();
    deferredInstall = event;
    var buttons = document.querySelectorAll("#install-btn");
    buttons.forEach(function (button) {
      button.hidden = false;
    });
  });
  window.addEventListener("appinstalled", function () {
    deferredInstall = null;
    document.querySelectorAll("#install-btn").forEach(function (button) {
      button.hidden = true;
    });
    showToast("OpenBerry installed.");
  });
  document.addEventListener("click", function (event) {
    var button = event.target.closest("#install-btn");
    if (!button || !deferredInstall) return;
    deferredInstall.prompt();
    deferredInstall.userChoice.then(function () {
      deferredInstall = null;
      button.hidden = true;
    });
  });
})();
