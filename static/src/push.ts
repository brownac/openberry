import { showToast } from "./ui";
import { t } from "./i18n";
import { setButtonLoading } from "./loading";
import { clearNavCache } from "./nav";
import { markSettingsClean, settingsSaveButton } from "./settings";
import { pushState } from "./state";
import type {
  PushPrefs,
  PushResult,
  PushRule,
  PushSubscriptionPrefs
} from "./types";

// ---------------------------------------------------------- Web Push setup
export const pushCard = (): HTMLElement | null => {
  return document.getElementById("push-card");
}

const pushDeviceId = (): string => {
  const match = document.cookie.match(/(?:^|; )device_id=([A-Za-z0-9_-]{8,80})/);
  if (match) return match[1];
  let id = "";
  if (window.crypto && typeof window.crypto.randomUUID === "function") {
    id = window.crypto.randomUUID();
  } else {
    const bytes = new Uint8Array(16);
    if (window.crypto && window.crypto.getRandomValues) {
      window.crypto.getRandomValues(bytes);
    } else {
      for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
    }
    id = Array.prototype.map
      .call(bytes, (b: number) => {
        return ("0" + b.toString(16)).slice(-2);
      })
      .join("");
  }
  document.cookie = "device_id=" + id + "; path=/; max-age=31536000; SameSite=Lax";
  return id;
}

const pushSupported = (): boolean => {
  return (
    "serviceWorker" in navigator &&
    "PushManager" in window &&
    "Notification" in window
  );
}

const pushIsStandalone = (): boolean => {
  return (
    window.matchMedia("(display-mode: standalone)").matches ||
    window.navigator.standalone === true
  );
}

const pushIsIOS = (): boolean => {
  return (
    /iPad|iPhone|iPod/.test(navigator.userAgent || "") ||
    (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
  );
}

const pushRequest = (path: string, options?: RequestInit): Promise<PushResult> => {
  const opts = Object.assign(
    { credentials: "same-origin", headers: { "Content-Type": "application/json" } },
    options || {}
  );
  return fetch(path, opts).then((response) => {
    return response
      .json()
      .catch(() => {
        return {};
      })
      .then((json) => {
        return { status: response.status, ok: response.ok, json: json };
      });
  });
}

const pushTzOffset = (): number => {
  return new Date().getTimezoneOffset();
}

const setPushStatus = (message: string): void => {
  if (!pushCard()) return;
  const status = document.getElementById("push-status");
  if (status) status.textContent = message;
}

const setPushButtons = (subscribed: boolean): void => {
  const enable = document.getElementById("push-enable-btn") as HTMLElement | null;
  const test = document.getElementById("push-test-btn") as HTMLElement | null;
  const disable = document.getElementById("push-disable-btn") as HTMLElement | null;
  const copy = document.getElementById("push-copy-btn") as HTMLElement | null;
  if (enable) enable.hidden = subscribed;
  if (test) test.hidden = !subscribed;
  if (disable) disable.hidden = !subscribed;
  if (copy) copy.hidden = !subscribed;
}

const minutesToTime = (minutes: number | null | undefined): string => {
  if (minutes === null || minutes === undefined) return "";
  const hour = Math.floor(minutes / 60);
  const minute = minutes % 60;
  return (hour < 10 ? "0" : "") + hour + ":" + (minute < 10 ? "0" : "") + minute;
}

const collectPushPrefs = (): PushPrefs => {
  const rules: PushRule[] = [];
  document.querySelectorAll<HTMLElement>(".push-rule").forEach((row) => {
    const enabled = row.querySelector<HTMLInputElement>(".push-rule-enabled");
    const delay = row.querySelector<HTMLInputElement>(".push-rule-delay");
    rules.push({
      kind: row.getAttribute("data-kind"),
      action: row.getAttribute("data-action"),
      enabled: !!(enabled && enabled.checked),
      delay_minutes: delay ? Number(delay.value || 0) : 0
    });
  });
  const allChildren = document.getElementById("push-child-all") as HTMLInputElement | null;
  const childIds: number[] = [];
  if (!allChildren || !allChildren.checked) {
    document
      .querySelectorAll<HTMLInputElement>(".push-child-choice:checked")
      .forEach((input) => {
        childIds.push(Number(input.value));
      });
  }
  const checked = (id: string): boolean => {
    const el = document.getElementById(id) as HTMLInputElement | null;
    return !!(el && el.checked);
  }
  const value = (id: string): string => {
    const el = document.getElementById(id) as HTMLInputElement | HTMLSelectElement | null;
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
    time_style: value("push-time-style") || "clock",
    badge_mode: value("push-badge-mode") || "count",
    quiet_start: value("push-quiet-start") || null,
    quiet_end: value("push-quiet-end") || null,
    quiet_mode: value("push-quiet-mode") || "defer",
    tz_offset_minutes: pushTzOffset(),
    daily_recap_enabled: checked("push-daily-recap-enabled"),
    daily_recap_time: value("push-daily-recap-time") || null,
    weekly_digest_enabled: checked("push-weekly-digest-enabled"),
    weekly_digest_day: Number(value("push-weekly-digest-day") || "1"),
    weekly_digest_time: value("push-weekly-digest-time") || null,
    rules: rules
  };
}

const applyPushPrefs = (sub: PushSubscriptionPrefs): void => {
  const section = pushCard();
  if (!sub || !section) return;
  pushState.formDirty = false;
  const setChecked = (id: string, val: unknown): void => {
    const el = document.getElementById(id) as HTMLInputElement | null;
    if (el) el.checked = !!val;
  }
  const setValue = (id: string, val: string | null | undefined): void => {
    const el = document.getElementById(id) as HTMLInputElement | HTMLSelectElement | null;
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
  setChecked("push-daily-recap-enabled", sub.daily_recap_enabled);
  setValue("push-daily-recap-time", minutesToTime(sub.daily_recap_time_minutes ?? 19 * 60));
  setChecked("push-weekly-digest-enabled", sub.weekly_digest_enabled);
  setValue("push-weekly-digest-day", String(sub.weekly_digest_day ?? 1));
  setValue("push-weekly-digest-time", minutesToTime(sub.weekly_digest_time_minutes ?? 9 * 60));
  const all = document.getElementById("push-child-all") as HTMLInputElement | null;
  const ids = sub.child_ids || [];
  if (all) all.checked = ids.length === 0;
  document.querySelectorAll<HTMLInputElement>(".push-child-choice").forEach((input) => {
    input.checked = ids.length === 0 || ids.indexOf(Number(input.value)) !== -1;
    input.disabled = ids.length === 0;
  });
  const byKey: Record<string, PushRule> = {};
  (sub.rules || []).forEach((rule) => {
    byKey[rule.kind + ":" + rule.action] = rule;
  });
  document.querySelectorAll<HTMLElement>(".push-rule").forEach((row) => {
    const rule =
      byKey[row.getAttribute("data-kind") + ":" + row.getAttribute("data-action")];
    if (!rule) return;
    const enabled = row.querySelector<HTMLInputElement>(".push-rule-enabled");
    const delay = row.querySelector<HTMLInputElement>(".push-rule-delay");
    if (enabled) enabled.checked = !!rule.enabled;
    if (delay) delay.value = String(rule.delay_minutes || 0);
  });
  section.setAttribute("data-current-id", sub.id ? String(sub.id) : "");
  const preset = document.getElementById("push-preset") as HTMLSelectElement | null;
  if (preset) preset.value = detectPushPreset(sub);
  setPushButtons(true);
}

const partnerDefaultRule = (kind: string | null, action: string | null): boolean => {
  if (kind === "sleep") return action === "started" || action === "finished" || action === "created";
  if (kind === "nursing") return action === "finished" || action === "created";
  if (kind === "bottle" || kind === "pumping") return action === "created";
  return false;
}

const pushRulesMatchPreset = (rules: PushRule[] | undefined, name: string): boolean => {
  const list = rules || [];
  if (!list.length) return false;
  for (let i = 0; i < list.length; i++) {
    const rule = list[i];
    const want =
      name === "everything"
        ? true
        : name === "quiet"
          ? false
          : partnerDefaultRule(rule.kind, rule.action);
    if (!!rule.enabled !== want) return false;
  }
  return true;
}

const detectPushPreset = (sub: PushSubscriptionPrefs | null | undefined): string => {
  if (!sub) return "custom";
  const enabled = !!sub.enabled;
  const others = !!sub.notify_others;
  const selfOther = !!sub.notify_self_other_devices;
  const origin = !!sub.notify_origin_device;
  const external = !!sub.notify_external_self;
  const imp = !!sub.notify_import_summary;
  if (
    !enabled &&
    !others &&
    !selfOther &&
    !origin &&
    !external &&
    !imp &&
    pushRulesMatchPreset(sub.rules, "quiet")
  )
    return "quiet";
  if (
    enabled &&
    others &&
    selfOther &&
    origin &&
    external &&
    imp &&
    pushRulesMatchPreset(sub.rules, "everything")
  )
    return "everything";
  if (
    enabled &&
    others &&
    !selfOther &&
    !origin &&
    external &&
    !imp &&
    pushRulesMatchPreset(sub.rules, "partner")
  )
    return "partner";
  if (
    enabled &&
    !others &&
    selfOther &&
    origin &&
    external &&
    !imp &&
    pushRulesMatchPreset(sub.rules, "self")
  )
    return "self";
  return "custom";
}

const applyPushPreset = (name: string): void => {
  const setChecked = (id: string, val: boolean): void => {
    const el = document.getElementById(id) as HTMLInputElement | null;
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
  document.querySelectorAll<HTMLElement>(".push-rule").forEach((row) => {
    const enabled = row.querySelector<HTMLInputElement>(".push-rule-enabled");
    if (!enabled) return;
    if (name === "everything") enabled.checked = true;
    else if (name === "quiet") enabled.checked = false;
    else
      enabled.checked = partnerDefaultRule(
        row.getAttribute("data-kind"),
        row.getAttribute("data-action")
      );
  });
}

const urlBase64ToUint8Array = (base64String: string): Uint8Array<ArrayBuffer> => {
  const padding = "=".repeat((4 - (base64String.length % 4)) % 4);
  const base64 = (base64String + padding).replace(/-/g, "+").replace(/_/g, "/");
  const raw = window.atob(base64);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

const pushLabelGuess = (): string => {
  return (navigator.platform || t("push.this_device")).replace(/\s+/g, " ").slice(0, 80);
}

export const refreshPushState = (): Promise<unknown> => {
  if (!pushCard()) return Promise.resolve();
  if (!pushSupported()) {
    setPushStatus(t("push.web_push_is_not_supported_in_this_browser"));
    return Promise.resolve();
  }
  if (pushIsIOS() && !pushIsStandalone()) {
    setPushStatus(
      t("push.on_iphone_ipad_use_share_add_to_home_screen_then_reopen_openberry_from_c13d18")
    );
    const enableBtn = document.getElementById("push-enable-btn") as HTMLButtonElement | null;
    if (enableBtn) enableBtn.disabled = true;
    return Promise.resolve();
  }
  return navigator.serviceWorker.ready
    .then((registration) => {
      return registration.pushManager.getSubscription();
    })
    .then((subscription) => {
      if (!subscription) {
        setPushButtons(false);
        setPushStatus(t("common.notifications_are_not_enabled_on_this_device_yet"));
        return null;
      }
      window.hbPushSubscription = subscription;
      return pushRequest(
        "/push/subscriptions/current?device_id=" + encodeURIComponent(pushDeviceId())
      ).then((result) => {
        if (result.ok) {
          if (!pushState.formDirty) applyPushPrefs(result.json);
          else setPushButtons(true);
          setPushStatus(t("push.notifications_are_enabled_on_this_device"));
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
          }).then((created) => {
            if (created.ok) {
              if (!pushState.formDirty) applyPushPrefs(created.json);
              else setPushButtons(true);
              setPushStatus(t("push.notifications_are_enabled_on_this_device"));
            } else {
              setPushButtons(true);
              setPushStatus(created.json.error || t("push.could_not_register_this_device"));
            }
            return created.json;
          });
        }
        setPushButtons(true);
        setPushStatus(result.json.error || t("push.could_not_load_notification_settings"));
        return null;
      });
    })
    .catch(() => {
      setPushStatus(t("push.could_not_check_notification_status_on_this_device"));
    });
}

const clearPushNotifications = (): Promise<unknown> => {
  const jobs: Promise<unknown>[] = [];
  if ("clearAppBadge" in navigator) {
    jobs.push(navigator.clearAppBadge!().catch(() => {}));
  } else if ("setAppBadge" in navigator) {
    jobs.push(navigator.setAppBadge!(0).catch(() => {}));
  }
  if ("serviceWorker" in navigator) {
    jobs.push(
      navigator.serviceWorker.ready
        .then((registration) => {
          if (typeof registration.getNotifications !== "function") return [];
          return registration.getNotifications();
        })
        .then((notifications) => {
          (notifications || []).forEach((notification) => {
            notification.close();
          });
        })
        .catch(() => {})
    );
    jobs.push(
      navigator.serviceWorker.ready
        .then((registration) => {
          return registration.pushManager.getSubscription();
        })
        .then((subscription) => {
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
        .catch(() => {})
    );
  }
  return Promise.all(jobs);
}

const syncExistingPushOnLoad = (): void => {
  if (!pushSupported()) return;
  pushDeviceId();
  if ("clearAppBadge" in navigator) {
    navigator.clearAppBadge!().catch(() => {});
  }
  navigator.serviceWorker.ready
    .then((registration) => {
      return registration.pushManager.getSubscription();
    })
    .then((subscription) => {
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
    .catch(() => {});
}

const savePushPrefs = (): void => {
  pushState.formDirty = true;
  const saveButton = settingsSaveButton();
  if (saveButton && !saveButton.hidden) {
    saveButton.disabled = true;
    setButtonLoading(saveButton, true);
    saveButton.textContent = t("push.saving");
  }
  const restoreButton = () => {
    if (saveButton && !saveButton.hidden) {
      saveButton.disabled = false;
      setButtonLoading(saveButton, false);
      saveButton.textContent = t("common.save_changes");
    }
  };
  pushRequest("/push/subscriptions/current/preferences", {
    method: "POST",
    body: JSON.stringify(collectPushPrefs())
  })
    .then((result) => {
      if (result.ok) {
        applyPushPrefs(result.json);
        clearNavCache();
        markSettingsClean();
        showToast(t("push.notification_settings_saved"));
      } else {
        restoreButton();
        showToast(result.json.error || t("push.enable_notifications_on_this_device_first"));
      }
    })
    .catch(() => {
      restoreButton();
      showToast(t("push.could_not_save_notification_settings"));
    });
}

const enablePush = (): void => {
  if (!pushSupported()) {
    setPushStatus(t("push.web_push_is_not_supported_in_this_browser"));
    return;
  }
  const section = pushCard();
  if (!section) return;
  const publicKey = section.getAttribute("data-vapid-public-key");
  if (!publicKey) {
    setPushStatus(t("push.web_push_is_not_configured_on_this_server"));
    return;
  }
  const vapidKey = publicKey;
  const prefsBefore = collectPushPrefs();
  prefsBefore.enabled = true;
  const enableButton = document.getElementById("push-enable-btn");
  setButtonLoading(enableButton, true);
  Notification.requestPermission()
    .then((permission) => {
      if (permission !== "granted") {
        setPushStatus(t("push.notification_permission_was_not_granted"));
        throw new Error("denied");
      }
      return navigator.serviceWorker.ready;
    })
    .then((registration) => {
      return registration.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: urlBase64ToUint8Array(vapidKey)
      });
    })
    .then((subscription) => {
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
    .then((result) => {
      if (!result.ok) throw new Error(result.json.error || t("push.could_not_register_this_device"));
      return pushRequest("/push/subscriptions/current/preferences", {
        method: "POST",
        body: JSON.stringify(prefsBefore)
      });
    })
    .then((result) => {
      if (!result.ok) throw new Error(result.json.error || t("push.could_not_save_notification_settings"));
      applyPushPrefs(result.json);
      clearNavCache();
      markSettingsClean();
      setPushStatus(t("push.notifications_are_enabled_on_this_device"));
      showToast(t("push.notifications_enabled"));
    })
    .catch((error: any) => {
      if (error && error.message && error.message !== "denied") {
        setPushStatus(error.message || t("push.could_not_enable_notifications"));
      }
    })
    .finally(() => {
      setButtonLoading(enableButton, false);
    });
}

document.addEventListener("change", (event) => {
  const target = event.target as HTMLInputElement | null;
  if (!target || !target.closest) return;
  if (target.id === "push-preset") {
    applyPushPreset(target.value);
  }
  if (target.id === "push-child-all") {
    const checked = target.checked;
    document.querySelectorAll<HTMLInputElement>(".push-child-choice").forEach((input) => {
      input.disabled = checked;
      input.checked = checked;
    });
  }
  if (target.closest("#push-prefs-form")) pushState.formDirty = true;
});

document.addEventListener("input", (event) => {
  const target = event.target as HTMLInputElement | null;
  if (!target || !target.closest || !target.closest("#push-prefs-form")) return;
  pushState.formDirty = true;
  const preset = document.getElementById("push-preset") as HTMLSelectElement | null;
  if (preset && target.id !== "push-preset") preset.value = "custom";
});

document.addEventListener("submit", (event) => {
  const form = event.target as HTMLFormElement | null;
  if (!form || form.id !== "push-prefs-form") return;
  event.preventDefault();
  savePushPrefs();
});

document.addEventListener("click", (event) => {
  const el = event.target instanceof Element ? event.target : null;
  if (!el) return;
  if (el.closest("#push-enable-btn")) {
    enablePush();
    return;
  }
  if (el.closest("#push-clear-btn")) {
    const clearButton = el.closest<HTMLElement>("#push-clear-btn");
    setButtonLoading(clearButton, true);
    clearPushNotifications().then(() => {
      setButtonLoading(clearButton, false);
      showToast(t("push.notifications_cleared"));
    });
    return;
  }
  if (el.closest("#push-test-btn")) {
    const testButton = el.closest<HTMLElement>("#push-test-btn");
    setButtonLoading(testButton, true);
    pushRequest("/push/test", {
      method: "POST",
      body: JSON.stringify({ device_id: pushDeviceId() })
    })
      .then((result) => {
        showToast(
          result.ok
            ? t("push.test_notification_sent")
            : result.json.error || t("push.could_not_send_test_notification")
        );
      })
      .catch(() => {
        showToast(t("push.could_not_send_test_notification"));
      })
      .finally(() => {
        setButtonLoading(testButton, false);
      });
    return;
  }
  if (el.closest("#push-disable-btn")) {
    const disableButton = el.closest<HTMLElement>("#push-disable-btn");
    setButtonLoading(disableButton, true);
    const done = () => {
      setButtonLoading(disableButton, false);
      window.location.reload();
    };
    pushRequest(
      "/push/subscriptions/current?device_id=" + encodeURIComponent(pushDeviceId()),
      { method: "DELETE" }
    )
      .then(() => {
        const sub = window.hbPushSubscription;
        if (sub) return sub.unsubscribe();
        return navigator.serviceWorker.ready
          .then((registration) => {
            return registration.pushManager.getSubscription();
          })
          .then((found) => {
            return found ? found.unsubscribe() : null;
          });
      })
      .then(done, done);
    return;
  }
  if (el.closest("#push-copy-btn")) {
    const copyButton = el.closest<HTMLElement>("#push-copy-btn");
    setButtonLoading(copyButton, true);
    pushRequest("/push/subscriptions/apply-to-my-devices", {
      method: "POST",
      body: JSON.stringify({ device_id: pushDeviceId() })
    })
      .then((result) => {
        if (result.ok) {
          showToast(t("push.copied_to_count_other_device_s", { count: result.json.updated || 0 }));
        } else {
          showToast(result.json.error || t("push.could_not_copy_notification_settings"));
        }
      })
      .catch(() => {
        showToast(t("push.could_not_copy_notification_settings"));
      })
      .finally(() => {
        setButtonLoading(copyButton, false);
      });
    return;
  }
  const button = el.closest<HTMLElement>("[data-push-remove-device]");
  if (!button) return;
  const section = pushCard();
  if (!section) return;
  const id = button.getAttribute("data-push-remove-device");
  const currentId = section.getAttribute("data-current-id") || "";
  setButtonLoading(button, true);
  const finish = () => {
    setButtonLoading(button, false);
    window.location.reload();
  };
  if (String(id) === String(currentId)) {
    const disable = document.getElementById("push-disable-btn") as HTMLElement | null;
    if (disable) disable.click();
    return;
  }
  pushRequest(
    "/push/subscriptions/by-id/" + encodeURIComponent(id || "") + "/delete",
    { method: "POST", body: JSON.stringify({}) }
  ).then(finish, finish);
});

document.addEventListener("submit", (event) => {
  const form = event.target as HTMLFormElement | null;
  if (
    !form ||
    form.getAttribute("action") !== "/logout" ||
    form.dataset.pushLogoutHandled
  )
    return;
  if (!pushSupported()) return;
  event.preventDefault();
  form.dataset.pushLogoutHandled = "1";
  const logoutForm = form;
  setButtonLoading(logoutForm.querySelector("button[type='submit']"), true);
  const done = () => {
    setButtonLoading(logoutForm.querySelector("button[type='submit']"), false);
    logoutForm.submit();
  };
  navigator.serviceWorker.ready
    .then((registration) => {
      return registration.pushManager.getSubscription();
    })
    .then((subscription) => {
      if (!subscription) return null;
      return pushRequest(
        "/push/subscriptions/current?device_id=" + encodeURIComponent(pushDeviceId()),
        { method: "DELETE" }
      ).then(() => {
        return subscription.unsubscribe();
      });
    })
    .then(done, done);
});

window.addEventListener("load", () => {
  syncExistingPushOnLoad();
  if (pushCard()) refreshPushState();
});
