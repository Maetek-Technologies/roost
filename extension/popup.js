// Clicking the toolbar button (or ⌥⇧R) saves the current page right away.
// With text selected, it asks: the page or just the selection?

import { call, isSaveable, readPage, reason, RoostError, setToken } from "./api.js";

const view = document.getElementById("view");
let tab;
let page = { text: "", selection: "" };

/** Tiny element builder: h("p", {class: "x"}, "text", child…). */
function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (v !== false && v != null) el.setAttribute(k, v === true ? "" : v);
  }
  el.append(...children.filter((c) => c != null && c !== false));
  return el;
}

const show = (...nodes) => view.replaceChildren(...nodes);

async function start() {
  [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!isSaveable(tab?.url)) {
    return show(h("p", { class: "muted" }, "roost can only save web pages (http or https)."));
  }
  page = await readPage(tab.id);
  if (page.selection.trim()) return chooseWhat();
  save({});
}

function chooseWhat() {
  const preview = page.selection.trim();
  show(
    h("p", {}, "Save the whole page, or just what you selected?"),
    h("p", { class: "muted small" }, `“${preview.length > 140 ? preview.slice(0, 140) + "…" : preview}”`),
    h(
      "div",
      { class: "row" },
      h("button", { class: "primary", onclick: () => save({}) }, "Save page"),
      h("button", { onclick: () => save({ selection: page.selection }) }, "Save selection"),
    ),
  );
}

/** opts: { selection?, on_duplicate? } */
async function save(opts) {
  show(h("p", { class: "muted" }, page.text || opts.selection ? "Saving…" : "Fetching the page…"));
  try {
    const r = await call("/v1/add", {
      url: tab.url,
      title: tab.title,
      text: page.text,
      selection: opts.selection ?? null,
      on_duplicate: opts.on_duplicate ?? "report",
    });
    if (r.status === "saved") return saved(r.item);
    if (r.status === "bumped") return bumped(r.duplicate.item);
    duplicate(r.duplicate, opts);
  } catch (e) {
    failed(e);
  }
}

function saved(item) {
  show(
    h("p", { class: "ok" }, "Saved to roost"),
    h("p", { class: "title" }, item.title),
    h("p", { class: "muted small" }, "Summary and tags are on their way. It'll come up for review today."),
  );
  setTimeout(() => window.close(), 2500);
}

function bumped(item) {
  show(
    h("p", { class: "ok" }, "Back in today's review"),
    h("p", { class: "title" }, item.title),
  );
  setTimeout(() => window.close(), 2500);
}

function duplicate(d, opts) {
  const archived = d.item.status === "archived" ? ", archived" : "";
  show(
    h("p", { class: "warn" }, `Already in your vault (${reason(d)}${archived})`),
    h("p", { class: "title" }, `#${d.item.id} ${d.item.title}`),
    d.item.summary && h("p", { class: "muted small" }, d.item.summary),
    h(
      "div",
      { class: "row" },
      h("button", { class: "primary", onclick: () => bump(d.item.id) }, "Review it again"),
      h("button", { onclick: () => save({ ...opts, on_duplicate: "save" }) }, "Save anyway"),
      h("button", { class: "link", onclick: () => window.close() }, "Cancel"),
    ),
  );
}

async function bump(id) {
  try {
    const r = await call("/v1/bump", { id });
    bumped(r.item);
  } catch (e) {
    failed(e);
  }
}

function failed(e) {
  if (e instanceof RoostError && e.kind === "unpaired") return pair(e.message);
  show(
    h("p", { class: "err" }, "Couldn't save"),
    h("p", {}, e.message),
    h("div", { class: "row" }, h("button", { onclick: start }, "Try again")),
  );
}

/** Paste the token from roost → Settings → Browser extension. */
function pair(message) {
  const input = h("input", { placeholder: "Pairing token", autofocus: true, spellcheck: "false" });
  const status = h("p", { class: "muted small" });
  const submit = async () => {
    const token = input.value.trim();
    if (!token) return;
    status.textContent = "Checking…";
    try {
      await call("/v1/status", null, token);
      await setToken(token);
      start();
    } catch (e) {
      status.textContent = e.message;
      status.className = "err small";
    }
  };
  input.addEventListener("keydown", (e) => e.key === "Enter" && submit());
  show(
    h("p", { class: "warn" }, "Pair with roost"),
    message && message !== "Not paired with roost yet." && h("p", { class: "muted small" }, message),
    h("p", { class: "small" }, "In the roost app, open Settings → Browser extension, copy the pairing token, and paste it here."),
    input,
    h("div", { class: "row" }, h("button", { class: "primary", onclick: submit }, "Pair")),
    status,
  );
  input.focus();
}

start();
