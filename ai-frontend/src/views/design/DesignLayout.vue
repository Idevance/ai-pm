<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from "vue";
import { useI18n } from "vue-i18n";

import { DESIGN_PATHS } from "@/router/design";
import { applyTheme, currentTheme, useTheme } from "@/lib/theme";

/**
 * 设计系统目录外壳 —— 全屏页布局（无应用壳导航）。
 * 左侧目录导航 + 顶部标题条（含深浅主题预览切换）+ 右侧内容插槽。
 *
 * 主题预览复用壳内 useTheme()（html 级 data-theme + aipm.theme 持久化，
 * 唯一写入点），不能挂布局子树——tokens.css 别名层（--surface-* 等）
 * 声明在 :root、var() 在声明处求值，子树覆盖只影响直接消费 --ws-* 的
 * 样式，消费别名的组件不变色（2026-11-05 实测确认并修复）。
 * 进入时记录当前主题，离开时恢复——预览态不外泄到应用壳。
 */

const { t } = useI18n();

const { theme, toggleTheme } = useTheme();
const isLight = computed(() => theme.value === "light");
const themeLabel = computed(() =>
  t(isLight.value ? "design.theme.dark" : "design.theme.light")
);

/** 进入目录前的主题（卸载时恢复） */
let previousTheme: "dark" | "light" | null = null;

onMounted(() => {
  previousTheme = currentTheme();
});

onBeforeUnmount(() => {
  if (previousTheme) applyTheme(previousTheme);
});

const navSections = computed(() => [
  {
    label: t("design.index.sectionTokens"),
    items: [{ label: t("design.tokens.title"), to: DESIGN_PATHS.tokens }]
  },
  {
    label: t("design.index.sectionComponents"),
    items: [
      {
        label: t("design.components.buttons.title").split(" — ")[0],
        to: DESIGN_PATHS.components.buttons
      },
      {
        label: t("design.components.forms.title").split(" — ")[0],
        to: DESIGN_PATHS.components.forms
      },
      {
        label: t("design.components.navigation.title").split(" — ")[0],
        to: DESIGN_PATHS.components.navigation
      },
      {
        label: t("design.components.overlays.title").split(" — ")[0],
        to: DESIGN_PATHS.components.overlays
      },
      {
        label: t("design.components.feedback.title").split(" — ")[0],
        to: DESIGN_PATHS.components.feedback
      },
      {
        label: t("design.components.data.title").split(" — ")[0],
        to: DESIGN_PATHS.components.data
      },
      {
        label: t("design.components.ai.title").split(" — ")[0],
        to: DESIGN_PATHS.components.ai
      }
    ]
  },
  {
    label: t("design.index.sectionNavigation"),
    items: [
      {
        label: t("design.navigation.global.title"),
        to: DESIGN_PATHS.navigation.global
      },
      {
        label: t("design.navigation.contexts.title"),
        to: DESIGN_PATHS.navigation.contexts
      },
      {
        label: t("design.navigation.switcher.title"),
        to: DESIGN_PATHS.navigation.switcher
      },
      {
        label: t("design.navigation.states.title"),
        to: DESIGN_PATHS.navigation.states
      },
      {
        label: t("design.navigation.switching.title"),
        to: DESIGN_PATHS.navigation.switching
      },
      {
        label: t("design.navigation.library.title"),
        to: DESIGN_PATHS.navigation.library
      },
      {
        label: t("design.navigation.v2.title"),
        to: DESIGN_PATHS.navigation.v2
      }
    ]
  },
  {
    label: t("design.index.sectionShell"),
    items: [
      { label: t("design.shell.states.title"), to: DESIGN_PATHS.shell.states }
    ]
  },
  {
    label: t("design.index.sectionAiInteraction"),
    items: [
      {
        label: t("design.aiInteraction.index.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.index
      },
      {
        label: t("design.aiInteraction.base.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.base
      },
      {
        label: t("design.aiInteraction.informational.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.informational
      },
      {
        label: t("design.aiInteraction.recommendation.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.recommendation
      },
      {
        label: t("design.aiInteraction.proposal.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.proposal
      },
      {
        label: t("design.aiInteraction.question.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.question
      },
      {
        label: t("design.aiInteraction.decision.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.decision
      },
      {
        label: t("design.aiInteraction.artifact.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.artifact
      },
      {
        label: t("design.aiInteraction.action.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.action
      },
      {
        label: t("design.aiInteraction.execution.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.execution
      },
      {
        label: t("design.aiInteraction.controls.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.controls
      },
      {
        label: t("design.aiInteraction.conversation.title").split(" — ")[0],
        to: DESIGN_PATHS.aiInteraction.conversation
      }
    ]
  },
  {
    label: t("design.index.sectionSettings"),
    items: [
      {
        label: t("settings.architecture.title"),
        to: DESIGN_PATHS.settings.architecture
      },
      {
        label: t("settings.personal.landing.title"),
        to: DESIGN_PATHS.settings.personal
      },
      {
        label: t("settings.tenant.landing.title"),
        to: DESIGN_PATHS.settings.tenant
      },
      {
        label: t("settings.project.landing.title"),
        to: DESIGN_PATHS.settings.project
      },
      {
        label: t("settings.states.title"),
        to: DESIGN_PATHS.settings.states
      },
      {
        label: t("settings.components.title"),
        to: DESIGN_PATHS.settings.components
      }
    ]
  }
]);
</script>

<template>
  <div class="design-layout">
    <aside class="design-layout__rail">
      <RouterLink class="design-layout__home" :to="DESIGN_PATHS.index">
        <span class="design-layout__brand">Cognivance</span>
        <span class="design-layout__brand-sub">DESIGN CATALOG</span>
      </RouterLink>

      <nav class="design-layout__nav">
        <div
          v-for="section in navSections"
          :key="section.label"
          class="design-layout__section"
        >
          <p class="design-layout__section-title">{{ section.label }}</p>
          <RouterLink
            v-for="item in section.items"
            :key="item.to"
            class="design-layout__link"
            :to="item.to"
          >
            {{ item.label }}
          </RouterLink>
        </div>
      </nav>
    </aside>

    <div class="design-layout__main">
      <header class="design-layout__header">
        <div class="design-layout__heading">
          <slot name="title" />
        </div>
        <button
          type="button"
          class="design-layout__theme"
          :aria-pressed="isLight ? 'true' : 'false'"
          @click="toggleTheme"
        >
          {{ themeLabel }} · {{ t("design.theme.toggle") }}
        </button>
      </header>

      <main class="design-layout__content">
        <slot />
      </main>
    </div>
  </div>
</template>

<style scoped>
.design-layout {
  display: grid;
  grid-template-columns: var(--ws-sidebar-width) minmax(0, 1fr);
  /* 固定视口高：长页面滚动收敛在内容区（body overflow hidden，容器被撑高会截断） */
  height: 100dvh;
  background-color: var(--ws-canvas);
  color: var(--ws-text-primary);
  font-family: var(--font-ui);
  font-size: var(--ws-font-size-body);
}

/* 左侧目录栏：侧栏底 + 右描边（壳同构） */
.design-layout__rail {
  display: flex;
  flex-direction: column;
  gap: var(--space-4);
  padding: var(--space-4) var(--space-3);
  background-color: var(--ws-sidebar);
  border-right: var(--border-1) solid var(--ws-border);
}

.design-layout__home {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: var(--space-2) var(--space-2);
  border-radius: var(--radius-sm);
  text-decoration: none;
}

.design-layout__home:hover {
  background-color: var(--surface-raised);
}

.design-layout__brand {
  font-size: var(--font-size-body-strong);
  font-weight: var(--weight-semibold);
  color: var(--ws-text-primary);
}

.design-layout__brand-sub {
  font-family: var(--font-mono);
  font-size: var(--font-size-nano);
  color: var(--ws-text-secondary);
}

.design-layout__nav {
  display: flex;
  flex-direction: column;
  gap: var(--space-4);
  overflow-y: auto;
}

.design-layout__section {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.design-layout__section-title {
  margin: 0 0 var(--space-1);
  padding: 0 var(--space-2);
  font-family: var(--font-mono);
  font-size: var(--font-size-nano);
  color: var(--ws-text-secondary);
}

.design-layout__link {
  padding: var(--space-1) var(--space-2);
  border-radius: var(--radius-xs);
  font-size: var(--ws-font-size-caption);
  color: var(--ws-text-secondary);
  text-decoration: none;
}

.design-layout__link:hover {
  background-color: var(--surface-raised);
  color: var(--ws-text-primary);
}

.design-layout__link.router-link-active {
  background-color: var(--accent-surface);
  color: var(--ws-text-primary);
}

.design-layout__link:focus-visible,
.design-layout__home:focus-visible,
.design-layout__theme:focus-visible {
  outline: var(--size-focus-ring) solid var(--ws-accent);
  outline-offset: 0;
}

.design-layout__main {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}

.design-layout__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-4);
  padding: var(--space-3) var(--space-6);
  border-bottom: var(--border-1) solid var(--ws-border);
  background-color: var(--ws-sidebar);
}

.design-layout__heading {
  min-width: 0;
}

.design-layout__theme {
  flex: none;
  height: var(--size-control-compact);
  padding: 0 var(--space-3);
  border: var(--border-1) solid var(--ws-border);
  border-radius: var(--radius-sm);
  background-color: var(--surface-raised);
  font-family: var(--font-ui);
  font-size: var(--ws-font-size-caption);
  color: var(--ws-text-secondary);
  cursor: pointer;
}

.design-layout__theme:hover {
  color: var(--ws-text-primary);
}

.design-layout__content {
  flex: 1;
  min-width: 0;
  min-height: 0;
  padding: var(--space-6);
  overflow: auto;
}

@media (prefers-reduced-motion: reduce) {
  .design-layout__link,
  .design-layout__home,
  .design-layout__theme {
    transition: none;
  }
}
</style>
