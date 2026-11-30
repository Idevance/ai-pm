import {
  computed,
  effectScope,
  getCurrentScope,
  onScopeDispose,
  reactive,
  readonly,
  ref,
  unref,
  watch,
  type MaybeRefOrGetter
} from "vue";

/**
 * 全局未保存变更保护（IC-01）。
 *
 * 设计要点：
 * - 单例注册表（模块级响应式状态，与 useToast 同模式）：
 *   支持同一页面多个编辑区/抽屉独立注册，按唯一 id 隔离注销，避免卸载或
 *   异步竞态误清其他页面的 dirty 状态。
 * - 浏览器离开兜底：仅当存在真实 dirty 项时挂载 window `beforeunload` 监听，
 *   全部变 clean 或注销后立即卸载监听；不自定义浏览器原生提示文案。
 * - 三选一导航确认协调：配合 DirtyGuardHost（复用 SettingsUnsavedChangesDialog）
 *   与 installDirtyRouteGuard（router.beforeEach），串行化弹窗、防连续触发重复弹窗、
 *   锁定异步保存期防重复提交，仅真实保存成功且 dirty 清除后才放行导航。
 */

export interface DirtyGuardOptions {
  /** 当前编辑区是否处于真实未保存状态 */
  isDirty: MaybeRefOrGetter<boolean>;
  /**
   * 选择「保存并离开」时调用的真实保存逻辑：
   * - 返回 `true`：表示保存成功（且保存后该注册项不得仍为 dirty）；
   * - 返回 `false` 或抛出异常：表示保存失败（阻断离开，保留表单与 dirty 状态）；
   * - 返回 `void`：以调用完成且该注册项不再 dirty 作为成功判据。
   */
  onSave?: () => boolean | void | Promise<boolean | void>;
  /** 选择「放弃更改」时复位本地草稿 */
  onDiscard?: () => void;
}

export interface DirtyGuardHandle {
  /** 注册项唯一标识 */
  readonly id: number;
  /** 幂等注销（组件卸载/scope 销毁时自动调用） */
  unregister: () => void;
}

interface DirtyGuardEntry {
  readonly id: number;
  readonly isDirty: () => boolean;
  readonly onSave?: () => boolean | void | Promise<boolean | void>;
  readonly onDiscard?: () => void;
}

export interface DirtyGuardPromptState {
  readonly open: boolean;
  readonly saving: boolean;
}

let nextEntryId = 1;
const entries = ref<DirtyGuardEntry[]>([]);
const promptState = reactive({
  open: false,
  saving: false
});

let pendingResolve: ((allow: boolean) => void) | null = null;
let beforeUnloadBound = false;

function normalizeDirtySource(
  source: MaybeRefOrGetter<boolean>
): () => boolean {
  if (typeof source === "function") {
    return () => Boolean(source());
  }
  return () => Boolean(unref(source));
}

function handleBeforeUnload(event: BeforeUnloadEvent): void {
  if (!hasDirtyEntries()) return;
  // 遵循 HTML 规范：触发浏览器原生离开提醒，不自定义提示文案
  event.preventDefault();
  event.returnValue = "";
}

function syncBeforeUnloadListener(dirty: boolean): void {
  if (typeof window === "undefined") return;
  if (dirty && !beforeUnloadBound) {
    window.addEventListener("beforeunload", handleBeforeUnload);
    beforeUnloadBound = true;
  } else if (!dirty && beforeUnloadBound) {
    window.removeEventListener("beforeunload", handleBeforeUnload);
    beforeUnloadBound = false;
  }
}

const hasAnyDirty = computed(() =>
  entries.value.some(entry => entry.isDirty())
);

const watcherScope = effectScope(true);
watcherScope.run(() => {
  watch(
    hasAnyDirty,
    dirty => {
      syncBeforeUnloadListener(dirty);
    },
    { immediate: true, flush: "sync" }
  );
});

/** 当前是否存在任意处于未保存状态的注册项 */
export function hasDirtyEntries(): boolean {
  return entries.value.some(entry => entry.isDirty());
}

/** 当前活跃注册项数量（主要用于诊断与测试断言） */
export function getDirtyGuardCount(): number {
  return entries.value.length;
}

/** 供 DirtyGuardHost 消费的只读弹窗状态 */
export function useDirtyGuardPromptState(): DirtyGuardPromptState {
  return readonly(promptState);
}

/**
 * 向全局未保存变更守卫注册一个编辑区域。
 *
 * 组件卸载（或所属 effectScope 销毁）时自动按 id 注销，不会影响其他页面或同页其他区域。
 */
export function useDirtyGuard(options: DirtyGuardOptions): DirtyGuardHandle {
  const id = nextEntryId++;
  const entry: DirtyGuardEntry = {
    id,
    isDirty: normalizeDirtySource(options.isDirty),
    onSave: options.onSave,
    onDiscard: options.onDiscard
  };

  entries.value = [...entries.value, entry];

  let unregistered = false;
  const unregister = () => {
    if (unregistered) return;
    unregistered = true;
    entries.value = entries.value.filter(item => item.id !== id);
    // 若挂起弹窗期间所有 dirty 项均已卸载且未在保存中，关闭残留弹窗避免死锁
    if (pendingResolve && !promptState.saving && !hasDirtyEntries()) {
      const resolve = pendingResolve;
      pendingResolve = null;
      promptState.open = false;
      resolve(false);
    }
  };

  if (getCurrentScope()) {
    onScopeDispose(unregister);
  }

  return { id, unregister };
}

/**
 * 由路由守卫发起离开确认：
 * - clean 时立即返回 `true`；
 * - 异步保存进行中再次触发导航：直接返回 `false`，阻止重复提交或状态错乱；
 * - 对话框已打开等待选择时再次触发导航：取消前一次挂起导航并复用同一弹窗，避免重复弹窗。
 */
export function requestDirtyGuardDecision(): Promise<boolean> {
  if (!hasDirtyEntries()) {
    return Promise.resolve(true);
  }
  if (promptState.saving) {
    return Promise.resolve(false);
  }
  if (pendingResolve) {
    const previousResolve = pendingResolve;
    pendingResolve = null;
    previousResolve(false);
  }
  promptState.open = true;
  return new Promise<boolean>(resolve => {
    pendingResolve = resolve;
  });
}

/** 用户选择「留在当前页面」（或 Escape / 点击关闭） */
export function cancelDirtyLeave(): void {
  if (promptState.saving) return;
  const resolve = pendingResolve;
  pendingResolve = null;
  promptState.open = false;
  resolve?.(false);
}

/** 用户选择「放弃修改」：调用各 dirty 项清理回调并放行导航 */
export function confirmDirtyDiscard(): void {
  if (promptState.saving) return;
  const dirtyEntries = entries.value.filter(entry => entry.isDirty());
  for (const entry of dirtyEntries) {
    entry.onDiscard?.();
  }
  const resolve = pendingResolve;
  pendingResolve = null;
  promptState.open = false;
  resolve?.(true);
}

/**
 * 用户选择「保存并离开」：
 * 串行等待所有当前 dirty 项的真实保存逻辑。
 * 任一项无保存回调、返回 false、抛出异常或保存后仍为 dirty，均阻断导航并保留页面状态。
 */
export async function confirmDirtySave(): Promise<void> {
  if (!pendingResolve || promptState.saving) return;

  const dirtyEntries = entries.value.filter(entry => entry.isDirty());
  if (dirtyEntries.length === 0) {
    const resolve = pendingResolve;
    pendingResolve = null;
    promptState.open = false;
    resolve(true);
    return;
  }

  promptState.saving = true;
  let allSaved = true;

  try {
    for (const entry of dirtyEntries) {
      if (!entry.onSave) {
        allSaved = false;
        continue;
      }
      try {
        const result = await entry.onSave();
        const stillRegistered = entries.value.some(
          item => item.id === entry.id
        );
        if (result === false || (stillRegistered && entry.isDirty())) {
          allSaved = false;
        }
      } catch {
        allSaved = false;
      }
    }

    if (allSaved && hasDirtyEntries()) {
      allSaved = false;
    }
  } finally {
    const resolve = pendingResolve;
    pendingResolve = null;
    promptState.saving = false;
    promptState.open = false;
    resolve?.(allSaved);
  }
}

/** 仅用于单测隔离：清空注册表、关闭弹窗并解除 beforeunload 监听 */
export function resetDirtyGuardForTest(): void {
  const resolve = pendingResolve;
  pendingResolve = null;
  promptState.saving = false;
  promptState.open = false;
  entries.value = [];
  syncBeforeUnloadListener(false);
  resolve?.(false);
}
