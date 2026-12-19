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

  // ---------------------------------------------------------------- Live timers
  function clockString(totalSeconds) {
    var seconds = Math.max(0, Math.floor(totalSeconds));
    var hours = Math.floor(seconds / 3600);
    var minutes = Math.floor((seconds % 3600) / 60);
    var secs = seconds % 60;
    return pad(hours) + ":" + pad(minutes) + ":" + pad(secs);
  }

  // Each timer starts from the seconds the server rendered, then adds the time
  // that has passed since the element was put on the page. This does not use
  // the device wall clock, so a wrong or fast device clock cannot change the rate.
  var timerAnchors = new WeakMap();

  function timerNow() {
    if (window.performance && typeof window.performance.now === "function") {
      return window.performance.now() / 1000;
    }
    return Date.now() / 1000;
  }

  function timerAnchor(element, baseSeconds) {
    var anchor = timerAnchors.get(element);
    if (!anchor) {
      anchor = { base: baseSeconds, at: timerNow() };
      timerAnchors.set(element, anchor);
    }
    return anchor;
  }

  function tickTimers() {
    var now = timerNow();
    document.querySelectorAll("[data-sleep-elapsed]").forEach(function (element) {
      var base = Number(element.getAttribute("data-sleep-elapsed") || "0");
      var anchor = timerAnchor(element, base);
      element.textContent = clockString(anchor.base + Math.max(0, now - anchor.at));
    });
    document.querySelectorAll("[data-nursing-timer]").forEach(function (tile) {
      var activeSide = tile.getAttribute("data-nursing-active") || "";
      tile.querySelectorAll("[data-nursing-side]").forEach(function (element) {
        var base = Number(element.getAttribute("data-nursing-seconds") || "0");
        var anchor = timerAnchor(element, base);
        var elapsed = 0;
        if (element.getAttribute("data-nursing-side") === activeSide) {
          elapsed = Math.max(0, now - anchor.at);
        }
        element.textContent = clockString(anchor.base + elapsed);
      });
    });
  }
  tickTimers();
  window.setInterval(tickTimers, 1000);
  document.body.addEventListener("htmx:afterSettle", tickTimers);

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
