// WP-UIUX-01-R1-0 正式复测驱动（RUN_ID: uixr10-1796018050497-jrtery）
// 复用原审计 lib.mjs（pageDiagnostics/ctxOptions/launch）保证测量口径一致；
// 新增 offenderScan（溢出元素定位）与 40x 响应捕获（RUNTIME-02）。
// 凭据经 UIUX_R10_CREDS 指向的本地文件注入（不入仓）；截图/证据输出到本 r1-0 目录。
import {
  launch,
  ctxOptions,
  attachDiagnostics,
  pageDiagnostics
} from "file:///C:/projects/ai-pm/docs/audit/uiux-2026-11-30/evidence/scripts/lib.mjs";
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";

const CREDS_PATH = process.env.UIUX_R10_CREDS ?? "C:/projects/ai-pm-uiux-r1-0-audit-env/.env.audit-r10";
const CREDS = Object.fromEntries(readFileSync(CREDS_PATH, "utf8").trim().split("\n").map(l => l.split("=")));
const BASE = process.env.UIUX_BASE_URL ?? "http://127.0.0.1:8093";
const PID = process.env.UIUX_PROJECT_ID ?? "e66bea60-ca25-4a15-b16d-1b6e1b4b2d2c";
const RUN_ID = "uixr10-1796018050497-jrtery";
const OUT = "C:/projects/ai-pm/docs/audit/uiux-2026-11-30/r1-0/evidence";
const SHOTS = OUT + "/shots-" + RUN_ID;
const STATE = "C:/projects/ai-pm-uiux-r1-0-audit-env/scripts";
mkdirSync(SHOTS, { recursive: true });

const results = {};

/** 溢出元素定位：主滚动容器内右缘超出 clientWidth 的去重元素（top 8） */
async function offenderScan(page) {
  return page
    .evaluate(() => {
      const main = document.querySelector(".workspace-main-scroll");
      if (!main) return [];
      const mcw = main.clientWidth;
      const seen = new Map();
      for (const el of main.querySelectorAll("*")) {
        const r = el.getBoundingClientRect();
        if (r.width > 0 && r.right > mcw + 1) {
          const key = el.tagName + "." + String(el.className).split(" ")[0];
          const cur = seen.get(key);
          if (!cur || r.right > cur.right)
            seen.set(key, {
              sel: key,
              right: Math.round(r.right),
              width: Math.round(r.width),
              text: (el.textContent || "").trim().slice(0, 40)
            });
        }
      }
      return Array.from(seen.values()).sort((a, b) => b.right - a.right).slice(0, 8);
    })
    .catch(() => []);
}

/** 打开页面 → 原口径诊断 + 溢出元素 + 截图 */
async function measure(ctx, url, tag, vp, zoom, shot, waitMs) {
  const page = await ctx.newPage();
  attachDiagnostics(page);
  const reqHosts = new Set();
  page.on("response", r => {
    try { reqHosts.add(new URL(r.url()).host); } catch {}
  });
  await page.goto(BASE + url, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(waitMs ?? 2500);
  const diag = await pageDiagnostics(page, url);
  diag.offenders = await offenderScan(page);
  diag.requestHosts = Array.from(reqHosts).sort();
  diag.tag = tag;
  diag.runId = RUN_ID;
  diag.gitSha = "7fc02cc795ba1be1f4ba6cee9e7f1f956e709a44";
  diag.pmApiImage = "sha256:fed5dc5e927174e29623545a5f4b09d3fc003bf5752cade909aef7d3ee748d04";
  diag.webImage = "sha256:6fb05f25e09020e8d8f4944185710b85ebcf1e44fdd00e2abd2a7833aeaee9a3";
  diag.viewport = vp;
  diag.zoom = zoom ?? 1;
  diag.role = ctx.__uixr10role ?? "unknown";
  if (shot) await page.screenshot({ path: SHOTS + "/" + shot + ".png" });
  await page.close();
  console.log(tag, "main=" + diag.mainScrollW + "/" + diag.mainClientW, "overflow=" + diag.mainOverflowX, "cols=" + diag.shellCols);
  return diag;
}

async function login(role) {
  const key = role === "admin" ? "UIUX_AUDIT" : "UIUX_MEMBER";
  const browser = await launch();
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "zh-CN" });
  const page = await ctx.newPage();
  attachDiagnostics(page);
  const httpErrors = [];
  page.on("response", r => {
    if (r.status() >= 400) httpErrors.push({ status: r.status(), url: r.url().replace(BASE, "") });
  });
  await page.goto(BASE + "/auth/login", { waitUntil: "load", timeout: 45000 });
  await page.waitForSelector("#auth-login-account", { timeout: 20000 });
  await page.fill("#auth-login-account", CREDS[key + "_USERNAME"]);
  await page.fill("#auth-login-password", CREDS[key + "_PASSWORD"]);
  await page.click('form button[type="submit"]');
  await page.waitForURL(u => !String(u).includes("/auth/login"), { timeout: 30000 });
  await page.waitForTimeout(8000);
  const landing = page.url();
  await page.screenshot({ path: SHOTS + "/" + RUN_ID + "-" + role + "-landing-1440x900.png" });
  await ctx.storageState({ path: STATE + "/storage-" + role + ".json" });
  const landingDiag = await pageDiagnostics(page, landing);
  await browser.close();
  return { landing, httpErrors, consoleErrors: landingDiag.errors, title: landingDiag.title };
}

/** 建「已登录」上下文（按角色加载 storage） */
async function roleContext(role, vp, zoom) {
  const browser = await launch();
  const opts = { ...(zoom ? ctxOptions(vp, zoom) : { viewport: vp }), locale: "zh-CN", storageState: STATE + "/storage-" + role + ".json" };
  const ctx = await browser.newContext(opts);
  ctx.__uixr10role = role;
  ctx.__browser = browser;
  return ctx;
}

async function closeCtx(ctx) {
  await ctx.__browser.close();
}

// ───────────────────────────────────────────────────────────────
async function main() {
  // ① 登录时序（RUNTIME-02）
  results.runtime02 = { admin: await login("admin"), member: await login("member") };
  console.log("runtime02 done");

  // ② 壳四栏矩阵（LAY-00 现状 + LAY-01 观测刷新）：/personal × 4 视口
  results.shellMatrix = {};
  for (const vp of [{ width: 1920, height: 1080 }, { width: 1440, height: 900 }, { width: 1280, height: 800 }, { width: 1024, height: 768 }]) {
    const ctx = await roleContext("admin", vp);
    results.shellMatrix[vp.width + "x" + vp.height] = await measure(ctx, "/personal", "shell-personal", vp.width + "x" + vp.height, 1, RUN_ID + "-shell-personal-" + vp.width + "x" + vp.height + ".png");
    await closeCtx(ctx);
  }
  console.log("shellMatrix done");

  // ③ LAY-11：个人设置四页 @1440
  results.lay11 = {};
  {
    const ctx = await roleContext("admin", { width: 1440, height: 900 });
    for (const p of ["profile", "security", "preferences", "notifications"]) {
      results.lay11[p] = await measure(ctx, "/settings/personal/" + p, "lay11-" + p, "1440x900", 1, RUN_ID + "-lay11-settings-" + p + "-1440x900.png");
    }
    await closeCtx(ctx);
  }
  console.log("lay11 done");

  // ④ LAY-12：七业务页 @1440
  const lay12Routes = {
    "tasks-backlog": "/project/tasks/backlog?project_id=" + PID,
    "tasks-readiness": "/project/tasks/readiness?project_id=" + PID,
    "command-center": "/project/command-center?project_id=" + PID,
    "visualizations": "/project/visualizations?project_id=" + PID,
    "discovery": "/project/discovery?project_id=" + PID,
    "tasks-relationships": "/project/tasks/relationships?project_id=" + PID,
    "tasks-planning-graph": "/project/tasks/planning/graph?project_id=" + PID
  };
  results.lay12 = {};
  {
    const ctx = await roleContext("admin", { width: 1440, height: 900 });
    for (const [k, u] of Object.entries(lay12Routes)) {
      results.lay12[k] = await measure(ctx, u, "lay12-" + k, "1440x900", 1, RUN_ID + "-lay12-" + k + "-1440x900.png");
    }
    await closeCtx(ctx);
  }
  console.log("lay12 done");

  // ⑤ 缩放仿真（原 zoom.mjs 口径）：7 页 × 125%/150%
  const zoomRoutes = {
    "dashboard": "/dashboard",
    "command-center": "/project/command-center?project_id=" + PID,
    "requirements": "/project/requirements?project_id=" + PID,
    "tasks-backlog": "/project/tasks/backlog?project_id=" + PID,
    "review-center": "/project/review-center?project_id=" + PID,
    "projects": "/projects",
    "team-members": "/settings/team/members"
  };
  results.zoom = {};
  for (const [k, u] of Object.entries(zoomRoutes)) {
    results.zoom[k] = {};
    for (const z of [1.25, 1.5]) {
      const ctx = await roleContext("admin", { width: 1440, height: 900 }, z);
      results.zoom[k][z] = await measure(ctx, u, "zoom-" + k + "-" + z, "1440x900@" + z, z, RUN_ID + "-zoom-" + k + "-" + z + ".png");
      await closeCtx(ctx);
    }
  }
  console.log("zoom done");

  // ⑥ member 视角（RUNTIME-03/04）
  results.member = {};
  {
    const ctx = await roleContext("member", { width: 1440, height: 900 });
    const page = await ctx.newPage();
    attachDiagnostics(page);
    const grab = async (url, tag, shot) => {
      await page.goto(BASE + url, { waitUntil: "load", timeout: 45000 });
      await page.waitForTimeout(2500);
      const text = await page.evaluate(() => document.body.innerText.slice(0, 400));
      const diag = await pageDiagnostics(page, url);
      await page.screenshot({ path: SHOTS + "/" + shot + ".png" });
      results.member[tag] = { url, text: text.replace(/\n+/g, "|").slice(0, 300), errors: diag.errors, shot };
      console.log("member", tag, JSON.stringify(text.replace(/\n+/g, "|").slice(0, 120)));
    };
    await grab("/projects", "projects-empty", RUN_ID + "-member-projects-empty-1440x900.png");
    await grab("/project/command-center?project_id=" + PID, "project-inaccessible", RUN_ID + "-member-project-inaccessible-1440x900.png");
    await grab("/admin/settings", "admin-settings", RUN_ID + "-member-admin-settings-1440x900.png");
    const nav = await page.evaluate(() => {
      const n = document.querySelector("nav, [class*='sidenav'], [class*='side-nav']");
      return n ? n.innerText.slice(0, 500) : "nav not found";
    });
    results.member.sidebar = nav.replace(/\n+/g, "|");
    await closeCtx(ctx);
  }
  console.log("member done");

  writeFileSync(OUT + "/retest-evidence.json", JSON.stringify({ runId: RUN_ID, generatedAt: new Date().toISOString(), ...results }, null, 1));
  console.log("WROTE", OUT + "/retest-evidence.json");
}

main().catch(e => { console.error("FATAL", e); process.exit(1); });
