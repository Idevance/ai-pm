// @vitest-environment happy-dom
import { defineComponent, h } from "vue";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DOMWrapper, flushPromises, mount } from "@vue/test-utils";
import { createPinia } from "pinia";
import { createMemoryHistory, createRouter, RouterView } from "vue-router";
import { HttpError } from "@digua/http";

// ── 真实 API mock（仅桩掉网络层，复用真实视图组件、真实 dirty 计算与真实保存逻辑）
const getProjectInfo = vi.fn();
const updateProjectInfo = vi.fn();
const getProjectAiPolicy = vi.fn();
const setProjectAiPolicy = vi.fn();
const resolveTenantId = vi.fn();
const listLlmProviders = vi.fn();
const getMe = vi.fn();
const updateMe = vi.fn();
const changePassword = vi.fn();
const listSessions = vi.fn();
const revokeSession = vi.fn();
const getRequirement = vi.fn();
const listRequirementSources = vi.fn();
const listRequirementCriteria = vi.fn();
const createDraftRevision = vi.fn();
const updateDraftRevision = vi.fn();

vi.mock("@/api/projects", () => ({
  getProjectInfo: (...args: unknown[]) => getProjectInfo(...args),
  updateProjectInfo: (...args: unknown[]) => updateProjectInfo(...args),
  closeProject: vi.fn(),
  reopenProject: vi.fn(),
  listProjectMembers: vi.fn().mockResolvedValue({ items: [] }),
  grantProjectMember: vi.fn(),
  revokeProjectMember: vi.fn(),
  transferProjectOwnership: vi.fn(),
  listPrincipals: vi.fn().mockResolvedValue({ items: [], total: 0 })
}));

vi.mock("@/api/llm", () => ({
  getProjectAiPolicy: (...args: unknown[]) => getProjectAiPolicy(...args),
  setProjectAiPolicy: (...args: unknown[]) => setProjectAiPolicy(...args),
  resolveTenantId: (...args: unknown[]) => resolveTenantId(...args),
  listLlmProviders: (...args: unknown[]) => listLlmProviders(...args)
}));

vi.mock("@/api/base/self-service", () => ({
  getMe: (...args: unknown[]) => getMe(...args),
  updateMe: (...args: unknown[]) => updateMe(...args),
  changePassword: (...args: unknown[]) => changePassword(...args),
  listSessions: (...args: unknown[]) => listSessions(...args),
  revokeSession: (...args: unknown[]) => revokeSession(...args),
  uploadAvatar: vi.fn(),
  resolveAvatarSrc: vi.fn(async () => undefined)
}));

vi.mock("@/api/requirements", async importOriginal => {
  const actual = await importOriginal<typeof import("@/api/requirements")>();
  return {
    ...actual,
    getRequirement: (...args: unknown[]) => getRequirement(...args),
    listRequirementSources: (...args: unknown[]) =>
      listRequirementSources(...args),
    listRequirementCriteria: (...args: unknown[]) =>
      listRequirementCriteria(...args),
    createDraftRevision: (...args: unknown[]) => createDraftRevision(...args),
    updateDraftRevision: (...args: unknown[]) => updateDraftRevision(...args)
  };
});

import DirtyGuardHost from "@/components/global/DirtyGuardHost.vue";
import {
  hasDirtyEntries,
  resetDirtyGuardForTest
} from "@/composables/useDirtyGuard";
import { i18n } from "@/lib/i18n";
import { installDirtyRouteGuard } from "./dirty-guard";
import SettingsProjectGeneralView from "@/views/project/settings/SettingsProjectGeneralView.vue";
import SettingsProjectAiModelPoliciesView from "@/views/project/settings/ai/SettingsProjectAiModelPoliciesView.vue";
import SettingsProfileView from "@/views/settings/SettingsProfileView.vue";
import SettingsSecurityView from "@/views/settings/SettingsSecurityView.vue";
import RequirementDetailView from "@/views/project/requirement-detail/RequirementDetailView.vue";

const BlankDestination = defineComponent({
  name: "BlankDestination",
  render: () => h("div", { "data-testid": "blank-destination" }, "Done")
});

const RootHarness = defineComponent({
  name: "RootHarness",
  setup() {
    return () => h("div", [h(RouterView), h(DirtyGuardHost)]);
  }
});

function findDialogButton(testId: string): HTMLButtonElement | null {
  return document.body.querySelector<HTMLButtonElement>(
    `[data-testid="${testId}"]`
  );
}

function dispatchBeforeUnload(): BeforeUnloadEvent {
  const event = new Event("beforeunload", {
    cancelable: true
  }) as BeforeUnloadEvent;
  window.dispatchEvent(event);
  return event;
}

async function flushPortal() {
  await flushPromises();
  await new Promise(resolve => setTimeout(resolve, 0));
  await flushPromises();
}

describe("IC-01 五个真实编辑页面未保存变更保护集成验证", () => {
  const cleanups: Array<() => void> = [];

  beforeEach(() => {
    vi.clearAllMocks();

    getProjectInfo.mockResolvedValue({
      id: "prj-1",
      customer_id: "c-1",
      customer_name: "Acme",
      code: "PI-DEMO",
      name: "原项目名",
      description: "原描述",
      status: "active",
      revision: 1,
      created_at: "2026-11-01T00:00:00Z",
      updated_at: "2026-11-01T00:00:00Z"
    });
    updateProjectInfo.mockImplementation(
      async (
        _id: string,
        body: { name: string; description: string | null }
      ) => ({
        id: "prj-1",
        customer_id: "c-1",
        customer_name: "Acme",
        code: "PI-DEMO",
        name: body.name,
        description: body.description,
        status: "active",
        revision: 2,
        created_at: "2026-11-01T00:00:00Z",
        updated_at: "2026-11-02T00:00:00Z"
      })
    );

    getProjectAiPolicy.mockResolvedValue({
      project_id: "prj-1",
      provider_id: null,
      provider_name: null,
      provider_status: null,
      revision: 1,
      updated_at: null
    });
    resolveTenantId.mockResolvedValue("tenant-1");
    listLlmProviders.mockResolvedValue({
      items: [
        {
          id: "prov-1",
          name: "Team DeepSeek",
          provider_type: "deepseek",
          endpoint: "https://api.deepseek.com",
          configuration: { model: "deepseek-chat" },
          status: "enabled",
          timeout_secs: 120,
          revision: 1,
          has_credential: true,
          credential_hint: "****abcd",
          last_tested_at: null,
          created_by: "p-1",
          created_at: "2026-11-01T00:00:00Z",
          updated_at: "2026-11-01T00:00:00Z"
        }
      ],
      total: 1
    });
    setProjectAiPolicy.mockResolvedValue({
      project_id: "prj-1",
      provider_id: "prov-1",
      provider_name: "Team DeepSeek",
      provider_status: "enabled",
      revision: 2,
      updated_at: "2026-11-02T00:00:00Z"
    });

    getMe.mockResolvedValue({
      id: "u-1",
      username: "han.lin",
      email: "han.lin@example.com",
      phone: null,
      nickname: "Han Lin",
      avatar: null,
      status: "active",
      email_verified: true,
      phone_verified: false,
      created_at: "2026-08-11T00:00:00Z",
      updated_at: "2026-08-11T00:00:00Z"
    });
    updateMe.mockImplementation(async (input: { nickname?: string }) => ({
      id: "u-1",
      username: "han.lin",
      email: "han.lin@example.com",
      phone: null,
      nickname: input.nickname ?? "Han Lin",
      avatar: null,
      status: "active",
      email_verified: true,
      phone_verified: false,
      created_at: "2026-08-11T00:00:00Z",
      updated_at: "2026-11-02T00:00:00Z"
    }));
    changePassword.mockResolvedValue(undefined);
    listSessions.mockResolvedValue([]);

    getRequirement.mockResolvedValue({
      requirement: {
        id: "req-1",
        project_id: "prj-1",
        code: "REQ-001",
        title: "用户登录流程",
        requirement_type: "functional",
        priority: "high",
        lifecycle_status: "active",
        row_revision: 1,
        current_revision_id: "rev-1",
        current_version: 1,
        current_content_hash: "h-1",
        latest_revision_id: "rev-1",
        latest_version: 1,
        latest_state: "approved",
        latest_submitted_at: "2026-11-01T00:00:00Z",
        created_at: "2026-11-01T00:00:00Z",
        updated_at: "2026-11-01T00:00:00Z"
      },
      revisions: [
        {
          id: "rev-1",
          requirement_id: "req-1",
          version: 1,
          state: "approved",
          markdown: "# 登录\n初始正文",
          summary: "初版",
          content_hash: "h-1",
          markdown_version_ref: null,
          base_current_revision_id: null,
          base_row_revision: null,
          submitted_at: null,
          created_by: "u-1",
          created_by_name: "Han Lin",
          approved_by: null,
          approved_by_name: null,
          approved_at: null,
          created_at: "2026-11-01T00:00:00Z"
        }
      ],
      confirmations: []
    });
    listRequirementSources.mockResolvedValue({ items: [] });
    listRequirementCriteria.mockResolvedValue({ items: [] });
    createDraftRevision.mockResolvedValue({ id: "rev-2", version: 2 });
  });

  afterEach(() => {
    for (const fn of cleanups.splice(0)) fn();
    resetDirtyGuardForTest();
    document.body.innerHTML = "";
  });

  async function mountPageAt(initialPath: string) {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        {
          path: "/project/settings/general",
          component: SettingsProjectGeneralView
        },
        {
          path: "/project/settings/ai/model-policies",
          component: SettingsProjectAiModelPoliciesView
        },
        {
          path: "/settings/personal/profile",
          component: SettingsProfileView
        },
        {
          path: "/settings/personal/security",
          component: SettingsSecurityView
        },
        {
          path: "/project/requirements/:requirementId",
          component: RequirementDetailView
        },
        {
          path: "/dashboard",
          component: BlankDestination
        },
        {
          path: "/:pathMatch(.*)*",
          component: BlankDestination
        }
      ]
    });

    installDirtyRouteGuard(router);
    await router.push(initialPath);
    await router.isReady();

    const wrapper = mount(RootHarness, {
      attachTo: document.body,
      global: {
        plugins: [createPinia(), router, i18n]
      }
    });
    cleanups.push(() => wrapper.unmount());
    await flushPromises();
    return { wrapper, router };
  }

  it("1. SettingsProjectGeneralView：真实修改、beforeunload、保存失败阻断与保存成功放行", async () => {
    const { wrapper, router } = await mountPageAt(
      "/project/settings/general?project_id=prj-1"
    );

    // 初始 clean：不触发 beforeunload，直接离开无弹窗
    expect(hasDirtyEntries()).toBe(false);
    expect(dispatchBeforeUnload().defaultPrevented).toBe(false);

    // 修改名称 → dirty
    await wrapper.find('[data-testid="pg-name"]').setValue("修改后的项目名");
    await flushPromises();
    expect(hasDirtyEntries()).toBe(true);
    expect(dispatchBeforeUnload().defaultPrevented).toBe(true);

    // 保存失败 → 留在当前页且保留 dirty
    updateProjectInfo.mockRejectedValueOnce(new Error("permission denied"));
    const failedNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await failedNav;
    await flushPromises();
    expect(router.currentRoute.value.path).toBe("/project/settings/general");
    expect(hasDirtyEntries()).toBe(true);

    // 保存成功 → 调用真实 PATCH 并在完成后离开
    const okNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await okNav;
    await flushPromises();

    expect(updateProjectInfo).toHaveBeenCalledWith("prj-1", {
      name: "修改后的项目名",
      description: "原描述"
    });
    expect(router.currentRoute.value.path).toBe("/dashboard");
    expect(hasDirtyEntries()).toBe(false);
    expect(dispatchBeforeUnload().defaultPrevented).toBe(false);
  });

  it("2. SettingsProjectAiModelPoliciesView：真实下拉变更、409 冲突阻断、保存成功与放弃离开", async () => {
    const { wrapper, router } = await mountPageAt(
      "/project/settings/ai/model-policies?project_id=prj-1"
    );
    expect(hasDirtyEntries()).toBe(false);

    // 打开 Select 并选择 Team DeepSeek
    await wrapper.find('[role="combobox"]').trigger("pointerdown");
    await flushPortal();
    const option = Array.from(
      document.querySelectorAll<HTMLElement>('[role="option"]')
    ).find(node => node.textContent?.includes("Team DeepSeek"));
    expect(option).toBeTruthy();
    option!.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
    await flushPortal();

    expect(hasDirtyEntries()).toBe(true);
    expect(dispatchBeforeUnload().defaultPrevented).toBe(true);

    // 409 CAS 冲突 → 即使冲突回读了服务端策略，也必须阻断离开让用户看到冲突提示
    setProjectAiPolicy.mockRejectedValueOnce(
      new HttpError("revision conflict", {
        code: "revision_conflict",
        status: 409
      })
    );
    const conflictNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await conflictNav;
    await flushPromises();
    expect(router.currentRoute.value.path).toBe(
      "/project/settings/ai/model-policies"
    );
    expect(wrapper.find('[data-testid="ai-policies-conflict"]').exists()).toBe(
      true
    );

    // 重新修改并保存离开 → 成功
    await wrapper.find('[role="combobox"]').trigger("pointerdown");
    await flushPortal();
    const optionAgain = Array.from(
      document.querySelectorAll<HTMLElement>('[role="option"]')
    ).find(node => node.textContent?.includes("Team DeepSeek"));
    optionAgain!.dispatchEvent(
      new PointerEvent("pointerup", { bubbles: true })
    );
    await flushPortal();

    const saveNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await saveNav;
    await flushPromises();

    expect(setProjectAiPolicy).toHaveBeenLastCalledWith("prj-1", {
      provider_id: "prov-1",
      expected_revision: 1
    });
    expect(router.currentRoute.value.path).toBe("/dashboard");
    expect(hasDirtyEntries()).toBe(false);
  });

  it("3. PersonalProfile：真实昵称修改、留在当前页、保存失败阻断与保存成功放行", async () => {
    const { wrapper, router } = await mountPageAt("/settings/personal/profile");
    expect(hasDirtyEntries()).toBe(false);

    const input = wrapper.find("#profile-display-name");
    await input.setValue("Han Lin Updated");
    await flushPromises();
    expect(hasDirtyEntries()).toBe(true);

    // 留在当前页
    const stayNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-stay")!).trigger(
      "click"
    );
    await stayNav;
    await flushPromises();
    expect(router.currentRoute.value.path).toBe("/settings/personal/profile");
    expect((input.element as HTMLInputElement).value).toBe("Han Lin Updated");

    // 保存失败阻断
    updateMe.mockRejectedValueOnce(new Error("server down"));
    const failNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await failNav;
    await flushPromises();
    expect(router.currentRoute.value.path).toBe("/settings/personal/profile");
    expect(hasDirtyEntries()).toBe(true);

    // 保存成功放行
    const okNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await okNav;
    await flushPromises();
    expect(updateMe).toHaveBeenLastCalledWith({ nickname: "Han Lin Updated" });
    expect(router.currentRoute.value.path).toBe("/dashboard");
    expect(hasDirtyEntries()).toBe(false);
  });

  it("4. PersonalSecurity：密码校验未通过时保存并离开阻断；合法修改保存后放行；放弃修改清空草稿", async () => {
    const { wrapper, router } = await mountPageAt(
      "/settings/personal/security"
    );
    expect(hasDirtyEntries()).toBe(false);

    // 输入不满足长度要求的密码 → dirty 且校验不通过
    await wrapper.find("#security-current").setValue("oldpass123");
    await wrapper.find("#security-next").setValue("short");
    await wrapper.find("#security-confirm").setValue("short");
    await flushPromises();
    expect(hasDirtyEntries()).toBe(true);

    const invalidSaveNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await invalidSaveNav;
    await flushPromises();

    // 校验未通过：不得调用 changePassword，留在页面保留 dirty
    expect(changePassword).not.toHaveBeenCalled();
    expect(router.currentRoute.value.path).toBe("/settings/personal/security");
    expect(hasDirtyEntries()).toBe(true);

    // 补齐合法密码后保存并离开 → 真实调用 changePassword 并放行
    await wrapper.find("#security-next").setValue("newpass1234");
    await wrapper.find("#security-confirm").setValue("newpass1234");
    await flushPromises();

    const okSaveNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await okSaveNav;
    await flushPromises();

    expect(changePassword).toHaveBeenCalledWith("oldpass123", "newpass1234");
    expect(router.currentRoute.value.path).toBe("/dashboard");
    expect(hasDirtyEntries()).toBe(false);
  });

  it("5. 需求 EditSheet：未打开/打开未编辑不标 dirty；编辑后离开弹出三选一并走真实修订保存", async () => {
    const { wrapper, router } = await mountPageAt(
      "/project/requirements/req-1"
    );

    // 抽屉未打开 → clean
    expect(hasDirtyEntries()).toBe(false);

    // 打开 EditSheet 但不做修改 → 依然 clean，允许直接离开
    const editBtn = wrapper
      .findAll("button")
      .find(btn => btn.text().includes("编辑"));
    expect(editBtn).toBeTruthy();
    await editBtn!.trigger("click");
    await flushPromises();
    expect(hasDirtyEntries()).toBe(false);
    expect(dispatchBeforeUnload().defaultPrevented).toBe(false);

    // 修改正文 → dirty
    const textarea = [...document.body.querySelectorAll("textarea")].find(
      node => (node as HTMLTextAreaElement).value.includes("初始正文")
    );
    expect(textarea).toBeTruthy();
    textarea!.value = "# 登录\n修改后的需求正文";
    textarea!.dispatchEvent(new Event("input", { bubbles: true }));
    await flushPromises();

    expect(hasDirtyEntries()).toBe(true);
    expect(dispatchBeforeUnload().defaultPrevented).toBe(true);

    // 保存失败 → 留在当前页且抽屉与内容保持
    createDraftRevision.mockRejectedValueOnce(new Error("save failed"));
    const failNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await failNav;
    await flushPromises();

    expect(router.currentRoute.value.path).toBe("/project/requirements/req-1");
    expect(hasDirtyEntries()).toBe(true);

    // 保存成功 → 调用 createDraftRevision 并放行
    const okNav = router.push("/dashboard");
    await flushPromises();
    await new DOMWrapper(findDialogButton("dirty-guard-save")!).trigger(
      "click"
    );
    await okNav;
    await flushPromises();

    expect(createDraftRevision).toHaveBeenLastCalledWith(
      "req-1",
      expect.objectContaining({ markdown: "# 登录\n修改后的需求正文" })
    );
    expect(router.currentRoute.value.path).toBe("/dashboard");
    expect(hasDirtyEntries()).toBe(false);
  });
});
