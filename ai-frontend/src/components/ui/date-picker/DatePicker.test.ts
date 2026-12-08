// @vitest-environment happy-dom
import { mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";

import { i18n } from "@/lib/i18n";
import DatePicker from "./DatePicker.vue";

describe("DatePicker", () => {
  beforeEach(() => {
    i18n.global.locale.value = "zh-CN";
  });
  it("默认渲染 label / 值 / 帮助文案", () => {
    const w = mount(DatePicker, { props: {}, global: { plugins: [i18n] } });
    expect(w.text()).toContain("截止日期");
    expect(w.text()).toContain("选择日期");
    expect(w.text()).toContain("日期格式：YYYY-MM-DD");
  });

  it("open=false 不渲染日历；open=true 渲染 6×7 网格与页脚", () => {
    const closed = mount(DatePicker, {
      props: {},
      global: { plugins: [i18n] }
    });
    expect(closed.find(".ui-datepicker__calendar").exists()).toBe(false);

    const open = mount(DatePicker, {
      props: { open: true },
      global: { plugins: [i18n] }
    });
    expect(open.text()).toContain("2026年11月");
    expect(open.text()).toContain("今天");
    expect(open.text()).toContain("清除");
    expect(open.findAll(".ui-datepicker__week").length).toBe(7);
  });

  it("点击日期发出 select 并回填值、收起日历", async () => {
    const w = mount(DatePicker, {
      props: { open: true, selectedDay: "18" },
      global: { plugins: [i18n] }
    });
    const dayButtons = w.findAll("button").filter(b => b.text() === "19");
    await dayButtons[0]!.trigger("click");
    expect(w.emitted("select")?.[0]).toEqual(["19"]);
    expect(w.emitted("update:modelValue")?.[0]).toEqual(["19"]);
    expect(w.emitted("update:open")?.[0]).toEqual([false]);
  });

  it("error 覆盖帮助文案并切换 danger 色", () => {
    const w = mount(DatePicker, {
      props: { error: "Choose a date after today." },
      global: { plugins: [i18n] }
    });
    expect(w.text()).toContain("Choose a date after today.");
    expect(w.html()).toContain("is-error");
  });

  it("disabled 时字段禁用", () => {
    const w = mount(DatePicker, {
      props: { disabled: true },
      global: { plugins: [i18n] }
    });
    expect(
      w.find("button.ui-datepicker__field").attributes("disabled")
    ).toBeDefined();
  });
});
