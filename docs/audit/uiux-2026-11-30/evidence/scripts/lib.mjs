// UIUX-01 审计驱动 · 公共库（R1-FIX1/FIX2 可移植版）
// - 路径自定位：基于 import.meta.url 推导仓库根，不依赖审计者本机用户目录
// - 服务/目录/凭据全部环境变量注入；密码不落仓（FIX1）
// - 截图默认输出系统临时目录的运行实例子目录，不触碰仓内原始证据（FIX2-03）
// - 凭据变量：UIUX_AUDIT_USERNAME / UIUX_AUDIT_PASSWORD / UIUX_MEMBER_USERNAME / UIUX_MEMBER_PASSWORD
import { createRequire } from "node:module";
import { existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { randomBytes } from "node:crypto";

const __dirname = dirname(fileURLToPath(import.meta.url));

// scripts 位于 <repo>/docs/audit/uiux-2026-11-30/evidence/scripts → 仓库根为其上 5 级
export const REPO_ROOT =
  process.env.UIUX_REPO_ROOT ?? resolve(__dirname, "../../../../..");
const FE_PKG = join(REPO_ROOT, "ai-frontend", "package.json");

/** 服务地址（默认本机 full-dev 前端） */
export const BASE = process.env.UIUX_BASE_URL ?? "http://127.0.0.1:8092";
/** 截图输出目录（R1-FIX2-03：默认 = 系统临时目录下按运行实例隔离的子目录，
 *  绝不默认写入 docs/audit 下的原始证据目录；显式设置 UIUX_SHOTS_DIR 时用用户目录。
 *  UIUX_RUN_ID 可固定运行实例 id 以便复现。） */
// R1-FIX3-02：毫秒精度 + 随机后缀，保证同一秒内多次运行不冲突；显式 UIUX_RUN_ID 优先
export const RUN_ID =
  process.env.UIUX_RUN_ID ??
  `${new Date().toISOString().replace(/[:.]/g, "-")}-${randomBytes(3).toString("hex")}`;
export const SHOTS = process.env.UIUX_SHOTS_DIR
  ?? join(tmpdir(), "uiux-audit-shots", RUN_ID);
/** storage state 目录（默认系统临时目录，不污染仓库） */
export const STATE_DIR =
  process.env.UIUX_STATE_DIR ?? join(tmpdir(), "uiux-audit-state");
export const STORAGE_PATH = join(STATE_DIR, "storage.json");
export const MEMBER_STORAGE_PATH = join(STATE_DIR, "storage-member.json");
/** 数据采样用项目 id（TASKFLOW；环境可覆盖） */
export const DEFAULT_PROJECT_ID =
  process.env.UIUX_PROJECT_ID ?? "74a545ea-379c-4c97-bd0e-0e5dc7c8bb02";

/** 读取必需环境变量（缺失即退出；用于密码类，杜绝硬编码） */
export function requireEnv(name) {
  const v = process.env[name];
  if (!v) {
    console.error(
      `[preflight] missing env ${name}. Inject it from your local secret store (never commit credentials).`
    );
    process.exit(1);
  }
  return v;
}

/**
 * 启动前检查：依赖（ai-frontend/package.json + playwright-core）、服务健康、storage state。
 * needStorage 传期望存在的 storage 文件路径（如 STORAGE_PATH）。
 */
export async function preflight({ needStorage } = {}) {
  const problems = [];
  if (!existsSync(FE_PKG)) {
    problems.push(
      `ai-frontend/package.json not found under REPO_ROOT=${REPO_ROOT} (set UIUX_REPO_ROOT)`
    );
  } else {
    // R1-FIX2-02：显式检查 playwright-core 可解析（原实现延迟到 launch 才失败）
    try {
      const pwPath = createRequire(FE_PKG).resolve("playwright-core");
      console.log(`[preflight] playwright-core: ${pwPath}`);
    } catch {
      problems.push(
        `playwright-core is not resolvable from ${FE_PKG}. ` +
          "Fix: run inside the repository checkout and install deps " +
          "(cd ai-frontend && pnpm install), or point UIUX_REPO_ROOT at a checkout " +
          "that has ai-frontend/node_modules/playwright-core installed. " +
          "Note: playwright-core does NOT bundle a browser - a local Microsoft Edge " +
          "(channel=msedge) must be installed separately."
      );
    }
  }
  if (problems.length) {
    console.error("[preflight] " + problems.join("; "));
    process.exit(1);
  }
  const health = await fetch(BASE + "/", { signal: AbortSignal.timeout(5000) })
    .then((r) => `HTTP ${r.status}`)
    .catch((e) => `UNREACHABLE: ${String(e).slice(0, 80)}`);
  console.log(
    `[preflight] BASE=${BASE} -> ${health}; SHOTS=${SHOTS}; STATE_DIR=${STATE_DIR}`
  );
  if (String(health).includes("UNREACHABLE")) process.exit(1);
  mkdirSync(STATE_DIR, { recursive: true });
  if (needStorage && !existsSync(needStorage)) {
    console.error(
      `[preflight] storage state missing: ${needStorage}. Run login.mjs (or member-probe.mjs) first.`
    );
    process.exit(1);
  }
}

export async function launch() {
  const require = createRequire(FE_PKG);
  const { chromium } = require("playwright-core");
  return chromium.launch({
    channel: "msedge",
    headless: true,
    args: ["--force-color-profile=srgb"]
  });
}

export function ctxOptions(viewport = { width: 1440, height: 900 }, zoom = 1) {
  // 浏览器缩放仿真：布局视口 = 物理/zoom，DPR = zoom（等效 Chrome Ctrl+ 缩放）
  return {
    viewport: {
      width: Math.round(viewport.width / zoom),
      height: Math.round(viewport.height / zoom)
    },
    deviceScaleFactor: zoom,
    locale: "zh-CN"
  };
}

export async function ensureShots() {
  mkdirSync(SHOTS, { recursive: true });
}

export function attachDiagnostics(page) {
  const errors = [];
  page.on("console", (msg) => {
    if (msg.type() === "error") {
      errors.push({ kind: "console", text: msg.text().slice(0, 300) });
    }
  });
  page.on("pageerror", (err) => {
    errors.push({ kind: "pageerror", text: String(err).slice(0, 300) });
  });
  page.__diagErrors = errors;
}

export async function pageDiagnostics(page, url) {
  const metrics = await page
    .evaluate(() => {
      const de = document.documentElement;
      const main = document.querySelector(".workspace-main-scroll");
      const grid = document.querySelector(".workspace-shell");
      return {
        docScrollW: de.scrollWidth,
        docClientW: de.clientWidth,
        docOverflowX: de.scrollWidth > de.clientWidth,
        mainScrollW: main ? main.scrollWidth : null,
        mainClientW: main ? main.clientWidth : null,
        mainOverflowX: main ? main.scrollWidth > main.clientWidth + 1 : null,
        shellCols: grid ? getComputedStyle(grid).gridTemplateColumns : null,
        title: document.title,
        lang: de.lang,
        h1s: Array.from(document.querySelectorAll("h1")).length,
        skipLink: !!document.querySelector(
          'a[href="#main"], a[href="#content"], [class*="skip"]'
        )
      };
    })
    .catch((e) => ({ error: String(e).slice(0, 200) }));
  return { url, ...metrics, errors: page.__diagErrors || [] };
}
