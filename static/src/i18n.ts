type I18nPayload = {
  locale?: string;
  nplurals?: number;
  plural?: string;
  fallback_plural?: string;
  messages?: Record<string, string | string[]>;
  fallback?: Record<string, string | string[]>;
};

const payload = ((window as unknown as { __OPENBERRY_I18N__?: I18nPayload }).__OPENBERRY_I18N__ ||
  {}) as I18nPayload;
export const locale = payload.locale || "en";
const messages = payload.messages || {};
const fallback = payload.fallback || {};
const pluralSource = payload.plural || "n != 1";
const fallbackPluralSource = payload.fallback_plural || "n != 1";

const compilePlural = (source: string): ((n: number) => number) | null => {
  if (!/^[0-9n\s()+\-*/%<>=!&|?:]+$/.test(source)) return null;
  try {
    return new Function("n", `return (${source});`) as (n: number) => number;
  } catch {
    return null;
  }
};

let pluralFn: ((n: number) => number) | null | undefined;
let fallbackPluralFn: ((n: number) => number) | null | undefined;

const getPluralFn = (): ((n: number) => number) | null => {
  if (pluralFn === undefined) pluralFn = compilePlural(pluralSource);
  return pluralFn;
};

const getFallbackPluralFn = (): ((n: number) => number) | null => {
  if (fallbackPluralFn === undefined) fallbackPluralFn = compilePlural(fallbackPluralSource);
  return fallbackPluralFn;
};

const pluralIndex = (count: number, fn: ((n: number) => number) | null): number => {
  if (fn) {
    try {
      const value = Number(fn(count));
      if (Number.isFinite(value) && value >= 0) return Math.floor(value);
    } catch {
      /* fall back to the Germanic default below */
    }
  }
  return count === 1 ? 0 : 1;
};

const interpolate = (
  template: string,
  params?: Record<string, string | number | undefined>
): string => {
  if (!params) return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name: string) => {
    const value = params[name];
    return value === undefined ? match : String(value);
  });
};

const pickText = (
  entry: string | string[] | undefined,
  key: string,
  index = 0
): string => {
  if (typeof entry === "string") return entry;
  if (Array.isArray(entry)) return entry[index] || entry[0] || "";
  return "";
};

export const t = (
  key: string,
  params?: Record<string, string | number | undefined>
): string => {
  const selected = pickText(messages[key], key);
  const text = selected || pickText(fallback[key], key) || key;
  return interpolate(text, params);
};

export const tn = (
  key: string,
  count: number,
  params?: Record<string, string | number | undefined>
): string => {
  const selected = messages[key];
  let text = "";
  if (Array.isArray(selected) && selected.length > 0) {
    const index = pluralIndex(count, getPluralFn());
    text = selected[index] || selected[0] || "";
  } else if (typeof selected === "string") {
    text = selected;
  }
  if (!text) {
    const english = fallback[key];
    if (Array.isArray(english) && english.length > 0) {
      const index = pluralIndex(count, getFallbackPluralFn());
      text = english[index] || english[0] || "";
    } else if (typeof english === "string") {
      text = english;
    }
  }
  if (!text) text = key;
  return interpolate(text, { count, ...(params || {}) });
};
