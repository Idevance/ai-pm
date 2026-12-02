// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises } from "@vue/test-utils";
import { createMemoryHistory, createRouter } from "vue-router";

import HumanInterventionView from "./HumanInterventionView.vue";
import { mountShell } from "@/components/shell/test-utils";
import { buildRoutes } from "@/router";
import { useShellStore } from "@/stores/shell";
import type { HumanAttentionQueue } from "@/api/execution-plans";

/**
 * 人工介入（S05-04，接真）行为测试：
 * 五个 waiting reason 各自成段——每值是不同的处置路径，**不得合并**。
 */

const getHumanAttentionQueue = vi.fn();
const getExecutionOverview = vi.fn();
const submitInteractionResponse = vi.fn();

vi.mock("@/api/execution-plans", () => ({
  getHumanAttentionQueue: (...args: unknown[]) =>
    getHumanAttentionQueue(...args),
  getExecutionOverview: (...args: unknown[]) => getExecutionOverview(...args),
  submitInteractionResponse: (...args: unknown[]) =>
    submitInteractionResponse(...args)
}));

const REASONS = [
  "needs_info",
  "needs_decision",
  "needs_approval",
  "external_dependency",
  "no_executor_available"
] as const;

function queue(): HumanAttentionQueue {
  return {
    waiting: REASONS.map((reason, index) => ({
      id: `w-${index}`,
      task_id: `task-${index}`,
      task_title: `任务 ${reason}`,
      task_status: "awaiting_decision",
      task_priority: "normal",
      reason,
      questions: [],
      requested_from: null,
      since: "2026-11-10T08:00:00Z",
      deadline: null
    })),
    interactions: [
      {
        id: "interaction-1",
        task_id: "task-1",
        task_title: "需要人工澄清",
        run_id: "run-1",
        reason: "needs_info",
        title: "请补充信息",
        question: "请说明预期行为。",
        options: [],
        required_response: true,
        deadline_at: "2026-11-10T12:00:00Z",
        created_at: "2026-11-10T08:00:00Z"
      }
    ],
    approvals: []
  };
}

async function mountView() {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: buildRoutes()
  });
  await router.push("/project/execution/intervention");
  await router.isReady();
  const { wrapper } = mountShell(
    HumanInterventionView,
    { attachTo: document.body },
    router
  );
  const shell = useShellStore();
  shell.setProjects([{ id: "proj-1", name: "评测项目" }]);
  shell.setCurrentProject("proj-1");
  await flushPromises();
  return { wrapper, router };
}

beforeEach(() => {
  getHumanAttentionQueue.mockReset();
  getExecutionOverview.mockReset();
  submitInteractionResponse.mockReset();
  getHumanAttentionQueue.mockResolvedValue(queue());
  submitInteractionResponse.mockResolvedValue({
    response_id: "response-1",
    interaction_id: "interaction-1",
    status: "responded",
    replayed: false,
    continue_command_id: "command-1"
  });
  getExecutionOverview.mockResolvedValue({
    active_run_count: 0,
    waiting_count: 5,
    pending_interaction_count: 0,
    pending_approval_count: 0,
    failed_run_count: 0,
    awaiting_review_count: 0,
    total_run_count: 0,
    succeeded_run_count: 0,
    success_rate: null,
    average_duration_seconds: null,
    device_ready_count: 0,
    device_total_count: 0,
    waiting_by_reason: REASONS.map(reason => [reason, 1])
  });
});

describe("HumanInterventionView", () => {
  it("五个等待原因各自成段，逐一可辨", async () => {
    const { wrapper } = await mountView();

    for (const reason of REASONS) {
      const section = wrapper.find(`[data-testid="hi-section-${reason}"]`);
      expect(section.exists()).toBe(true);
      expect(section.text().length).toBeGreaterThan(0);
    }
  });

  it("无等待项时每段给空态而非隐藏", async () => {
    getHumanAttentionQueue.mockResolvedValue({
      waiting: [],
      interactions: [],
      approvals: []
    });
    const { wrapper } = await mountView();

    expect(wrapper.find('[data-testid="hi-section-needs_info"]').exists()).toBe(
      true
    );
  });

  it("允许用户提交自由文本答复并刷新待答队列", async () => {
    const { wrapper } = await mountView();
    const textarea = wrapper.find(
      '[data-testid="hi-response-content-interaction-1"] textarea'
    );
    await textarea.setValue("按方案 A 继续。");
    await wrapper
      .find('[data-testid="hi-submit-interaction-1"]')
      .trigger("click");
    await flushPromises();

    expect(submitInteractionResponse).toHaveBeenCalledTimes(1);
    expect(submitInteractionResponse).toHaveBeenCalledWith(
      "interaction-1",
      { content: "按方案 A 继续。" },
      expect.any(String)
    );
    expect(getHumanAttentionQueue).toHaveBeenCalledTimes(2);
    expect(wrapper.text()).toContain("答复已提交");
  });

  it("旧格式或非法 options 不会渲染损坏的选择器，回退为自由文本", async () => {
    const legacyQueue = queue();
    legacyQueue.interactions[0].options = ["A", "B"];
    getHumanAttentionQueue.mockResolvedValue(legacyQueue);
    const { wrapper } = await mountView();

    expect(
      wrapper.find('[data-testid="hi-response-choice-interaction-1"]').exists()
    ).toBe(false);
    expect(
      wrapper
        .find('[data-testid="hi-response-content-interaction-1"] textarea')
        .exists()
    ).toBe(true);
  });

  it("答复失败后修改内容会生成新的幂等键", async () => {
    submitInteractionResponse
      .mockRejectedValueOnce(new Error("temporary failure"))
      .mockResolvedValueOnce({
        response_id: "response-1",
        interaction_id: "interaction-1",
        status: "responded",
        replayed: false,
        continue_command_id: "command-1"
      });
    const { wrapper } = await mountView();
    const textarea = wrapper.find(
      '[data-testid="hi-response-content-interaction-1"] textarea'
    );
    const submit = wrapper.find('[data-testid="hi-submit-interaction-1"]');

    await textarea.setValue("先提交的答复");
    await submit.trigger("click");
    await flushPromises();
    await textarea.setValue("修改后的答复");
    await submit.trigger("click");
    await flushPromises();

    const firstKey = submitInteractionResponse.mock.calls[0][2];
    const secondKey = submitInteractionResponse.mock.calls[1][2];
    expect(firstKey).not.toBe(secondKey);
    expect(submitInteractionResponse.mock.calls[1][1]).toEqual({
      content: "修改后的答复"
    });
  });

  it("必填答复为空时禁止提交", async () => {
    const { wrapper } = await mountView();
    const submit = wrapper.find('[data-testid="hi-submit-interaction-1"]');

    expect((submit.element as HTMLButtonElement).disabled).toBe(true);
    expect(submitInteractionResponse).not.toHaveBeenCalled();
  });
});
