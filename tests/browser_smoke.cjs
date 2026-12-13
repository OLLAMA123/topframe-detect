const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs/promises");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_PATH || "playwright");

const host = "io.github.ollama123.topframe_detect";
const article = [
  "I stepped outside after breakfast and found the back gate swinging in the wind.",
  "The little brass latch had finally given up after years of getting stuck in the rain.",
  "I took it off with a screwdriver that was too small and walked to the hardware shop on the corner.",
  "The person at the counter found a matching one in a dusty cardboard box under the till.",
  "When I got home the neighbor's dog was waiting for me on the front step, as if he had been elected to supervise.",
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
      res.end(`<!doctype html><main><p>${article}</p><img width="300" src="/fixture.jpg"></main>`);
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
    manifest.content_scripts = [{ matches: [match], js: ["content.js"], run_at: "document_idle" }];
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
    await page.waitForFunction(() => document.querySelectorAll("[data-topframe-detect]").length >= 2, null, { timeout: 15_000 });
    const badges = await page.locator("[data-topframe-detect]").count();
    assert.equal(badges, 2);
    for (const badge of await page.locator("[data-topframe-detect]").all()) {
      assert.match(await badge.getAttribute("aria-label"), /Likely AI|Low AI signal|Uncertain|AI declared/);
    }
    assert.ok(requests.includes("/fixture.jpg"));
    assert.deepEqual(offPageNetwork, []);
    console.log("Chrome: text and image verdict badges arrived through the real native model worker.");
    const service = browser.serviceWorkers()[0];
    assert.ok(service);
    await service.evaluate(() => chrome.storage.local.set({ paused: true }));
    await page.waitForFunction(() => document.querySelectorAll("[data-topframe-detect]").length === 0, null, { timeout: 8000 });
    await service.evaluate(() => chrome.storage.local.set({ paused: false }));
    await page.waitForFunction(() => document.querySelectorAll("[data-topframe-detect]").length === 2, null, { timeout: 10_000 });
    await service.evaluate(() => chrome.storage.local.set({ imageEnabled: false }));
    await page.waitForFunction(() => document.querySelectorAll("[data-topframe-detect]").length === 1, null, { timeout: 8000 });
    await service.evaluate(() => chrome.storage.local.set({ imageEnabled: true }));
    await page.waitForFunction(() => document.querySelectorAll("[data-topframe-detect]").length === 2, null, { timeout: 10_000 });
    console.log("Browser pause/resume and image enable/disable refreshed overlays.");
    const popup = await browser.newPage();
    await popup.goto(`chrome-extension://${id}/popup.html`);
    await popup.locator("#status").waitFor();
    await popup.screenshot({ path: path.join(folder, "popup.png") });
  } finally {
    await browser?.close();
    server.close();
    await fs.rm(folder, { recursive: true, force: true });
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
