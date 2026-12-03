// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { flushPromises } from "@vue/test-utils";
import { nextTick } from "vue";

import ConfirmationDialog from "@/components/ui/confirmation-dialog/ConfirmationDialog.vue";
import { useToastState } from "@/components/ui/toast";
import { mountShell, waitForRoute } from "@/components/shell/test-utils";
import { i18n } from "@/lib/i18n";

import ProjectListView from "./ProjectListView.vue";
import { loadProjectEntries } from "./fixtures";

const t = (key: string, params?: Record<string, unknown>) =>
  i18n.global.t(key, params ?? {}) as string;

/** reka-ui 浮层（菜单/确认弹窗）为异步渲染：留出宏任务时间 */
async function flushMenu() {
  await nextTick();
  await new Promise(resolve => setTimeout(resolve, 10));
  await nextTick();
}

async function mountList(props: Record<string, unknown> = {}) {
  const mounted = mountShell(ProjectListView, { props });
  await mounted.router.isReady();
  await mounted.router.push("/projects");
  await flushPromises();
  return mounted;
}

describe("ProjectListView", () => {
  it("渲染项目列表：页头、四指标、样本项目、工具栏与仓库摘要", async () => {
    const mounted = await mountList();
    const text = mounted.wrapper.text();

    // 页头（设计稿 §3）
    expect(text).toContain(t("pm.projects.pageTitle"));
    expect(text).toContain(t("pm.projects.new"));
    // 概览指标（§4）
    expect(text).toContain(t("pm.projects.metricTotal"));
    expect(text).toContain(t("pm.projects.metricRecent"));
    expect(text).toContain(t("pm.projects.metricAttention"));
    expect(text).toContain(t("pm.projects.metricArchived"));
    // 工具栏（§5）与五种形态样本（§6）：多仓库 / 零仓库 / 无主仓库 / 不可达 / 归档
    expect(text).toContain(t("pm.projects.filterAll"));
    expect(text).toContain(t("pm.projects.sortUpdated"));
    expect(text).toContain("Atlas Platform");
    expect(text).toContain("Docs Portal");
    expect(text).toContain("Mobile Companion");
    expect(text).toContain("Billing Core");
    expect(text).toContain("Legacy Reporter");
    expect(text).toContain(t("pm.projects.repoNone"));
    expect(text).toContain(t("pm.projects.repoNoPrimary"));
    expect(text).toContain(t("pm.projects.repoUnreachable"));
    expect(text).toContain(t("pm.projects.statusArchived"));
  });

  it("指标点击联动过滤：归档指标只剩归档项目，关注指标只剩存在不可达仓库的项目", async () => {
    const mounted = await mountList();

    const archivedMetric = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.metricArchived")));
    await archivedMetric?.trigger("click");
    await flushPromises();

    let text = mounted.wrapper.text();
    expect(text).toContain("Legacy Reporter");
    expect(text).not.toContain("Atlas Platform");

    // 回到全部，再点「需要关注」：Billing Core 有 unreachable 仓库
    const totalMetric = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.metricTotal")));
    await totalMetric?.trigger("click");
    const attentionMetric = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.metricAttention")));
    await attentionMetric?.trigger("click");
    await flushPromises();

    text = mounted.wrapper.text();
    expect(text).toContain("Billing Core");
    expect(text).not.toContain("Atlas Platform");
    // 关注过滤 chip 出现且可移除
    expect(text).toContain(t("pm.projects.attentionChip"));
  });

  it("搜索无结果呈现空态，清除过滤后恢复", async () => {
    const mounted = await mountList();

    const input = mounted.wrapper.find("input");
    await input.setValue("no-such-project-zzz");
    await flushPromises();

    expect(mounted.wrapper.text()).toContain(t("pm.projects.noResultsTitle"));

    const clearButton = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.noResultsCta")));
    await clearButton?.trigger("click");
    await flushPromises();

    expect(mounted.wrapper.text()).toContain("Atlas Platform");
  });

  it("删除是显式操作：必须经确认弹窗，确认后项目才被移除", async () => {
    const mounted = await mountList();

    // 打开第一行（Atlas Platform）的操作菜单 → Delete
    const trigger = mounted.wrapper.find('[aria-haspopup="menu"]');
    await trigger.trigger("click");
    await flushMenu();

    const deleteItem = Array.from(
      document.querySelectorAll<HTMLElement>('[role="menuitem"]')
    ).find(node => node.textContent?.includes(t("pm.projects.menuDelete")));
    expect(deleteItem).toBeTruthy();
    deleteItem?.click();
    await flushMenu();

    // 确认弹窗出现（危险 variant），项目尚未被移除（红线：未确认不生效）
    expect(document.body.textContent).toContain(t("pm.projects.deleteTitle"));
    expect(mounted.wrapper.text()).toContain("Atlas Platform");

    const dialog = mounted.wrapper.findComponent(ConfirmationDialog);
    expect(dialog.exists()).toBe(true);
    dialog.vm.$emit("confirm");
    await flushPromises();

    expect(mounted.wrapper.text()).not.toContain("Atlas Platform");
  });

  it("加载失败呈现错误态，重试成功后恢复列表", async () => {
    let shouldFail = true;
    const loader = () =>
      shouldFail
        ? Promise.reject(new Error("network down"))
        : loadProjectEntries();

    const mounted = await mountList({ loader });

    expect(mounted.wrapper.text()).toContain(t("pm.projects.errorTitle"));

    const retryButton = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.errorCta")));
    shouldFail = false;
    await retryButton?.trigger("click");
    await flushPromises();

    expect(mounted.wrapper.text()).toContain("Atlas Platform");
    expect(mounted.wrapper.text()).not.toContain(t("pm.projects.errorTitle"));
  });

  it("点击项目行打开项目总控台，并携带项目上下文 query", async () => {
    const mounted = await mountList();

    const row = mounted.wrapper.find(".proj-row");
    await row.trigger("click");
    await flushPromises();

    // 总控台以 ?project_id= 为数据真源（CommandCenterView 只认 URL query），
    // 不带 query 会命中「请先在顶栏选择一个项目」空态。
    // 懒路由组件的动态导入跨宏任务，flushPromises 等不到导航落定
    await waitForRoute(mounted.router, "/project/command-center");
    expect(mounted.router.currentRoute.value.path).toBe(
      "/project/command-center"
    );
    expect(mounted.router.currentRoute.value.query.project_id).toBe("proj-001");
  });

  it("删除接真 API：确认后调注入的 deleter，成功才移除；失败保留条目", async () => {
    const deletedIds: string[] = [];
    const mounted = await mountList({
      deleter: (id: string) => {
        deletedIds.push(id);
        return Promise.resolve();
      }
    });

    // 打开第一行操作菜单 → 删除 → 确认
    const trigger = mounted.wrapper.find('[aria-haspopup="menu"]');
    await trigger.trigger("click");
    await flushMenu();
    const deleteItem = Array.from(
      document.querySelectorAll<HTMLElement>('[role="menuitem"]')
    ).find(node => node.textContent?.includes(t("pm.projects.menuDelete")));
    deleteItem?.click();
    await flushMenu();
    const dialog = mounted.wrapper.findComponent(ConfirmationDialog);
    dialog.vm.$emit("confirm");
    await flushPromises();

    // deleter 被调且项目被移除
    expect(deletedIds).toEqual(["proj-001"]);
    expect(mounted.wrapper.text()).not.toContain("Atlas Platform");
    expect(document.body.textContent).not.toContain(
      t("pm.projects.deleteTitle")
    );
  });

  it("删除失败：deleter reject 时条目保留并弹错误 toast（应用级单例）", async () => {
    const mounted = await mountList({
      deleter: () => Promise.reject(new Error("boom"))
    });

    const trigger = mounted.wrapper.find('[aria-haspopup="menu"]');
    await trigger.trigger("click");
    await flushMenu();
    const deleteItem = Array.from(
      document.querySelectorAll<HTMLElement>('[role="menuitem"]')
    ).find(node => node.textContent?.includes(t("pm.projects.menuDelete")));
    deleteItem?.click();
    await flushMenu();
    const dialog = mounted.wrapper.findComponent(ConfirmationDialog);
    dialog.vm.$emit("confirm");
    await flushPromises();

    // 失败：项目仍在列表，确认弹窗已关，错误经 toast 单例透出
    expect(mounted.wrapper.text()).toContain("Atlas Platform");
    expect(document.body.textContent).not.toContain(
      t("pm.projects.deleteTitle")
    );
    const { current } = useToastState();
    expect(current.value?.variant).toBe("danger");
    expect(String(current.value?.title)).toContain("boom");
  });

  it("归档接真 API：确认菜单触发注入的 archiver，成功后进入已归档档位", async () => {
    const archivedIds: string[] = [];
    const mounted = await mountList({
      archiver: (id: string) => {
        archivedIds.push(id);
        return Promise.resolve();
      }
    });

    // 第一行（Atlas Platform）操作菜单 → 归档
    const trigger = mounted.wrapper.find('[aria-haspopup="menu"]');
    await trigger.trigger("click");
    await flushMenu();
    const archiveItem = Array.from(
      document.querySelectorAll<HTMLElement>('[role="menuitem"]')
    ).find(node => node.textContent?.includes(t("pm.projects.menuArchive")));
    expect(archiveItem).toBeTruthy();
    archiveItem?.click();
    await flushPromises();

    // archiver 被调且项目进入已归档档位（归档指标过滤后可见）
    expect(archivedIds).toEqual(["proj-001"]);
    const archivedMetric = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.metricArchived")));
    await archivedMetric?.trigger("click");
    await flushPromises();
    expect(mounted.wrapper.text()).toContain("Atlas Platform");
  });

  it("恢复接真 API：归档行菜单触发注入的 restorer，成功后回到进行中", async () => {
    const restoredIds: string[] = [];
    const mounted = await mountList({
      restorer: (id: string) => {
        restoredIds.push(id);
        return Promise.resolve();
      }
    });

    // 归档行（Legacy Reporter，proj-005）操作菜单 → 恢复
    const row = mounted.wrapper
      .findAll(".proj-row")
      .find(node => node.text().includes("Legacy Reporter"));
    expect(row).toBeTruthy();
    await row!.find('[aria-haspopup="menu"]').trigger("click");
    await flushMenu();
    const restoreItem = Array.from(
      document.querySelectorAll<HTMLElement>('[role="menuitem"]')
    ).find(node => node.textContent?.includes(t("pm.projects.menuRestore")));
    expect(restoreItem).toBeTruthy();
    restoreItem?.click();
    await flushPromises();

    // restorer 被调且项目回到进行中档位（active 指标过滤后可见）
    expect(restoredIds).toEqual(["proj-005"]);
    const activeMetric = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.metricRecent")));
    await activeMetric?.trigger("click");
    await flushPromises();
    expect(mounted.wrapper.text()).toContain("Legacy Reporter");
  });

  it("归档失败：archiver reject 时状态保留并弹错误 toast", async () => {
    const mounted = await mountList({
      archiver: () => Promise.reject(new Error("archive boom"))
    });

    const trigger = mounted.wrapper.find('[aria-haspopup="menu"]');
    await trigger.trigger("click");
    await flushMenu();
    const archiveItem = Array.from(
      document.querySelectorAll<HTMLElement>('[role="menuitem"]')
    ).find(node => node.textContent?.includes(t("pm.projects.menuArchive")));
    archiveItem?.click();
    await flushPromises();

    // 失败：项目未进入已归档档位，错误经 toast 单例透出
    const archivedMetric = mounted.wrapper
      .findAll("button")
      .find(node => node.text().includes(t("pm.projects.metricArchived")));
    await archivedMetric?.trigger("click");
    await flushPromises();
    expect(mounted.wrapper.text()).not.toContain("Atlas Platform");
    const { current } = useToastState();
    expect(current.value?.variant).toBe("danger");
    expect(String(current.value?.title)).toContain("archive boom");
  });
});
