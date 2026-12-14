const HOST = "io.github.ollama123.topframe_detect";
const defaults = { paused: false, textEnabled: true, imageEnabled: true, profile: "balanced", imageBudget: 30, reuse: true, style: "underline" };
const MAX_IMAGE = 8 * 1024 * 1024;
const queue = [];
const cache = new Map();
let preferences = { ...defaults };
let port, active;
const settings = chrome.storage.local.get(defaults).then(value => { preferences = value; });

chrome.storage.onChanged.addListener((changes, area) => {
  if (area !== "local") return;
  for (const key of Object.keys(defaults)) {
    if (changes[key]) preferences[key] = changes[key].newValue ?? defaults[key];
  }
  if (!preferences.reuse) cache.clear();
});

// One native worker at a time: requests queue here so the worker never runs two models at once.
function ask(message, urgent) {
  return new Promise(resolve => {
    if (queue.length >= 12) return resolve({ error: "Scan queue full." });
    const task = { message, resolve };
    if (urgent) queue.unshift(task); else queue.push(task);
    pump();
  });
}

function finish(reply) {
  const task = active;
  active = undefined;
  clearTimeout(task.timer);
  task.resolve(reply);
  pump();
}

function connect() {
  const connection = chrome.runtime.connectNative(HOST);
  connection.onMessage.addListener(reply => {
    if (connection === port && active) finish(reply);
  });
  connection.onDisconnect.addListener(() => {
    const detail = chrome.runtime.lastError?.message || "";
    if (connection !== port) return;
    port = undefined;
    if (!active) return; // The worker exits on its own after a few idle seconds.
    if (!/not found|forbidden/i.test(detail) && !active.retried) {
      // The worker may have idled out just as this request was sent: resend once.
      clearTimeout(active.timer);
      active.retried = true;
      queue.unshift(active);
      active = undefined;
      pump();
      return;
    }
    const error = /not found|forbidden/i.test(detail)
      ? "Install the browser connector in Top Frame Detect."
      : "Local worker closed. Try again.";
    for (const task of [active, ...queue.splice(0)]) {
      clearTimeout(task.timer);
      task.resolve({ error });
    }
    active = undefined;
  });
  return connection;
}

function pump() {
  if (active || !queue.length) return;
  active = queue.shift();
  active.timer = setTimeout(() => {
    const previous = port;
    port = undefined;
    previous?.disconnect();
    finish({ error: "Local scan timed out." });
  }, 60_000);
  try {
    port ??= connect();
    port.postMessage(active.message);
  } catch {
    const previous = port;
    port = undefined;
    previous?.disconnect();
    finish({ error: "Install the browser connector in Top Frame Detect." });
  }
}

async function key(kind, data, profile) {
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(`${kind}\0${profile}\0${data}`));
  return Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, "0")).join("");
}

function recall(id) {
  const hit = preferences.reuse && cache.get(id);
  if (!hit) return undefined;
  cache.delete(id);
  cache.set(id, hit);
  return { ...hit, cached: true };
}

function remember(id, reply) {
  if (!preferences.reuse || reply?.error) return;
  cache.set(id, reply);
  if (cache.size > 256) cache.delete(cache.keys().next().value);
}

function options(profile) {
  return { profile, cache_entries: preferences.reuse ? 32 : 0 };
}

async function imageBytes(url) {
  if (!["https:", "http:"].includes(new URL(url).protocol)) return null;
  // Host access (the watched site, or every site) lets this skip CORS; nothing else is sent anywhere.
  const res = await fetch(url, { credentials: "omit", signal: AbortSignal.timeout(10_000) });
  const type = res.headers.get("Content-Type") || "";
  if (!res.ok || !res.body || !/^image\//i.test(type) || /svg/i.test(type)) return null;
  if (Number(res.headers.get("Content-Length")) > MAX_IMAGE) return null;
  const reader = res.body.getReader();
  const parts = [];
  let length = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    length += value.length;
    if (length > MAX_IMAGE) {
      await reader.cancel();
      return null;
    }
    parts.push(value);
  }
  let binary = "";
  for (const part of parts) {
    for (let i = 0; i < part.length; i += 0x8000) binary += String.fromCharCode.apply(null, part.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

async function scan(kind, data, manual) {
  const profile = preferences.profile; // One profile for the cache key and the request.
  if (kind === "text") {
    const id = await key(kind, data, profile);
    const hit = recall(id);
    if (hit) return hit;
    const reply = await ask({ kind, data, options: options(profile) }, manual);
    remember(id, reply);
    return reply;
  }
  if (kind === "texts") {
    const ids = await Promise.all(data.map(text => key("text", text, profile)));
    const results = ids.map(recall);
    const missing = results.flatMap((result, index) => result ? [] : [index]);
    if (missing.length) {
      const reply = await ask({ kind, data: missing.map(index => data[index]), options: options(profile) }, manual);
      if (reply.error) return reply;
      missing.forEach((index, position) => {
        results[index] = reply.results[position];
        remember(ids[index], results[index]);
      });
    }
    return { kind, results };
  }
  const id = await key("image-url", data, profile);
  const hit = recall(id);
  if (hit) return hit;
  const bytes = await imageBytes(data).catch(() => null);
  if (!bytes) return { error: "Image bytes are unavailable on this page." };
  const reply = await ask({ kind: "image", data: bytes, options: options(profile) }, manual);
  remember(id, reply);
  return reply;
}

function valid(kind, data) {
  if (kind === "text") return typeof data === "string" && data.length > 0 && data.length <= 24_000;
  if (kind === "texts") return Array.isArray(data) && data.length > 0 && data.length <= 32 && data.every(item => typeof item === "string" && item.length <= 8000);
  if (kind === "image-url") return typeof data === "string" && data.length <= 8192 && /^https?:/i.test(data);
  return false;
}

function siteOrigin(url) {
  const target = new URL(url);
  return ["https:", "http:"].includes(target.protocol) ? target.protocol + "//" + target.hostname + "/*" : null;
}

chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (message?.type === "ensure" && !sender.tab) {
    ensure(message.tabId).then(() => respond(true), () => respond(false));
    return true;
  }
  if (!sender.tab || sender.frameId !== 0) return;
  if (message?.type === "flags") {
    chrome.action.setBadgeText({ tabId: sender.tab.id, text: message.count ? String(Math.min(message.count, 999)) : "" }).catch(() => {});
    return;
  }
  const origin = sender.url && siteOrigin(sender.url);
  if (!origin) return;
  if (message?.type === "check-site") {
    chrome.permissions.contains({ origins: [origin] }).then(respond, () => respond(false));
    return true;
  }
  if (message?.type !== "scan") return;
  const { kind, data, manual } = message;
  if (!valid(kind, data)) {
    respond({ error: "Input exceeds the browser scan limit." });
    return;
  }
  (async () => {
    await settings;
    if (!manual) {
      const enabled = kind === "image-url" ? preferences.imageEnabled : preferences.textEnabled;
      if (preferences.paused || !enabled) return { error: "Automatic scan paused." };
      if (!await chrome.permissions.contains({ origins: [origin] })) return { error: "Automatic scans disabled on this site." };
    }
    return scan(kind, data, Boolean(manual));
  })().then(respond, () => respond({ error: "Local scan unavailable." }));
  return true;
});

async function ensure(tabId) {
  const [probe] = await chrome.scripting.executeScript({ target: { tabId }, func: () => Boolean(globalThis.topFrameDetect) });
  if (probe?.result) return;
  await chrome.scripting.insertCSS({ target: { tabId }, files: ["overlay.css"] });
  await chrome.scripting.executeScript({ target: { tabId }, files: ["content.js"] });
}

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({ id: "scan-image", title: "Scan image with Top Frame Detect", contexts: ["image"] });
    chrome.contextMenus.create({ id: "scan-selection", title: "Scan selected text with Top Frame Detect", contexts: ["selection"] });
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (!tab?.id) return;
  try {
    await ensure(tab.id);
    const message = info.menuItemId === "scan-image"
      ? { type: "context-image", url: info.srcUrl }
      : { type: "scan-selection", text: info.selectionText };
    await chrome.tabs.sendMessage(tab.id, message, { frameId: 0 });
  } catch { /* Restricted page. */ }
});

chrome.commands.onCommand.addListener(async command => {
  if (command !== "toggle-paused") return;
  await settings;
  await chrome.storage.local.set({ paused: !preferences.paused });
});

chrome.tabs.onUpdated.addListener((tabId, change) => {
  if (change.status === "loading") chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
});

chrome.action.setBadgeBackgroundColor({ color: "#d93025" }).catch(() => {});
