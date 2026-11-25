import { computed, type MaybeRefOrGetter, toValue } from "vue";
import { formatTimeAgo, useTimeAgo } from "@vueuse/core";
import { useI18n } from "vue-i18n";

/**
 * 相对时间格式化（活动流、项目最近活跃时间共用）。
 *
 * 采用 VueUse useTimeAgo 模式（https://vueuse.org/core/useTimeAgo/）：
 *   - useTimeAgo 返回响应式 ComputedRef，随时间自动刷新（"刚刚"→"3 分钟前"）；
 *   - formatTimeAgo 是非响应式版本，供模板里以 `relative(iso)` 函数形式调用，
 *     保持既有调用点签名不变；
 *   - 中文文案经 messages 定制，沿用项目既有的 pm.personalHome.time.* 键。
 *
 * 只做"多久之前"的呈现，不参与任何紧急度判定 ——
 * 紧急度只能来自后端给出的逾期/截止字段（高保真稿 §6 禁止把更新时间当紧急度）。
 */

type TFunction = ReturnType<typeof useI18n>["t"];

function messagesFor(t: TFunction) {
  return {
    justNow: t("pm.personalHome.time.justNow"),
    // past/future 是模板串（VueUse 用 {n} 占位符填入已格式化的「数值+单位」）
    past: t("pm.personalHome.time.past"),
    future: t("pm.personalHome.time.future"),
    invalid: t("pm.personalHome.time.unknown"),
    second: (n: number) => t("pm.personalHome.time.secondsAgo", { n }),
    minute: (n: number) => t("pm.personalHome.time.minutesAgo", { n }),
    hour: (n: number) => t("pm.personalHome.time.hoursAgo", { n }),
    day: (n: number) => t("pm.personalHome.time.daysAgo", { n }),
    week: (n: number) => t("pm.personalHome.time.weeksAgo", { n }),
    month: (n: number) => t("pm.personalHome.time.monthsAgo", { n }),
    year: (n: number) => t("pm.personalHome.time.yearsAgo", { n })
  };
}

/** 非响应式：返回字符串，兼容既有 `relative(iso)` 调用点 */
export function useRelativeTime() {
  const { t, locale } = useI18n();

  function relative(iso: string | null | undefined): string {
    if (!iso) return t("pm.personalHome.time.unknown");
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return t("pm.personalHome.time.unknown");
    return formatTimeAgo(date, {
      messages: locale.value === "zh-CN" ? messagesFor(t) : undefined
    });
  }

  return { relative, locale };
}

/**
 * 响应式相对时间：入参可为 ref / getter / 字符串，随时间自动刷新文案。
 * 新代码优先用这个（useTimeAgo 的响应式模式）。
 */
export function useTimeAgoText(
  iso: MaybeRefOrGetter<string | null | undefined>
) {
  const { t, locale } = useI18n();
  const validDate = computed(() => {
    const raw = toValue(iso);
    if (!raw) return null;
    const parsed = new Date(raw);
    return Number.isNaN(parsed.getTime()) ? null : parsed;
  });

  const timeAgo = useTimeAgo(() => validDate.value ?? new Date(), {
    messages: locale.value === "zh-CN" ? messagesFor(t) : undefined
  });

  return computed(() =>
    validDate.value === null ? t("pm.personalHome.time.unknown") : timeAgo.value
  );
}
