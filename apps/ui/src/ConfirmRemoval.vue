<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import type { AdminRequest } from '../../../packages/ui/contracts'
import type { ImpactKind } from '../../../packages/ui/admin-api'
import ImpactPreview from './ImpactPreview.vue'

const props = defineProps<{ request: AdminRequest; kind: ImpactKind; target: string; name: string; busy: boolean }>()
const emit = defineEmits<{ confirm: [] }>()
const labels = {
  resource: ['删除资源', '关联账号将失去访问权限。使用此资源的网络连接及相关远控会话会结束。'],
  user: ['删除账号', '此账号的登录、设备登记和授权会被移除。相关网络连接和远控会话会结束。'],
  grant: ['撤销桌面授权', '此账号在这台电脑上的远控会话会结束。'],
}
const action = computed(() => props.kind === 'grant' ? '撤销' : '删除')
const dialog = ref<HTMLDialogElement>(), open = ref(false)
async function review() {
  open.value = true
  await nextTick()
  dialog.value?.showModal()
}
function confirm() {
  dialog.value?.close()
  if (!props.busy) emit('confirm')
}
</script>

<template>
  <button type="button" class="secondary danger" :disabled="busy" aria-haspopup="dialog" @click="review">{{ action }}</button>
  <dialog v-if="open" ref="dialog" class="review" aria-labelledby="review-title" @close="open = false">
    <h3 id="review-title">{{ labels[kind][0] }} · {{ name }}</h3>
    <ImpactPreview :kind="kind" :target="target" :request="request" removing>{{ labels[kind][1] }}</ImpactPreview>
    <div class="actions">
      <button type="button" class="secondary" autofocus @click="dialog?.close()">取消</button>
      <button type="button" class="destructive" :disabled="busy" @click="confirm">确认{{ action }}</button>
    </div>
  </dialog>
</template>
