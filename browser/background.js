const HOST = "io.github.ollama123.topframe_detect";
const pending = [];
const cache = new Map();
let port, active;
const defaults = { paused: false, textEnabled: true, imageEnabled: true, flagsOnly: false, profile: "balanced", imageBudget: 30, reuse: true };
let preferences = { ...defaults };
const settings = chrome.storage.local.get(defaults).then(value => { preferences = value; });
chrome.storage.onChanged.addListener((changes, area) => {
  if (area !== "local") return;
  for (const key of Object.keys(defaults)) {
    if (changes[key]) preferences[key] = changes[key].newValue ?? defaults[key];
  }
  if (!preferences.reuse) cache.clear();
});

function fail(message) {
  if (!active) return;
  clearTimeout(active.timeout);
  active.respond({ error: message });
  active = undefined;
}

function connect() {
  const connection = chrome.runtime.connectNative(HOST);
  port = connection;
  connection.onMessage.addListener((reply) => {
    if (port !== connection || !active) return;
    clearTimeout(active.timeout);
    if (!reply.error && active.digest && preferences.reuse) {
      cache.set(active.digest, reply);
      if (cache.size > 128) cache.delete(cache.keys().next().value);
    }
    active.respond(reply);
    active = undefined;
    pump();
  });
  connection.onDisconnect.addListener(() => {
    const detail = chrome.runtime.lastError?.message;
    if (connection !== port) return;
    port = undefined;
    if (!active) return;
    fail(detail?.includes("not found") || detail?.includes("forbidden")
      ? "Install the browser connector in Top Frame Detect."
      : "Local worker closed. Try again.");
    const queued = pending.splice(0);
    for (const task of queued) task.respond({ error: "Local worker unavailable." });
  });
}

function pump() {
  if (active || !pending.length) return;
  active = pending.shift();
  if (preferences.reuse && cache.has(active.digest)) {
    active.respond({ ...cache.get(active.digest), cached: true });
    active = undefined;
    pump();
    return;
  }
  active.timeout = setTimeout(() => {
    fail("Local scan timed out.");
    const previous = port;
    port = undefined;
    previous?.disconnect();
    pump();
  }, 30_000);
  try {
    if (!port) connect();
    port.postMessage(active.message);
  } catch {
    const previous = port;
    port = undefined;
    previous?.disconnect();
    fail("Install the browser connector in Top Frame Detect.");
    pump();
  }
}

chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (!sender.tab || sender.frameId !== 0 || message?.type !== "scan") return;
  const { kind, data, manual } = message;
  const max = kind === "text" ? 24_000 : kind === "image" ? 7_000_000 : 0;
  if (typeof data !== "string" || !data.length || data.length > max) {
    respond({ error: "Input exceeds the browser scan limit." });
    return;
  }
  const target = new URL(sender.url || sender.tab.url);
  if (!["https:", "http:"].includes(target.protocol)) return;
  (async () => {
    await settings;
    if (!manual && (preferences.paused || kind === "text" && !preferences.textEnabled || kind === "image" && !preferences.imageEnabled)) {
      respond({ error: "Automatic scan paused." });
      return;
    }
    if (!manual && !await chrome.permissions.contains({ origins: [target.protocol + "//" + target.hostname + "/*"] })) {
      respond({ error: "Automatic scans disabled on this site." });
      return;
    }
    if (pending.length >= 10) {
      respond({ error: "Scan queue full." });
      return;
    }
    let digest;
    const profile = preferences.profile;
    if (preferences.reuse) {
      const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(data));
      digest = kind + profile + Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, "0")).join("");
    }
    if (pending.length >= 10) {
      respond({ error: "Scan queue full." });
      return;
    }
    const task = { message: { kind, data, options: { profile, cache_entries: preferences.reuse ? 32 : 0 } }, respond, digest };
    if (manual) pending.unshift(task); else pending.push(task);
    pump();
  })().catch(() => respond({ error: "Local scan unavailable." }));
  return true;
});

chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (message?.type !== "check-site" || sender.frameId !== 0 || !sender.url) return;
  const url = new URL(sender.url);
  const origin = url.protocol + "//" + url.hostname + "/*";
  chrome.permissions.contains({ origins: [origin] }).then(respond, () => respond(false));
  return true;
});
