<script setup lang="ts">
import { useI18n } from "vue-i18n";

import Button from "@/components/ui/button/Button.vue";
import Dialog from "@/components/ui/dialog/Dialog.vue";

/**
 * SettingsUnsavedChangesDialog —— 未保存更改警告（Settings Framework §6.6/§7）。
 *
 * 组合 ui/dialog（§7：不重复造弹窗）：域内跳转且有未保存更改时弹出，
 * 三选一 —— 保存后离开 / 放弃更改 / 继续编辑。不做自动静默丢弃。
 */
const props = withDefaults(
  defineProps<{
    /** 是否打开（v-model:open） */
    open: boolean;
    /** 异步保存中：锁定按钮与关闭动作，防止重复提交 */
    saving?: boolean;
    /** 点击保存/放弃后是否自动关闭；全局托管模式由宿主控制关闭时机 */
    autoClose?: boolean;
  }>(),
  {
    saving: false,
    autoClose: true
  }
);

const emit = defineEmits<{
  "update:open": [value: boolean];
  /** 保存并离开 */
  save: [];
  /** 放弃更改并离开 */
  discard: [];
}>();

const { t } = useI18n();

function onOpenChange(next: boolean) {
  if (!next && props.saving) return;
  emit("update:open", next);
}

function close() {
  if (props.saving) return;
  emit("update:open", false);
}

function onSave() {
  if (props.saving) return;
  emit("save");
  if (props.autoClose) close();
}

function onDiscard() {
  if (props.saving) return;
  emit("discard");
  if (props.autoClose) close();
}
</script>

<template>
  <Dialog
    :open="open"
    :title="t('settings.common.unsavedTitle')"
    :description="t('settings.common.unsavedDesc')"
    size="sm"
    @update:open="onOpenChange"
  >
    <template #footer>
      <div class="settings-unsaved__actions">
        <Button
          variant="ghost"
          size="sm"
          :disabled="saving"
          data-testid="dirty-guard-stay"
          @click="close"
        >
          {{ t("settings.common.keepEditing") }}
        </Button>
        <Button
          variant="tertiary"
          size="sm"
          :disabled="saving"
          data-testid="dirty-guard-discard"
          @click="onDiscard"
        >
          {{ t("settings.common.discard") }}
        </Button>
        <Button
          variant="primary"
          size="sm"
          :loading="saving"
          :disabled="saving"
          data-testid="dirty-guard-save"
          @click="onSave"
        >
          {{ t("settings.common.saveAndLeave") }}
        </Button>
      </div>
    </template>
  </Dialog>
</template>

<style scoped>
.settings-unsaved__actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
