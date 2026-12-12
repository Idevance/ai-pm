// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises } from "@vue/test-utils";

import ProjectCreateView from "./ProjectCreateView.vue";
import { mountShell, waitForRoute } from "@/components/shell/test-utils";

const createProject = vi.fn();
vi.mock("@/api/projects", () => ({
  createProject: (...args: unknown[]) => createProject(...args)
}));

const fetchTeamContext = vi.fn();
vi.mock("@/api/team", () => ({
  fetchTeamContext: (...args: unknown[]) => fetchTeamContext(...args)
}));

const TEAM_ID = "00000000-0000-0000-0000-000000007ea1";

function teamContext(memberships: Array<Record<string, unknown>>) {
  return {
    principal_id: "p-owner",
    display_name: "dev-off",
    is_active: true,
    is_admin: true,
    tenant_id: "00000000-0000-0000-0000-000000000010",
    team_role: "owner",
    team: memberships[0] ?? null,
    onboarding_required: false,
    memberships
  };
}

async function mountView() {
  const mounted = mountShell(ProjectCreateView);
  await mounted.router.isReady();
  await flushPromises();
  return mounted;
}

function findButtonByText(
  wrapper: {
    findAll: (
      sel: string
    ) => { text: () => string; trigger: (e: string) => Promise<void> }[];
  },
  text: string
) {
  const target = wrapper
    .findAll("button")
    .find(button => button.text().includes(text));
  expect(target, `button "${text}" should exist`).toBeTruthy();
  return target!;
}

describe("ProjectCreateView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    // 单 Team：自动选中 owning Team（多 Team 须显式选择）。
    fetchTeamContext.mockResolvedValue(
      teamContext([
        {
          team_id: TEAM_ID,
          team_name: "Platform Engineering",
          role: "owner",
          status: "active"
        }
      ])
    );
  });

  it("名称自动建议 Key；人工编辑后停止跟随，可用「使用建议」还原", async () => {
    const { wrapper } = await mountView();
    const inputs = wrapper.findAll("input");
    const nameInput = inputs[0];
    const keyInput = inputs[1];

    // i18n 真实命中（键 MISS 时 t() 会原样吐键名，字面量断言防恒真）
    expect(wrapper.text()).toContain("项目标识（Key）");

    await nameInput.setValue("Cognivance");
    expect((keyInput.element as HTMLInputElement).value).toBe("COGNIVANCE");

    // 人工编辑后不再跟随名称
    await keyInput.setValue("CUSTOM");
    await nameInput.setValue("Cognivance Labs");
    expect((keyInput.element as HTMLInputElement).value).toBe("CUSTOM");

    // 还原建议
    await findButtonByText(wrapper, "使用建议").trigger("click");
    expect((keyInput.element as HTMLInputElement).value).toBe("COGNIVANCE");
  });

  it("空表单提交触发必填校验且不调用 API", async () => {
    const { wrapper } = await mountView();
    await wrapper.find("form").trigger("submit");
    await flushPromises();

    expect(wrapper.text()).toContain("请填写项目名称。");
    expect(wrapper.text()).toContain("请填写项目标识。");
    expect(createProject).not.toHaveBeenCalled();
  });

  it("提交成功调用 createProject（携带 owning team_id）并直接进入项目总控台", async () => {
    createProject.mockResolvedValue({
      id: "prj-1",
      name: "Atlas Platform"
    });
    const { wrapper, router } = await mountView();

    const inputs = wrapper.findAll("input");
    await inputs[0].setValue("Atlas Platform");
    await wrapper
      .find("textarea")
      .setValue("R&D delivery workbench for platform teams");
    await wrapper.find("form").trigger("submit");
    await flushPromises();

    expect(createProject).toHaveBeenCalledWith({
      code: "ATLAS",
      name: "Atlas Platform",
      description: "R&D delivery workbench for platform teams",
      team_id: TEAM_ID
    });

    // 创建即可工作：无成功停留页，直接进入总控台（不再经过初始化总览）
    // 懒路由组件的动态导入跨宏任务，flushPromises 等不到导航落定
    await waitForRoute(router, "/project/command-center");
    expect(router.currentRoute.value.path).toBe("/project/command-center");
    expect(router.currentRoute.value.query.project_id).toBe("prj-1");
    wrapper.unmount();
  });

  it("服务端 409 冲突落在 Key 字段，表单数据保留", async () => {
    createProject.mockRejectedValue(
      Object.assign(new Error("conflict"), { status: 409 })
    );
    const { wrapper } = await mountView();

    const inputs = wrapper.findAll("input");
    await inputs[0].setValue("Atlas Platform");
    await wrapper.find("form").trigger("submit");
    await flushPromises();

    expect(wrapper.text()).toContain("该标识已被其他项目占用，请更换一个。");
    expect((inputs[0].element as HTMLInputElement).value).toBe(
      "Atlas Platform"
    );
    expect(createProject).toHaveBeenCalledTimes(1);
  });

  it("无 Team 成员行时提交被 Team 必填校验阻断", async () => {
    fetchTeamContext.mockResolvedValue(teamContext([]));
    const { wrapper } = await mountView();

    const inputs = wrapper.findAll("input");
    await inputs[0].setValue("Atlas Platform");
    await wrapper.find("form").trigger("submit");
    await flushPromises();

    expect(wrapper.text()).toContain("请选择所属团队。");
    expect(createProject).not.toHaveBeenCalled();
  });
});
