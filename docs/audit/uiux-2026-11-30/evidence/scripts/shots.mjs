// UIUX-01 step2：全页面截图 + 诊断采集（真实后端 8092）
import { writeFileSync } from "node:fs";
import { launch, BASE, SHOTS, STORAGE_PATH, STATE_DIR, DEFAULT_PROJECT_ID, ensureShots, attachDiagnostics, pageDiagnostics, preflight } from "./lib.mjs";

const T = DEFAULT_PROJECT_ID;
await preflight({ needStorage: STORAGE_PATH });
const STORAGE = STORAGE_PATH;

const PAGES = [
  // key, path, 视口子集(all|resp|zoom|one), 备注
  ["personal", "/personal", "all"],
  ["dashboard", "/dashboard", "all"],
  ["projects", "/projects", "all"],
  ["notifications-placeholder", "/notifications", "one"],
  ["feeds-deadlink", "/feeds", "one"],
  ["notfound", "/no-such-page-404", "one"],
  ["command-center", `/project/command-center?project_id=${T}`, "all"],
  ["discovery", `/project/discovery?project_id=${T}`, "one"],
  ["requirements", `/project/requirements?project_id=${T}`, "all"],
  ["requirement-detail", `/project/requirements/cc52196b-2a40-4339-9652-9e6ae42e6f4c?project_id=${T}`, "resp"],
  ["requirements-review", `/project/requirements/review?project_id=${T}`, "one"],
  ["requirements-baselines", `/project/requirements/baselines?project_id=${T}`, "one"],
  ["invalid-requirement", `/project/requirements/00000000-0000-0000-0000-000000000000?project_id=${T}`, "one"],
  ["execution", `/project/execution?project_id=${T}`, "resp"],
  ["collaboration-overview", `/project/collaboration?project_id=${T}`, "all"],
  ["collaboration-execution", `/project/collaboration/execution?project_id=${T}`, "one"],
  ["collaboration-decisions", `/project/collaboration/decisions?project_id=${T}`, "one"],
  ["collaboration-knowledge", `/project/collaboration/knowledge?project_id=${T}`, "one"],
  ["collaboration-plan", `/project/collaboration/plan?project_id=${T}`, "one"],
  ["collaboration-delivery", `/project/collaboration/delivery?project_id=${T}`, "one"],
  ["collaboration-recovery", `/project/collaboration/recovery?project_id=${T}`, "one"],
  ["collaboration-authorization", `/project/collaboration/authorization?project_id=${T}`, "one"],
  ["collaboration-commits", `/project/collaboration/commits?project_id=${T}`, "one"],
  ["knowledge-kb", `/project/knowledge?project_id=${T}&tab=kb`, "all"],
  ["knowledge-pc", `/project/knowledge?project_id=${T}&tab=pc`, "one"],
  ["knowledge-reports", `/project/knowledge?project_id=${T}&tab=reports`, "one"],
  ["review-center", `/project/review-center?project_id=${T}`, "all"],
  ["baseline", `/project/baseline?project_id=${T}`, "one"],
  ["design-analysis", `/project/design?project_id=${T}`, "resp"],
  ["design-designs", `/project/design/technical-designs?project_id=${T}`, "one"],
  ["design-adrs", `/project/design/adrs?project_id=${T}`, "one"],
  ["design-readiness", `/project/design/readiness?project_id=${T}`, "one"],
  ["tasks-overview", `/project/tasks?project_id=${T}`, "one"],
  ["tasks-list", `/project/tasks/list?project_id=${T}`, "resp"],
  ["tasks-backlog", `/project/tasks/backlog?project_id=${T}`, "all"],
  ["tasks-planning-graph", `/project/tasks/planning/graph?project_id=${T}`, "all"],
  ["tasks-planning-timeline", `/project/tasks/planning/timeline?project_id=${T}`, "resp"],
  ["tasks-breakdown", `/project/tasks/breakdown?project_id=${T}`, "one"],
  ["tasks-readiness", `/project/tasks/readiness?project_id=${T}`, "one"],
  ["tasks-relationships", `/project/tasks/relationships?project_id=${T}`, "one"],
  ["task-detail", `/project/tasks/eca0ce8d-49de-47cf-9c7c-2bf3a99bc7ba?project_id=${T}`, "resp"],
  ["task-detail-runs", `/project/tasks/eca0ce8d-49de-47cf-9c7c-2bf3a99bc7ba/runs?project_id=${T}`, "one"],
  ["execution-dashboard", `/project/dashboard?project_id=${T}`, "one"],
  ["products", `/project/products?project_id=${T}`, "resp"],
  ["analysis", `/project/analysis?project_id=${T}`, "all"],
  ["product-cognition", `/project/product-cognition?project_id=${T}`, "one"],
  ["cognition", `/project/cognition?project_id=${T}`, "one"],
  ["assistant-page", `/project/assistant?project_id=${T}`, "one"],
  ["visualizations-zeroentry", `/project/visualizations?project_id=${T}`, "one"],
  ["project-create", "/project/create", "one"],
  ["settings-project-general", `/project/settings/general?project_id=${T}`, "resp"],
  ["settings-project-members", `/project/settings/members?project_id=${T}`, "one"],
  ["settings-project-repositories", `/project/settings/repositories?project_id=${T}`, "one"],
  ["settings-project-sshkeys", `/project/settings/ssh-keys?project_id=${T}`, "one"],
  ["settings-project-runners", `/project/settings/runners?project_id=${T}`, "one"],
  ["settings-project-ai-overview", `/project/settings/ai/overview?project_id=${T}`, "one"],
  ["settings-project-ai-roles", `/project/settings/ai/roles?project_id=${T}`, "one"],
  ["settings-project-ai-model-policies", `/project/settings/ai/model-policies?project_id=${T}`, "one"],
  ["settings-project-ai-execution-policies", `/project/settings/ai/execution-policies?project_id=${T}`, "one"],
  ["settings-project-ai-monitor", `/project/settings/ai/monitor?project_id=${T}`, "one"],
  ["devenv-devices", `/project/settings/devenv/devices?project_id=${T}`, "one"],
  ["devenv-executors-placeholder", `/project/settings/devenv/executors?project_id=${T}`, "one"],
  ["settings-landing", "/settings", "one"],
  ["settings-profile", "/settings/personal/profile", "one"],
  ["settings-security", "/settings/personal/security", "one"],
  ["settings-preferences", "/settings/personal/preferences", "one"],
  ["settings-notifications", "/settings/personal/notifications", "one"],
  ["team-general", "/settings/team/general", "all"],
  ["team-members", "/settings/team/members", "all"],
  ["team-products", "/settings/team/products", "resp"],
  ["team-ai-providers", "/settings/team/ai-providers", "one"],
  ["team-credentials-placeholder", "/settings/team/credentials", "one"],
  ["admin-settings", "/admin/settings", "one"],
  ["admin-announcements", "/admin/announcements", "one"]
];

const VIEWPORTS = {
  all: { "1920x1080": { width: 1920, height: 1080 }, "1440x900": { width: 1440, height: 900 }, "1280x800": { width: 1280, height: 800 }, "1024x768": { width: 1024, height: 768 } },
  resp: { "1920x1080": { width: 1920, height: 1080 }, "1280x800": { width: 1280, height: 800 }, "1024x768": { width: 1024, height: 768 } },
  one: { "1440x900": { width: 1440, height: 900 } }
};

const evidence = {};
await ensureShots();
const browser = await launch();
const only = process.argv[2]; // 可选：只跑某个 key

for (const [key, path, set] of PAGES) {
  if (only && key !== only) continue;
  evidence[key] = {};
  for (const [vn, vp] of Object.entries(VIEWPORTS[set])) {
    const ctx = await browser.newContext({
      viewport: vp,
      deviceScaleFactor: 1,
      locale: "zh-CN",
      storageState: STORAGE
    });
    const page = await ctx.newPage();
    attachDiagnostics(page);
    try {
      await page.goto(BASE + path, { waitUntil: "load", timeout: 45000 });
      await page.waitForTimeout(1800);
      await page.screenshot({ path: `${SHOTS}/${key}-${vn}.png`, fullPage: false });
      evidence[key][vn] = await pageDiagnostics(page, path);
    } catch (e) {
      evidence[key][vn] = { url: path, error: String(e).slice(0, 200) };
    }
    await ctx.close();
  }
  console.log("done:", key);
}
writeFileSync(STATE_DIR + "/evidence.json", JSON.stringify(evidence, null, 1));
await browser.close();
console.log("ALL DONE");
