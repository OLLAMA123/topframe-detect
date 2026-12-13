(() => {
  if (globalThis.topFrameDetect) return;
  let seen = new WeakMap();
  const active = new WeakSet();
  let observer, changes, timer, previousText = "", generation = 0;
  let running = false, pageBadge, sheet, inFlight = 0, scanned = 0;
  const defaults = { paused: false, textEnabled: true, imageEnabled: true, flagsOnly: false, imageBudget: 30, profile: "balanced" };
  let settings = { ...defaults };
  chrome.storage.onChanged.addListener((changes, area) => {
    if (area !== "local") return;
    for (const key of Object.keys(defaults)) if (changes[key]) settings[key] = changes[key].newValue ?? defaults[key];
    if (changes.profile || changes.paused || changes.textEnabled || changes.imageEnabled || changes.flagsOnly) generation++;
    if (changes.profile || settings.paused || !settings.textEnabled || changes.flagsOnly) {
      pageBadge?.host.remove();
      pageBadge = undefined;
      previousText = "";
    }
    if (changes.paused || changes.imageEnabled || changes.flagsOnly || changes.profile) {
      for (const label of labels.values()) label.remove();
      labels.clear();
      queued.clear();
      seen = new WeakMap();
      scanned = 0;
      if (running && !settings.paused && settings.imageEnabled) {
        activeImages().forEach(image => queued.add(image));
      }
    }
    if (!settings.paused) { schedule(); drain(); }
  });
  const queued = new Set();

  function send(kind, data, manual = false) {
    return chrome.runtime.sendMessage({ type: "scan", kind, data, manual });
  }

  function badge() {
    const host = document.createElement("span");
    host.setAttribute("data-topframe-detect", "");
    const shadow = host.attachShadow({ mode: "closed" });
    const label = document.createElement("span");
    label.style.cssText = "background:#202126;color:#fff;border:1px solid #ffffff26;border-radius:9px;padding:5px 8px;font:600 11px/1.25 system-ui;display:inline-block;box-shadow:0 2px 8px #0003;white-space:nowrap";
    shadow.append(label);
    return { host, label };
  }

  function present(result) {
    if (result?.error) return result.error;
    if (result?.verdict === "declared_ai") return "AI declared";
    const score = Number.isFinite(result?.score) ? ` · ${Math.round(result.score * 100)}%` : "";
    return (result?.verdict === "likely_ai" ? "Likely AI" : result?.verdict === "low_signal" ? "Low AI signal" : "Uncertain") + score;
  }

  function flagged(result) {
    return result?.verdict === "likely_ai" || result?.verdict === "declared_ai";
  }

  function activeImages() {
    return [...document.images].filter(image => active.has(image)).slice(0, 20);
  }

  function showPage(result) {
    if (!pageBadge) {
      pageBadge = badge();
      pageBadge.host.style.cssText = "position:fixed;bottom:14px;right:14px;z-index:2147483647;pointer-events:none";
      document.documentElement.append(pageBadge.host);
    }
    if (pageBadge.label.textContent !== "Top Frame Detect · " + present(result)) {
      pageBadge.label.textContent = "Top Frame Detect · " + present(result);
      pageBadge.host.setAttribute("aria-label", pageBadge.label.textContent);
    }
  }

  function currentText(selection = false) {
    if (selection) return window.getSelection()?.toString().trim().slice(0, 24_000) || "";
    const root = document.querySelector("article, main, [role=main]") || document.body;
    return (root?.innerText || "").trim().slice(0, 9_000);
  }

  async function scanPage() {
    if (!running || document.hidden || settings.paused || !settings.textEnabled) return;
    const text = currentText();
    if (text === previousText || (text.match(/\S+/g)?.length || 0) < 35) return;
    previousText = text;
    const token = generation;
    try {
      const response = await send("text", text);
      if (running && token === generation && text === previousText) {
        if (response.error === "Scan queue full.") {
          previousText = "";
          schedule();
        } else if (!settings.flagsOnly || flagged(response) || response.error) showPage(response);
        else { pageBadge?.host.remove(); pageBadge = undefined; }
      }
    } catch { /* Extension was removed or reloaded. */ }
  }

  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(scanPage, 1100);
  }

  async function imageBytes(url) {
    if (!["https:", "http:"].includes(new URL(url).protocol)) return null;
    const res = await fetch(url, { credentials: "omit", signal: AbortSignal.timeout(8000) });
    if (!res.ok || !res.body || !/^(image\/(jpeg|png|webp|tiff|bmp))\b/i.test(res.headers.get("Content-Type") || "")) return null;
    const reader = res.body.getReader();
    const buffers = [];
    let length = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      length += value.length;
      if (length > 5 * 1024 * 1024) {
        await reader.cancel();
        return null;
      }
      buffers.push(value);
    }
    const blob = new Blob(buffers);
    return await new Promise((resolve) => {
      const file = new FileReader();
      file.onerror = () => resolve(null);
      file.onload = () => resolve(String(file.result).split(",", 2)[1] || null);
      file.readAsDataURL(blob);
    });
  }

  function place(image, reply) {
    const item = badge();
    item.label.textContent = present(reply);
    item.host.setAttribute("aria-label", item.label.textContent);
    if (!sheet) {
      sheet = document.createElement("span");
      sheet.style.cssText = "position:absolute;inset:0;z-index:2147483646;pointer-events:none";
      document.documentElement.append(sheet);
      window.addEventListener("resize", reposition, { passive: true });
      window.addEventListener("scroll", reposition, { passive: true });
    }
    item.host.style.position = "absolute";
    sheet.append(item.host);
    labels.set(image, item.host);
    position(image, item.host);
  }

  const labels = new Map();
  let scheduled = false;
  function position(image, label) {
    const rect = image.getBoundingClientRect();
    label.hidden = !rect.width || !rect.height || rect.bottom < 0 || rect.top > window.innerHeight;
    label.style.top = Math.round(rect.top + window.scrollY + 6) + "px";
    label.style.left = Math.round(rect.left + window.scrollX + 6) + "px";
  }
  function reposition() {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(() => {
      scheduled = false;
      for (const [image, label] of labels) {
        if (image.isConnected) position(image, label);
        else { label.remove(); labels.delete(image); }
      }
    });
  }

  async function scanImage(image, manual = false) {
    const url = image.currentSrc || image.src;
    if (!url || !image.complete || Math.min(image.naturalWidth, image.naturalHeight) < 64 || !manual && seen.get(image) === url) {
      return { error: "Choose a larger, fully loaded image." };
    }
    labels.get(image)?.remove();
    labels.delete(image);
    seen.set(image, url);
    const token = generation;
    try {
      const bytes = await imageBytes(url);
      if (!bytes || !manual && (!running || settings.paused || generation !== token) || !image.isConnected) {
        if (seen.get(image) === url) seen.delete(image);
        return { error: "Image bytes are unavailable on this page." };
      }
      const answer = await send("image", bytes, manual);
      if ((manual || running && !settings.paused && generation === token) && image.isConnected && (image.currentSrc || image.src) === url) {
        if (answer.error) seen.delete(image);
        else {
          if (!manual) scanned++;
          if (labels.size < 100 && (manual || !settings.flagsOnly || flagged(answer))) place(image, answer);
        }
      }
      return answer;
    } catch {
      seen.delete(image);
      return { error: "This image cannot be read from the page." };
    }
  }

  function drain() {
    if (!running || document.hidden || settings.paused || !settings.imageEnabled ||
        scanned >= settings.imageBudget || inFlight || !queued.size) return;
    const image = queued.values().next().value;
    queued.delete(image);
    inFlight++;
    scanImage(image).finally(() => { inFlight--; drain(); });
  }

  function track(node) {
    if (node instanceof HTMLImageElement) observer.observe(node);
    if (node instanceof Element) node.querySelectorAll("img").forEach(image => observer.observe(image));
  }

  function imageLoaded(event) {
    if (!(event.target instanceof HTMLImageElement) || !active.has(event.target)) return;
    if (queued.size < 20) queued.add(event.target);
    drain();
  }

  function start() {
    if (running) return;
    running = true;
    observer = new IntersectionObserver(entries => {
      for (const { target, isIntersecting } of entries) {
        if (isIntersecting) {
          active.add(target);
          if (queued.size < 20) queued.add(target);
        } else { active.delete(target); queued.delete(target); }
      }
      drain();
    }, { rootMargin: "100px" });
    document.querySelectorAll("img").forEach(image => observer.observe(image));
    changes = new MutationObserver(entries => {
      if (!entries.some(entry => !entry.target.closest?.("[data-topframe-detect]"))) return;
      for (const entry of entries) {
        if (entry.target instanceof HTMLImageElement) track(entry.target);
        for (const node of entry.addedNodes) track(node);
      }
      schedule();
      if (labels.size) reposition();
    });
    changes.observe(document.body || document.documentElement, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["src", "srcset"] });
    document.addEventListener("load", imageLoaded, true);
    document.addEventListener("visibilitychange", onVisible);
    schedule();
  }

  function onVisible() {
    if (!document.hidden) { schedule(); drain(); }
  }

  function stop() {
    running = false;
    scanned = 0;
    generation++;
    previousText = "";
    clearTimeout(timer);
    observer?.disconnect();
    changes?.disconnect();
    queued.clear();
    for (const image of labels.keys()) seen.delete(image);
    labels.clear();
    document.removeEventListener("load", imageLoaded, true);
    document.removeEventListener("visibilitychange", onVisible);
    window.removeEventListener("resize", reposition);
    window.removeEventListener("scroll", reposition);
    pageBadge?.host.remove();
    sheet?.remove();
    pageBadge = sheet = undefined;
  }

  globalThis.topFrameDetect = { start, stop };
  chrome.runtime.onMessage.addListener((message, _sender, respond) => {
    if (message.type === "start") start();
    else if (message.type === "stop") stop();
    else if (message.type === "scan-visible-image") {
      const image = [...document.images].filter(item => {
        const rect = item.getBoundingClientRect();
        return rect.bottom > 0 && rect.top < window.innerHeight && rect.right > 0 && rect.left < window.innerWidth
          && item.complete && Math.min(item.naturalWidth, item.naturalHeight) >= 64;
      }).sort((a, b) => b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight)[0];
      if (!image) { respond({ error: "No supported image is visible." }); return; }
      scanImage(image, true).then(respond);
      return true;
    }
    else if (message.type === "scan-page" || message.type === "scan-selection") {
      const text = currentText(message.type === "scan-selection");
      if (!text) { respond({ error: "Select text on the page first." }); return; }
      send("text", text, true).then(result => { showPage(result); respond(result); }, () => respond({ error: "Scan unavailable." }));
      return true;
    }
  });

  // Registered scripts run only for sites the user has enabled.
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", maybeStart, { once: true });
  else maybeStart();

  async function maybeStart() {
    try {
      settings = await chrome.storage.local.get(defaults);
      if (await chrome.runtime.sendMessage({ type: "check-site" })) start();
    } catch { /* Restricted or closed tab. */ }
  }
})();
