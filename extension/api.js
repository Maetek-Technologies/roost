// Talking to the roost app's local server. Shared by the popup and the
// background worker.

export const BASE = "http://127.0.0.1:47821";

export class RoostError extends Error {
  /** kind: "unpaired" | "offline" | "failed" */
  constructor(kind, message) {
    super(message);
    this.kind = kind;
  }
}

export async function getToken() {
  const { token } = await chrome.storage.local.get("token");
  return token || null;
}

export const setToken = (token) => chrome.storage.local.set({ token });
export const clearToken = () => chrome.storage.local.remove("token");

/** GET (no body) or POST JSON to the app. Throws RoostError. */
export async function call(path, body, token) {
  token = token ?? (await getToken());
  if (!token) throw new RoostError("unpaired", "Not paired with roost yet.");
  let res;
  try {
    res = await fetch(BASE + path, {
      method: body ? "POST" : "GET",
      headers: {
        Authorization: `Bearer ${token}`,
        ...(body ? { "Content-Type": "application/json" } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
    });
  } catch {
    throw new RoostError("offline", "roost isn't running. Open the roost app and try again.");
  }
  const data = await res.json().catch(() => ({}));
  if (res.status === 401) throw new RoostError("unpaired", data.error || "Pairing token rejected.");
  if (!res.ok) throw new RoostError("failed", data.error || `roost returned ${res.status}`);
  return data;
}

/**
 * The page's visible text and current selection, read in the tab (so pages
 * behind a login work). Empty on pages extensions can't script (edge://,
 * the store, PDFs) — roost then fetches the URL itself.
 */
export async function readPage(tabId) {
  try {
    const [r] = await chrome.scripting.executeScript({
      target: { tabId },
      func: () => ({
        text: document.body ? document.body.innerText : "",
        selection: String(window.getSelection() ?? ""),
      }),
    });
    return r?.result ?? { text: "", selection: "" };
  } catch {
    return { text: "", selection: "" };
  }
}

export const isSaveable = (url) => /^https?:\/\//.test(url || "");

/** "same URL" / "93% similar". */
export const reason = (d) =>
  d.kind === "url" ? "same URL" : `${Math.round(d.similarity * 100)}% similar`;
