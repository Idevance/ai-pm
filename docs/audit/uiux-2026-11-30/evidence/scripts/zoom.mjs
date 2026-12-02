// UIUX-01 浏览器缩放仿真：125% / 150%（布局视口=物理/zoom，DPR=zoom，等效 Chrome Ctrl+ 缩放）
import { writeFileSync } from "node:fs";
import { launch, BASE, SHOTS, STORAGE_PATH, STATE_DIR, DEFAULT_PROJECT_ID, ensureShots, attachDiagnostics, pageDiagnostics, preflight } from "./lib.mjs";

const T = DEFAULT_PROJECT_ID;
await preflight({ needStorage: STORAGE_PATH });
const STORAGE = STORAGE_PATH;
const PAGES = [
  ["dashboard", "/dashboard"],
  ["command-center", `/project/command-center?project_id=${T}`],
  ["requirements", `/project/requirements?project_id=${T}`],
  ["tasks-backlog", `/project/tasks/backlog?project_id=${T}`],
  ["review-center", `/project/review-center?project_id=${T}`],
  ["projects", "/projects"],
  ["team-members", "/settings/team/members"]
];
const ZOOMS = ["125", "150"];
const evidence = {};
await ensureShots();
const browser = await launch();
for (const [key, path] of PAGES) {
  evidence[key] = {};
  for (const z of ZOOMS) {
    const scale = parseInt(z) / 100;
    const ctx = await browser.newContext({
      viewport: { width: Math.round(1440 / scale), height: Math.round(900 / scale) },
      deviceScaleFactor: scale,
      locale: "zh-CN",
      storageState: STORAGE
    });
    const page = await ctx.newPage();
    attachDiagnostics(page);
    try {
      await page.goto(BASE + path, { waitUntil: "load", timeout: 45000 });
      await page.waitForTimeout(1800);
      await page.screenshot({ path: `${SHOTS}/zoom${z}-${key}-1440x900.png` });
      evidence[key][z] = await pageDiagnostics(page, path);
    } catch (e) {
      evidence[key][z] = { url: path, error: String(e).slice(0, 160) };
    }
    await ctx.close();
  }
  console.log("zoom done:", key);
}
writeFileSync(STATE_DIR + "/zoom-evidence.json", JSON.stringify(evidence, null, 1));
await browser.close();
console.log("ZOOM DONE");
