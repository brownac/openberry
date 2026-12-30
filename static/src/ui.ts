import { pad } from "./util";

// ---------------------------------------------------------------- PWA setup
if ("serviceWorker" in navigator) {
  window.addEventListener("load", () => {
    navigator.serviceWorker.register("/sw.js").catch((error) => {
      console.warn("Service worker registration failed", error);
    });
  });
}

const updateOnline = (): void => {
  const offline = !navigator.onLine;
  const banner = document.getElementById("offline-banner");
  const pill = document.getElementById("offline-pill");
  if (banner) banner.hidden = !offline;
  if (pill) pill.hidden = !offline;
}
window.addEventListener("online", updateOnline);
window.addEventListener("offline", updateOnline);
updateOnline();

// ---------------------------------------------------------------- Toast
let toastTimer: number | undefined;
export const showToast = (message: unknown): void => {
  const toast = document.getElementById("toast");
  if (!toast) return;
  const toastEl = toast;
  toastEl.textContent = String(message || "");
  toastEl.classList.add("is-visible");
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toastEl.classList.remove("is-visible");
  }, 3200);
}
window.hbToast = showToast;

document.body.addEventListener("hxToast", (event) => {
  const detail = (event as CustomEvent).detail;
  const value = detail && typeof detail === "object" ? detail.value : detail;
  showToast(value || "Saved.");
});

document.body.addEventListener("hxCloseDialogs", () => {
  document.querySelectorAll<HTMLDialogElement>("dialog[open]").forEach((dialog) => {
    dialog.close();
  });
});

document.body.addEventListener("htmx:afterSwap", (event) => {
  const target = event.target as HTMLDialogElement | null;
  if (!target || target.id !== "edit-dialog") return;
  if (!target.querySelector("form")) return;
  if (typeof target.showModal === "function") {
    if (!target.open) target.showModal();
  } else if (!target.open) {
    target.setAttribute("open", "");
  }
});

// Closing a modal restores focus to the element that had focus before it
// opened. After a tab switch that is the app content container (#app-content),
// which has tabindex="-1". On mobile that restored focus can match
// :focus-visible, drawing the container outline as a blue line below the top
// bar. Drop that focus so the outline does not stay after the dialog closes.
const clearRestoredContentFocus = (): void => {
  const main = document.getElementById("app-content");
  if (main && document.activeElement === main) {
    main.blur();
  }
};

document.addEventListener(
  "close",
  (event) => {
    const target = event.target as HTMLDialogElement | null;
    if (target && target.id === "edit-dialog") {
      target.innerHTML = "";
    }
    clearRestoredContentFocus();
  },
  true
);

document.body.addEventListener("htmx:responseError", () => {
  showToast("Something went wrong. Try again.");
});
document.body.addEventListener("htmx:sendError", () => {
  showToast("You're offline. Reconnect and try again.");
});
document.body.addEventListener("htmx:beforeRequest", (event) => {
  const detail = (event as CustomEvent).detail;
  const el = detail && detail.elt;
  if (el && el.closest) {
    const dialog = el.closest("dialog");
    if (dialog) {
      const slot = dialog.querySelector(".form-error");
      if (slot) slot.textContent = "";
    }
  }
});

// ---------------------------------------------------------------- Number inputs
// Reject scientific notation, signs or decimals in whole-number fields
// before the form submits. Values are kept so the user can correct them.
const numberPattern = (input: HTMLInputElement): RegExp => {
  return input.getAttribute("inputmode") === "numeric" ? /^[0-9]*$/ : /^[0-9]*\.?[0-9]*$/;
}

document.addEventListener("input", (event) => {
  const input = event.target as HTMLInputElement | null;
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
const localInputValue = (date: Date): string => {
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

const fillNow = (scope: Element): void => {
  const now = new Date();
  scope.querySelectorAll<HTMLInputElement>("input[data-now-input]").forEach((input) => {
    const shift = parseInt(input.getAttribute("data-offset-minutes") || "0", 10);
    const value = new Date(now.getTime() + shift * 60000);
    input.value = localInputValue(value);
  });
}

const PREFS = {
  bottleAmount: "openberry:last-bottle-amount",
  bottleSubtype: "openberry:last-bottle-subtype",
  diaperSubtype: "openberry:last-diaper-subtype",
} as const;

const readPref = (key: string): string => {
  try {
    return localStorage.getItem(key) || "";
  } catch {
    return "";
  }
};
const writePref = (key: string, value: string): void => {
  try {
    if (value) localStorage.setItem(key, value);
    else localStorage.removeItem(key);
  } catch {
    /* ignore */
  }
};

const applyRememberedDefaults = (dialogId: string, form: Element): void => {
  if (dialogId === "log-bottle") {
    const amount = form.querySelector<HTMLInputElement>("#bottle-amount");
    const savedAmount = readPref(PREFS.bottleAmount);
    if (amount && savedAmount && !amount.value) amount.value = savedAmount;
    const subtype = form.querySelector<HTMLSelectElement>('select[name="subtype"]');
    const savedSubtype = readPref(PREFS.bottleSubtype);
    if (subtype && savedSubtype) subtype.value = savedSubtype;
  }
  if (dialogId === "log-diaper") {
    const saved = readPref(PREFS.diaperSubtype);
    if (saved) {
      const radio = form.querySelector<HTMLInputElement>(`input[name="subtype"][value="${CSS.escape(saved)}"]`);
      if (radio) radio.checked = true;
    }
  }
};

const rememberDialogValues = (form: HTMLFormElement): void => {
  const kind = form.querySelector<HTMLInputElement>('input[name="kind"]')?.value || "";
  if (kind === "bottle") {
    const amount = form.querySelector<HTMLInputElement>("#bottle-amount")?.value || "";
    const subtype = form.querySelector<HTMLSelectElement>('select[name="subtype"]')?.value || "";
    writePref(PREFS.bottleAmount, amount);
    writePref(PREFS.bottleSubtype, subtype);
  }
  if (kind === "diaper") {
    const subtype = form.querySelector<HTMLInputElement>('input[name="subtype"]:checked')?.value || "";
    writePref(PREFS.diaperSubtype, subtype);
  }
};

document.body.addEventListener("htmx:afterRequest", (event) => {
  const detail = (event as CustomEvent).detail as { elt?: Element; successful?: boolean } | undefined;
  if (!detail || !detail.successful) return;
  const form = detail.elt instanceof HTMLFormElement ? detail.elt : detail.elt?.closest("form");
  if (form instanceof HTMLFormElement && form.closest(".log-dialog")) {
    rememberDialogValues(form);
  }
});

document.addEventListener("click", (event) => {
  const el = event.target instanceof Element ? event.target : null;
  if (!el) return;
  const opener = el.closest<HTMLElement>("[data-open-dialog]");
  if (opener) {
    const id = opener.getAttribute("data-open-dialog") || "";
    const dialog = document.getElementById(id) as HTMLDialogElement | null;
    if (dialog) {
      const form = dialog.querySelector("form");
      if (form) {
        form.querySelectorAll(".form-error").forEach((slot) => {
          slot.textContent = "";
        });
        fillNow(form);
        applyRememberedDefaults(id, form);
      }
      if (typeof dialog.showModal === "function") {
        dialog.showModal();
      } else {
        dialog.setAttribute("open", "");
      }
    }
    return;
  }

  const closer = el.closest<HTMLElement>("[data-close-dialog]");
  if (closer) {
    const open = closer.closest("dialog") as HTMLDialogElement | null;
    if (open) open.close();
    return;
  }

  const picker = el.closest<HTMLElement>("[data-fill-target]");
  if (picker) {
    const target = document.querySelector<HTMLInputElement>(picker.getAttribute("data-fill-target") || "");
    if (target) {
      target.value = picker.getAttribute("data-fill-value") || "";
      target.focus();
      target.dispatchEvent(new Event("input", { bubbles: true }));
    }
    return;
  }

  const printBtn = el.closest<HTMLElement>("[data-print]");
  if (printBtn) {
    window.print();
    return;
  }

  const printHref = el.closest<HTMLElement>("[data-print-href]");
  if (printHref) {
    const href = printHref.getAttribute("data-print-href");
    if (href) window.location.href = href;
    return;
  }

  const shareBtn = el.closest<HTMLElement>("[data-share-summary]");
  if (shareBtn) {
    const sel = shareBtn.getAttribute("data-share-summary") || "";
    const source = sel ? document.querySelector<HTMLElement>(sel) : null;
    const text = source
      ? (((source as HTMLTextAreaElement).value || source.textContent || "").trim())
      : "";
    if (text) {
      const title = shareBtn.getAttribute("data-share-title") || "OpenBerry summary";
      const originPath = shareBtn.getAttribute("data-share-url-origin") || "";
      const url = originPath ? `${window.location.origin}${originPath}` : window.location.href;
      const fallbackCopyShare = (): void => {
        const message = shareBtn.getAttribute("data-share-message") || "Summary copied.";
        const notify = (): void => { showToast(message); };
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(notify).catch(() => {
            fallbackCopy(text, notify);
          });
        } else {
          fallbackCopy(text, notify);
        }
      };
      const nav = navigator as Navigator & { share?: (data: ShareData) => Promise<void> };
      if (nav.share) {
        nav.share({ title, text, url }).catch((err: unknown) => {
          if (err && typeof err === "object" && "name" in err && (err as { name?: string }).name === "AbortError") return;
          fallbackCopyShare();
        });
      } else {
        fallbackCopyShare();
      }
    }
    return;
  }

  const copy = el.closest<HTMLElement>("[data-copy]");
  if (copy) {
    const source = document.querySelector<HTMLElement>(copy.getAttribute("data-copy") || "");
    if (source) {
      const originPath = source.getAttribute("data-origin-path");
      const text = originPath
        ? `${window.location.origin}${originPath}`
        : (source.getAttribute("data-copy-text") || source.textContent || "").trim();
      const message = copy.getAttribute("data-copy-message") || "Copied.";
      const notify = () => {
        showToast(message);
      };
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(notify).catch(() => {
          fallbackCopy(text, notify);
        });
      } else {
        fallbackCopy(text, notify);
      }
    }
  }
});

const fallbackCopy = (text: string, done: () => void): void => {
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  let copied = false;
  try {
    copied = document.execCommand("copy");
  } catch (error) {
    copied = false;
  }
  document.body.removeChild(area);
  if (copied) {
    done();
  } else {
    showToast("Couldn't copy. Please copy manually.");
  }
}

// Close a dialog when the backdrop is clicked.
document.addEventListener("click", (event) => {
  const target = event.target as HTMLElement | null;
  if (target && target.tagName === "DIALOG") {
    const dialog = target as HTMLDialogElement;
    const rect = dialog.getBoundingClientRect();
    const inside =
      event.clientX >= rect.left &&
      event.clientX <= rect.right &&
      event.clientY >= rect.top &&
      event.clientY <= rect.bottom;
    if (!inside) dialog.close();
  }
});

// ---------------------------------------------------------------- Action deep links (?action=bottle opens the matching log dialog)
const openDialogById = (id: string): void => {
  const dialog = document.getElementById(id) as HTMLDialogElement | null;
  if (!dialog) return;
  const form = dialog.querySelector("form");
  if (form) {
    form.querySelectorAll(".form-error").forEach((slot) => {
      slot.textContent = "";
    });
    fillNow(form);
    applyRememberedDefaults(id, form);
  }
  if (typeof dialog.showModal === "function") {
    dialog.showModal();
  } else {
    dialog.setAttribute("open", "");
  }
};

const applyActionDeepLink = (): void => {
  if (window.location.pathname !== "/app") return;
  const params = new URLSearchParams(window.location.search);
  const action = (params.get("action") || "").trim().toLowerCase();
  if (!action) return;
  const allowed = new Set([
    "sleep",
    "bottle",
    "diaper",
    "pumping",
    "solids",
    "growth",
    "medicine",
    "temperature",
    "milestone",
  ]);
  if (!allowed.has(action)) return;
  const id = "log-" + action;
  params.delete("action");
  const next =
    window.location.pathname +
    (params.toString() ? "?" + params.toString() : "") +
    window.location.hash;
  window.history.replaceState(window.history.state, "", next);
  // Defer so the page is fully interactive before showing a modal.
  window.setTimeout(() => {
    openDialogById(id);
  }, 0);
};

applyActionDeepLink();

// ---------------------------------------------------------------- Install prompt
let deferredInstall: BeforeInstallPromptEvent | null = null;
window.addEventListener("beforeinstallprompt", (event) => {
  const promptEvent = event as BeforeInstallPromptEvent;
  promptEvent.preventDefault();
  deferredInstall = promptEvent;
  const buttons = document.querySelectorAll<HTMLElement>("#install-btn");
  buttons.forEach((button) => {
    button.hidden = false;
  });
});
window.addEventListener("appinstalled", () => {
  deferredInstall = null;
  document.querySelectorAll<HTMLElement>("#install-btn").forEach((button) => {
    button.hidden = true;
  });
  showToast("OpenBerry installed.");
});
document.addEventListener("click", (event) => {
  const el = event.target instanceof Element ? event.target : null;
  const button = el ? el.closest<HTMLElement>("#install-btn") : null;
  if (!button || !deferredInstall) return;
  const installButton = button;
  const promptEvent = deferredInstall;
  promptEvent.prompt();
  promptEvent.userChoice.then(() => {
    deferredInstall = null;
    installButton.hidden = true;
  });
});
