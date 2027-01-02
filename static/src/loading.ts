// ---------------------------------------------------------------- Button loading states
// Buttons that start a request show a spinner and aria-busy until the request ends.
// Native form posts, htmx requests and client-side actions all use this module.
const LOADING_CLASS = "is-loading";
const BUTTON_SELECTOR = "button, input[type='submit'], input[type='button']";

export const setButtonLoading = (button: Element | null, loading: boolean): void => {
  if (!(button instanceof HTMLElement)) return;
  if (!button.matches(BUTTON_SELECTOR)) return;
  if (loading) {
    button.classList.add(LOADING_CLASS);
    button.setAttribute("aria-busy", "true");
  } else {
    button.classList.remove(LOADING_CLASS);
    button.removeAttribute("aria-busy");
  }
};

const submitButtonFor = (form: HTMLFormElement): HTMLElement | null => {
  return (
    form.querySelector<HTMLElement>(
      "button[type='submit'], button:not([type]), input[type='submit']"
    ) || null
  );
};

// Native form submissions (login, settings, logout, ...) navigate away.
// Listen on window so handlers on document can cancel the submit first.
window.addEventListener("submit", (event) => {
  if (event.defaultPrevented) return;
  const form = event.target;
  if (!(form instanceof HTMLFormElement)) return;
  const submitter = (event as SubmitEvent).submitter;
  const button =
    submitter instanceof HTMLElement && submitter.matches(BUTTON_SELECTOR)
      ? submitter
      : submitButtonFor(form);
  setButtonLoading(button, true);
});

// htmx requests (button clicks and form posts that swap content in place).
const htmxButtons = new WeakMap<Element, HTMLElement>();

const htmxButtonFor = (elt: Element): HTMLElement | null => {
  if (elt.matches(BUTTON_SELECTOR)) return elt as HTMLElement;
  if (elt instanceof HTMLFormElement) return submitButtonFor(elt);
  return null;
};

document.body.addEventListener("htmx:beforeRequest", (event) => {
  const elt = (event as CustomEvent).detail?.elt as Element | undefined;
  if (!elt || typeof elt.matches !== "function") return;
  const button = htmxButtonFor(elt);
  if (!button) return;
  htmxButtons.set(elt, button);
  setButtonLoading(button, true);
});

const finishHtmxRequest = (event: Event): void => {
  const detail = (event as CustomEvent).detail as { elt?: Element } | undefined;
  const elt = detail?.elt;
  if (!elt || typeof elt.matches !== "function") return;
  const button = htmxButtons.get(elt) || htmxButtonFor(elt);
  if (!button) return;
  htmxButtons.delete(elt);
  setButtonLoading(button, false);
};

document.body.addEventListener("htmx:afterRequest", finishHtmxRequest);
document.body.addEventListener("htmx:sendError", finishHtmxRequest);
document.body.addEventListener("htmx:responseError", finishHtmxRequest);
document.body.addEventListener("htmx:abort", finishHtmxRequest);

// Clear stale states when the page is restored from the back/forward cache.
window.addEventListener("pageshow", () => {
  document.querySelectorAll<HTMLElement>("." + LOADING_CLASS).forEach((button) => {
    setButtonLoading(button, false);
  });
});
