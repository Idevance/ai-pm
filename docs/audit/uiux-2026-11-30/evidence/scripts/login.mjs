// UIUX-01 step1：登录 + 登录页截图（默认/错误态）+ 存储 storage state
// R1-FIX1/FIX2：凭据经环境变量注入（UIUX_AUDIT_USERNAME / UIUX_AUDIT_PASSWORD），不落仓。
import {
  launch,
  BASE,
  SHOTS,
  STORAGE_PATH,
  STATE_DIR,
  ensureShots,
  attachDiagnostics,
  pageDiagnostics,
  preflight,
  requireEnv
} from "./lib.mjs";
import { mkdirSync } from "node:fs";

const USERNAME = process.env.UIUX_AUDIT_USERNAME ?? "uixaudit";
const PASSWORD = requireEnv("UIUX_AUDIT_PASSWORD");

await preflight();
await ensureShots();
mkdirSync(STATE_DIR, { recursive: true });

const browser = await launch();
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "zh-CN" });
const page = await ctx.newPage();
attachDiagnostics(page);

// 1) 登录页默认态
await page.goto(BASE + "/auth/login", { waitUntil: "load", timeout: 45000 });
await page.waitForSelector("#auth-login-account", { timeout: 20000 });
await page.waitForTimeout(2500);
await page.screenshot({ path: SHOTS + "/auth-login-default-1440x900.png" });

// 2) 错误态：故意错误口令（非真实凭据，仅验证错误呈现）
await page.fill("#auth-login-account", USERNAME);
await page.fill("#auth-login-password", "WrongPassword!123");
await page.click('form button[type="submit"]');
await page.waitForTimeout(2500);
await page.screenshot({ path: SHOTS + "/auth-login-error-1440x900.png" });
const errText = await page.evaluate(() => {
  const alerts = Array.from(document.querySelectorAll('[role="alert"], [class*="error"], [class*="alert"]'));
  return alerts.map(a => (a.textContent || "").trim()).filter(Boolean).slice(0, 3);
});
console.log("error text:", JSON.stringify(errText));

// 3) 正确口令登录（来自环境变量）
await page.fill("#auth-login-password", PASSWORD);
await page.click('form button[type="submit"]');
await page.waitForURL((u) => !String(u).includes("/auth/login"), { timeout: 30000 });
await page.waitForTimeout(3500);
console.log("landed:", page.url());
await page.screenshot({ path: SHOTS + "/landing-after-login-1440x900.png" });

// 4) 保存会话
await ctx.storageState({ path: STORAGE_PATH });
const diag = await pageDiagnostics(page, page.url());
console.log("DIAG:", JSON.stringify(diag));
await browser.close();
