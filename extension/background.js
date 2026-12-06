// Right-click "Save … to roost". There's no one to ask from a menu, so the
// app's "auto" policy applies: a URL you already have goes back into
// review; similar content is saved anyway. The toolbar badge reports back.

import { call, isSaveable, readPage, reason } from "./api.js";

const MENUS = [
  { id: "page", title: "Save page to roost", contexts: ["page"] },
  { id: "link", title: "Save link to roost", contexts: ["link"] },
  { id: "selection", title: "Save selection to roost", contexts: ["selection"] },
];

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    for (const m of MENUS) chrome.contextMenus.create(m);
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  try {
    let body;
    if (info.menuItemId === "link") {
      body = { url: info.linkUrl };
    } else {
      const url = tab?.url || info.pageUrl;
      if (!isSaveable(url)) throw new Error("roost can only save web pages.");
      const page = tab?.id != null ? await readPage(tab.id) : { text: "", selection: "" };
      body =
        info.menuItemId === "selection"
          ? { url, selection: page.selection.trim() || info.selectionText }
          : { url, title: tab?.title, text: page.text };
    }
    const r = await call("/v1/add", { ...body, on_duplicate: "auto" });
    if (r.status === "bumped") {
      badge(tab, "↺", "#e8a33d", `Already saved (${reason(r.duplicate)}): ${r.duplicate.item.title} — back in today's review`);
    } else if (r.similar_to) {
      badge(tab, "✓", "#3a9a5b", `Saved: ${r.item.title} (${reason(r.similar_to)} to “${r.similar_to.item.title}”)`);
    } else {
      badge(tab, "✓", "#3a9a5b", `Saved: ${r.item.title}`);
    }
  } catch (e) {
    badge(tab, "!", "#c0564f", e.message);
  }
});

/** Show a result on the toolbar icon for a few seconds (hover for details). */
function badge(tab, text, color, title) {
  const tabId = tab?.id;
  chrome.action.setBadgeBackgroundColor({ color, tabId });
  chrome.action.setBadgeText({ text, tabId });
  chrome.action.setTitle({ title: `roost — ${title}`, tabId });
  setTimeout(() => {
    chrome.action.setBadgeText({ text: "", tabId });
    chrome.action.setTitle({ title: "Save to roost", tabId });
  }, 6000);
}
