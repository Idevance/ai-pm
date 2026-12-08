/**
 * 快捷键修饰键展示（本地化：Windows 用户占绝大多数，不能只显示 ⌘）。
 *
 * - 逻辑层始终同时监听 metaKey / ctrlKey，两个平台都能触发；
 * - 展示层按平台选修饰键：macOS/iOS 显示 ⌘，其余（Windows/Linux）显示 Ctrl。
 *
 * 模板统一用 `{mod}` 占位符，经 formatShortcut 渲染，避免各组件硬编码 ⌘。
 * 平台在模块加载时判定一次；SSR / 测试无 navigator 时回退 Ctrl。
 */

export type ModKey = "⌘" | "Ctrl";

export function detectModKey(platform?: string): ModKey {
  const raw =
    platform ??
    (typeof navigator === "undefined"
      ? ""
      : ((navigator as Navigator & { userAgentData?: { platform?: string } })
          .userAgentData?.platform ??
        navigator.platform ??
        ""));
  return /mac|iphone|ipad|ipod/i.test(raw) ? "⌘" : "Ctrl";
}

export const MOD_KEY: ModKey = detectModKey();

/** 把模板中的 {mod} 替换为当前平台修饰键 */
export function formatShortcut(template: string): string {
  return template.replace(/\{mod\}/g, MOD_KEY);
}
