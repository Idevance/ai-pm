<script setup lang="ts">
import SettingsUnsavedChangesDialog from "@/components/settings/SettingsUnsavedChangesDialog.vue";
import {
  cancelDirtyLeave,
  confirmDirtyDiscard,
  confirmDirtySave,
  useDirtyGuardPromptState
} from "@/composables/useDirtyGuard";

/**
 * 全局未保存变更三选一对话框宿主（IC-01）。
 *
 * 与 ToastHost 同级挂载在 App.vue 根部，复用 SettingsUnsavedChangesDialog，
 * 覆盖应用壳与全屏布局页面，避免仅存在于设计原型页。
 */
const promptState = useDirtyGuardPromptState();

function onOpenChange(open: boolean) {
  if (!open) {
    cancelDirtyLeave();
  }
}
</script>

<template>
  <SettingsUnsavedChangesDialog
    :open="promptState.open"
    :saving="promptState.saving"
    :auto-close="false"
    @update:open="onOpenChange"
    @save="confirmDirtySave"
    @discard="confirmDirtyDiscard"
  />
</template>
