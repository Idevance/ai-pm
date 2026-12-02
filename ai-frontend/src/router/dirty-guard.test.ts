// @vitest-environment happy-dom
import { defineComponent, h, ref } from "vue";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DOMWrapper, flushPromises, mount } from "@vue/test-utils";
import { createMemoryHistory, createRouter, RouterView } from "vue-router";

import DirtyGuardHost from "@/components/global/DirtyGuardHost.vue";
import {
  getDirtyGuardCount,
  hasDirtyEntries,
  resetDirtyGuardForTest,
  useDirtyGuard
} from "@/composables/useDirtyGuard";
import { i18n } from "@/lib/i18n";
import { installDirtyRouteGuard } from "./dirty-guard";

const TargetView = defineComponent({
  name: "TargetView",
  render: () => h("div", { "data-testid": "target-view" }, "Target")
});

const SecondaryTargetView = defineComponent({
  name: "SecondaryTargetView",
  render: () => h("div", { "data-testid": "secondary-view" }, "Secondary")
});

const AppHarness = defineComponent({
  name: "AppHarness",
  setup() {
    return () => h("div", [h(RouterView), h(DirtyGuardHost)]);
  }
});

function findDialogButton(testId: string): HTMLButtonElement | null {
  return document.body.querySelector<HTMLButtonElement>(
    `[data-testid="${testId}"]`
  );
}

function getDialogCount(): number {
  return document.body.querySelectorAll('[role="dialog"]').length;
}

describe("installDirtyRouteGuard + DirtyGuardHost", () => {
  const cleanups: Array<() => void> = [];

  afterEach(() => {
    for (const fn of cleanups.splice(0)) fn();
    resetDirtyGuardForTest();
    document.body.innerHTML = "";
  });

  async function mountRouterApp(options?: {
    onSave?: () => Promise<boolean>;
    shouldBypass?: (path: string) => boolean;
  }) {
    const value = ref("initial");
    const savedValue = ref("initial");
    const saveSpy = vi.fn(async () => {
      if (options?.onSave) {
        const ok = await options.onSave();
        if (ok) savedValue.value = value.value;
        return ok;
      }
      savedValue.value = value.value;
      return true;
    });

    const EditView = defineComponent({
      name: "EditView",
      setup() {
        useDirtyGuard({
          isDirty: () => value.value !== savedValue.value,
          onSave: saveSpy,
          onDiscard: () => {
            value.value = savedValue.value;
          }
        });
        return () =>
          h("input", {
            "data-testid": "edit-input",
            value: value.value,
            onInput: (e: Event) => {
              value.value = (e.target as HTMLInputElement).value;
            }
          });
      }
    });

    const EditViewB = defineComponent({
      name: "EditViewB",
      setup() {
        const localDirty = ref(false);
        useDirtyGuard({
          isDirty: localDirty
        });
        return () =>
          h(
            "button",
            {
              "data-testid": "make-b-dirty",
              onClick: () => {
                localDirty.value = true;
              }
            },
            "dirty-b"
          );
      }
    });

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: "/edit", component: EditView },
        { path: "/edit-b", component: EditViewB },
        { path: "/target", component: TargetView },
        { path: "/secondary", component: SecondaryTargetView }
      ]
    });

    installDirtyRouteGuard(router, {
      shouldBypass: options?.shouldBypass
        ? to => options.shouldBypass!(to.path)
        : undefined
    });

    await router.push("/edit");
    await router.isReady();

    const wrapper = mount(AppHarness, {
      attachTo: document.body,
      global: { plugins: [router, i18n] }
    });
    cleanups.push(() => wrapper.unmount());
    await flushPromises();

    return { wrapper, router, value, savedValue, saveSpy };
  }

  it("页面无修改直接导航：正常离开，不弹窗", async () => {
    const { router } = await mountRouterApp();
    await router.push("/target");
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/target");
    expect(getDialogCount()).toBe(0);
  });

  it("页面修改后导航 → 选择留在当前页面：取消导航并保留数据与 dirty", async () => {
    const { wrapper, router, value } = await mountRouterApp();
    await wrapper.find('[data-testid="edit-input"]').setValue("changed");
    await flushPromises();

    const navPromise = router.push("/target");
    await flushPromises();

    expect(getDialogCount()).toBe(1);
    const stayBtn = findDialogButton("dirty-guard-stay");
    expect(stayBtn).not.toBeNull();
    await new DOMWrapper(stayBtn!).trigger("click");
    await navPromise;
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/edit");
    expect(value.value).toBe("changed");
    expect(hasDirtyEntries()).toBe(true);
    expect(getDialogCount()).toBe(0);
  });

  it("页面修改后导航 → 选择放弃修改：正常离开且 dirty 清理", async () => {
    const { wrapper, router } = await mountRouterApp();
    await wrapper.find('[data-testid="edit-input"]').setValue("changed");
    await flushPromises();

    const navPromise = router.push("/target");
    await flushPromises();

    expect(getDialogCount()).toBe(1);
    await new DOMWrapper(findDialogButton("dirty-guard-discard")!).trigger(
      "click"
    );
    await navPromise;
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/target");
    expect(hasDirtyEntries()).toBe(false);
    expect(getDirtyGuardCount()).toBe(0);
    expect(getDialogCount()).toBe(0);
  });

  it("页面修改后导航 → 选择保存且成功：等待异步保存完成后正常离开", async () => {
    let resolveSave!: (ok: boolean) => void;
    const { wrapper, router, saveSpy } = await mountRouterApp({
      onSave: () =>
        new Promise<boolean>(resolve => {
          resolveSave = resolve;
        })
    });

    await wrapper.find('[data-testid="edit-input"]').setValue("saved-value");
    await flushPromises();

    const navPromise = router.push("/target");
    await flushPromises();

    const saveBtn = findDialogButton("dirty-guard-save")!;
    await new DOMWrapper(saveBtn).trigger("click");
    await flushPromises();

    // 异步保存进行中：尚未离开，三按钮全部禁用，连点保存不会重复提交
    expect(router.currentRoute.value.path).toBe("/edit");
    expect(saveSpy).toHaveBeenCalledTimes(1);
    expect(findDialogButton("dirty-guard-save")!.disabled).toBe(true);
    expect(findDialogButton("dirty-guard-discard")!.disabled).toBe(true);
    expect(findDialogButton("dirty-guard-stay")!.disabled).toBe(true);

    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    expect(saveSpy).toHaveBeenCalledTimes(1);

    // 异步保存中按 Escape 不可关闭弹窗
    document.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true })
    );
    await flushPromises();
    expect(getDialogCount()).toBe(1);

    resolveSave(true);
    await navPromise;
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/target");
    expect(getDialogCount()).toBe(0);
    expect(hasDirtyEntries()).toBe(false);
  });

  it("页面修改后导航 → 保存失败：留在当前页面且保留 dirty 与表单数据", async () => {
    const { wrapper, router, value, saveSpy } = await mountRouterApp({
      onSave: async () => false
    });

    await wrapper.find('[data-testid="edit-input"]').setValue("unsaved-edit");
    await flushPromises();

    const navPromise = router.push("/target");
    await flushPromises();

    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await navPromise;
    await flushPromises();

    expect(saveSpy).toHaveBeenCalledTimes(1);
    expect(router.currentRoute.value.path).toBe("/edit");
    expect(value.value).toBe("unsaved-edit");
    expect(hasDirtyEntries()).toBe(true);
    expect(getDialogCount()).toBe(0);
  });

  it("连续触发导航：只出现单个弹窗且最终按最新目标完成导航", async () => {
    const { wrapper, router } = await mountRouterApp();
    await wrapper.find('[data-testid="edit-input"]').setValue("changed");
    await flushPromises();

    const firstNav = router.push("/target");
    await flushPromises();
    expect(getDialogCount()).toBe(1);

    const secondNav = router.push("/secondary");
    await flushPromises();
    expect(getDialogCount()).toBe(1);

    await new DOMWrapper(findDialogButton("dirty-guard-discard")!).trigger(
      "click"
    );
    await Promise.all([firstNav, secondNav]);
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/secondary");
    expect(getDialogCount()).toBe(0);
  });

  it("对话框键盘操作：Escape 取消导航并留在当前页，不丢失编辑内容", async () => {
    const { wrapper, router, value } = await mountRouterApp();
    await wrapper.find('[data-testid="edit-input"]').setValue("kb-edit");
    await flushPromises();

    const navPromise = router.push("/target");
    await flushPromises();
    expect(getDialogCount()).toBe(1);

    // reka-ui Dialog 响应 Escape 关闭并触发 update:open(false)
    document.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true })
    );
    await navPromise;
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/edit");
    expect(value.value).toBe("kb-edit");
    expect(hasDirtyEntries()).toBe(true);
    expect(getDialogCount()).toBe(0);
  });

  it("页面卸载后重新进入不残留上一次 dirty 状态；不同页面间不串扰", async () => {
    const { wrapper, router } = await mountRouterApp();
    await wrapper.find('[data-testid="edit-input"]').setValue("dirty-a");
    await flushPromises();

    // 放弃离开 /edit → /edit-b
    const navToB = router.push("/edit-b");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-discard")!).trigger(
      "click"
    );
    await navToB;
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/edit-b");
    expect(hasDirtyEntries()).toBe(false);

    // /edit-b 无修改直接返回 /edit，不应弹窗
    await router.push("/edit");
    await flushPromises();
    expect(router.currentRoute.value.path).toBe("/edit");
    expect(getDialogCount()).toBe(0);
    expect(hasDirtyEntries()).toBe(false);
  });

  it("shouldBypass 返回 true 时跳过确认直接放行", async () => {
    const { wrapper, router } = await mountRouterApp({
      shouldBypass: path => path === "/target"
    });
    await wrapper.find('[data-testid="edit-input"]').setValue("dirty-a");
    await flushPromises();

    await router.push("/target");
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/target");
    expect(getDialogCount()).toBe(0);
  });
});
