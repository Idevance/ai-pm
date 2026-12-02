// UIUX-01 交互态截图：抽屉/弹窗/⌘K/浅色主题/侧栏折叠/加载态/空态/错误态
import { launch, BASE, SHOTS, STORAGE_PATH, DEFAULT_PROJECT_ID, ensureShots, attachDiagnostics, preflight } from "./lib.mjs";

const T = DEFAULT_PROJECT_ID;
await preflight({ needStorage: STORAGE_PATH });
const STORAGE = STORAGE_PATH;
const browser = await launch();
await ensureShots();

async function withPage(name, fn) {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "zh-CN", storageState: STORAGE });
  const page = await ctx.newPage();
  attachDiagnostics(page);
  try { await fn(page); console.log("ok:", name); } catch (e) { console.log("FAIL:", name, String(e).slice(0, 160)); }
  await ctx.close();
}

// 1) 加载态：命令中心 early frame
await withPage("loading-command-center", async (page) => {
  await page.goto(BASE + `/project/command-center?project_id=${T}`, { waitUntil: "commit", timeout: 45000 });
  await page.waitForTimeout(400);
  await page.screenshot({ path: SHOTS + "/loading-command-center-1440x900.png" });
  await page.waitForTimeout(2500);
});
await withPage("loading-projects", async (page) => {
  await page.goto(BASE + "/projects", { waitUntil: "commit", timeout: 45000 });
  await page.waitForTimeout(350);
  await page.screenshot({ path: SHOTS + "/loading-projects-1440x900.png" });
});

// 2) 评审中心：非模态抽屉（点击首条队列项 .review-item）
await withPage("drawer-review-detail", async (page) => {
  await page.goto(BASE + `/project/review-center?project_id=${T}`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(2500);
  const row = page.locator(".review-item").first();
  await row.click({ timeout: 8000 });
  await page.waitForTimeout(1200);
  const drawerVisible = await page.evaluate(() => !!document.querySelector("[class*='review-detail'], [class*='drawer']"));
  console.log("  drawer visible:", drawerVisible);
  await page.screenshot({ path: SHOTS + "/drawer-review-detail-1440x900.png" });
  // Escape 关闭验证
  await page.keyboard.press("Escape");
  await page.waitForTimeout(600);
});

// 3) 看板新建弹层（?create=1 深链）
await withPage("dialog-backlog-create", async (page) => {
  await page.goto(BASE + `/project/tasks/backlog?project_id=${T}&create=1`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(2200);
  const dlg = page.locator('[role="dialog"], [class*="dialog"]');
  if (await dlg.count()) { await page.screenshot({ path: SHOTS + "/dialog-backlog-create-1440x900.png" }); }
  else { console.log("no dialog opened via ?create=1"); }
});

// 4) ⌘K 搜索面板
await withPage("palette-search", async (page) => {
  await page.goto(BASE + `/dashboard`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(1500);
  await page.keyboard.press("ControlOrMeta+k");
  await page.waitForTimeout(800);
  await page.screenshot({ path: SHOTS + "/palette-search-1440x900.png" });
});

// 5) 浅色主题
await withPage("theme-light-dashboard", async (page) => {
  await page.addInitScript(() => localStorage.setItem("aipm.theme", "light"));
  await page.goto(BASE + `/dashboard`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(1800);
  const theme = await page.evaluate(() => document.documentElement.dataset.theme);
  console.log("  theme =", theme);
  await page.screenshot({ path: SHOTS + "/theme-light-dashboard-1440x900.png" });
});

// 6) 侧栏折叠态
await withPage("sidebar-collapsed", async (page) => {
  await page.goto(BASE + `/dashboard`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(1500);
  const btn = page.locator('button.shell-sidenav__control-button').first();
  await btn.click({ timeout: 6000 });
  await page.waitForTimeout(900);
  const cols = await page.evaluate(() => getComputedStyle(document.querySelector(".workspace-shell")).gridTemplateColumns);
  console.log("  collapsed cols:", cols);
  await page.screenshot({ path: SHOTS + "/sidebar-collapsed-1440x900.png" });
});

// 7) 空态：产品页（无产品数据）
await withPage("empty-products", async (page) => {
  await page.goto(BASE + `/project/products?project_id=${T}`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(2000);
  await page.screenshot({ path: SHOTS + "/empty-products-1440x900.png" });
});

// 8) 错误态：无效需求 ID 深链
await withPage("error-invalid-requirement", async (page) => {
  await page.goto(BASE + `/project/requirements/00000000-0000-0000-0000-000000000000?project_id=${T}`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(2200);
  await page.screenshot({ path: SHOTS + "/error-invalid-requirement-1440x900.png" });
});

// 9) 专注模式（顶栏按钮）
await withPage("focus-mode", async (page) => {
  await page.goto(BASE + `/dashboard`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(1500);
  const fb = page.locator('[aria-label*="专注"], [title*="专注"], [class*="focus"]').first();
  await fb.click({ timeout: 5000 });
  await page.waitForTimeout(800);
  const attrs = await page.evaluate(() => document.querySelector(".workspace-shell").getAttribute("data-focus"));
  console.log("  data-focus =", attrs);
  await page.screenshot({ path: SHOTS + "/focus-mode-1440x900.png" });
});

// 10) 项目切换器菜单
await withPage("switcher-project-menu", async (page) => {
  await page.goto(BASE + `/dashboard`, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(1500);
  const sw = page.locator("button.ps-trigger").first();
  await sw.click({ timeout: 6000 });
  await page.waitForTimeout(900);
  await page.screenshot({ path: SHOTS + "/switcher-project-menu-1440x900.png" });
});

await browser.close();
console.log("INTERACTIONS DONE");
