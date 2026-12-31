import { t } from "./i18n";
import type { TimerError } from "./types";

export const pad = (value: number | string): string => {
  return String(value).padStart(2, "0");
}

export const readJson = (key: string): Record<string, any> | null => {
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return null;
    const value: unknown = JSON.parse(raw);
    return value && typeof value === "object" ? (value as Record<string, any>) : null;
  } catch (error) {
    return null;
  }
}

export const writeJson = (key: string, value: unknown | null): void => {
  try {
    if (value === null) window.localStorage.removeItem(key);
    else window.localStorage.setItem(key, JSON.stringify(value));
  } catch (error) {}
}

const formParams = (data: Record<string, unknown>): URLSearchParams => {
  const params = new URLSearchParams();
  Object.keys(data).forEach((key) => {
    const value = data[key];
    if (value === null || value === undefined) return;
    params.append(key, String(value));
  });
  return params;
}

export const postTimerForm = (url: string, data: Record<string, unknown>): Promise<Response> => {
  const params = formParams(data);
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

export const postTimerJson = <T = any>(url: string, data: Record<string, unknown>): Promise<T> => {
  const params = formParams(data);
  return fetch(url, {
    method: "POST",
    headers: {
      "HX-Request": "true",
      "Content-Type": "application/x-www-form-urlencoded;charset=UTF-8"
    },
    body: params.toString(),
    credentials: "same-origin"
  }).then((response) => {
    return response.text().then((text) => {
      let parsed: any = null;
      try {
        parsed = JSON.parse(text);
      } catch (error) {}
      if (!response.ok) {
        const message = (parsed && parsed.error) || extractErrorMessage(text);
        const err = new Error(message) as TimerError;
        err.timerMessage = message;
        throw err;
      }
      if (!parsed) throw new Error(t("common.something_went_wrong_try_again"));
      return parsed as T;
    });
  });
}

export const readToastHeader = (response: Response): string => {
  const raw = response.headers.get("HX-Trigger");
  if (!raw) return "";
  try {
    const parsed = JSON.parse(raw);
    return parsed && parsed.hxToast ? String(parsed.hxToast) : "";
  } catch (error) {
    return "";
  }
}

export const extractErrorMessage = (text: string): string => {
  const value = (text || "").trim();
  if (!value || value.charAt(0) === "<" || value.length > 300) {
    return t("common.something_went_wrong_try_again");
  }
  return value;
}
