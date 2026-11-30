// UIUX-01 member 视角探针：member 账号（团队 member、无项目成员、非管理员）
// R1-FIX1/FIX2：凭据经 UIUX_MEMBER_USERNAME / UIUX_MEMBER_PASSWORD 环境变量注入，不落仓。
import { launch, BASE, SHOTS, MEMBER_STORAGE_PATH, STATE_DIR, DEFAULT_PROJECT_ID, attachDiagnostics, pageDiagnostics, preflight, requireEnv, ensureShots } from "./lib.mjs";
import { mkdirSync } from "node:fs";
const T = DEFAULT_PROJECT_ID;
const MEMBER_USERNAME = process.env.UIUX_MEMBER_USERNAME ?? "uixmember";
const MEMBER_PASSWORD = requireEnv("UIUX_MEMBER_PASSWORD");
await preflight();
await ensureShots();
mkdirSync(STATE_DIR, { recursive: true });
const browser = await launch();
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "zh-CN" });
const page = await ctx.newPage();
attachDiagnostics(page);

// 登录
await page.goto(BASE + "/auth/login", { waitUntil: "load", timeout: 45000 });
await page.waitForSelector("#auth-login-account", { timeout: 20000 });
await page.fill("#auth-login-account", MEMBER_USERNAME);
await page.fill("#auth-login-password", MEMBER_PASSWORD);
await page.click('form button[type="submit"]');
await page.waitForURL((u) => !String(u).includes("/auth/login"), { timeout: 30000 });
await page.waitForTimeout(3000);
console.log("member landed:", page.url());

// 1) /projects 空态（有团队无项目成员）
await page.goto(BASE + "/projects", { waitUntil: "load", timeout: 45000 });
await page.waitForTimeout(2000);
await page.screenshot({ path: SHOTS + "/member-projects-empty-1440x900.png" });

// 2) 项目深链不可访问态
await page.goto(BASE + `/project/command-center?project_id=${T}`, { waitUntil: "load", timeout: 45000 });
await page.waitForTimeout(2200);
await page.screenshot({ path: SHOTS + "/member-project-inaccessible-1440x900.png" });
const inaccessibleText = await page.evaluate(() => document.body.innerText.slice(0, 300));

// 3) 管理组可见性（IA-03 实证）
await page.goto(BASE + "/admin/settings", { waitUntil: "load", timeout: 45000 });
await page.waitForTimeout(2200);
await page.screenshot({ path: SHOTS + "/member-admin-settings-1440x900.png" });
const adminText = await page.evaluate(() => document.body.innerText.slice(0, 300));

// 4) 团队设置（member 视角）
await page.goto(BASE + "/settings/team/members", { waitUntil: "load", timeout: 45000 });
await page.waitForTimeout(2200);
await page.screenshot({ path: SHOTS + "/member-team-members-1440x900.png" });
const memberTeamText = await page.evaluate(() => document.body.innerText.slice(0, 300));

// 侧栏管理组文本
const navText = await page.evaluate(() => {
  const nav = document.querySelector("nav, [class*='sidenav'], [class*='side-nav']");
  return nav ? nav.innerText.slice(0, 500) : "nav not found";
});
console.log("--- inaccessible:", inaccessibleText.replace(/\n/g, "|").slice(0, 200));
console.log("--- admin:", adminText.replace(/\n/g, "|").slice(0, 200));
console.log("--- team members:", memberTeamText.replace(/\n/g, "|").slice(0, 200));
console.log("--- sidebar:", navText.replace(/\n/g, "|").slice(0, 400));
await ctx.storageState({ path: MEMBER_STORAGE_PATH });
await browser.close();
console.log("MEMBER PROBE DONE");
