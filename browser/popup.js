const $ = selector => document.querySelector(selector);
const watch = $("#watch"), watchAll = $("#watchAll"), status = $("#status"), summary = $("#summary");
const buttons = [[$("#page"), "scan-page"], [$("#selection"), "scan-selection"], [$("#image"), "scan-visible-image"]];
const ALL_SITES = ["http://*/*", "https://*/*"];
const defaults = { paused: false, textEnabled: true, imageEnabled: true, profile: "balanced", imageBudget: 30, reuse: true, style: "underline" };
chrome.storage.local.get(defaults).then(values => {
  for (const [key, fallback] of Object.entries(defaults)) {
    const field = document.getElementById(key);
    if (typeof fallback === "boolean") field.checked = values[key];
    else field.value = values[key];
    field.addEventListener("change", () => chrome.storage.local.set({
      [key]: typeof fallback === "boolean" ? field.checked : typeof fallback === "number" ? Number(field.value) : field.value,
    }));
  }
});

function describe(result) {
  if (result.error) return result.error;
  if (result.score == null) return result.verdict === "declared_ai" ? "AI declared by signed provenance" : "Uncertain";
  return `${Math.round(result.score * 100)}% AI score · ${result.verdict.replaceAll("_", " ")}`;
}

async function showSummary(tabId) {
  const state = await chrome.tabs.sendMessage(tabId, { type: "state" }, { frameId: 0 }).catch(() => null);
  const parts = [];
  if (state?.passages) parts.push(`${state.passages} AI passage${state.passages === 1 ? "" : "s"}`);
  if (state?.images) parts.push(`${state.images} AI image${state.images === 1 ? "" : "s"}`);
  summary.hidden = !parts.length;
  summary.textContent = parts.join(" · ") + " marked on this page";
}

async function setScripts(id, matches, on) {
  await chrome.scripting.unregisterContentScripts({ ids: [id] }).catch(() => {});
  if (on) await chrome.scripting.registerContentScripts([{ id, matches, js: ["content.js"], css: ["overlay.css"], runAt: "document_idle" }]);
}

async function broadcast(type, matches) {
  for (const tab of await chrome.tabs.query({ url: matches }).catch(() => [])) {
    chrome.tabs.sendMessage(tab.id, { type }, { frameId: 0 }).catch(() => {});
  }
}

(async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  let url;
  try { url = new URL(tab.url); } catch { /* Restricted page. */ }
  const everywhere = await chrome.permissions.contains({ origins: ALL_SITES });
  watchAll.checked = everywhere;
  watchAll.disabled = false;
  watchAll.addEventListener("change", async () => {
    watchAll.disabled = true;
    try {
      if (watchAll.checked) {
        if (!await chrome.permissions.request({ origins: ALL_SITES })) { watchAll.checked = false; return; }
        await setScripts("all-sites", ALL_SITES, true);
        if (url && ["https:", "http:"].includes(url.protocol)) {
          await chrome.runtime.sendMessage({ type: "ensure", tabId: tab.id });
          await chrome.tabs.sendMessage(tab.id, { type: "start" }, { frameId: 0 });
        }
      } else {
        await setScripts("all-sites", ALL_SITES, false);
        await broadcast("stop", ALL_SITES); // Before removal: finding the tabs needs this access.
        await chrome.permissions.remove({ origins: ALL_SITES });
      }
      status.textContent = watchAll.checked ? "Watching every site." : "Stopped watching every site.";
    } catch {
      status.textContent = "Could not change site access.";
      watchAll.checked = await chrome.permissions.contains({ origins: ALL_SITES });
    } finally {
      watchAll.disabled = false;
      watch.disabled = watchAll.checked || !url;
      if (url) watch.checked = await chrome.permissions.contains({ origins: [url.protocol + "//" + url.hostname + "/*"] });
    }
  });
  if (!url || !["https:", "http:"].includes(url.protocol)) {
    status.textContent = "Open a website to scan.";
    return;
  }
  const origin = url.protocol + "//" + url.hostname + "/*";
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(origin));
  const id = "site-" + Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, "0")).join("");
  watch.checked = await chrome.permissions.contains({ origins: [origin] });
  watch.disabled = everywhere;
  for (const [button] of buttons) button.disabled = false;
  status.textContent = watch.checked ? "Automatic scans are on." : "Automatic scans are off.";
  showSummary(tab.id);
  watch.addEventListener("change", async () => {
    watch.disabled = true;
    try {
      if (watch.checked) {
        if (!await chrome.permissions.request({ origins: [origin] })) {
          watch.checked = false;
          return;
        }
        await setScripts(id, [origin], true);
        await chrome.runtime.sendMessage({ type: "ensure", tabId: tab.id });
        await chrome.tabs.sendMessage(tab.id, { type: "start" }, { frameId: 0 });
      } else {
        await setScripts(id, [origin], false);
        await broadcast("stop", [origin]); // Before removal: finding the tabs needs this access.
        await chrome.permissions.remove({ origins: [origin] });
      }
      status.textContent = watch.checked ? "Automatic scans are on." : "Automatic scans are off.";
    } catch {
      status.textContent = "Could not update scanning for this site.";
      watch.checked = await chrome.permissions.contains({ origins: [origin] });
    } finally { watch.disabled = watchAll.checked; }
  });

  for (const [button, type] of buttons) {
    button.addEventListener("click", async () => {
      for (const [item] of buttons) item.disabled = true;
      status.textContent = "Scanning locally…";
      try {
        if (!await chrome.runtime.sendMessage({ type: "ensure", tabId: tab.id })) throw new Error();
        status.textContent = describe(await chrome.tabs.sendMessage(tab.id, { type }, { frameId: 0 }));
        await showSummary(tab.id);
      } catch {
        status.textContent = "This tab cannot be scanned.";
      } finally { for (const [item] of buttons) item.disabled = false; }
    });
  }
})().catch(() => { status.textContent = "Browser access unavailable."; });
