<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { RefreshCw } from "lucide-vue-next";

import Alert from "@/components/ui/alert/Alert.vue";
import Badge from "@/components/ui/badge/Badge.vue";
import Button from "@/components/ui/button/Button.vue";
import Card from "@/components/ui/card/Card.vue";
import EmptyState from "@/components/ui/empty-state/EmptyState.vue";
import Select from "@/components/ui/select/Select.vue";
import Textarea from "@/components/ui/textarea/Textarea.vue";
import { PageFrame } from "@/components/shell";
import {
  getHumanAttentionQueue,
  submitInteractionResponse,
  type HumanAttentionQueue,
  type InteractionItem,
  type InteractionOption
} from "@/api/execution-plans";
import { useDesignProject } from "@/views/project/design/use-design-project";
import ExecutionFrame from "./ExecutionFrame.vue";
import { formatDateTime, waitingTone } from "./execution-contract";

/**
 * 人工介入（S05-04，接真）。
 *
 * 五场景按 **waiting reason 五值**分组呈现——每值是不同的处置路径
 * （澄清 / 决策 / 审批 / 外部依赖 / 无可用执行者），不做「等待中」合并。
 * 待答交互带出问题原文（人工答复的对象）。
 *
 * 诚实缺位：权限申请（permission request）无实体表；答复动作走
 * POST /interactions/{id}/responses（本页直接提供人工答复入口）。
 */
const { t } = useI18n();
const router = useRouter();
const { projectId, hasProject } = useDesignProject();

const queue = ref<HumanAttentionQueue | null>(null);
const loading = ref(true);
const loadError = ref(false);

const selectedDecisions = reactive<Record<string, string>>({});
const responseContents = reactive<Record<string, string>>({});
const responseErrors = reactive<Record<string, string>>({});
const idempotencyKeys = reactive<Record<string, string>>({});
const submittingId = ref<string | null>(null);
const responseSuccess = ref("");

const REASONS = [
  "needs_info",
  "needs_decision",
  "needs_approval",
  "external_dependency",
  "no_executor_available"
] as const;

async function load() {
  if (!hasProject.value) {
    queue.value = null;
    loading.value = false;
    return;
  }
  loading.value = true;
  loadError.value = false;
  try {
    queue.value = await getHumanAttentionQueue(projectId.value);
  } catch {
    loadError.value = true;
    queue.value = null;
  } finally {
    loading.value = false;
  }
}

onMounted(load);
watch(projectId, load);

const interactions = computed(() => queue.value?.interactions ?? []);

function waitingBy(reason: string) {
  return (queue.value?.waiting ?? []).filter(item => item.reason === reason);
}

function openRun(runId: string) {
  void router.push(`/project/execution/runs/${runId}`);
}

function responseOptions(item: InteractionItem) {
  if (!Array.isArray(item.options)) return [];
  return item.options.filter((option: unknown): option is InteractionOption => {
    if (typeof option !== "object" || option === null) return false;
    const candidate = option as Record<string, unknown>;
    return (
      typeof candidate.value === "string" && typeof candidate.label === "string"
    );
  });
}

function canSubmitResponse(item: InteractionItem) {
  if (responseOptions(item).length > 0) {
    return Boolean(selectedDecisions[item.id]);
  }
  return !item.required_response || Boolean(responseContents[item.id]?.trim());
}

function invalidateResponse(itemId: string) {
  delete idempotencyKeys[itemId];
  responseErrors[itemId] = "";
  responseSuccess.value = "";
}

function idempotencyKey(itemId: string) {
  if (!idempotencyKeys[itemId]) {
    if (globalThis.crypto?.randomUUID) {
      idempotencyKeys[itemId] = globalThis.crypto.randomUUID();
    } else {
      const bytes = new Uint8Array(16);
      globalThis.crypto.getRandomValues(bytes);
      bytes[6] = (bytes[6] & 0x0f) | 0x40;
      bytes[8] = (bytes[8] & 0x3f) | 0x80;
      const hex = [...bytes].map(value => value.toString(16).padStart(2, "0"));
      idempotencyKeys[itemId] = [
        hex.slice(0, 4).join(""),
        hex.slice(4, 6).join(""),
        hex.slice(6, 8).join(""),
        hex.slice(8, 10).join(""),
        hex.slice(10, 16).join("")
      ].join("-");
    }
  }
  return idempotencyKeys[itemId];
}

async function submitResponse(item: InteractionItem) {
  if (!canSubmitResponse(item) || submittingId.value) return;
  const options = responseOptions(item);
  let payload: Record<string, unknown> = {};
  if (options.length > 0) {
    payload = { decision: selectedDecisions[item.id] };
  } else if (responseContents[item.id]?.trim()) {
    payload = { content: responseContents[item.id].trim() };
  }
  submittingId.value = item.id;
  responseErrors[item.id] = "";
  responseSuccess.value = "";
  try {
    await submitInteractionResponse(item.id, payload, idempotencyKey(item.id));
    delete idempotencyKeys[item.id];
    responseSuccess.value = t("s05.execution.intervention.responseSuccess");
    await load();
  } catch {
    responseErrors[item.id] = t("s05.execution.intervention.responseError");
  } finally {
    submittingId.value = null;
  }
}
</script>

<template>
  <PageFrame
    :breadcrumbs="[{ label: t('s05.execution.module') }]"
    :title="t('s05.execution.page.interventionTitle')"
    :description="t('s05.execution.page.interventionDesc')"
  >
    <template #actions>
      <Button
        variant="secondary"
        size="sm"
        data-testid="hi-refresh"
        @click="load"
      >
        <RefreshCw :size="14" />
        {{ t("s05.execution.common.refresh") }}
      </Button>
    </template>

    <ExecutionFrame>
      <Alert
        v-if="loadError"
        variant="danger"
        size="sm"
        :title="t('s05.execution.common.errorTitle')"
      />

      <p
        v-if="responseSuccess"
        class="hi-feedback hi-feedback--success"
        role="status"
      >
        {{ responseSuccess }}
      </p>

      <EmptyState
        v-if="!hasProject"
        :title="t('s05.execution.common.noProjectTitle')"
        :description="t('s05.execution.common.noProjectHint')"
      />

      <template v-else>
        <Card
          v-for="reason in REASONS"
          :key="reason"
          class="hi-section"
          :data-testid="`hi-section-${reason}`"
        >
          <template #header>
            <div class="hi-head">
              <Badge :variant="waitingTone(reason)" size="sm">
                {{ t(`s05.execution.waitingReason.${reason}`) }}
              </Badge>
              <span class="hi-count">{{ waitingBy(reason).length }}</span>
            </div>
          </template>
          <p v-if="waitingBy(reason).length === 0" class="hi-empty">
            {{ t("s05.execution.intervention.sectionEmpty") }}
          </p>
          <ul v-else class="hi-list">
            <li
              v-for="item in waitingBy(reason)"
              :key="item.id"
              class="hi-row"
              :data-testid="`hi-waiting-${item.id}`"
            >
              <span class="hi-row__title">{{ item.task_title }}</span>
              <Badge v-if="item.task_status" variant="neutral" size="sm">
                {{
                  t(
                    `s05.execution.taskStatus.${item.task_status}`,
                    item.task_status
                  )
                }}
              </Badge>
              <span class="hi-row__meta">
                {{ t("s05.execution.intervention.since") }}
                {{ formatDateTime(item.since) }}
              </span>
              <span v-if="item.deadline" class="hi-row__meta">
                {{ t("s05.execution.intervention.deadline") }}
                {{ formatDateTime(item.deadline) }}
              </span>
            </li>
          </ul>
        </Card>

        <Card class="hi-section" data-testid="hi-interactions">
          <template #header>
            {{
              t("s05.execution.intervention.interactionsTitle", {
                count: interactions.length
              })
            }}
          </template>
          <p v-if="interactions.length === 0" class="hi-empty">
            {{ t("s05.execution.intervention.interactionsEmpty") }}
          </p>
          <ul v-else class="hi-list">
            <li
              v-for="item in interactions"
              :key="item.id"
              class="hi-row"
              :data-testid="`hi-interaction-${item.id}`"
            >
              <span class="hi-row__title">{{ item.title }}</span>
              <Badge variant="warning" size="sm">
                {{
                  t(`s05.execution.waitingReason.${item.reason}`, item.reason)
                }}
              </Badge>
              <span class="hi-row__question">{{ item.question }}</span>
              <div class="hi-response" :data-testid="`hi-response-${item.id}`">
                <Select
                  v-if="responseOptions(item).length > 0"
                  v-model="selectedDecisions[item.id]"
                  :options="
                    responseOptions(item).map(option => ({
                      value: option.value,
                      label: option.label
                    }))
                  "
                  :placeholder="t('s05.execution.intervention.chooseResponse')"
                  :aria-label="t('s05.execution.intervention.responseLabel')"
                  :disabled="submittingId === item.id"
                  :data-testid="`hi-response-choice-${item.id}`"
                  @update:model-value="invalidateResponse(item.id)"
                />
                <Textarea
                  v-else
                  v-model="responseContents[item.id]"
                  size="sm"
                  :rows="3"
                  :placeholder="
                    t('s05.execution.intervention.responsePlaceholder')
                  "
                  :disabled="submittingId === item.id"
                  :data-testid="`hi-response-content-${item.id}`"
                  @update:model-value="invalidateResponse(item.id)"
                />
                <p
                  v-if="responseErrors[item.id]"
                  class="hi-feedback hi-feedback--error"
                  role="alert"
                >
                  {{ responseErrors[item.id] }}
                </p>
                <Button
                  variant="primary"
                  size="sm"
                  :disabled="
                    !canSubmitResponse(item) || submittingId === item.id
                  "
                  :data-testid="`hi-submit-${item.id}`"
                  @click="submitResponse(item)"
                >
                  {{ t("s05.execution.intervention.submitResponse") }}
                </Button>
              </div>
              <span class="hi-row__meta">
                {{ t("s05.execution.intervention.deadline") }}
                {{ formatDateTime(item.deadline_at) }}
              </span>
              <Button
                variant="ghost"
                size="sm"
                :data-testid="`hi-open-${item.id}`"
                @click="openRun(item.run_id)"
              >
                {{ t("s05.execution.common.open") }}
              </Button>
            </li>
          </ul>
        </Card>
      </template>
    </ExecutionFrame>
  </PageFrame>
</template>

<style scoped>
.hi-section {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.hi-head {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.hi-count {
  font-variant-numeric: tabular-nums;
  color: var(--ws-text-secondary);
}

.hi-empty {
  font-size: var(--font-size-caption);
  color: var(--ws-text-secondary);
}

.hi-list {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.hi-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--font-size-caption);
}

.hi-row__title {
  flex: 1;
  min-width: 140px;
  color: var(--ws-text-primary);
}

.hi-row__question {
  flex-basis: 100%;
  color: var(--ws-text-primary);
}

.hi-row__meta {
  color: var(--ws-text-secondary);
  font-variant-numeric: tabular-nums;
}

.hi-response {
  display: flex;
  flex-basis: 100%;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: var(--space-2);
  max-width: 560px;
}

.hi-response :deep(.ui-textarea) {
  flex-basis: 100%;
}

.hi-feedback {
  flex-basis: 100%;
  margin: 0;
  font-size: var(--font-size-caption);
}

.hi-feedback--success {
  color: var(--ws-color-success-text);
}

.hi-feedback--error {
  color: var(--ws-color-danger-text);
}
</style>
