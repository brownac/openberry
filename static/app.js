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
    "/notifications": "notifications",
    "/settings": "settings"
  };
  var TAB_TITLES = {
    home: "Today",
    reports: "Reports",
    insights: "Insights",
    notifications: "Notifications",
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
    markSettingsClean();
    setupSettingsTabs();
    if (pushCard()) refreshPushState();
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

  // ---------------------------------------------------------- Web Push setup
  var pushFormDirty = false;

  function pushCard() {
    return document.getElementById("push-card");
  }

  function pushDeviceId() {
    var match = document.cookie.match(/(?:^|; )device_id=([A-Za-z0-9_-]{8,80})/);
    if (match) return match[1];
    var id = "";
    if (window.crypto && typeof window.crypto.randomUUID === "function") {
      id = window.crypto.randomUUID();
    } else {
      var bytes = new Uint8Array(16);
      if (window.crypto && window.crypto.getRandomValues) {
        window.crypto.getRandomValues(bytes);
      } else {
        for (var i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
      }
      id = Array.prototype.map.call(bytes, function (b) {
        return ("0" + b.toString(16)).slice(-2);
      }).join("");
    }
    document.cookie = "device_id=" + id + "; path=/; max-age=31536000; SameSite=Lax";
    return id;
  }

  function pushSupported() {
    return (
      "serviceWorker" in navigator &&
      "PushManager" in window &&
      "Notification" in window
    );
  }

  function pushIsStandalone() {
    return (
      window.matchMedia("(display-mode: standalone)").matches ||
      window.navigator.standalone === true
    );
  }

  function pushIsIOS() {
    return /iPad|iPhone|iPod/.test(navigator.userAgent || "") ||
      (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  }

  function pushRequest(path, options) {
    var opts = Object.assign(
      { credentials: "same-origin", headers: { "Content-Type": "application/json" } },
      options || {}
    );
    return fetch(path, opts).then(function (response) {
      return response
        .json()
        .catch(function () {
          return {};
        })
        .then(function (json) {
          return { status: response.status, ok: response.ok, json: json };
        });
    });
  }

  function pushTzOffset() {
    return new Date().getTimezoneOffset();
  }

  function setPushStatus(message) {
    if (!pushCard()) return;
    var status = document.getElementById("push-status");
    if (status) status.textContent = message;
  }

  function setPushButtons(subscribed) {
    var enable = document.getElementById("push-enable-btn");
    var test = document.getElementById("push-test-btn");
    var disable = document.getElementById("push-disable-btn");
    var copy = document.getElementById("push-copy-btn");
    if (enable) enable.hidden = subscribed;
    if (test) test.hidden = !subscribed;
    if (disable) disable.hidden = !subscribed;
    if (copy) copy.hidden = !subscribed;
  }

  function minutesToTime(minutes) {
    if (minutes === null || minutes === undefined) return "";
    var hour = Math.floor(minutes / 60);
    var minute = minutes % 60;
    return (hour < 10 ? "0" : "") + hour + ":" + (minute < 10 ? "0" : "") + minute;
  }

  function collectPushPrefs() {
    var rules = [];
    document.querySelectorAll(".push-rule").forEach(function (row) {
      var enabled = row.querySelector(".push-rule-enabled");
      var delay = row.querySelector(".push-rule-delay");
      rules.push({
        kind: row.getAttribute("data-kind"),
        action: row.getAttribute("data-action"),
        enabled: !!(enabled && enabled.checked),
        delay_minutes: delay ? Number(delay.value || 0) : 0
      });
    });
    var allChildren = document.getElementById("push-child-all");
    var childIds = [];
    if (!allChildren || !allChildren.checked) {
      document.querySelectorAll(".push-child-choice:checked").forEach(function (input) {
        childIds.push(Number(input.value));
      });
    }
    function checked(id) {
      var el = document.getElementById(id);
      return !!(el && el.checked);
    }
    function value(id) {
      var el = document.getElementById(id);
      return el ? el.value : "";
    }
    return {
      device_id: pushDeviceId(),
      enabled: checked("push-enabled"),
      notify_others: checked("push-notify-others"),
      notify_self_other_devices: checked("push-notify-self-other"),
      notify_origin_device: checked("push-notify-origin"),
      notify_external_self: checked("push-notify-external"),
      notify_import_summary: checked("push-notify-import"),
      child_ids: childIds,
      detail_level: value("push-detail-level") || "standard",
      show_child_name: checked("push-show-child"),
      show_actor_name: checked("push-show-actor"),
      show_details: checked("push-show-details"),
      show_free_text: checked("push-show-free-text"),
      time_style: value("push-time-style") || "relative",
      badge_mode: value("push-badge-mode") || "count",
      quiet_start: value("push-quiet-start") || null,
      quiet_end: value("push-quiet-end") || null,
      quiet_mode: value("push-quiet-mode") || "defer",
      tz_offset_minutes: pushTzOffset(),
      rules: rules
    };
  }

  function applyPushPrefs(sub) {
    var section = pushCard();
    if (!sub || !section) return;
    pushFormDirty = false;
    function setChecked(id, val) {
      var el = document.getElementById(id);
      if (el) el.checked = !!val;
    }
    function setValue(id, val) {
      var el = document.getElementById(id);
      if (el && val !== undefined && val !== null) el.value = val;
    }
    setChecked("push-enabled", sub.enabled);
    setChecked("push-notify-others", sub.notify_others);
    setChecked("push-notify-self-other", sub.notify_self_other_devices);
    setChecked("push-notify-origin", sub.notify_origin_device);
    setChecked("push-notify-external", sub.notify_external_self);
    setChecked("push-notify-import", sub.notify_import_summary);
    setChecked("push-show-child", sub.show_child_name);
    setChecked("push-show-actor", sub.show_actor_name);
    setChecked("push-show-details", sub.show_details);
    setChecked("push-show-free-text", sub.show_free_text);
    setValue("push-detail-level", sub.detail_level);
    setValue("push-time-style", sub.time_style);
    setValue("push-badge-mode", sub.badge_mode);
    setValue("push-quiet-mode", sub.quiet_mode);
    setValue("push-quiet-start", minutesToTime(sub.quiet_start_minutes));
    setValue("push-quiet-end", minutesToTime(sub.quiet_end_minutes));
    var all = document.getElementById("push-child-all");
    var ids = sub.child_ids || [];
    if (all) all.checked = ids.length === 0;
    document.querySelectorAll(".push-child-choice").forEach(function (input) {
      input.checked = ids.length === 0 || ids.indexOf(Number(input.value)) !== -1;
      input.disabled = ids.length === 0;
    });
    var byKey = {};
    (sub.rules || []).forEach(function (rule) {
      byKey[rule.kind + ":" + rule.action] = rule;
    });
    document.querySelectorAll(".push-rule").forEach(function (row) {
      var rule = byKey[row.getAttribute("data-kind") + ":" + row.getAttribute("data-action")];
      if (!rule) return;
      var enabled = row.querySelector(".push-rule-enabled");
      var delay = row.querySelector(".push-rule-delay");
      if (enabled) enabled.checked = !!rule.enabled;
      if (delay) delay.value = rule.delay_minutes || 0;
    });
    section.setAttribute("data-current-id", sub.id || "");
    var preset = document.getElementById("push-preset");
    if (preset) preset.value = detectPushPreset(sub);
    setPushButtons(true);
  }

  function partnerDefaultRule(kind, action) {
    if (kind === "sleep") return action === "started" || action === "finished" || action === "created";
    if (kind === "nursing") return action === "finished" || action === "created";
    if (kind === "bottle" || kind === "pumping") return action === "created";
    return false;
  }

  function pushRulesMatchPreset(rules, name) {
    var list = rules || [];
    if (!list.length) return false;
    for (var i = 0; i < list.length; i++) {
      var rule = list[i];
      var want = name === "everything" ? true : name === "quiet" ? false : partnerDefaultRule(rule.kind, rule.action);
      if (!!rule.enabled !== want) return false;
    }
    return true;
  }

  function detectPushPreset(sub) {
    if (!sub) return "custom";
    var enabled = !!sub.enabled;
    var others = !!sub.notify_others;
    var selfOther = !!sub.notify_self_other_devices;
    var origin = !!sub.notify_origin_device;
    var external = !!sub.notify_external_self;
    var imp = !!sub.notify_import_summary;
    if (!enabled && !others && !selfOther && !origin && !external && !imp && pushRulesMatchPreset(sub.rules, "quiet")) return "quiet";
    if (enabled && others && selfOther && origin && external && imp && pushRulesMatchPreset(sub.rules, "everything")) return "everything";
    if (enabled && others && !selfOther && !origin && external && !imp && pushRulesMatchPreset(sub.rules, "partner")) return "partner";
    if (enabled && !others && selfOther && origin && external && !imp && pushRulesMatchPreset(sub.rules, "self")) return "self";
    return "custom";
  }

  function applyPushPreset(name) {
    function setChecked(id, val) {
      var el = document.getElementById(id);
      if (el) el.checked = !!val;
    }
    if (name === "partner") {
      setChecked("push-enabled", true);
      setChecked("push-notify-others", true);
      setChecked("push-notify-self-other", false);
      setChecked("push-notify-origin", false);
      setChecked("push-notify-external", true);
      setChecked("push-notify-import", false);
    } else if (name === "everything") {
      setChecked("push-enabled", true);
      setChecked("push-notify-others", true);
      setChecked("push-notify-self-other", true);
      setChecked("push-notify-origin", true);
      setChecked("push-notify-external", true);
      setChecked("push-notify-import", true);
    } else if (name === "self") {
      setChecked("push-enabled", true);
      setChecked("push-notify-others", false);
      setChecked("push-notify-self-other", true);
      setChecked("push-notify-origin", true);
      setChecked("push-notify-external", true);
      setChecked("push-notify-import", false);
    } else if (name === "quiet") {
      setChecked("push-enabled", false);
      setChecked("push-notify-others", false);
      setChecked("push-notify-self-other", false);
      setChecked("push-notify-origin", false);
      setChecked("push-notify-external", false);
      setChecked("push-notify-import", false);
    } else {
      return;
    }
    document.querySelectorAll(".push-rule").forEach(function (row) {
      var enabled = row.querySelector(".push-rule-enabled");
      if (!enabled) return;
      if (name === "everything") enabled.checked = true;
      else if (name === "quiet") enabled.checked = false;
      else enabled.checked = partnerDefaultRule(row.getAttribute("data-kind"), row.getAttribute("data-action"));
    });
  }

  function urlBase64ToUint8Array(base64String) {
    var padding = "=".repeat((4 - (base64String.length % 4)) % 4);
    var base64 = (base64String + padding).replace(/-/g, "+").replace(/_/g, "/");
    var raw = window.atob(base64);
    var output = new Uint8Array(raw.length);
    for (var i = 0; i < raw.length; i++) output[i] = raw.charCodeAt(i);
    return output;
  }

  function pushLabelGuess() {
    return (navigator.platform || "This device").replace(/\s+/g, " ").slice(0, 80);
  }

  function refreshPushState() {
    if (!pushCard()) return Promise.resolve();
    if (!pushSupported()) {
      setPushStatus("Web Push is not supported in this browser.");
      return Promise.resolve();
    }
    if (pushIsIOS() && !pushIsStandalone()) {
      setPushStatus("On iPhone/iPad: use Share → Add to Home Screen, then reopen OpenBerry from the Home Screen icon to enable notifications.");
      var enableBtn = document.getElementById("push-enable-btn");
      if (enableBtn) enableBtn.disabled = true;
      return Promise.resolve();
    }
    return navigator.serviceWorker.ready
      .then(function (registration) {
        return registration.pushManager.getSubscription();
      })
      .then(function (subscription) {
        if (!subscription) {
          setPushButtons(false);
          setPushStatus("Notifications are not enabled on this device yet.");
          return null;
        }
        window.hbPushSubscription = subscription;
        return pushRequest(
          "/push/subscriptions/current?device_id=" + encodeURIComponent(pushDeviceId())
        ).then(function (result) {
          if (result.ok) {
            if (!pushFormDirty) applyPushPrefs(result.json);
            else setPushButtons(true);
            setPushStatus("Notifications are enabled on this device.");
            return result.json;
          }
          if (result.status === 404) {
            return pushRequest("/push/subscriptions", {
              method: "POST",
              body: JSON.stringify({
                endpoint: subscription.endpoint,
                keys: subscription.toJSON().keys,
                device_id: pushDeviceId(),
                label: pushLabelGuess(),
                tz_offset_minutes: pushTzOffset()
              })
            }).then(function (created) {
              if (created.ok) {
                if (!pushFormDirty) applyPushPrefs(created.json);
                else setPushButtons(true);
                setPushStatus("Notifications are enabled on this device.");
              } else {
                setPushButtons(true);
                setPushStatus(created.json.error || "Could not register this device.");
              }
              return created.json;
            });
          }
          setPushButtons(true);
          setPushStatus(result.json.error || "Could not load notification settings.");
          return null;
        });
      })
      .catch(function () {
        setPushStatus("Could not check notification status on this device.");
      });
  }

  function clearPushNotifications() {
    var jobs = [];
    if ("clearAppBadge" in navigator) {
      jobs.push(navigator.clearAppBadge().catch(function () {}));
    } else if ("setAppBadge" in navigator) {
      jobs.push(navigator.setAppBadge(0).catch(function () {}));
    }
    if ("serviceWorker" in navigator) {
      jobs.push(
        navigator.serviceWorker.ready
          .then(function (registration) {
            if (typeof registration.getNotifications !== "function") return [];
            return registration.getNotifications();
          })
          .then(function (notifications) {
            (notifications || []).forEach(function (notification) {
              notification.close();
            });
          })
          .catch(function () {})
      );
      jobs.push(
        navigator.serviceWorker.ready
          .then(function (registration) {
            return registration.pushManager.getSubscription();
          })
          .then(function (subscription) {
            if (subscription) window.hbPushSubscription = subscription;
            return pushRequest("/push/subscriptions/heartbeat", {
              method: "POST",
              body: JSON.stringify({
                device_id: pushDeviceId(),
                tz_offset_minutes: pushTzOffset(),
                clear_badge: true,
                clear_notifications: true
              })
            });
          })
          .catch(function () {})
      );
    }
    return Promise.all(jobs);
  }

  function syncExistingPushOnLoad() {
    if (!pushSupported()) return;
    pushDeviceId();
    if ("clearAppBadge" in navigator) {
      navigator.clearAppBadge().catch(function () {});
    }
    navigator.serviceWorker.ready
      .then(function (registration) {
        return registration.pushManager.getSubscription();
      })
      .then(function (subscription) {
        if (!subscription) return null;
        window.hbPushSubscription = subscription;
        return pushRequest("/push/subscriptions/heartbeat", {
          method: "POST",
          body: JSON.stringify({
            device_id: pushDeviceId(),
            tz_offset_minutes: pushTzOffset(),
            clear_badge: true
          })
        });
      })
      .catch(function () {});
  }

  function savePushPrefs() {
    pushFormDirty = true;
    var saveButton = settingsSaveButton();
    if (saveButton && !saveButton.hidden) {
      saveButton.disabled = true;
      saveButton.textContent = "Saving…";
    }
    var restoreButton = function () {
      if (saveButton && !saveButton.hidden) {
        saveButton.disabled = false;
        saveButton.textContent = "Save changes";
      }
    };
    pushRequest("/push/subscriptions/current/preferences", {
      method: "POST",
      body: JSON.stringify(collectPushPrefs())
    }).then(function (result) {
      if (result.ok) {
        applyPushPrefs(result.json);
        clearNavCache();
        markSettingsClean();
        showToast("Notification settings saved.");
      } else {
        restoreButton();
        showToast(result.json.error || "Enable notifications on this device first.");
      }
    }).catch(function () {
      restoreButton();
      showToast("Could not save notification settings.");
    });
  }

  function enablePush() {
    if (!pushSupported()) {
      setPushStatus("Web Push is not supported in this browser.");
      return;
    }
    var section = pushCard();
    if (!section) return;
    var publicKey = section.getAttribute("data-vapid-public-key");
    if (!publicKey) {
      setPushStatus("Web Push is not configured on this server.");
      return;
    }
    var prefsBefore = collectPushPrefs();
    prefsBefore.enabled = true;
    Notification.requestPermission()
      .then(function (permission) {
        if (permission !== "granted") {
          setPushStatus("Notification permission was not granted.");
          throw new Error("denied");
        }
        return navigator.serviceWorker.ready;
      })
      .then(function (registration) {
        return registration.pushManager.subscribe({
          userVisibleOnly: true,
          applicationServerKey: urlBase64ToUint8Array(publicKey)
        });
      })
      .then(function (subscription) {
        window.hbPushSubscription = subscription;
        return pushRequest("/push/subscriptions", {
          method: "POST",
          body: JSON.stringify({
            endpoint: subscription.endpoint,
            keys: subscription.toJSON().keys,
            device_id: pushDeviceId(),
            label: pushLabelGuess(),
            tz_offset_minutes: pushTzOffset()
          })
        });
      })
      .then(function (result) {
        if (!result.ok) throw new Error(result.json.error || "Could not register this device.");
        return pushRequest("/push/subscriptions/current/preferences", {
          method: "POST",
          body: JSON.stringify(prefsBefore)
        });
      })
      .then(function (result) {
        if (!result.ok) throw new Error(result.json.error || "Could not save notification settings.");
        applyPushPrefs(result.json);
        clearNavCache();
        markSettingsClean();
        setPushStatus("Notifications are enabled on this device.");
        showToast("Notifications enabled.");
      })
      .catch(function (error) {
        if (error && error.message && error.message !== "denied") {
          setPushStatus(error.message || "Could not enable notifications.");
        }
      });
  }

  document.addEventListener("change", function (event) {
    var target = event.target;
    if (!target || !target.closest) return;
    if (target.id === "push-preset") {
      applyPushPreset(target.value);
    }
    if (target.id === "push-child-all") {
      document.querySelectorAll(".push-child-choice").forEach(function (input) {
        input.disabled = target.checked;
        input.checked = target.checked;
      });
    }
    if (target.closest("#push-prefs-form")) pushFormDirty = true;
  });

  document.addEventListener("input", function (event) {
    var target = event.target;
    if (!target || !target.closest || !target.closest("#push-prefs-form")) return;
    pushFormDirty = true;
    var preset = document.getElementById("push-preset");
    if (preset && target.id !== "push-preset") preset.value = "custom";
  });

  document.addEventListener("submit", function (event) {
    var form = event.target;
    if (!form || form.id !== "push-prefs-form") return;
    event.preventDefault();
    savePushPrefs();
  });

  document.addEventListener("click", function (event) {
    var target = event.target;
    if (!target || !target.closest) return;
    if (target.closest("#push-enable-btn")) {
      enablePush();
      return;
    }
    if (target.closest("#push-clear-btn")) {
      clearPushNotifications().then(function () {
        showToast("Notifications cleared.");
      });
      return;
    }
    if (target.closest("#push-test-btn")) {
      pushRequest("/push/test", {
        method: "POST",
        body: JSON.stringify({ device_id: pushDeviceId() })
      }).then(function (result) {
        showToast(result.ok ? "Test notification sent." : result.json.error || "Could not send test notification.");
      }).catch(function () {
        showToast("Could not send test notification.");
      });
      return;
    }
    if (target.closest("#push-disable-btn")) {
      var done = function () { window.location.reload(); };
      pushRequest("/push/subscriptions/current?device_id=" + encodeURIComponent(pushDeviceId()), {
        method: "DELETE"
      }).then(function () {
        var sub = window.hbPushSubscription;
        if (sub) return sub.unsubscribe();
        return navigator.serviceWorker.ready.then(function (registration) {
          return registration.pushManager.getSubscription();
        }).then(function (found) {
          return found ? found.unsubscribe() : null;
        });
      }).then(done, done);
      return;
    }
    if (target.closest("#push-copy-btn")) {
      pushRequest("/push/subscriptions/apply-to-my-devices", {
        method: "POST",
        body: JSON.stringify({ device_id: pushDeviceId() })
      }).then(function (result) {
        if (result.ok) {
          showToast("Copied to " + (result.json.updated || 0) + " other device(s).");
        } else {
          showToast(result.json.error || "Could not copy notification settings.");
        }
      }).catch(function () {
        showToast("Could not copy notification settings.");
      });
      return;
    }
    var button = target.closest("[data-push-remove-device]");
    if (!button) return;
    var section = pushCard();
    if (!section) return;
    var id = button.getAttribute("data-push-remove-device");
    var currentId = section.getAttribute("data-current-id") || "";
    var finish = function () { window.location.reload(); };
    if (String(id) === String(currentId)) {
      var disable = document.getElementById("push-disable-btn");
      if (disable) disable.click();
      return;
    }
    pushRequest("/push/subscriptions/by-id/" + encodeURIComponent(id) + "/delete", {
      method: "POST",
      body: JSON.stringify({})
    }).then(finish, finish);
  });

  document.addEventListener("submit", function (event) {
    var form = event.target;
    if (!form || form.getAttribute("action") !== "/logout" || form.dataset.pushLogoutHandled) return;
    if (!pushSupported()) return;
    event.preventDefault();
    form.dataset.pushLogoutHandled = "1";
    var done = function () { form.submit(); };
    navigator.serviceWorker.ready
      .then(function (registration) {
        return registration.pushManager.getSubscription();
      })
      .then(function (subscription) {
        if (!subscription) return null;
        return pushRequest("/push/subscriptions/current?device_id=" + encodeURIComponent(pushDeviceId()), {
          method: "DELETE"
        }).then(function () {
          return subscription.unsubscribe();
        });
      })
      .then(done, done);
  });

  window.addEventListener("load", function () {
    syncExistingPushOnLoad();
    if (pushCard()) refreshPushState();
  });

  // ------------------------------------------------------- Settings tabs
  var SETTINGS_TAB_KEY = "hb_settings_tab";

  function activateSettingsTab(name, updateUrl) {
    var tabs = document.querySelectorAll("[data-settings-tab]");
    if (!tabs.length) return;
    var valid = false;
    tabs.forEach(function (tab) {
      if (tab.getAttribute("data-settings-tab") === name) valid = true;
    });
    if (!valid) name = tabs[0].getAttribute("data-settings-tab");
    tabs.forEach(function (tab) {
      var on = tab.getAttribute("data-settings-tab") === name;
      tab.classList.toggle("is-active", on);
      tab.setAttribute("aria-selected", on ? "true" : "false");
      tab.setAttribute("tabindex", on ? "0" : "-1");
    });
    document.querySelectorAll("[data-settings-panel]").forEach(function (panel) {
      panel.hidden = panel.getAttribute("data-settings-panel") !== name;
    });
    try {
      window.sessionStorage.setItem(SETTINGS_TAB_KEY, name);
    } catch (error) {}
    if (updateUrl && window.history && typeof window.history.replaceState === "function") {
      window.history.replaceState(
        window.history.state,
        "",
        window.location.pathname + window.location.search + "#" + name
      );
    }
  }

  function setupSettingsTabs() {
    var tabs = document.querySelectorAll("[data-settings-tab]");
    if (!tabs.length) return;
    var wanted = "";
    if (window.location.pathname === "/settings" && window.location.hash) {
      wanted = window.location.hash.slice(1);
    }
    if (!wanted) {
      try {
        wanted = window.sessionStorage.getItem(SETTINGS_TAB_KEY) || "";
      } catch (error) {}
    }
    activateSettingsTab(wanted || "family", false);
  }

  document.addEventListener("click", function (event) {
    var tab =
      event.target && event.target.closest ? event.target.closest("[data-settings-tab]") : null;
    if (!tab) return;
    event.preventDefault();
    activateSettingsTab(tab.getAttribute("data-settings-tab"), true);
  });

  document.addEventListener("keydown", function (event) {
    var tab =
      event.target && event.target.closest ? event.target.closest("[data-settings-tab]") : null;
    if (!tab) return;
    var keys = ["ArrowRight", "ArrowLeft", "Home", "End"];
    if (keys.indexOf(event.key) === -1) return;
    var tabs = Array.prototype.slice.call(document.querySelectorAll("[data-settings-tab]"));
    var index = tabs.indexOf(tab);
    if (index === -1) return;
    var next = index;
    if (event.key === "ArrowRight") next = (index + 1) % tabs.length;
    else if (event.key === "ArrowLeft") next = (index - 1 + tabs.length) % tabs.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = tabs.length - 1;
    event.preventDefault();
    activateSettingsTab(tabs[next].getAttribute("data-settings-tab"), true);
    tabs[next].focus();
  });

  setupSettingsTabs();

  // ------------------------------------------------------- Floating settings save
  var activeSettingsForm = null;

  function settingsSaveButton() {
    return document.getElementById("settings-floating-save");
  }

  function markSettingsClean() {
    activeSettingsForm = null;
    pushFormDirty = false;
    var button = settingsSaveButton();
    if (button) {
      button.hidden = true;
      button.disabled = false;
      button.textContent = "Save changes";
    }
  }

  function markSettingsDirty(target) {
    if (!target || !target.closest) return;
    var form = target.closest("form[data-settings-form]");
    if (!form) return;
    activeSettingsForm = form;
    var button = settingsSaveButton();
    if (button) {
      button.hidden = false;
      button.disabled = false;
      button.textContent = "Save changes";
    }
  }

  document.addEventListener("input", function (event) {
    markSettingsDirty(event.target);
  });
  document.addEventListener("change", function (event) {
    markSettingsDirty(event.target);
  });

  document.addEventListener("click", function (event) {
    var button =
      event.target && event.target.closest
        ? event.target.closest("#settings-floating-save")
        : null;
    if (!button) return;
    event.preventDefault();
    var form = activeSettingsForm;
    if (!form || !form.isConnected) {
      form = document.querySelector("form[data-settings-form]");
    }
    if (!form) {
      markSettingsClean();
      return;
    }
    if (typeof form.requestSubmit === "function") {
      form.requestSubmit();
    } else {
      form.submit();
    }
  });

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
