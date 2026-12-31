<script setup lang="ts">
import { DIRECT_SHARE_NOTE, PERMANENT_SHARE_NOTE } from '../p115/p115Formatters'
import { computed, onMounted, onUnmounted, reactive, shallowRef } from 'vue'
import {
  Plus,
  Play,
  Trash2,
  RefreshCw,
  Loader2,
  Power
} from 'lucide-vue-next'
import {
  ingestApi,
  type CreateSubscriptionPayload,
  type IngestVaultMode,
  type SubscriptionItem,
  type SubscriptionKind,
  type SubscriptionMediaType
} from '../../api/ingest'
import { useConfirm, useToast } from '../../composables/useToast'
import {
  MEDIA_TYPE_OPTIONS,
  SUBSCRIPTION_KIND_OPTIONS,
  VAULT_MODE_OPTIONS,
  formatDateTime,
  getMediaTypeLabel,
  getSubscriptionKindLabel,
  getVaultModeLabel,
  normalizeKeywordList,
  parseKeywordInput
} from './ingestFormatters'

const emit = defineEmits<{
  mutated: []
}>()

const toast = useToast()
const confirmModal = useConfirm()

const items = shallowRef<readonly SubscriptionItem[]>([])
const loading = shallowRef(false)
const loadError = shallowRef('')
const submitting = shallowRef(false)
const busyId = shallowRef<number | null>(null)
const runningId = shallowRef<number | null>(null)

let listAbortController: AbortController | null = null

const form = reactive<{
  kind: SubscriptionKind
  title: string
  query: string
  tmdbId: string
  mediaType: SubscriptionMediaType
  vaultMode: IngestVaultMode
  qualityKeywords: string
  excludeKeywords: string
}>({
  kind: 'tmdb_work',
  title: '',
  query: '',
  tmdbId: '',
  mediaType: 'tv',
  vaultMode: 'direct_share',
  qualityKeywords: '',
  excludeKeywords: ''
})

const canSubmit = computed(
  () => form.title.trim().length > 0 && form.query.trim().length > 0 && !submitting.value
)

async function fetchSubscriptions() {
  listAbortController?.abort()
  const controller = new AbortController()
  listAbortController = controller
  loading.value = true
  loadError.value = ''
  try {
    const res = await ingestApi.listSubscriptions({ signal: controller.signal })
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
  form.title = ''
  form.query = ''
  form.tmdbId = ''
  form.qualityKeywords = ''
  form.excludeKeywords = ''
}

async function handleCreate() {
  if (!canSubmit.value) return
  const rawTmdb = form.tmdbId.trim()
  let parsedTmdbId: number | undefined
  if (rawTmdb) {
    const num = Number(rawTmdb)
    if (!Number.isInteger(num) || num <= 0) {
      toast.warn('TMDB ID 需填写正整数')
      return
    }
    parsedTmdbId = num
  }

  const qualityList = parseKeywordInput(form.qualityKeywords)
  const excludeList = parseKeywordInput(form.excludeKeywords)

  const payload: CreateSubscriptionPayload = {
    kind: form.kind,
    title: form.title.trim(),
    query: form.query.trim(),
    vault_mode: form.vaultMode
  }
  if (parsedTmdbId !== undefined) {
    payload.tmdb_id = parsedTmdbId
  }
  if (form.kind === 'tmdb_work') {
    payload.media_type = form.mediaType
  }
  if (qualityList.length > 0) {
    payload.quality_keywords = qualityList
  }
  if (excludeList.length > 0) {
    payload.exclude_keywords = excludeList
  }

  submitting.value = true
  try {
    await ingestApi.createSubscription(payload)
    toast.success(`已创建订阅「${payload.title}」`)
    resetForm()
    await fetchSubscriptions()
    emit('mutated')
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`创建订阅失败：${message}`)
  } finally {
    submitting.value = false
  }
}

async function handleToggleEnabled(item: SubscriptionItem) {
  if (busyId.value !== null) return
  busyId.value = item.id
  try {
    const nextEnabled = !item.enabled
    const res = await ingestApi.updateSubscription(item.id, { enabled: nextEnabled })
    const updated = res.item ?? { ...item, enabled: nextEnabled }
    items.value = items.value.map(entry => (entry.id === item.id ? updated : entry))
    toast.success(nextEnabled ? `已启用「${item.title}」` : `已暂停「${item.title}」`)
    emit('mutated')
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`更新状态失败：${message}`)
  } finally {
    busyId.value = null
  }
}

async function handleRunOnce(item: SubscriptionItem) {
  if (runningId.value !== null) return
  runningId.value = item.id
  try {
    const res = await ingestApi.runSubscription(item.id)
    if (res.ok) {
      toast.success(`巡检完成，新增入库 ${res.enqueued ?? 0} 条`)
      await fetchSubscriptions()
      emit('mutated')
    } else {
      toast.warn(`订阅「${item.title}」巡检未执行`)
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`执行巡检失败：${message}`)
  } finally {
    runningId.value = null
  }
}

async function handleDelete(item: SubscriptionItem) {
  if (busyId.value !== null) return
  const ok = await confirmModal({
    title: `删除订阅「${item.title}」`,
    message: '删除后不再自动巡检该订阅，已入库的任务与媒体不受影响。',
    confirmText: '确认删除',
    danger: true
  })
  if (!ok) return

  busyId.value = item.id
  try {
    await ingestApi.deleteSubscription(item.id)
    items.value = items.value.filter(entry => entry.id !== item.id)
    toast.info(`已删除订阅「${item.title}」`)
    emit('mutated')
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`删除订阅失败：${message}`)
  } finally {
    busyId.value = null
  }
}

onMounted(() => {
  fetchSubscriptions()
})

onUnmounted(() => {
  listAbortController?.abort()
})
</script>

<template>
  <div class="space-y-4">
    <!-- 新建订阅表单 -->
    <form class="rx-card p-5 space-y-4" @submit.prevent="handleCreate">
      <div>
        <h2 class="text-sm font-bold rx-ink">新建订阅</h2>
        <p class="text-xs rx-ink-3 mt-0.5">
          按 TMDB 作品、关键词或榜单定期搜索新资源，命中条件后自动加入入库队列。
        </p>
      </div>

      <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
        <div class="space-y-1.5">
          <label for="sub-kind" class="block text-xs font-semibold rx-ink-2">订阅类型</label>
          <select id="sub-kind" v-model="form.kind" class="rx-input w-full px-3 py-2 text-xs">
            <option v-for="opt in SUBSCRIPTION_KIND_OPTIONS" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
        </div>

        <div class="space-y-1.5">
          <label for="sub-title" class="block text-xs font-semibold rx-ink-2">标题</label>
          <input
            id="sub-title"
            v-model="form.title"
            type="text"
            placeholder="例如：庆余年 第二季"
            class="rx-input w-full px-3 py-2 text-xs"
          />
        </div>

        <div class="space-y-1.5">
          <label for="sub-query" class="block text-xs font-semibold rx-ink-2">查询词</label>
          <input
            id="sub-query"
            v-model="form.query"
            type="text"
            placeholder="传给搜索源的检索词"
            class="rx-input w-full px-3 py-2 text-xs"
          />
        </div>

        <div class="space-y-1.5">
          <label for="sub-vault-mode" class="block text-xs font-semibold rx-ink-2">导入方式</label>
          <select id="sub-vault-mode" aria-describedby="sub-vault-mode-note" v-model="form.vaultMode" class="rx-input w-full px-3 py-2 text-xs">
            <option v-for="opt in VAULT_MODE_OPTIONS" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
          <p id="sub-vault-mode-note" class="text-xs rx-ink-2">
            {{ form.vaultMode === 'direct_share' ? DIRECT_SHARE_NOTE : PERMANENT_SHARE_NOTE }}
          </p>
        </div>

        <div class="space-y-1.5">
          <label for="sub-tmdb-id" class="block text-xs font-semibold rx-ink-2">TMDB ID（可选）</label>
          <input
            id="sub-tmdb-id"
            v-model="form.tmdbId"
            type="text"
            inputmode="numeric"
            placeholder="例如：93405"
            class="rx-input w-full px-3 py-2 text-xs font-mono"
          />
        </div>

        <div v-if="form.kind === 'tmdb_work'" class="space-y-1.5">
          <label for="sub-media-type" class="block text-xs font-semibold rx-ink-2">作品类型</label>
          <select id="sub-media-type" v-model="form.mediaType" class="rx-input w-full px-3 py-2 text-xs">
            <option v-for="opt in MEDIA_TYPE_OPTIONS" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
        </div>

        <div class="space-y-1.5">
          <label for="sub-quality" class="block text-xs font-semibold rx-ink-2">画质保留词（可选）</label>
          <input
            id="sub-quality"
            v-model="form.qualityKeywords"
            type="text"
            placeholder="逗号分隔，如：4K, 2160p, REMUX"
            class="rx-input w-full px-3 py-2 text-xs"
          />
        </div>

        <div class="space-y-1.5">
          <label for="sub-exclude" class="block text-xs font-semibold rx-ink-2">排除词（可选）</label>
          <input
            id="sub-exclude"
            v-model="form.excludeKeywords"
            type="text"
            placeholder="逗号分隔，如：TC, 枪版, 预告"
            class="rx-input w-full px-3 py-2 text-xs"
          />
        </div>
      </div>

      <div class="flex justify-end">
        <button type="submit" :disabled="!canSubmit" class="rx-btn rx-btn-primary">
          <Loader2 v-if="submitting" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
          <Plus v-else class="w-3.5 h-3.5" aria-hidden="true" />
          <span>{{ submitting ? '保存中…' : '新增订阅' }}</span>
        </button>
      </div>
    </form>

    <!-- 订阅列表 -->
    <div class="rx-card overflow-hidden">
      <div class="px-5 py-3.5 border-b border-[var(--rx-border)] flex items-center justify-between gap-2">
        <span class="text-xs font-semibold rx-ink">已配置订阅</span>
        <div class="flex items-center gap-2 text-xs rx-ink-3 font-mono tabular-nums">
          <span>共 {{ items.length.toLocaleString() }} 条</span>
          <button type="button" :disabled="loading" class="rx-btn px-2.5 py-1" @click="fetchSubscriptions">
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
        订阅列表加载失败：{{ loadError }}
      </div>

      <div tabindex="0" role="region" aria-label="订阅规则列表" class="overflow-x-auto">
        <table class="w-full text-left border-collapse">
          <thead class="bg-[var(--rx-surface-well)] text-xs rx-ink-3 border-b border-[var(--rx-border)]">
            <tr>
              <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap">订阅项</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">类型</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">入库模式</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">过滤词</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">状态</th>
              <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap text-right">操作</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-[var(--rx-border)] text-xs">
            <tr v-if="loading && items.length === 0">
              <td colspan="6" class="px-5 py-10 text-center rx-ink-3">
                <span class="inline-flex items-center gap-2">
                  <Loader2 class="w-4 h-4 animate-spin rx-primary-text" aria-hidden="true" />
                  <span>正在加载订阅列表…</span>
                </span>
              </td>
            </tr>
            <tr v-else-if="items.length === 0">
              <td colspan="6" class="px-5 py-10 text-center rx-ink-3">
                还没有订阅。填写要追踪的片名或关键词，再保存订阅。
              </td>
            </tr>

            <tr
              v-for="item in items"
              :key="item.id"
              class="hover:bg-[var(--rx-hover-wash)] transition-colors align-top"
            >
              <td class="px-4 py-3 min-w-[200px] max-w-[300px]">
                <div class="font-semibold rx-ink break-words">
                  {{ item.title }}
                </div>
                <div v-if="item.query" class="text-[11px] font-mono rx-ink-3 mt-0.5 break-all">
                  查询词：{{ item.query }}
                </div>
                <div
                  v-if="item.tmdb_id || item.last_checked_at || item.last_run_at"
                  class="flex flex-wrap items-center gap-2 text-[11px] font-mono rx-ink-3 mt-1"
                >
                  <span v-if="item.tmdb_id">
                    TMDB #{{ item.tmdb_id }}{{ item.media_type ? ` (${getMediaTypeLabel(item.media_type)})` : '' }}
                  </span>
                  <span v-if="item.last_checked_at || item.last_run_at">
                    上次巡检 {{ formatDateTime(item.last_checked_at ?? item.last_run_at) }}
                  </span>
                </div>
              </td>

              <td class="px-3 py-3 whitespace-nowrap">
                <span class="rx-badge">{{ getSubscriptionKindLabel(item.kind) }}</span>
              </td>

              <td class="px-3 py-3 whitespace-nowrap rx-ink-2">
                {{ getVaultModeLabel(item.vault_mode) }}
              </td>

              <td class="px-3 py-3 min-w-[160px] max-w-[260px]">
                <div class="flex flex-wrap gap-1">
                  <span
                    v-for="kw in normalizeKeywordList(item.quality_keywords)"
                    :key="`q-${kw}`"
                    class="rx-badge rx-badge-primary text-[10px]"
                  >
                    +{{ kw }}
                  </span>
                  <span
                    v-for="kw in normalizeKeywordList(item.exclude_keywords)"
                    :key="`e-${kw}`"
                    class="rx-badge rx-badge-danger text-[10px]"
                  >
                    -{{ kw }}
                  </span>
                  <span
                    v-if="
                      normalizeKeywordList(item.quality_keywords).length === 0 &&
                      normalizeKeywordList(item.exclude_keywords).length === 0
                    "
                    class="rx-ink-3"
                  >
                    -
                  </span>
                </div>
              </td>

              <td class="px-3 py-3 whitespace-nowrap">
                <button
                  type="button"
                  :disabled="busyId === item.id"
                  :aria-pressed="item.enabled"
                  class="rx-btn px-2.5 py-1 text-[11px]"
                  :class="item.enabled ? 'rx-btn-soft' : ''"
                  @click="handleToggleEnabled(item)"
                >
                  <Power class="w-3 h-3" :class="item.enabled ? 'rx-signal-text' : 'rx-ink-3'" aria-hidden="true" />
                  <span>{{ item.enabled ? '已启用' : '已暂停' }}</span>
                </button>
              </td>

              <td class="px-4 py-3 whitespace-nowrap text-right">
                <div class="inline-flex items-center justify-end gap-1.5">
                  <button
                    type="button"
                    :disabled="runningId === item.id || busyId === item.id"
                    class="rx-btn rx-btn-soft px-2.5 py-1 text-[11px]"
                    @click="handleRunOnce(item)"
                  >
                    <Loader2 v-if="runningId === item.id" class="w-3 h-3 animate-spin" aria-hidden="true" />
                    <Play v-else class="w-3 h-3" aria-hidden="true" />
                    <span>立即巡检</span>
                  </button>

                  <button
                    type="button"
                    :disabled="busyId === item.id || runningId === item.id"
                    class="rx-btn rx-btn-danger px-2.5 py-1 text-[11px]"
                    @click="handleDelete(item)"
                  >
                    <Trash2 class="w-3 h-3" aria-hidden="true" />
                    <span>删除</span>
                  </button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>
