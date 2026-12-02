// UIUX-01 定位 404/401 具体资源 URL
import { launch, BASE, STORAGE_PATH, DEFAULT_PROJECT_ID, preflight } from "./lib.mjs";
const T = DEFAULT_PROJECT_ID;
await preflight({ needStorage: STORAGE_PATH });
const STORAGE = STORAGE_PATH;
const browser = await launch();
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "zh-CN", storageState: STORAGE });
const page = await ctx.newPage();
const bad = [];
page.on("response", (r) => { const s = r.status(); if (s >= 400) bad.push(`${s} ${r.request().method()} ${r.url().replace(BASE, "")}`); });
for (const p of [`/project/command-center?project_id=${T}`, `/project/requirements?project_id=${T}`, `/project/discovery?project_id=${T}`, "/personal"]) {
  bad.push("--- " + p.slice(0, 40));
  await page.goto(BASE + p, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(2500);
}
console.log(bad.join("\n"));
await browser.close();
