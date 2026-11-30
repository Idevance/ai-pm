import type { RouteLocationNormalized, Router } from "vue-router";

import {
  hasDirtyEntries,
  requestDirtyGuardDecision
} from "@/composables/useDirtyGuard";

export interface DirtyRouteGuardOptions {
  /** 允许在特定强制重定向场景（如未登录回跳登录页）跳过未保存确认 */
  shouldBypass?: (
    to: RouteLocationNormalized,
    from: RouteLocationNormalized
  ) => boolean;
}

/**
 * 在 vue-router 上安装全局未保存变更离开守卫（IC-01）。
 *
 * - 首次启动导航（from.matched 为空）或目标与当前完全一致时不拦截；
 * - 无 dirty 注册项时零阻塞直通；
 * - 存在 dirty 注册项时挂起导航并交由全局三选一对话框裁决（保存并离开 / 放弃修改 / 留在当前页）。
 */
export function installDirtyRouteGuard(
  router: Router,
  options?: DirtyRouteGuardOptions
): () => void {
  return router.beforeEach(async (to, from) => {
    if (from.matched.length === 0) return true;
    if (to.fullPath === from.fullPath) return true;
    if (options?.shouldBypass?.(to, from)) return true;
    if (!hasDirtyEntries()) return true;
    return await requestDirtyGuardDecision();
  });
}
