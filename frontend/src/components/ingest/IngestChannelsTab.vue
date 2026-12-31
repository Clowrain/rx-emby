<script setup lang="ts">
import { DIRECT_SHARE_NOTE, PERMANENT_SHARE_NOTE } from '../p115/p115Formatters'
import { computed, onMounted, onUnmounted, reactive, shallowRef } from 'vue'
import {
  Plus,
  Trash2,
  RefreshCw,
  Loader2
} from 'lucide-vue-next'
import {
  ingestApi,
  type ChannelRuleItem,
  type CreateChannelRulePayload,
  type IngestVaultMode
} from '../../api/ingest'
import { useConfirm, useToast } from '../../composables/useToast'
import {
  VAULT_MODE_OPTIONS,
  getVaultModeLabel,
  normalizeKeywordList,
  parseKeywordInput
} from './ingestFormatters'

const emit = defineEmits<{
  mutated: []
}>()

const toast = useToast()
const confirmModal = useConfirm()

const items = shallowRef<readonly ChannelRuleItem[]>([])
const loading = shallowRef(false)
const loadError = shallowRef('')
const submitting = shallowRef(false)
const busyId = shallowRef<number | null>(null)

let listAbortController: AbortController | null = null

const form = reactive<{
  chatId: string
  name: string
  includeKeywords: string
  excludeKeywords: string
  vaultMode: IngestVaultMode
}>({
  chatId: '',
  name: '',
  includeKeywords: '',
  excludeKeywords: '',
  vaultMode: 'direct_share'
})

const canSubmit = computed(
  () => form.chatId.trim().length > 0 && form.name.trim().length > 0 && !submitting.value
)

async function fetchChannels() {
  listAbortController?.abort()
  const controller = new AbortController()
  listAbortController = controller
  loading.value = true
  loadError.value = ''
  try {
    const res = await ingestApi.listChannels({ signal: controller.signal })
    items.value = Array.isArray(res.items) ? res.items : []
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return
    loadError.value = err instanceof Error ? err.message : String(err)
  } finally {
    if (listAbortController === controller) {
      listAbortController = null
    }
    loading.value = false
  }
}

function resetForm() {
  form.chatId = ''
  form.name = ''
  form.includeKeywords = ''
  form.excludeKeywords = ''
}

async function handleCreate() {
  if (!canSubmit.value) return
  const includeList = parseKeywordInput(form.includeKeywords)
  const excludeList = parseKeywordInput(form.excludeKeywords)

  const payload: CreateChannelRulePayload = {
    chat_id: form.chatId.trim(),
    name: form.name.trim(),
    vault_mode: form.vaultMode
  }
  if (includeList.length > 0) {
    payload.include_keywords = includeList
  }
  if (excludeList.length > 0) {
    payload.exclude_keywords = excludeList
  }

  submitting.value = true
  try {
    await ingestApi.createChannel(payload)
    toast.success(`已添加频道规则「${payload.name}」`)
    resetForm()
    await fetchChannels()
    emit('mutated')
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`添加频道规则失败：${message}`)
  } finally {
    submitting.value = false
  }
}

async function handleDelete(item: ChannelRuleItem) {
  if (busyId.value !== null) return
  const ok = await confirmModal({
    title: `删除频道规则「${item.name}」`,
    message: `删除后不再监听 ${item.chat_id} 推送的资源链接。`,
    confirmText: '确认删除',
    danger: true
  })
  if (!ok) return

  busyId.value = item.id
  try {
    await ingestApi.deleteChannel(item.id)
    items.value = items.value.filter(entry => entry.id !== item.id)
    toast.info(`已删除频道规则「${item.name}」`)
    emit('mutated')
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`删除频道规则失败：${message}`)
  } finally {
    busyId.value = null
  }
}

onMounted(() => {
  fetchChannels()
})

onUnmounted(() => {
  listAbortController?.abort()
})
</script>

<template>
  <div class="space-y-4">
    <!-- 新增频道规则表单 -->
    <form class="rx-card p-5 space-y-4" @submit.prevent="handleCreate">
      <div>
        <h2 class="text-sm font-bold rx-ink">新增 Telegram 频道监控</h2>
        <p class="text-xs rx-ink-3 mt-0.5">
          自动导入频道消息中符合关键词的链接。
        </p>
      </div>

      <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
        <div class="space-y-1.5">
          <label for="ch-chat-id" class="block text-xs font-semibold rx-ink-2">频道账号或编号</label>
          <input
            id="ch-chat-id"
            v-model="form.chatId"
            type="text"
            placeholder="例如：-1001234567890 或 @channel"
            class="rx-input w-full px-3 py-2 text-xs font-mono"
          />
        </div>

        <div class="space-y-1.5">
          <label for="ch-name" class="block text-xs font-semibold rx-ink-2">规则名称</label>
          <input
            id="ch-name"
            v-model="form.name"
            type="text"
            placeholder="例如：4K 电影分享频道"
            class="rx-input w-full px-3 py-2 text-xs"
          />
        </div>

        <div class="space-y-1.5">
          <label for="ch-vault-mode" class="block text-xs font-semibold rx-ink-2">导入方式</label>
          <select id="ch-vault-mode" aria-describedby="ch-vault-mode-note" v-model="form.vaultMode" class="rx-input w-full px-3 py-2 text-xs">
            <option v-for="opt in VAULT_MODE_OPTIONS" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
          <p id="ch-vault-mode-note" class="text-xs rx-ink-2">
            {{ form.vaultMode === 'direct_share' ? DIRECT_SHARE_NOTE : PERMANENT_SHARE_NOTE }}
          </p>
        </div>

        <div class="space-y-1.5">
          <label for="ch-include" class="block text-xs font-semibold rx-ink-2">包含关键词（可选）</label>
          <input
            id="ch-include"
            v-model="form.includeKeywords"
            type="text"
            placeholder="逗号分隔，留空则不过滤"
            class="rx-input w-full px-3 py-2 text-xs"
          />
        </div>

        <div class="space-y-1.5 sm:col-span-2">
          <label for="ch-exclude" class="block text-xs font-semibold rx-ink-2">排除关键词（可选）</label>
          <input
            id="ch-exclude"
            v-model="form.excludeKeywords"
            type="text"
            placeholder="逗号分隔，命中任意词则跳过"
            class="rx-input w-full px-3 py-2 text-xs"
          />
        </div>
      </div>

      <div class="flex justify-end">
        <button type="submit" :disabled="!canSubmit" class="rx-btn rx-btn-primary">
          <Loader2 v-if="submitting" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
          <Plus v-else class="w-3.5 h-3.5" aria-hidden="true" />
          <span>{{ submitting ? '保存中…' : '新增频道规则' }}</span>
        </button>
      </div>
    </form>

    <!-- 频道规则列表 -->
    <div class="rx-card overflow-hidden">
      <div class="px-5 py-3.5 border-b border-[var(--rx-border)] flex items-center justify-between gap-2">
        <span class="text-xs font-semibold rx-ink">已配置频道规则</span>
        <div class="flex items-center gap-2 text-xs rx-ink-3 font-mono tabular-nums">
          <span>共 {{ items.length.toLocaleString() }} 条</span>
          <button type="button" :disabled="loading" class="rx-btn px-2.5 py-1" @click="fetchChannels">
            <RefreshCw class="w-3.5 h-3.5" :class="{ 'animate-spin': loading }" aria-hidden="true" />
            <span>刷新</span>
          </button>
        </div>
      </div>

      <div
        v-if="loadError"
        role="alert"
        class="mx-5 mt-4 rounded-xl px-4 py-2.5 border border-[var(--rx-danger-border)] bg-[var(--rx-danger-soft)] text-xs rx-danger-text"
      >
        频道规则加载失败：{{ loadError }}
      </div>

      <div tabindex="0" role="region" aria-label="Telegram 频道监控规则列表" class="overflow-x-auto">
        <table class="w-full text-left border-collapse">
          <thead class="bg-[var(--rx-surface-well)] text-xs rx-ink-3 border-b border-[var(--rx-border)]">
            <tr>
              <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap">规则名称</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">Chat ID</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">入库模式</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">包含 / 排除关键词</th>
              <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap text-right">操作</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-[var(--rx-border)] text-xs">
            <tr v-if="loading && items.length === 0">
              <td colspan="5" class="px-5 py-10 text-center rx-ink-3">
                <span class="inline-flex items-center gap-2">
                  <Loader2 class="w-4 h-4 animate-spin rx-primary-text" aria-hidden="true" />
                  <span>正在加载频道规则…</span>
                </span>
              </td>
            </tr>
            <tr v-else-if="items.length === 0">
              <td colspan="5" class="px-5 py-10 text-center rx-ink-3">
                还没有监控频道。填写 Telegram 频道账号或编号，再添加频道。
              </td>
            </tr>

            <tr
              v-for="item in items"
              :key="item.id"
              class="hover:bg-[var(--rx-hover-wash)] transition-colors align-top"
            >
              <td class="px-4 py-3 font-semibold rx-ink whitespace-nowrap">
                {{ item.name }}
              </td>

              <td class="px-3 py-3 whitespace-nowrap font-mono rx-ink-2">
                {{ item.chat_id }}
              </td>

              <td class="px-3 py-3 whitespace-nowrap rx-ink-2">
                {{ getVaultModeLabel(item.vault_mode) }}
              </td>

              <td class="px-3 py-3 min-w-[160px] max-w-[300px]">
                <div class="flex flex-wrap gap-1">
                  <span
                    v-for="kw in normalizeKeywordList(item.include_keywords)"
                    :key="`i-${kw}`"
                    class="rx-badge rx-badge-primary text-[10px]"
                  >
                    +{{ kw }}
                  </span>
                  <span
                    v-for="kw in normalizeKeywordList(item.exclude_keywords)"
                    :key="`x-${kw}`"
                    class="rx-badge rx-badge-danger text-[10px]"
                  >
                    -{{ kw }}
                  </span>
                  <span
                    v-if="
                      normalizeKeywordList(item.include_keywords).length === 0 &&
                      normalizeKeywordList(item.exclude_keywords).length === 0
                    "
                    class="rx-ink-3"
                  >
                    -
                  </span>
                </div>
              </td>

              <td class="px-4 py-3 whitespace-nowrap text-right">
                <button
                  type="button"
                  :disabled="busyId === item.id"
                  class="rx-btn rx-btn-danger px-2.5 py-1 text-[11px]"
                  @click="handleDelete(item)"
                >
                  <Trash2 class="w-3 h-3" aria-hidden="true" />
                  <span>删除</span>
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>
