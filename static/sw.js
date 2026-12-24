const STATIC_CACHE = "openberry-static-v2";
const STATIC_ASSETS = [
  "/static/style.css",
  "/static/app.js",
  "/static/htmx.min.js",
  "/static/icons.svg",
  "/manifest.webmanifest",
  "/favicon.svg",
  "/icons/icon-192.png",
  "/icons/icon-512.png",
  "/icons/icon-maskable-512.png",
  "/icons/apple-touch-icon.png",
  "/offline"
];

self.addEventListener("install", function (event) {
  event.waitUntil(
    caches
      .open(STATIC_CACHE)
      .then(function (cache) {
        return cache.addAll(STATIC_ASSETS);
      })
      .then(function () {
        return self.skipWaiting();
      })
  );
});

self.addEventListener("activate", function (event) {
  event.waitUntil(
    caches
      .keys()
      .then(function (keys) {
        return Promise.all(
          keys
            .filter(function (key) {
              return key !== STATIC_CACHE;
            })
            .map(function (key) {
              return caches.delete(key);
            })
        );
      })
      .then(function () {
        return self.clients.claim();
      })
  );
});

self.addEventListener("push", function (event) {
  var fallback = {
    title: "OpenBerry",
    body: "New OpenBerry update",
    url: "/app"
  };
  var payload = fallback;
  try {
    if (event.data) payload = Object.assign({}, fallback, event.data.json());
  } catch (error) {}

  var promises = [];
  if (payload.badge_count && "setAppBadge" in self.navigator) {
    promises.push(
      self.navigator.setAppBadge(payload.badge_count).catch(function () {})
    );
  }
  promises.push(
    self.registration.showNotification(payload.title || fallback.title, {
      body: payload.body || fallback.body,
      icon: payload.icon || "/icons/icon-192.png",
      badge: "/icons/icon-192.png",
      tag: payload.tag || undefined,
      renotify: !!payload.renotify,
      data: payload.data || { url: payload.url || "/app" }
    })
  );
  event.waitUntil(Promise.all(promises));
});

self.addEventListener("notificationclick", function (event) {
  event.notification.close();
  var target = (event.notification.data && event.notification.data.url) || "/app";
  event.waitUntil(
    self.clients
      .matchAll({ type: "window", includeUncontrolled: true })
      .then(function (clients) {
        for (var i = 0; i < clients.length; i++) {
          var client = clients[i];
          if ("focus" in client) {
            if ("navigate" in client) client.navigate(target).catch(function () {});
            return client.focus();
          }
        }
        return self.clients.openWindow(target);
      })
      .catch(function () {
        return self.clients.openWindow(target);
      })
  );
});

function isStatic(url) {
  return (
    url.pathname.indexOf("/static/") === 0 ||
    url.pathname.indexOf("/icons/") === 0 ||
    url.pathname === "/manifest.webmanifest" ||
    url.pathname === "/favicon.svg"
  );
}

self.addEventListener("fetch", function (event) {
  if (event.request.method !== "GET") return;

  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;

  // Pages are always network-first and never cached: they contain private logs.
  // If the network is down, show the cached offline page instead.
  if (event.request.mode === "navigate") {
    event.respondWith(
      fetch(event.request).catch(function () {
        return caches.match("/offline").then(function (cached) {
          if (cached) return cached;
          return new Response(
            "<!doctype html><title>Offline</title><h1>You are offline</h1><p>Reconnect and try again.</p>",
            { status: 503, headers: { "Content-Type": "text/html; charset=utf-8" } }
          );
        });
      })
    );
    return;
  }

  // Static assets are fetched fresh first so code updates take effect at once,
  // with the cache used only when the network is down.
  if (isStatic(url)) {
    event.respondWith(
      fetch(event.request)
        .then(function (response) {
          if (response && response.ok) {
            const copy = response.clone();
            caches.open(STATIC_CACHE).then(function (cache) {
              cache.put(event.request, copy);
            });
          }
          return response;
        })
        .catch(function () {
          return caches.match(event.request);
        })
    );
  }
});
