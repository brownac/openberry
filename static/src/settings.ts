import { t } from "./i18n";
import { setButtonLoading } from "./loading";
import { pushState } from "./state";

// ------------------------------------------------------- Settings tabs
const SETTINGS_TAB_KEY = "hb_settings_tab";

const activateSettingsTab = (name: string, updateUrl: boolean): void => {
  const tabs = document.querySelectorAll<HTMLElement>("[data-settings-tab]");
  if (!tabs.length) return;
  let valid = false;
  tabs.forEach((tab) => {
    if (tab.getAttribute("data-settings-tab") === name) valid = true;
  });
  if (!valid) {
    const first = tabs[0].getAttribute("data-settings-tab");
    if (first) name = first;
  }
  tabs.forEach((tab) => {
    const on = tab.getAttribute("data-settings-tab") === name;
    tab.classList.toggle("is-active", on);
    tab.setAttribute("aria-selected", on ? "true" : "false");
    tab.setAttribute("tabindex", on ? "0" : "-1");
  });
  document.querySelectorAll<HTMLElement>("[data-settings-panel]").forEach((panel) => {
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

export const setupSettingsTabs = (): void => {
  const tabs = document.querySelectorAll<HTMLElement>("[data-settings-tab]");
  if (!tabs.length) return;
  let wanted = "";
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

document.addEventListener("click", (event) => {
  const el = event.target instanceof Element ? event.target : null;
  const tab = el ? el.closest<HTMLElement>("[data-settings-tab]") : null;
  if (!tab) return;
  event.preventDefault();
  const name = tab.getAttribute("data-settings-tab");
  if (name) activateSettingsTab(name, true);
});

document.addEventListener("keydown", (event) => {
  const el = event.target instanceof Element ? event.target : null;
  const tab = el ? el.closest<HTMLElement>("[data-settings-tab]") : null;
  if (!tab) return;
  const keys = ["ArrowRight", "ArrowLeft", "Home", "End"];
  if (keys.indexOf(event.key) === -1) return;
  const tabs = Array.prototype.slice.call(
    document.querySelectorAll<HTMLElement>("[data-settings-tab]")
  ) as HTMLElement[];
  const index = tabs.indexOf(tab);
  if (index === -1) return;
  let next = index;
  if (event.key === "ArrowRight") next = (index + 1) % tabs.length;
  else if (event.key === "ArrowLeft") next = (index - 1 + tabs.length) % tabs.length;
  else if (event.key === "Home") next = 0;
  else if (event.key === "End") next = tabs.length - 1;
  event.preventDefault();
  const name = tabs[next].getAttribute("data-settings-tab");
  if (name) activateSettingsTab(name, true);
  tabs[next].focus();
});

setupSettingsTabs();

// ------------------------------------------------------- Floating settings save
let activeSettingsForm: HTMLFormElement | null = null;

export const settingsSaveButton = (): HTMLButtonElement | null => {
  return document.getElementById("settings-floating-save") as HTMLButtonElement | null;
}

export const markSettingsClean = (): void => {
  activeSettingsForm = null;
  pushState.formDirty = false;
  const button = settingsSaveButton();
  if (button) {
    button.hidden = true;
    button.disabled = false;
    setButtonLoading(button, false);
    button.textContent = t("common.save_changes");
  }
}

const markSettingsDirty = (target: EventTarget | null): void => {
  if (!target || !(target instanceof Element)) return;
  const form = target.closest<HTMLFormElement>("form[data-settings-form]");
  if (!form) return;
  activeSettingsForm = form;
  const button = settingsSaveButton();
  if (button) {
    button.hidden = false;
    button.disabled = false;
    button.textContent = t("common.save_changes");
  }
}

document.addEventListener("input", (event) => {
  markSettingsDirty(event.target);
});
document.addEventListener("change", (event) => {
  markSettingsDirty(event.target);
});

// ------------------------------------------------------- Child avatar preview
const AVATAR_PIXELS = 128;

const setAvatarPreview = (form: HTMLFormElement, src: string | null): void => {
  const preview = form.querySelector<HTMLImageElement>("[data-avatar-preview]");
  if (!preview) return;
  if (src) {
    preview.src = src;
    preview.hidden = false;
  } else {
    preview.removeAttribute("src");
    preview.hidden = true;
  }
};

document.addEventListener("change", (event) => {
  const input = event.target instanceof HTMLInputElement ? event.target : null;
  if (!input) return;
  const form = input.closest<HTMLFormElement>("form");
  if (!form) return;
  if (input.matches("[data-avatar-input]")) {
    const file = input.files && input.files[0];
    if (!file) return;
    if (!/^image\/(jpeg|png|webp)$/.test(file.type)) {
      input.value = "";
      window.alert(t("settings.choose_a_jpeg_png_or_webp_image"));
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const image = new Image();
      image.onload = () => {
        const canvas = document.createElement("canvas");
        canvas.width = AVATAR_PIXELS;
        canvas.height = AVATAR_PIXELS;
        const context = canvas.getContext("2d");
        if (!context) return;
        const scale = Math.max(AVATAR_PIXELS / image.width, AVATAR_PIXELS / image.height);
        const width = image.width * scale;
        const height = image.height * scale;
        context.drawImage(image, (AVATAR_PIXELS - width) / 2, (AVATAR_PIXELS - height) / 2, width, height);
        const data = canvas.toDataURL("image/jpeg", 0.82);
        const hidden = form.querySelector<HTMLInputElement>("[data-avatar-data]");
        if (hidden) hidden.value = data;
        const remove = form.querySelector<HTMLInputElement>("[data-avatar-remove]");
        if (remove) remove.checked = false;
        setAvatarPreview(form, data);
      };
      image.onerror = () => {
        input.value = "";
        window.alert(t("settings.that_image_could_not_be_read_choose_another_photo"));
      };
      image.src = String(reader.result || "");
    };
    reader.onerror = () => {
      input.value = "";
      window.alert(t("settings.that_image_could_not_be_read_choose_another_photo"));
    };
    reader.readAsDataURL(file);
    return;
  }
  if (input.matches("[data-avatar-remove]")) {
    const hidden = form.querySelector<HTMLInputElement>("[data-avatar-data]");
    if (hidden && input.checked) hidden.value = "";
    const fileInput = form.querySelector<HTMLInputElement>("[data-avatar-input]");
    if (fileInput && input.checked) fileInput.value = "";
    if (input.checked) setAvatarPreview(form, null);
  }
});

document.addEventListener("click", (event) => {
  const el = event.target instanceof Element ? event.target : null;
  const button = el ? el.closest<HTMLButtonElement>("#settings-floating-save") : null;
  if (!button) return;
  event.preventDefault();
  let form = activeSettingsForm;
  if (!form || !form.isConnected) {
    form = document.querySelector<HTMLFormElement>("form[data-settings-form]");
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
  setButtonLoading(button, true);
});
