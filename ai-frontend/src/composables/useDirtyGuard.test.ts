// @vitest-environment happy-dom
import { effectScope, ref } from "vue";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  cancelDirtyLeave,
  confirmDirtyDiscard,
  confirmDirtySave,
  getDirtyGuardCount,
  hasDirtyEntries,
  requestDirtyGuardDecision,
  resetDirtyGuardForTest,
  useDirtyGuard,
  useDirtyGuardPromptState
} from "./useDirtyGuard";

function dispatchBeforeUnload(): BeforeUnloadEvent {
  const event = new Event("beforeunload", {
    cancelable: true
  }) as BeforeUnloadEvent;
  window.dispatchEvent(event);
  return event;
}

describe("useDirtyGuard", () => {
  afterEach(() => {
    resetDirtyGuardForTest();
  });

  it("支持多区域注册、按 id 独立注销且不串扰其他注册项", () => {
    const dirtyA = ref(false);
    const dirtyB = ref(false);
    const scopeA = effectScope();
    const scopeB = effectScope();

    scopeA.run(() => {
      useDirtyGuard({ isDirty: dirtyA });
    });
    scopeB.run(() => {
      useDirtyGuard({ isDirty: dirtyB });
    });

    expect(getDirtyGuardCount()).toBe(2);
    expect(hasDirtyEntries()).toBe(false);

    dirtyA.value = true;
    expect(hasDirtyEntries()).toBe(true);

    dirtyB.value = true;
    scopeA.stop();
    // 卸载 A 不得影响 B 的 dirty 状态
    expect(getDirtyGuardCount()).toBe(1);
    expect(hasDirtyEntries()).toBe(true);

    scopeB.stop();
    expect(getDirtyGuardCount()).toBe(0);
    expect(hasDirtyEntries()).toBe(false);
  });

  it("beforeunload：仅 dirty 时阻止卸载，clean 或注销后立即解除", () => {
    const dirty = ref(false);
    const scope = effectScope();
    scope.run(() => {
      useDirtyGuard({ isDirty: dirty });
    });

    // clean 态不触发浏览器离开提醒
    const cleanEvent = dispatchBeforeUnload();
    expect(cleanEvent.defaultPrevented).toBe(false);

    // 变 dirty 后触发原生提醒
    dirty.value = true;
    const dirtyEvent = dispatchBeforeUnload();
    expect(dirtyEvent.defaultPrevented).toBe(true);

    // 变回 clean 后解除提醒
    dirty.value = false;
    const restoredEvent = dispatchBeforeUnload();
    expect(restoredEvent.defaultPrevented).toBe(false);

    // dirty 时直接卸载 scope 也必须解除提醒
    dirty.value = true;
    expect(dispatchBeforeUnload().defaultPrevented).toBe(true);
    scope.stop();
    expect(dispatchBeforeUnload().defaultPrevented).toBe(false);
  });

  it("clean 时 requestDirtyGuardDecision 直接放行且不打开弹窗", async () => {
    const dirty = ref(false);
    const handle = useDirtyGuard({ isDirty: dirty });
    const promptState = useDirtyGuardPromptState();

    const allowed = await requestDirtyGuardDecision();
    expect(allowed).toBe(true);
    expect(promptState.open).toBe(false);

    handle.unregister();
  });

  it("保存并离开：等待真实异步保存并校验 dirty 清除；保存中拒绝重入与重复导航", async () => {
    const dirty = ref(true);
    let resolveSave!: (value: boolean) => void;
    const onSave = vi.fn(
      () =>
        new Promise<boolean>(resolve => {
          resolveSave = resolve;
        })
    );
    const onDiscard = vi.fn();

    const handle = useDirtyGuard({ isDirty: dirty, onSave, onDiscard });
    const promptState = useDirtyGuardPromptState();

    const decisionPromise = requestDirtyGuardDecision();
    expect(promptState.open).toBe(true);
    expect(promptState.saving).toBe(false);

    // 发起保存并连续双击 / 尝试取消或放弃 / 触发重复导航
    const savePromise = confirmDirtySave();
    expect(promptState.saving).toBe(true);

    await confirmDirtySave();
    cancelDirtyLeave();
    confirmDirtyDiscard();
    const reentrantNav = await requestDirtyGuardDecision();

    expect(reentrantNav).toBe(false);
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onDiscard).not.toHaveBeenCalled();
    expect(promptState.open).toBe(true);

    // 完成异步保存并清除 dirty
    dirty.value = false;
    resolveSave(true);
    await savePromise;

    expect(await decisionPromise).toBe(true);
    expect(promptState.open).toBe(false);
    expect(promptState.saving).toBe(false);
    handle.unregister();
  });

  it("保存失败（返回 false / 抛错 / 保存后仍 dirty / 缺 onSave）均阻断离开并保留 dirty", async () => {
    // 1. 返回 false
    const dirty1 = ref(true);
    const h1 = useDirtyGuard({
      isDirty: dirty1,
      onSave: async () => false
    });
    const d1 = requestDirtyGuardDecision();
    await confirmDirtySave();
    expect(await d1).toBe(false);
    expect(dirty1.value).toBe(true);
    h1.unregister();

    // 2. 抛出异常
    const dirty2 = ref(true);
    const h2 = useDirtyGuard({
      isDirty: dirty2,
      onSave: async () => {
        throw new Error("network error");
      }
    });
    const d2 = requestDirtyGuardDecision();
    await confirmDirtySave();
    expect(await d2).toBe(false);
    expect(dirty2.value).toBe(true);
    h2.unregister();

    // 3. 返回 true 但未真实清除 dirty（禁止伪造保存成功）
    const dirty3 = ref(true);
    const h3 = useDirtyGuard({
      isDirty: dirty3,
      onSave: async () => true
    });
    const d3 = requestDirtyGuardDecision();
    await confirmDirtySave();
    expect(await d3).toBe(false);
    expect(dirty3.value).toBe(true);
    h3.unregister();

    // 4. 未提供 onSave
    const dirty4 = ref(true);
    const h4 = useDirtyGuard({ isDirty: dirty4 });
    const d4 = requestDirtyGuardDecision();
    await confirmDirtySave();
    expect(await d4).toBe(false);
    expect(dirty4.value).toBe(true);
    h4.unregister();
  });

  it("等待选择期间连续触发导航：取消前一次挂起导航并复用同一弹窗", async () => {
    const dirty = ref(true);
    const onDiscard = vi.fn(() => {
      dirty.value = false;
    });
    const handle = useDirtyGuard({ isDirty: dirty, onDiscard });
    const promptState = useDirtyGuardPromptState();

    const first = requestDirtyGuardDecision();
    expect(promptState.open).toBe(true);

    const second = requestDirtyGuardDecision();
    expect(await first).toBe(false);
    expect(promptState.open).toBe(true);

    confirmDirtyDiscard();
    expect(await second).toBe(true);
    expect(onDiscard).toHaveBeenCalledTimes(1);
    expect(promptState.open).toBe(false);
    handle.unregister();
  });

  it("弹窗挂起期间唯一 dirty 项被卸载：自动关闭弹窗并安全终止挂起导航", async () => {
    const dirty = ref(true);
    const handle = useDirtyGuard({ isDirty: dirty });
    const promptState = useDirtyGuardPromptState();

    const decision = requestDirtyGuardDecision();
    expect(promptState.open).toBe(true);

    handle.unregister();
    expect(await decision).toBe(false);
    expect(promptState.open).toBe(false);
  });
});
