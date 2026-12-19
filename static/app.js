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

  // Timers run on this device and are saved in localStorage. They are sent to
  // the server only when they are finished. The server keeps no live timer state.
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
      endedAt: endedAt > 0 ? endedAt : null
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
      legacy: !!state.legacy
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

  // An in-progress timer from the older server-side flow is moved into local
  // storage on the next page render, then finished like any other local timer.
  function adoptLegacyTimers(container, childId) {
    var sleepStart = Number(container.getAttribute("data-legacy-sleep-start") || "0");
    if (sleepStart > 0 && !loadSleep(childId)) {
      saveSleep(childId, { startedAt: sleepStart * 1000, endedAt: null });
    }
    var nursingStart = Number(container.getAttribute("data-legacy-nursing-start") || "0");
    if (nursingStart > 0 && !loadNursing(childId)) {
      var side = container.getAttribute("data-legacy-nursing-side") || "";
      var since = Number(container.getAttribute("data-legacy-nursing-since") || "0");
      saveNursing(childId, {
        startedAt: nursingStart * 1000,
        leftMs: Number(container.getAttribute("data-legacy-nursing-left") || "0") * 1000,
        rightMs: Number(container.getAttribute("data-legacy-nursing-right") || "0") * 1000,
        activeSide: side === "left" || side === "right" ? side : null,
        sideSince: since > 0 ? since * 1000 : null,
        endedAt: null,
        legacy: true
      });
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
    if (startedLabel) startedLabel.textContent = "Started " + formatClockTime(state.startedAt);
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
    if (summary) summary.textContent = "Started " + formatClockTime(state.startedAt);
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

  function syncHomeTimers() {
    var container = homeContainer();
    if (!container) return;
    var childId = currentChildId();
    if (!childId) return;
    adoptLegacyTimers(container, childId);
    syncSleepTile(container, childId);
    syncNursingTile(container, childId);
  }

  function tickTimers() {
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

  var committingSleep = {};
  var committingNursing = {};

  function startSleep(childId) {
    if (loadSleep(childId)) return;
    saveSleep(childId, { startedAt: Date.now(), endedAt: null });
    syncHomeTimers();
  }

  function submitSleep(childId) {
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
    if (loadNursing(childId)) return;
    var nowMs = Date.now();
    saveNursing(childId, {
      startedAt: nowMs,
      leftMs: 0,
      rightMs: 0,
      activeSide: side,
      sideSince: nowMs,
      endedAt: null,
      legacy: false
    });
    syncHomeTimers();
  }

  function clickNursingSide(childId, side) {
    var state = loadNursing(childId);
    if (!state || state.endedAt) return;
    var nowMs = Date.now();
    var totals = nursingTotals(state, nowMs);
    state.leftMs = totals.leftMs;
    state.rightMs = totals.rightMs;
    if (state.activeSide === side) {
      state.activeSide = null;
      state.sideSince = null;
    } else {
      state.activeSide = side;
      state.sideSince = nowMs;
    }
    saveNursing(childId, state);
    syncHomeTimers();
  }

  function submitNursing(childId) {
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
  document.body.addEventListener("htmx:afterSettle", syncHomeTimers);
  syncHomeTimers();
  window.setInterval(tickTimers, 1000);
  window.setTimeout(retryPendingTimers, 0);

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
    showToast("AugustBerry installed.");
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
