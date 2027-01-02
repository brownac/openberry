import { showToast, applyActionDeepLink } from "./ui";
import { t } from "./i18n";
import { markSettingsClean, setupSettingsTabs } from "./settings";
import { pushCard, refreshPushState } from "./push";
import { syncHomeTimers } from "./timers";
import type { NavCacheEntry } from "./types";

// ------------------------------------------------------- App navigation
// Tab taps navigate optimistically: the active tab, URL, title and a
// skeleton update immediately, then the page fragment loads in the
// background and replaces the skeleton. No full-page reload, so the
// shell (CSS/JS/htmx/timers) stays put. Links keep their real hrefs,
// so no-JS and modified clicks still do a normal navigation.
const TAB_PATHS: Record<string, string> = {
  "/app": "home",
  "/reports": "reports",
  "/insights": "insights",
  "/notifications": "notifications",
  "/settings": "settings"
};
const TAB_TITLES: Record<string, string> = {
  home: "common.today",
  reports: "common.reports",
  insights: "common.insights",
  notifications: "common.notifications",
  settings: "common.settings"
};
const NAV_CACHE_TTL = 30000;
const NAV_REVALIDATE_AFTER = 5000;
let navCache: Record<string, NavCacheEntry> = {};
let navInflight: Record<string, Promise<string>> = {};
let navSeq = 0;
let navRedirecting = false;

export const clearNavCache = (): void => {
  navCache = {};
  navInflight = {};
}

const appContent = (): HTMLElement | null => {
  return document.getElementById("app-content");
}

const setActiveTab = (tab: string): void => {
  document.querySelectorAll<HTMLElement>("[data-tab]").forEach((link) => {
    const on = link.getAttribute("data-tab") === tab;
    link.classList.toggle("active", on);
    if (on) {
      link.setAttribute("aria-current", "page");
    } else {
      link.removeAttribute("aria-current");
    }
  });
}

const setNavLoading = (loading: boolean): void => {
  const bar = document.getElementById("nav-progress");
  if (bar) bar.hidden = !loading;
  const main = appContent();
  if (main) {
    if (loading) main.setAttribute("aria-busy", "true");
    else main.removeAttribute("aria-busy");
  }
}

const extractFragment = (html: string): string => {
  const startMarker = "<!--app-nav-start-->";
  const endMarker = "<!--app-nav-end-->";
  const start = html.indexOf(startMarker);
  const end = html.indexOf(endMarker);
  if (start !== -1 && end > start) {
    return html.slice(start + startMarker.length, end);
  }
  const doc = new DOMParser().parseFromString(html, "text/html");
  const main = doc.getElementById("app-content") || doc.querySelector("main.content");
  return main ? main.innerHTML : html;
}

export const loadFragment = (key: string): Promise<string> => {
  const pending = navInflight[key];
  if (pending) return pending;
  const promise = fetch(key, {
    headers: { "X-App-Nav": "1", "HX-Request": "true" },
    credentials: "same-origin",
    cache: "no-store"
  })
    .then((response) => {
      const redirect = response.headers.get("HX-Redirect");
      if (redirect) {
        navRedirecting = true;
        window.location.href = redirect;
        throw new Error("nav-redirect");
      }
      if (!response.ok) throw new Error("nav failed");
      return response.text();
    })
    .then((html) => {
      const fragment = extractFragment(html);
      navCache[key] = { html: fragment, at: Date.now() };
      return fragment;
    });
  const tracked = promise.then(
    (value) => {
      if (navInflight[key] === tracked) delete navInflight[key];
      return value;
    },
    (error) => {
      if (navInflight[key] === tracked) delete navInflight[key];
      throw error;
    }
  );
  navInflight[key] = tracked;
  tracked.catch(() => {});
  return tracked;
}

export const renderContent = (html: string, focusMain: boolean): void => {
  const main = appContent();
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
  applyActionDeepLink();
  if (focusMain) {
    try {
      main.focus({ preventScroll: true });
    } catch (error) {
      main.focus();
    }
  }
}

const skeletonHtml = (): string => {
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

const escapeHtml = (value: string): string =>
  value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");

const navErrorHtml = (key: string): string => {
  const escaped = key.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");
  return (
    '<div class="empty-card card"><h2>' +
    escapeHtml(t("nav.couldn_t_load_this_page")) +
    "</h2>" +
    "<p>" +
    escapeHtml(t("nav.check_your_connection_and_try_again")) +
    "</p>" +
    '<button type="button" class="btn btn-primary" data-nav-retry="' +
    escaped +
    '">' +
    escapeHtml(t("common.retry")) +
    "</button></div>"
  );
}

const scrollToHash = (url: URL): void => {
  if (!url.hash) return;
  let el = null;
  try {
    el = document.getElementById(decodeURIComponent(url.hash.slice(1)));
  } catch (error) {}
  if (el) el.scrollIntoView();
}

const navigateTo = (target: string, push: boolean, force: boolean): boolean => {
  let url: URL | null = null;
  try {
    url = new URL(target, window.location.href);
  } catch (error) {
    return false;
  }
  const tab = TAB_PATHS[url.pathname];
  const main = appContent();
  if (!tab || !main) return false;
  const navUrl = url;

  const seq = ++navSeq;
  // Optimistic: switch tab, title and URL before any data loads.
  setActiveTab(tab);
  document.title = t(TAB_TITLES[tab]) + " · OpenBerry";
  if (push) {
    window.history.pushState({}, "", url.pathname + url.search + url.hash);
  }
  if (!url.hash) window.scrollTo(0, 0);

  const key = url.pathname + url.search;
  const cached = force ? null : navCache[key];
  const age = cached ? Date.now() - cached.at : Infinity;

  if (cached && age < NAV_CACHE_TTL) {
    // Recent enough to show instantly; refresh quietly if it is stale-ish.
    const cachedEntry = cached;
    renderContent(cachedEntry.html, true);
    setNavLoading(false);
    scrollToHash(navUrl);
    if (age >= NAV_REVALIDATE_AFTER) {
      loadFragment(key)
        .then((html) => {
          if (seq !== navSeq || html === cachedEntry.html) return;
          renderContent(html, false);
          scrollToHash(navUrl);
        })
        .catch(() => {
          if (seq === navSeq) setNavLoading(false);
        });
    }
    return true;
  }

  main.innerHTML = skeletonHtml();
  setNavLoading(true);
  loadFragment(key)
    .then((html) => {
      if (seq !== navSeq) return;
      renderContent(html, true);
      setNavLoading(false);
      scrollToHash(navUrl);
    })
    .catch(() => {
      if (seq !== navSeq || navRedirecting) return;
      setNavLoading(false);
      renderContent(navErrorHtml(key), false);
      showToast(t("nav.couldn_t_load_that_page_check_your_connection_and_try_again"));
    });
  return true;
}

// Reload the current view without a full page load when it is an app tab.
// Resolves to false when the refresh request fails (for example, offline).
export const refreshCurrentPage = (): Promise<boolean> => {
  const main = appContent();
  const key = window.location.pathname + window.location.search;
  if (!main || !TAB_PATHS[window.location.pathname]) {
    window.location.reload();
    return Promise.resolve(true);
  }
  const seq = ++navSeq;
  clearNavCache();
  setNavLoading(true);
  return loadFragment(key)
    .then((html) => {
      if (seq !== navSeq) return true;
      renderContent(html, false);
      setNavLoading(false);
      window.scrollTo(0, 0);
      return true;
    })
    .catch(() => {
      if (seq === navSeq) setNavLoading(false);
      return false;
    });
}

const tabUrlFromLink = (link: HTMLAnchorElement | null): URL | null => {
  if (!link || !link.href) return null;
  let url: URL | null = null;
  try {
    url = new URL(link.href, window.location.href);
  } catch (error) {
    return null;
  }
  if (url.origin !== window.location.origin || !TAB_PATHS[url.pathname]) return null;
  if (!appContent()) return null;
  return url;
}

const closestTabUrl = (target: EventTarget | null): URL | null => {
  if (!target || typeof (target as Element).closest !== "function") return null;
  const link = (target as Element).closest<HTMLAnchorElement>("a[href]");
  return tabUrlFromLink(link);
}

const prefetchAllowed = (): boolean => {
  const conn = navigator.connection || navigator.mozConnection || navigator.webkitConnection;
  if (!conn) return true;
  if (conn.saveData) return false;
  if (conn.effectiveType && /2g/.test(conn.effectiveType)) return false;
  return true;
}

const prefetchTabLink = (target: EventTarget | null): void => {
  if (!prefetchAllowed()) return;
  const url = closestTabUrl(target);
  if (!url) return;
  if (url.pathname === window.location.pathname && url.search === window.location.search) return;
  const key = url.pathname + url.search;
  const cached = navCache[key];
  if (cached && Date.now() - cached.at < NAV_CACHE_TTL) return;
  loadFragment(key).catch(() => {});
}

if (appContent()) {
  const initialTab = TAB_PATHS[window.location.pathname];
  if (initialTab) setActiveTab(initialTab);

  document.addEventListener("click", (event) => {
    const el = event.target instanceof Element ? event.target : null;
    const retry = el ? el.closest<HTMLElement>("[data-nav-retry]") : null;
    if (retry) {
      event.preventDefault();
      const retryKey = retry.getAttribute("data-nav-retry");
      if (retryKey) navigateTo(retryKey, false, true);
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
    const link = el ? el.closest<HTMLAnchorElement>("a[href]") : null;
    if (!link || (link.target && link.target !== "_self") || link.hasAttribute("download")) {
      return;
    }
    const url = tabUrlFromLink(link);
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
  document.addEventListener("pointerover", (event) => {
    prefetchTabLink(event.target);
  });
  document.addEventListener("pointerdown", (event) => {
    prefetchTabLink(event.target);
  });
  document.addEventListener("focusin", (event) => {
    prefetchTabLink(event.target);
  });

  window.addEventListener("popstate", () => {
    const target = window.location.pathname + window.location.search + window.location.hash;
    if (!navigateTo(target, false, false)) window.location.href = target;
  });

  // A successful htmx mutation changes the data behind the tabs.
  document.body.addEventListener("htmx:afterRequest", (event) => {
    const detail = (event as CustomEvent).detail;
    const xhr = detail && detail.xhr;
    if (xhr && xhr.status >= 200 && xhr.status < 300) clearNavCache();
  });
}
