const watch = document.querySelector("#watch");
const status = document.querySelector("#status");
const page = document.querySelector("#page");
const selection = document.querySelector("#selection");
const image = document.querySelector("#image");
const defaults = { paused: false, textEnabled: true, imageEnabled: true, flagsOnly: false, profile: "balanced", imageBudget: 30, reuse: true };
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

(async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  let url;
  try { url = new URL(tab.url); } catch { /* Restricted page. */ }
  if (!url || !["https:", "http:"].includes(url.protocol)) {
    status.textContent = "Open a website to scan.";
    return;
  }
  const origin = url.protocol + "//" + url.hostname + "/*";
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(origin));
  const id = "site-" + Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, "0")).join("");
  const inject = () => chrome.scripting.executeScript({ target: { tabId: tab.id }, files: ["content.js"] });
  watch.checked = await chrome.permissions.contains({ origins: [origin] });
  watch.disabled = page.disabled = selection.disabled = image.disabled = false;
  status.textContent = watch.checked ? "Automatic scans are on." : "Automatic scans are off.";
  watch.addEventListener("change", async () => {
    watch.disabled = true;
    try {
      if (watch.checked) {
        if (!await chrome.permissions.request({ origins: [origin] })) {
          watch.checked = false;
          return;
        }
        if (!(await chrome.scripting.getRegisteredContentScripts({ ids: [id] })).length) {
          await chrome.scripting.registerContentScripts([{ id, matches: [origin], js: ["content.js"], runAt: "document_idle" }]);
        }
        await inject();
        await chrome.tabs.sendMessage(tab.id, { type: "start" });
      } else {
        const tabs = await chrome.tabs.query({ url: origin }).catch(() => []);
        await chrome.scripting.unregisterContentScripts({ ids: [id] }).catch(() => {});
        await chrome.permissions.remove({ origins: [origin] });
        for (const entry of [...tabs, tab]) {
          if (!entry.url) continue;
          const address = new URL(entry.url);
          if (address.protocol === url.protocol && address.hostname === url.hostname) {
            chrome.tabs.sendMessage(entry.id, { type: "stop" }).catch(() => {});
          }
        }
      }
      status.textContent = watch.checked ? "Automatic scans are on." : "Automatic scans are off.";
    } catch {
      status.textContent = "Could not update scanning for this site.";
      watch.checked = await chrome.permissions.contains({ origins: [origin] });
    } finally { watch.disabled = false; }
  });

  for (const [button, type] of [[page, "scan-page"], [selection, "scan-selection"], [image, "scan-visible-image"]]) {
    button.addEventListener("click", async () => {
      page.disabled = selection.disabled = image.disabled = true;
      status.textContent = "Scanning locally…";
      try {
        await inject();
        const result = await chrome.tabs.sendMessage(tab.id, { type });
        status.textContent = result.error || (result.score == null ? "Uncertain" :
          `${Math.round(result.score * 100)}% AI score · ${result.verdict.replaceAll("_", " ")}`);
      } catch {
        status.textContent = "This tab cannot be scanned.";
      } finally { page.disabled = selection.disabled = image.disabled = false; }
    });
  }
})().catch(() => { status.textContent = "Browser access unavailable."; });
