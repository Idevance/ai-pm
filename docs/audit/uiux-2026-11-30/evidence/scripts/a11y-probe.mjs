// UIUX-01 a11y 探针：Tab 遍历 + 焦点可见性 + 对比度采样
import { writeFileSync } from "node:fs";
import { launch, BASE, STORAGE_PATH, STATE_DIR, DEFAULT_PROJECT_ID, attachDiagnostics, preflight } from "./lib.mjs";

const T = DEFAULT_PROJECT_ID;
await preflight({ needStorage: STORAGE_PATH });
const STORAGE = STORAGE_PATH;
const PAGES = [
  ["dashboard", "/dashboard"],
  ["requirements", `/project/requirements?project_id=${T}`],
  ["review-center", `/project/review-center?project_id=${T}`],
  ["settings-profile", "/settings/personal/profile"],
  ["assistant", `/project/assistant?project_id=${T}`],
  ["login", "/auth/login"]
];

const out = {};
const browser = await launch();
for (const [key, path] of PAGES) {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "zh-CN", storageState: STORAGE });
  const page = await ctx.newPage();
  attachDiagnostics(page);
  await page.goto(BASE + path, { waitUntil: "load", timeout: 45000 });
  await page.waitForTimeout(1500);
  const r = {};

  // 1) Tab 遍历 15 步 + 焦点可见性
  r.tabOrder = [];
  for (let i = 0; i < 15; i++) {
    await page.keyboard.press("Tab");
    const el = await page.evaluate(() => {
      const a = document.activeElement;
      if (!a || a === document.body) return { i: -1 };
      const cs = getComputedStyle(a);
      const rect = a.getBoundingClientRect();
      // 判定可见焦点：outline 宽度或 box-shadow 非 none
      const focusVisible = (cs.outlineStyle !== "none" && parseFloat(cs.outlineWidth) > 0) || (cs.boxShadow !== "none");
      return {
        tag: a.tagName.toLowerCase(),
        cls: (a.className && String(a.className).slice(0, 40)) || "",
        label: (a.getAttribute("aria-label") || a.textContent || "").trim().slice(0, 24),
        outline: `${cs.outlineStyle}/${cs.outlineWidth}`,
        shadow: cs.boxShadow.slice(0, 60),
        visibleInViewport: rect.top >= 0 && rect.top < innerHeight
      };
    });
    r.tabOrder.push({ step: i + 1, ...el });
  }

  // 2) 对比度采样（取可见文本元素）
  r.contrast = await page.evaluate(() => {
    function parse(c) {
      const m = (c.match(/[\d.]+/g) || []).map(Number);
      return { r: m[0] || 0, g: m[1] || 0, b: m[2] || 0, a: m.length > 3 ? m[3] : 1 };
    }
    // 沿祖先链取首个非透明背景；alpha<1 时向下逐层合成
    function effBg(el) {
      const chain = [];
      let n = el;
      while (n && n !== document.documentElement) {
        const bg = getComputedStyle(n).backgroundColor;
        if (bg && bg !== "transparent" && !/rgba\(0, 0, 0, 0\)/.test(bg)) chain.push(parse(bg));
        if (chain.length && chain[chain.length - 1].a >= 1) break;
        n = n.parentElement;
      }
      if (!chain.length) chain.push(parse("rgb(23,28,36)"));
      let out = chain[chain.length - 1];
      for (let i = chain.length - 2; i >= 0; i--) {
        const top = chain[i], bot = out;
        out = {
          r: top.r * top.a + bot.r * (1 - top.a),
          g: top.g * top.a + bot.g * (1 - top.a),
          b: top.b * top.a + bot.b * (1 - top.a),
          a: 1
        };
      }
      return `rgb(${Math.round(out.r)},${Math.round(out.g)},${Math.round(out.b)})`;
    }
    function lum(c) {
      const m = c.match(/\d+(\.\d+)?/g) || [0, 0, 0];
      const [r, g, b] = m.slice(0, 3).map((v) => {
        const x = parseFloat(v) / 255;
        return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
      });
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    }
    function ratio(a, b) {
      const [l1, l2] = [lum(a), lum(b)].sort((x, y) => y - x);
      return (l1 + 0.05) / (l2 + 0.05);
    }
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const seen = new Set();
    const samples = [];
    let node;
    while ((node = walker.nextNode()) && samples.length < 60) {
      const el = node.parentElement;
      if (!el || seen.has(el)) continue;
      seen.add(el);
      const cs = getComputedStyle(el);
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 || rect.height === 0) continue;
      const txt = (node.textContent || "").trim();
      if (!txt) continue;
      const fs = parseFloat(cs.fontSize);
      const bold = parseInt(cs.fontWeight) >= 600;
      const large = fs >= 24 || (fs >= 18.66 && bold);
      const bg = effBg(el);
      const cr = ratio(cs.color, bg);
      samples.push({ text: txt.slice(0, 20), color: cs.color, bg, fs, large, ratio: Math.round(cr * 100) / 100, pass: large ? cr >= 3 : cr >= 4.5 });
    }
    return samples.filter((s) => !s.pass).slice(0, 12).concat({ totalSampled: samples.length, failures: samples.filter((s) => !s.pass).length });
  });

  out[key] = r;
  await ctx.close();
  console.log("probe done:", key);
}
writeFileSync(STATE_DIR + "/a11y.json", JSON.stringify(out, null, 1));
await browser.close();
console.log("A11Y DONE");
