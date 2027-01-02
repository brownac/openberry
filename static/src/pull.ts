import { t } from "./i18n";
import { refreshCurrentPage } from "./nav";
import { showToast } from "./ui";

// ------------------------------------------------------- Pull to refresh
// On touch screens, pulling down from the top of the page refreshes the
// current view. The browser's own pull-to-refresh is disabled in CSS
// (`overscroll-behavior-y: contain`) so this gesture replaces it.
const PULL_THRESHOLD = 60; // indicator px that arm a refresh
const PULL_MAX = 88; // furthest the indicator can move down
const PULL_RESISTANCE = 0.6; // finger travel -> indicator travel
const PULL_START = 6; // ignore tiny jitter before a pull starts

let indicator: HTMLElement | null = null;
let indicatorLabel: HTMLElement | null = null;
let indicatorIcon: SVGElement | null = null;

let startX = 0;
let startY = 0;
let tracking = false;
let pulling = false;
let refreshing = false;
let distance = 0;

const ensureIndicator = (): HTMLElement => {
  if (indicator) return indicator;
  const existing = document.getElementById("pull-refresh");
  if (existing) {
    indicator = existing;
  } else {
    const el = document.createElement("div");
    el.id = "pull-refresh";
    el.className = "pull-refresh";
    el.setAttribute("aria-hidden", "true");
    el.innerHTML =
      '<svg class="pull-refresh-icon" viewBox="0 0 24 24" aria-hidden="true">' +
      '<path d="M20.5 12a8.5 8.5 0 1 1-2.49-6.01"/>' +
      '<polyline points="20.5 3.5 20.5 8.5 15.5 8.5"/>' +
      "</svg>" +
      '<span class="pull-refresh-label"></span>';
    document.body.appendChild(el);
    indicator = el;
  }
  indicatorLabel = indicator.querySelector<HTMLElement>(".pull-refresh-label");
  indicatorIcon = indicator.querySelector<SVGElement>(".pull-refresh-icon");
  if (indicatorLabel && !indicatorLabel.textContent) {
    indicatorLabel.textContent = t("ui.pull_to_refresh");
  }
  return indicator;
};

const canPull = (target: EventTarget | null): boolean => {
  if (refreshing) return false;
  if (document.querySelector("dialog[open]")) return false;
  if (window.scrollY > 0 || document.documentElement.scrollTop > 0) return false;
  // Ignore pulls that start inside a nested scroller that is not at its top.
  let el = target instanceof Element ? target : null;
  while (el && el !== document.body && el !== document.documentElement) {
    const overflowY = window.getComputedStyle(el).overflowY;
    if ((overflowY === "auto" || overflowY === "scroll") && el.scrollTop > 0) return false;
    el = el.parentElement;
  }
  return true;
};

const updateIndicator = (pull: number): void => {
  const el = indicator;
  if (!el) return;
  const progress = Math.min(1, pull / PULL_THRESHOLD);
  el.style.opacity = String(Math.min(1, 0.25 + progress * 0.85));
  el.style.transform = "translate3d(-50%, " + Math.round(pull - 52) + "px, 0)";
  if (indicatorIcon) {
    indicatorIcon.style.transform = "rotate(" + Math.round(progress * 180) + "deg)";
  }
  el.classList.toggle("is-armed", pull >= PULL_THRESHOLD);
  if (indicatorLabel) {
    indicatorLabel.textContent = pull >= PULL_THRESHOLD ? t("ui.release_to_refresh") : t("ui.pull_to_refresh");
  }
};

const resetIndicator = (): void => {
  distance = 0;
  const el = indicator;
  if (!el) return;
  el.classList.remove("is-dragging", "is-armed", "is-visible", "is-refreshing");
  el.style.opacity = "";
  el.style.transform = "";
  if (indicatorIcon) indicatorIcon.style.transform = "";
  if (indicatorLabel) indicatorLabel.textContent = t("ui.pull_to_refresh");
};

const startRefresh = (): void => {
  const el = ensureIndicator();
  refreshing = true;
  distance = 0;
  el.classList.remove("is-dragging", "is-armed");
  el.classList.add("is-visible", "is-refreshing");
  el.style.opacity = "";
  el.style.transform = "";
  if (indicatorIcon) indicatorIcon.style.transform = "";
  if (indicatorLabel) indicatorLabel.textContent = t("ui.refreshing");
  refreshCurrentPage()
    .then((ok) => {
      refreshing = false;
      resetIndicator();
      if (!ok) showToast(t("ui.couldn_t_refresh_check_your_connection_and_try_again"));
    })
    .catch(() => {
      refreshing = false;
      resetIndicator();
      showToast(t("ui.couldn_t_refresh_check_your_connection_and_try_again"));
    });
};

const onTouchStart = (event: TouchEvent): void => {
  if (event.touches.length !== 1) {
    if (pulling) resetIndicator();
    tracking = false;
    pulling = false;
    return;
  }
  const touch = event.touches[0];
  startX = touch.clientX;
  startY = touch.clientY;
  tracking = canPull(event.target);
  pulling = false;
  distance = 0;
};

const onTouchMove = (event: TouchEvent): void => {
  if (refreshing) return;
  if (!tracking && !pulling) return;
  if (event.touches.length !== 1) {
    tracking = false;
    if (pulling) {
      pulling = false;
      resetIndicator();
    }
    return;
  }
  const touch = event.touches[0];
  const dx = touch.clientX - startX;
  const dy = touch.clientY - startY;
  if (!pulling) {
    if (dy <= 0) return;
    // Horizontal swipes keep their default behaviour.
    if (Math.abs(dx) > Math.abs(dy)) {
      tracking = false;
      return;
    }
    if (dy < PULL_START) return;
    if (!canPull(event.target)) {
      tracking = false;
      return;
    }
    pulling = true;
    ensureIndicator().classList.add("is-dragging");
  }
  if (event.cancelable) event.preventDefault();
  distance = Math.min(PULL_MAX, Math.max(0, (dy - PULL_START) * PULL_RESISTANCE));
  updateIndicator(distance);
};

const onTouchEnd = (): void => {
  if (!tracking && !pulling) return;
  tracking = false;
  if (!pulling) return;
  pulling = false;
  if (distance >= PULL_THRESHOLD) {
    startRefresh();
  } else {
    resetIndicator();
  }
};

document.addEventListener("touchstart", onTouchStart, { passive: true });
document.addEventListener("touchmove", onTouchMove, { passive: false });
document.addEventListener("touchend", onTouchEnd, { passive: true });
document.addEventListener("touchcancel", onTouchEnd, { passive: true });
