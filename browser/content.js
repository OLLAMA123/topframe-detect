(() => {
  if (globalThis.topFrameDetect) return;
  const defaults = { paused: false, textEnabled: true, imageEnabled: true, imageBudget: 30, profile: "balanced", style: "underline" };
  const NAMES = { underline: "topframe-ai", highlight: "topframe-ai-mark" };
  const BLOCK = new Set(["P", "LI", "BLOCKQUOTE", "DD", "DT", "FIGCAPTION", "TD", "TH", "H1", "H2", "H3", "H4", "H5", "H6",
    "DIV", "SECTION", "ARTICLE", "MAIN", "BODY", "UL", "OL", "DL", "TABLE", "TBODY", "TR", "FIGURE", "DETAILS", "SUMMARY"]);
  const SKIP = "script,style,noscript,template,textarea,input,select,button,code,pre,nav,header,footer,aside,form,[role=navigation],[aria-hidden=true],[contenteditable]:not([contenteditable=false])";
  const PASSAGE_WORDS = 75; // The engine withholds text verdicts below 75 words.
  const TEXT_BUDGET = 160;
  const support = typeof Highlight === "function" && globalThis.CSS?.highlights;
  const marks = support ? new Highlight() : null;
  const results = new Map();
  const flaggedBlocks = new Map();
  const flaggedImages = new Map();
  const manualRanges = new Set();
  const queued = new Set();
  const visible = new WeakSet();
  let seen = new WeakMap();
  let settings = { ...defaults };
  let running = false, generation = 0, timer, observer, changes, tip, toast, toastTimer;
  let textSent = 0, imagesSent = 0, flaggedPassages = 0, reported = -1, textBusy = false, inFlight = 0;

  chrome.storage.onChanged.addListener((change, area) => {
    if (area !== "local") return;
    for (const key of Object.keys(defaults)) if (change[key]) settings[key] = change[key].newValue ?? defaults[key];
    if (change.style) register();
    if (change.profile) {
      results.clear();
      textSent = 0;
    }
    if (change.profile || change.paused || change.textEnabled) {
      generation++;
      clearText();
    }
    if (change.profile || change.paused || change.imageEnabled) {
      generation++;
      clearImages();
      if (running && !settings.paused && settings.imageEnabled) activeImages().forEach(image => queued.add(image));
    }
    if (running && !settings.paused) { schedule(); drain(); }
  });

  function send(kind, data, manual = false) {
    return chrome.runtime.sendMessage({ type: "scan", kind, data, manual });
  }

  function present(result) {
    if (result?.error) return result.error;
    if (result?.verdict === "declared_ai") return "AI declared";
    const score = Number.isFinite(result?.score) ? ` · ${Math.round(result.score * 100)}%` : "";
    const label = { likely_ai: "Likely AI", low_signal: "Low AI signal", mixed: "Mixed signals" }[result?.verdict] || "Uncertain";
    return label + score;
  }

  function flagged(result) {
    return result?.verdict === "likely_ai" || result?.verdict === "declared_ai";
  }

  function register() {
    if (!support) return;
    for (const name of Object.values(NAMES)) CSS.highlights.delete(name);
    if (running || marks.size) CSS.highlights.set(NAMES[settings.style] || NAMES.underline, marks);
  }

  function report() {
    const count = flaggedPassages + flaggedImages.size;
    if (count === reported) return;
    reported = count;
    chrome.runtime.sendMessage({ type: "flags", count }).catch(() => {});
  }

  function shadowLabel() {
    const host = document.createElement("span");
    host.setAttribute("data-topframe-detect", "");
    host.style.cssText = "position:fixed;z-index:2147483647;pointer-events:none;top:0;left:0";
    const shadow = host.attachShadow({ mode: "closed" });
    const label = document.createElement("span");
    label.style.cssText = "display:block;max-width:280px;background:#1d1e22;color:#fff;border:1px solid #ff5a4f;border-radius:8px;padding:5px 8px;font:600 11px/1.35 system-ui,sans-serif;box-shadow:0 3px 10px #0004";
    const detail = document.createElement("span");
    detail.style.cssText = "display:block;font-weight:400;opacity:.8";
    shadow.append(label);
    document.documentElement.append(host);
    return { host, label, detail };
  }

  function fill(item, result) {
    item.label.textContent = "Top Frame Detect · " + present(result);
    const evidence = Array.isArray(result?.evidence) ? result.evidence[0] : "";
    if (evidence) {
      item.detail.textContent = evidence;
      item.label.append(item.detail);
    }
    item.host.setAttribute("aria-label", item.label.textContent);
  }

  function showTip(result, x, y) {
    tip ??= shadowLabel();
    fill(tip, result);
    tip.host.hidden = false;
    const width = tip.host.offsetWidth, height = tip.host.offsetHeight;
    tip.host.style.left = Math.max(4, Math.min(x + 12, innerWidth - width - 4)) + "px";
    tip.host.style.top = Math.max(4, y + 16 + height > innerHeight ? y - height - 8 : y + 16) + "px";
  }

  function hideTip() {
    if (tip) tip.host.hidden = true;
  }

  function onPointer(event) {
    const target = event.target;
    let result = target instanceof HTMLImageElement ? flaggedImages.get(target) : undefined;
    for (let node = target; !result && node && flaggedBlocks.size; node = node.parentElement) result = flaggedBlocks.get(node);
    if (result) showTip(result, event.clientX, event.clientY);
    else hideTip();
  }

  function notify(result) {
    toast ??= shadowLabel();
    fill(toast, result);
    toast.host.hidden = false;
    toast.host.style.left = toast.host.style.top = "auto";
    toast.host.style.right = toast.host.style.bottom = "14px";
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { if (toast) toast.host.hidden = true; }, 6000);
  }

  // Groups the page's own text into passages: each block keeps the text that is directly its own,
  // then neighbouring blocks under one parent join until a passage is long enough to score.
  function passages() {
    const blocks = new Map();
    const owners = new Map();
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);
    let count = 0;
    for (let node = walker.nextNode(); node && count < 40_000; node = walker.nextNode(), count++) {
      const parent = node.parentElement;
      if (!parent || !node.nodeValue.trim()) continue;
      let block = owners.get(parent);
      if (block === undefined) {
        block = null;
        if (!parent.closest(SKIP)) {
          block = parent;
          while (block && !BLOCK.has(block.tagName)) block = block.parentElement;
          if (block && block.checkVisibility?.() === false) block = null;
        }
        owners.set(parent, block);
      }
      if (!block) continue;
      let entry = blocks.get(block);
      if (!entry) blocks.set(block, entry = { block, nodes: [], text: "" });
      entry.nodes.push(node);
      entry.text += node.nodeValue;
    }
    const out = [];
    let current;
    for (const entry of blocks.values()) {
      entry.text = entry.text.replace(/\s+/g, " ").trim();
      entry.words = entry.text.match(/\S+/g)?.length || 0;
      if (entry.words < 6) continue;
      const parent = entry.block.parentElement;
      if (current && current.parent === parent && current.words < 120 && current.text.length + entry.text.length < 7800) {
        current.items.push(entry);
        current.words += entry.words;
        current.text += "\n\n" + entry.text;
      } else out.push(current = { parent, items: [entry], words: entry.words, text: entry.text });
    }
    return out.filter(passage => passage.words >= PASSAGE_WORDS).map(passage => ({ ...passage, text: passage.text.slice(0, 8000) }));
  }

  function distance(passage) {
    const rect = passage.items[0].block.getBoundingClientRect();
    return rect.bottom < 0 ? -rect.bottom : Math.max(0, rect.top - innerHeight);
  }

  function paint(all) {
    flaggedBlocks.clear();
    marks?.clear();
    flaggedPassages = 0;
    for (const passage of all) {
      const result = results.get(passage.text);
      if (!flagged(result)) continue;
      flaggedPassages++;
      for (const item of passage.items) {
        flaggedBlocks.set(item.block, result);
        for (const node of item.nodes) {
          const range = new Range();
          range.selectNodeContents(node);
          marks?.add(range);
        }
      }
    }
    for (const range of manualRanges) marks?.add(range);
    register();
    report();
  }

  function clearText() {
    flaggedBlocks.clear();
    manualRanges.clear();
    marks?.clear();
    flaggedPassages = 0;
    report();
  }

  async function scanText(manual = false) {
    if (!manual && (!running || document.hidden || settings.paused || !settings.textEnabled)) return;
    if (textBusy) {
      if (!manual) schedule();
      return;
    }
    const all = passages();
    paint(all);
    const near = all.filter(passage => !results.has(passage.text) && (manual || distance(passage) < innerHeight * 2));
    if (!near.length || !manual && textSent >= TEXT_BUDGET) return;
    near.sort((a, b) => distance(a) - distance(b));
    const batch = near.slice(0, manual ? 32 : 12);
    const token = generation;
    textBusy = true;
    try {
      const reply = await send("texts", batch.map(passage => passage.text), manual);
      if (token !== generation) return;
      if (reply?.error) {
        if (reply.error === "Scan queue full.") schedule(3000);
        return;
      }
      reply.results.forEach((result, index) => results.set(batch[index].text, result));
      for (const key of results.keys()) if (results.size > 2000) results.delete(key); else break;
      if (!manual) textSent += batch.length;
      paint(passages());
      if (near.length > batch.length && running) schedule(400);
    } catch { /* Extension reloaded. */ } finally { textBusy = false; }
  }

  // Throttled, not debounced: pages that mutate constantly still get scanned.
  function schedule(delay = 1100) {
    if (timer) return;
    timer = setTimeout(() => { timer = undefined; scanText(); }, delay);
  }

  function activeImages() {
    return [...document.images].filter(image => visible.has(image)).slice(0, 20);
  }

  function mark(image, result) {
    if (flagged(result)) {
      flaggedImages.set(image, result);
      image.setAttribute("data-topframe-ai", result.verdict);
    } else {
      flaggedImages.delete(image);
      image.removeAttribute("data-topframe-ai");
    }
    report();
  }

  function clearImages() {
    for (const image of flaggedImages.keys()) image.removeAttribute("data-topframe-ai");
    flaggedImages.clear();
    queued.clear();
    seen = new WeakMap();
    imagesSent = 0;
    report();
  }

  async function scanImage(image, manual = false) {
    const url = image.currentSrc || image.src;
    if (!url || !image.complete || Math.min(image.naturalWidth, image.naturalHeight) < 64 || !manual && seen.get(image) === url) {
      return { error: "Choose a larger, fully loaded image." };
    }
    seen.set(image, url);
    const token = generation;
    try {
      const answer = await send("image-url", url, manual);
      const current = image.isConnected && (image.currentSrc || image.src) === url;
      if (answer.error) seen.delete(image);
      else if (current && (manual || running && token === generation)) {
        if (!manual) imagesSent++;
        mark(image, answer);
      }
      return answer;
    } catch {
      seen.delete(image);
      return { error: "This image cannot be read from the page." };
    }
  }

  function drain() {
    if (!running || document.hidden || settings.paused || !settings.imageEnabled ||
        imagesSent >= settings.imageBudget || inFlight || !queued.size) return;
    const image = queued.values().next().value;
    queued.delete(image);
    inFlight++;
    scanImage(image).finally(() => { inFlight--; drain(); });
  }

  function track(node) {
    if (node instanceof HTMLImageElement) observer.observe(node);
    else if (node instanceof Element) node.querySelectorAll("img").forEach(image => observer.observe(image));
  }

  function imageLoaded(event) {
    if (!(event.target instanceof HTMLImageElement) || !visible.has(event.target)) return;
    if (queued.size < 20) queued.add(event.target);
    drain();
  }

  function onScroll() {
    hideTip();
    schedule();
  }

  function onVisible() {
    if (!document.hidden) { schedule(); drain(); }
  }

  function start() {
    if (running) return;
    running = true;
    register();
    observer = new IntersectionObserver(entries => {
      for (const { target, isIntersecting } of entries) {
        if (isIntersecting) {
          visible.add(target);
          if (queued.size < 20) queued.add(target);
        } else { visible.delete(target); queued.delete(target); }
      }
      drain();
    }, { rootMargin: "100px" });
    document.querySelectorAll("img").forEach(image => observer.observe(image));
    changes = new MutationObserver(entries => {
      for (const entry of entries) {
        if (entry.target instanceof HTMLImageElement) track(entry.target);
        for (const node of entry.addedNodes) track(node);
      }
      schedule();
    });
    changes.observe(document.body || document.documentElement, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["src", "srcset"] });
    document.addEventListener("load", imageLoaded, true);
    document.addEventListener("visibilitychange", onVisible);
    document.addEventListener("pointerover", onPointer, { passive: true });
    window.addEventListener("scroll", onScroll, { passive: true });
    reported = -1;
    report();
    schedule();
  }

  function stop() {
    running = false;
    generation++;
    clearTimeout(timer);
    timer = undefined;
    observer?.disconnect();
    changes?.disconnect();
    document.removeEventListener("load", imageLoaded, true);
    document.removeEventListener("visibilitychange", onVisible);
    document.removeEventListener("pointerover", onPointer);
    window.removeEventListener("scroll", onScroll);
    clearText();
    clearImages();
    results.clear();
    textSent = 0;
    register();
    tip?.host.remove();
    toast?.host.remove();
    tip = toast = undefined;
  }

  function biggestVisibleImage() {
    return [...document.images].filter(item => {
      const rect = item.getBoundingClientRect();
      return rect.bottom > 0 && rect.top < innerHeight && rect.right > 0 && rect.left < innerWidth
        && item.complete && Math.min(item.naturalWidth, item.naturalHeight) >= 64;
    }).sort((a, b) => b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight)[0];
  }

  function pageText() {
    const root = document.querySelector("article, main, [role=main]") || document.body;
    return (root?.innerText || "").trim().slice(0, 9000);
  }

  async function manualImage(image, url) {
    const result = image ? await scanImage(image, true) : await send("image-url", url, true);
    notify(result);
    return result;
  }

  async function manualSelection(fallback) {
    const selection = window.getSelection();
    const text = (selection?.toString().trim() || fallback || "").slice(0, 24_000);
    if (!text) return { error: "Select text on the page first." };
    const range = selection?.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
    const result = await send("text", text, true);
    if (range && flagged(result)) {
      manualRanges.add(range);
      marks?.add(range);
      register();
    }
    notify(result);
    return result;
  }

  globalThis.topFrameDetect = { start, stop };
  chrome.runtime.onMessage.addListener((message, _sender, respond) => {
    const reply = promise => { promise.then(respond, () => respond({ error: "Scan unavailable." })); return true; };
    switch (message?.type) {
      case "start": start(); break;
      case "stop": stop(); break;
      case "state":
        respond({ running, passages: flaggedPassages, images: flaggedImages.size, scannedPassages: results.size, scannedImages: imagesSent });
        break;
      case "scan-visible-image": {
        const image = biggestVisibleImage();
        if (!image) { respond({ error: "No supported image is visible." }); break; }
        return reply(manualImage(image));
      }
      case "context-image": {
        const image = [...document.images].find(item => item.currentSrc === message.url || item.src === message.url);
        return reply(manualImage(image, message.url));
      }
      case "scan-selection":
        return reply(manualSelection(message.text));
      case "scan-page": {
        const text = pageText();
        if (!text) { respond({ error: "This page has no readable text." }); break; }
        return reply(Promise.all([send("text", text, true), scanText(true)]).then(([result]) => { notify(result); return result; }));
      }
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
