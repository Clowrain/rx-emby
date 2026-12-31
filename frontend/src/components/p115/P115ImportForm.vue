<script setup lang="ts">
import { computed, shallowRef } from 'vue'
import { CloudDownload, Eraser, Loader2, Info } from 'lucide-vue-next'
import { p115Api, type P115ImportMode } from '../../api/p115'
import { useToast } from '../../composables/useToast'
import { DIRECT_SHARE_NOTE, PERMANENT_SHARE_NOTE, parseImportUrls } from './p115Formatters'

const { configured = true } = defineProps<{
  configured?: boolean
}>()

const emit = defineEmits<{
  imported: []
}>()

const toast = useToast()

const rawUrls = shallowRef('')
const receiveCode = shallowRef('')
const mode = shallowRef<P115ImportMode>('direct_share')
const submitting = shallowRef(false)

const parsedUrls = computed(() => parseImportUrls(rawUrls.value))
const canSubmit = computed(() => parsedUrls.value.length > 0 && !submitting.value)

const modeOptions: ReadonlyArray<{
  value: P115ImportMode
  title: string
  description: string
}> = [
  {
    value: 'direct_share',
    title: '直接使用分享（不占空间）',
    description: DIRECT_SHARE_NOTE
  },
  {
    value: 'permanent_share_purge',
    title: '永久分享并自动清理源文件',
    description: PERMANENT_SHARE_NOTE
  }
]

function handleClear() {
  rawUrls.value = ''
  receiveCode.value = ''
}

async function handleSubmit() {
  if (!canSubmit.value) return
  submitting.value = true
  try {
    const trimmedCode = receiveCode.value.trim()
    const res = await p115Api.importLinks({
      urls: parsedUrls.value,
      mode: mode.value,
      receive_code: trimmedCode || undefined
    })
    const created = res.created ?? 0
    const skipped = res.skipped ?? 0
    if (created > 0) {
      toast.success(`已创建 ${created} 条任务${skipped > 0 ? `，跳过 ${skipped} 条重复或无效链接` : ''}`)
      rawUrls.value = ''
    } else {
      toast.info(`未创建新任务，跳过 ${skipped} 条重复或无效链接`)
    }
    emit('imported')
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`提交导入失败：${message}`)
  } finally {
    submitting.value = false
  }
}
</script>

<template>
  <form class="rx-card p-5 space-y-4" @submit.prevent="handleSubmit">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div>
        <h2 class="text-sm font-bold rx-ink flex items-center gap-2">
          <CloudDownload class="w-4 h-4 rx-primary-text shrink-0" aria-hidden="true" />
          <span>批量导入链接</span>
        </h2>
        <p class="text-xs rx-ink-3 mt-0.5">
          每行一条链接，磁力和 ED2K 链接请选择永久分享。
        </p>
      </div>
      <span class="rx-badge font-mono tabular-nums">
        已识别 {{ parsedUrls.length }} 条
      </span>
    </div>

    <div
      v-if="!configured"
      class="rounded-xl px-3.5 py-2.5 border border-[var(--rx-warn-border)] bg-[var(--rx-warn-soft)] flex items-center gap-2 text-xs rx-ink-2"
    >
      <Info class="w-4 h-4 rx-warn-text shrink-0" aria-hidden="true" />
      <span>请先在系统设置中连接 115 VIP 账号，导入任务才能执行。</span>
    </div>

    <div class="space-y-3">
      <div>
        <label for="p115-urls-input" class="block text-xs font-semibold rx-ink-2 mb-1.5">
          资源链接列表
        </label>
        <textarea
          id="p115-urls-input"
          v-model="rawUrls"
          rows="5"
          placeholder="https://115cdn.com/s/xxxxxx?password=abcd&#10;magnet:?xt=urn:btih:...&#10;ed2k://|file|..."
          class="rx-input w-full px-3.5 py-2.5 text-xs font-mono leading-relaxed resize-y"
        ></textarea>
      </div>

      <div class="grid grid-cols-1 lg:grid-cols-3 gap-3 items-start">
        <fieldset class="lg:col-span-2 min-w-0">
          <legend class="text-xs font-semibold rx-ink-2 mb-2">导入方式</legend>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            <label
              v-for="option in modeOptions"
              :key="option.value"
              class="rx-well px-3.5 py-3 cursor-pointer flex items-start gap-2.5 transition-colors"
              :class="
                mode === option.value
                  ? 'border-[var(--rx-primary-border)] bg-[var(--rx-primary-soft)]'
                  : 'hover:border-[var(--rx-border-strong)]'
              "
            >
              <input
                v-model="mode"
                type="radio"
                name="p115-import-mode"
                :value="option.value"
                class="mt-0.5 shrink-0"
              />
              <span class="space-y-0.5 min-w-0">
                <span class="block text-xs font-semibold rx-ink">{{ option.title }}</span>
                <span class="block text-xs rx-ink-2 leading-relaxed">{{ option.description }}</span>
              </span>
            </label>
          </div>
        </fieldset>

        <div class="space-y-1.5">
          <label for="p115-receive-code" class="block text-xs font-semibold rx-ink-2">
            默认提取码（可选）
          </label>
          <input
            id="p115-receive-code"
            v-model="receiveCode"
            type="text"
            maxlength="16"
            autocomplete="off"
            placeholder="链接未自带密码时使用"
            class="rx-input w-full px-3 py-2 text-xs font-mono"
          />
          <p class="text-[11px] rx-ink-3">
            链接本身已带提取码时，优先使用链接中的提取码。
          </p>
        </div>
      </div>
    </div>

    <div class="flex flex-wrap items-center justify-end gap-2 border-t border-[var(--rx-border)] pt-4">
      <button
        type="button"
        :disabled="submitting || (!rawUrls && !receiveCode)"
        class="rx-btn"
        @click="handleClear"
      >
        <Eraser class="w-3.5 h-3.5" aria-hidden="true" />
        <span>清空</span>
      </button>
      <button
        type="submit"
        :disabled="!canSubmit"
        class="rx-btn rx-btn-primary"
      >
        <Loader2 v-if="submitting" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
        <CloudDownload v-else class="w-3.5 h-3.5" aria-hidden="true" />
        <span>{{ submitting ? '正在提交…' : '提交导入任务' }}</span>
      </button>
    </div>
  </form>
</template>
