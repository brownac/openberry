import { t } from "./i18n";
import { setButtonLoading } from "./loading";

function b64urlToBuffer(value: string): ArrayBuffer {
  const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
  const pad = base64.length % 4 === 0 ? "" : "=".repeat(4 - (base64.length % 4));
  const binary = atob(base64 + pad);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes.buffer;
}

function bufferToB64url(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  for (let i = 0; i < bytes.length; i += 1) binary += String.fromCharCode(bytes[i]);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function credentialCreationOptions(options: any): CredentialCreationOptions {
  const publicKey = options.publicKey || options;
  return {
    publicKey: {
      ...publicKey,
      challenge: b64urlToBuffer(publicKey.challenge),
      user: {
        ...publicKey.user,
        id: b64urlToBuffer(publicKey.user.id),
      },
      excludeCredentials: (publicKey.excludeCredentials || []).map((cred: any) => ({
        ...cred,
        id: b64urlToBuffer(cred.id),
      })),
    },
  };
}

function credentialRequestOptions(options: any): CredentialRequestOptions {
  const publicKey = options.publicKey || options;
  return {
    publicKey: {
      ...publicKey,
      challenge: b64urlToBuffer(publicKey.challenge),
      allowCredentials: (publicKey.allowCredentials || []).map((cred: any) => ({
        ...cred,
        id: b64urlToBuffer(cred.id),
      })),
    },
  };
}

function serializeRegistrationCredential(cred: PublicKeyCredential): any {
  const response = cred.response as AuthenticatorAttestationResponse;
  return {
    id: cred.id,
    rawId: bufferToB64url(cred.rawId),
    type: cred.type,
    response: {
      attestationObject: bufferToB64url(response.attestationObject),
      clientDataJSON: bufferToB64url(response.clientDataJSON),
    },
    clientExtensionResults: cred.getClientExtensionResults ? cred.getClientExtensionResults() : {},
  };
}

function serializeAuthenticationCredential(cred: PublicKeyCredential): any {
  const response = cred.response as AuthenticatorAssertionResponse;
  return {
    id: cred.id,
    rawId: bufferToB64url(cred.rawId),
    type: cred.type,
    response: {
      authenticatorData: bufferToB64url(response.authenticatorData),
      clientDataJSON: bufferToB64url(response.clientDataJSON),
      signature: bufferToB64url(response.signature),
      userHandle: response.userHandle ? bufferToB64url(response.userHandle) : null,
    },
    clientExtensionResults: cred.getClientExtensionResults ? cred.getClientExtensionResults() : {},
  };
}

async function postJson(url: string, body: any): Promise<any> {
  const res = await fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/json", "Accept": "application/json" },
    credentials: "same-origin",
    body: JSON.stringify(body),
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok || data.ok === false) {
    throw new Error(data.message || t("common.something_went_wrong_try_again"));
  }
  return data;
}

function setStatus(el: HTMLElement | null, message: string, isError = false): void {
  if (!el) return;
  el.textContent = message;
  el.classList.toggle("field-error", isError);
}

function webauthnAvailable(): boolean {
  return !!(window.PublicKeyCredential && navigator.credentials);
}

async function handleRegister(): Promise<void> {
  const btn = document.getElementById("passkey-register-btn") as HTMLButtonElement | null;
  const status = document.getElementById("passkey-register-status");
  const nameInput = document.getElementById("passkey-new-name") as HTMLInputElement | null;
  if (!btn) return;
  if (!webauthnAvailable()) {
    setStatus(status, t("passkeys.passkeys_are_not_supported_in_this_browser"), true);
    return;
  }
  btn.disabled = true;
  setButtonLoading(btn, true);
  setStatus(status, t("passkeys.waiting_for_your_device"));
  try {
    const start = await postJson("/settings/passkeys/register/start", {});
    const created = (await navigator.credentials.create(credentialCreationOptions(start.options))) as PublicKeyCredential | null;
    if (!created) throw new Error(t("passkeys.passkey_registration_was_cancelled"));
    const name = (nameInput?.value || "").trim();
    await postJson("/settings/passkeys/register/finish", {
      token: start.token,
      name: name || null,
      credential: serializeRegistrationCredential(created),
    });
    setStatus(status, t("passkeys.passkey_saved_reloading"));
    window.location.reload();
  } catch (err: any) {
    const message = err?.name === "NotAllowedError"
      ? t("passkeys.passkey_registration_was_cancelled_or_timed_out")
      : (err?.message || t("passkeys.could_not_register_passkey"));
    setStatus(status, message, true);
  } finally {
    btn.disabled = false;
    setButtonLoading(btn, false);
  }
}

async function handleLogin(): Promise<void> {
  const btn = document.getElementById("passkey-login-btn") as HTMLButtonElement | null;
  const status = document.getElementById("passkey-login-status");
  if (!btn) return;
  if (!webauthnAvailable()) {
    setStatus(status, t("passkeys.passkeys_are_not_supported_in_this_browser"), true);
    return;
  }
  btn.disabled = true;
  setButtonLoading(btn, true);
  setStatus(status, t("passkeys.waiting_for_your_passkey"));
  try {
    const start = await postJson("/login/passkey/start", {});
    const got = (await navigator.credentials.get(credentialRequestOptions(start.options))) as PublicKeyCredential | null;
    if (!got) throw new Error(t("passkeys.passkey_sign_in_was_cancelled"));
    const finish = await postJson("/login/passkey/finish", {
      token: start.token,
      credential: serializeAuthenticationCredential(got),
    });
    setStatus(status, t("passkeys.signed_in_redirecting"));
    window.location.assign(finish.redirect || "/app");
  } catch (err: any) {
    const message = err?.name === "NotAllowedError"
      ? t("passkeys.passkey_sign_in_was_cancelled_or_timed_out")
      : (err?.message || t("passkeys.could_not_sign_in_with_passkey"));
    setStatus(status, message, true);
  } finally {
    btn.disabled = false;
    setButtonLoading(btn, false);
  }
}

document.addEventListener("DOMContentLoaded", () => {
  const registerBtn = document.getElementById("passkey-register-btn");
  if (registerBtn) registerBtn.addEventListener("click", () => { void handleRegister(); });

  const loginBtn = document.getElementById("passkey-login-btn");
  if (loginBtn) {
    loginBtn.addEventListener("click", () => { void handleLogin(); });
    if (!webauthnAvailable()) {
      (loginBtn as HTMLButtonElement).disabled = true;
      setStatus(document.getElementById("passkey-login-status"), t("passkeys.passkeys_are_not_supported_in_this_browser"), true);
    }
  }
});

export {};
