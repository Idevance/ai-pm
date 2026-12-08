// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { VueWrapper } from "@vue/test-utils";
import { flushPromises } from "@vue/test-utils";
import { createMemoryHistory, createRouter } from "vue-router";
import { mountShell, settle, waitForRoute } from "@/lib/test-utils";
import { i18n } from "@/lib/i18n";
import { buildRoutes } from "@/router";

import ProductCreateView from "./ProductCreateView.vue";

/**
 * 创建流程页契约（TEAM-COLLAB Greenfield，2026-12-09 简化为 C1→C2）：
 *   - 两步向导：基本信息 → Review 提交；
 *   - Product key = 只读派生预览（PA-07 §4.8，服务端权威生成）；
 *   - 提交载荷 = { name }——创建者即初始 Product Owner（责任记录，非读取 ACL）；
 *   - 任意 Team Member 可进入（Team Owner-only 准入废止）。
 */
const TEAM_ID = "00000000-0000-0000-0000-000000000010";
const PRODUCT_ID = "00000000-0000-0000-0000-000000000020";

const mountedWrappers: VueWrapper[] = [];

const createProduct = vi.fn();
const fetchTeamContext = vi.fn();

vi.mock("@/api/team", () => ({
  listTeamMembers: vi.fn(),
  fetchTeamContext: (...args: unknown[]) => fetchTeamContext(...args)
}));

vi.mock("@/api/products", () => ({
  createProduct: (...args: unknown[]) => createProduct(...args),
  listProducts: vi.fn(),
  listProductMembers: vi.fn(),
  listProductLinks: vi.fn(),
  fetchProduct: vi.fn(),
  addProductMember: vi.fn(),
  removeProductMember: vi.fn(),
  appointProductOwner: vi.fn(),
  demoteProductOwner: vi.fn(),
  setProductLifecycle: vi.fn(),
  createProductLink: vi.fn(),
  endProductLink: vi.fn()
}));

vi.mock("@/components/ui/toast", () => ({
  useToast: () => ({ toast: vi.fn() })
}));

async function mountAt() {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: buildRoutes()
  });
  await router.push("/settings/team/products/create");
  await router.isReady();
  const wrapper = mountShell(ProductCreateView, {
    global: { plugins: [router] }
  });
  mountedWrappers.push(wrapper);
  await flushPromises();
  return { wrapper, router };
}

function contextFor(role: "owner" | "member") {
  return {
    principal_id: "p-owner",
    display_name: "Alex Morgan",
    is_active: true,
    is_admin: role === "owner",
    tenant_id: "00000000-0000-0000-0000-000000000099",
    team_role: role,
    team: {
      id: TEAM_ID,
      name: "Platform Engineering",
      slug: "PE",
      description: null
    },
    onboarding_required: false,
    memberships: [
      {
        team_id: TEAM_ID,
        team_name: "Platform Engineering",
        role,
        status: "active"
      }
    ]
  };
}

afterEach(() => {
  for (const wrapper of mountedWrappers.splice(0)) {
    wrapper.unmount();
  }
  document.body.innerHTML = "";
});

beforeEach(() => {
  vi.clearAllMocks();
  i18n.global.locale.value = "en";
  fetchTeamContext.mockResolvedValue(contextFor("owner"));
});

describe("ProductCreateView", () => {
  it("derives the key preview from the name and advances to review", async () => {
    const { wrapper } = await mountAt();
    expect(wrapper.find("[data-testid='create-steps']").exists()).toBe(true);
    // key 只读派生预览（PA-07 §4.8 架构决策覆盖设计稿输入框）。
    const nameInput = wrapper.find("[data-test='create-name'] input");
    await nameInput.setValue("World View");
    expect(
      (
        wrapper.find("[data-test='create-key-preview']")
          .element as HTMLInputElement
      ).querySelector("input")!.value
    ).toBe("WORLD-VIEW");
    expect(
      (
        wrapper.find("[data-test='create-key-preview']")
          .element as HTMLInputElement
      ).querySelector("input")!.disabled
    ).toBe(true);
    expect(wrapper.text()).toContain("Platform Engineering");
    await wrapper.find("[data-test='create-review']").trigger("click");
    await flushPromises();
    // Review 复核明细（创建者即初始 Owner）。
    const review = wrapper.find("[data-testid='create-review-details']");
    expect(review.text()).toContain("WORLD-VIEW");
    expect(review.text()).toContain("Alex Morgan");
  });

  it("submits { name } (creator becomes initial owner) and deep-links the overview", async () => {
    createProduct.mockResolvedValue({
      id: PRODUCT_ID,
      team_id: TEAM_ID,
      key: "NOTI",
      name: "Notification service",
      description: null,
      status: "normal",
      updated_at: "2026-11-21T00:00:00Z"
    });
    const { wrapper, router } = await mountAt();
    await wrapper
      .find("[data-test='create-name'] input")
      .setValue("Notification service");
    await wrapper.find("[data-test='create-review']").trigger("click");
    await flushPromises();
    await wrapper.find("[data-test='create-submit']").trigger("click");
    await settle();
    expect(createProduct).toHaveBeenCalledWith(TEAM_ID, {
      name: "Notification service"
    });
    await waitForRoute(router, `/settings/team/products/${PRODUCT_ID}`);
    expect(router.currentRoute.value.path).toBe(
      `/settings/team/products/${PRODUCT_ID}`
    );
  });

  it("is accessible to plain team members (no owner-only redirect)", async () => {
    fetchTeamContext.mockResolvedValue(contextFor("member"));
    const { wrapper, router } = await mountAt();
    await settle();
    expect(router.currentRoute.value.path).toBe(
      "/settings/team/products/create"
    );
    expect(wrapper.find("[data-test='create-name']").exists()).toBe(true);
  });
});
