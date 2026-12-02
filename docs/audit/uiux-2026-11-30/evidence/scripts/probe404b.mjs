// UIUX-01 判定 404 根因：项目列表可见性 vs 路由缺失
import { launch, BASE, STORAGE_PATH, DEFAULT_PROJECT_ID, preflight } from "./lib.mjs";
const T = DEFAULT_PROJECT_ID;
await preflight({ needStorage: STORAGE_PATH });
const STORAGE = STORAGE_PATH;
const browser = await launch();
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "zh-CN", storageState: STORAGE });
const page = await ctx.newPage();
const results = [];
page.on("response", async (r) => {
  const u = r.url();
  if (u.includes("/api/v1/pm/") && (r.status() >= 400 || u.includes("/v1/pm/me") || u.includes("/v1/pm/projects?") || u.endsWith("/v1/pm/projects") || u.includes("/projects/"))) {
    let body = "";
    try { body = (await r.text()).slice(0, 200); } catch {}
    results.push(`${r.status()} ${r.request().method()} ${u.replace(BASE, "")} :: ${body}`);
  }
});
await page.goto(BASE + "/projects", { waitUntil: "load", timeout: 45000 });
await page.waitForTimeout(2500);
const listed = await page.evaluate(() => document.body.innerText.slice(0, 600));
await page.goto(BASE + `/project/requirements?project_id=${T}`, { waitUntil: "load", timeout: 45000 });
await page.waitForTimeout(2000);
const reqPage = await page.evaluate(() => document.body.innerText.slice(0, 400));
console.log(results.join("\n"));
console.log("--- /projects 页文本 ---");
console.log(listed);
console.log("--- requirements 页文本 ---");
console.log(reqPage);
await browser.close();
