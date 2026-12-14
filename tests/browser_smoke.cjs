const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs/promises");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");

const host = "io.github.ollama123.topframe_detect";
// Public-domain human prose (Moby-Dick, 1851) and a stock machine-written paragraph.
const human = [
  "Call me Ishmael. Some years ago, never mind how long precisely, having little or no money in my purse, and nothing particular to interest me on shore, I thought I would sail about a little and see the watery part of the world.",
  "It is a way I have of driving off the spleen and regulating the circulation.",
  "Whenever I find myself growing grim about the mouth; whenever it is a damp, drizzly November in my soul; whenever I find myself involuntarily pausing before coffin warehouses, and bringing up the rear of every funeral I meet;",
  "and especially whenever my hypos get such an upper hand of me, that it requires a strong moral principle to prevent me from deliberately stepping into the street, and methodically knocking people's hats off, then, I account it high time to get to sea as soon as I can.",
].join(" ");
const machine = [
  "In today's rapidly evolving digital landscape, effective communication has become more important than ever.",
  "Organizations that prioritize clear, consistent messaging are better positioned to build trust with their stakeholders, foster collaboration across teams, and drive meaningful results.",
  "By leveraging modern tools and embracing best practices, leaders can create an environment where ideas flow freely and every voice is heard.",
  "Ultimately, investing in communication is not just a strategic advantage; it is a fundamental component of long-term success.",
].join(" ");

(async function main() {
  const [worker, fixture] = process.argv.slice(2).map(p => path.resolve(p));
  assert.ok(worker && fixture, "usage: node tests/browser_smoke.cjs WORKER JPEG");
  const folder = await fs.mkdtemp(path.join(os.tmpdir(), "topframe-chrome-"));
  const profile = path.join(folder, "profile");
  const extension = path.join(folder, "extension");
  const native = path.join(profile, "NativeMessagingHosts");
  const photo = await fs.readFile(fixture);
  const requests = [];
  const server = http.createServer((req, res) => {
    requests.push(req.url);
    if (req.url === "/fixture.jpg") {
      res.writeHead(200, { "Content-Type": "image/jpeg", "Cache-Control": "public,max-age=600" });
      res.end(photo);
    } else {
      res.writeHead(200, { "Content-Type": "text/html;charset=utf-8" });
      res.end(`<!doctype html><main><p id="human">${human}</p><section><p id="machine">${machine}</p></section><img width="300" src="/fixture.jpg"></main>`);
    }
  });
  let browser;
  try {
    await fs.cp(path.join(__dirname, "../browser"), extension, { recursive: true });
    const manifestPath = path.join(extension, "manifest.json");
    const manifest = JSON.parse(await fs.readFile(manifestPath));
    const id = createHash("sha256").update(Buffer.from(manifest.key, "base64")).digest("hex").slice(0, 32)
      .replace(/[0-9a-f]/g, hex => String.fromCharCode(97 + parseInt(hex, 16)));
    const match = "http://127.0.0.1/*";
    manifest.host_permissions = [match]; // Test fixture handles the Chrome permission prompt.
    manifest.content_scripts = [{ matches: [match], js: ["content.js"], css: ["overlay.css"], run_at: "document_idle" }];
    await fs.writeFile(manifestPath, JSON.stringify(manifest));
    await fs.mkdir(native, { recursive: true });
    await fs.writeFile(path.join(native, host + ".json"), JSON.stringify({
      name: host, description: host, path: worker, type: "stdio", allowed_origins: [`chrome-extension://${id}/`],
    }));
    await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
    browser = await chromium.launchPersistentContext(profile, {
      executablePath: process.env.CHROME_PATH,
      channel: "chromium",
      headless: true,
      args: [`--disable-extensions-except=${extension}`, `--load-extension=${extension}`, "--disable-background-networking"],
    });
    const page = await browser.newPage();
    const offPageNetwork = [];
    page.on("request", request => {
      if (!request.url().startsWith("http://127.0.0.1:")) offPageNetwork.push(request.url());
    });
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    const service = browser.serviceWorkers()[0] || await browser.waitForEvent("serviceworker");
    const state = () => service.evaluate(async () => {
      const [tab] = await chrome.tabs.query({ url: "http://127.0.0.1/*" });
      const result = await chrome.tabs.sendMessage(tab.id, { type: "state" });
      return { ...result, badge: await chrome.action.getBadgeText({ tabId: tab.id }) };
    });
    const marked = name => page.evaluate(name => [...(CSS.highlights.get(name) || [])].map(range => range.toString()).join(" "), name);
    const until = async (test, label, timeout = 20_000) => {
      const end = Date.now() + timeout;
      for (let last; ; await new Promise(resolve => setTimeout(resolve, 250))) {
        last = await state().catch(error => ({ error: String(error) }));
        if (test(last)) return last;
        if (Date.now() > end) throw new Error(`${label}: ${JSON.stringify(last)}`);
      }
    };

    let current = await until(s => s.passages >= 1 && s.scannedImages >= 1, "AI passage and image scan");
    const underlined = await marked("topframe-ai");
    assert.match(underlined, /rapidly evolving digital landscape/);
    assert.doesNotMatch(underlined, /Ishmael/);
    assert.equal(current.badge, String(current.passages + current.images));
    assert.ok(requests.includes("/fixture.jpg"));
    assert.deepEqual(offPageNetwork, []);
    const outline = await page.evaluate(() => {
      const image = document.querySelector("img");
      const had = image.hasAttribute("data-topframe-ai");
      image.setAttribute("data-topframe-ai", "likely_ai");
      const style = getComputedStyle(image);
      const value = [style.outlineStyle, style.outlineColor, style.outlineWidth];
      if (!had) image.removeAttribute("data-topframe-ai");
      return value;
    });
    assert.deepEqual(outline, ["solid", "rgb(229, 57, 53)", "2px"]);
    console.log(`Chrome: AI passage underlined, human passage left alone, image scanned (${current.images} flagged), badge ${current.badge}.`);

    await page.hover("#machine");
    assert.ok(await page.locator("[data-topframe-detect]").count() >= 1);
    assert.match(await page.locator("[data-topframe-detect]").first().getAttribute("aria-label"), /Likely AI/);
    console.log("Hovering a marked passage shows its verdict.");

    await service.evaluate(() => chrome.storage.local.set({ style: "highlight" }));
    await page.waitForFunction(() => CSS.highlights.has("topframe-ai-mark") && !CSS.highlights.has("topframe-ai"));
    await service.evaluate(() => chrome.storage.local.set({ paused: true }));
    current = await until(s => s.passages === 0 && s.images === 0 && s.badge === "", "pause clears marks");
    assert.equal(await marked("topframe-ai-mark"), "");
    await service.evaluate(() => chrome.storage.local.set({ paused: false, style: "underline" }));
    await until(s => s.passages >= 1, "resume restores marks");
    assert.match(await marked("topframe-ai"), /rapidly evolving/);
    console.log("Style switch, pause and resume refreshed the marks.");

    const popup = await browser.newPage();
    await popup.goto(`chrome-extension://${id}/popup.html`);
    await popup.locator("#status").waitFor();
    await popup.screenshot({ path: path.join(folder, "popup.png") });
    if (process.env.SMOKE_SHOTS) {
      await page.screenshot({ path: path.join(process.env.SMOKE_SHOTS, "page.png") });
      await popup.screenshot({ path: path.join(process.env.SMOKE_SHOTS, "popup.png") });
    }
  } finally {
    await browser?.close();
    server.close();
    await fs.rm(folder, { recursive: true, force: true });
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
