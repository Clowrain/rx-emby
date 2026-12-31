<script setup lang="ts">
import { computed, onUnmounted, shallowRef } from 'vue'
import {
  Search,
  Loader2,
  CloudDownload,
  HardDrive
} from 'lucide-vue-next'
import {
  ingestApi,
  type IngestVaultMode,
  type SearchResultItem
} from '../../api/ingest'
import { useToast } from '../../composables/useToast'
import {
  formatSearchResultSize,
  getSearchResultLinkBadge,
  getSearchResultProvider,
  getSearchResultPublishedAt,
  getSearchResultUrl
} from './ingestFormatters'

const { providers = [] } = defineProps<{
  providers?: readonly string[]
}>()

const toast = useToast()

const query = shallowRef('')
const selectedProvider = shallowRef('')
const searching = shallowRef(false)
const searchError = shallowRef('')
const hasSearched = shallowRef(false)
const results = shallowRef<readonly SearchResultItem[]>([])
const enqueuingKey = shallowRef<string | null>(null)

let searchAbortController: AbortController | null = null

const canSearch = computed(() => query.value.trim().length > 0 && !searching.value)

async function handleSearch() {
  const trimmed = query.value.trim()
  if (!trimmed || searching.value) return

  searchAbortController?.abort()
  const controller = new AbortController()
  searchAbortController = controller

  searching.value = true
  searchError.value = ''
  hasSearched.value = true
  try {
    const res = await ingestApi.search(
      {
        query: trimmed,
        provider: selectedProvider.value || undefined
      },
      { signal: controller.signal }
    )
    results.value = Array.isArray(res.items) ? res.items : []
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return
    results.value = []
    searchError.value = err instanceof Error ? err.message : String(err)
  } finally {
    if (searchAbortController === controller) {
      searchAbortController = null
    }
    searching.value = false
  }
}

function getRowKey(item: SearchResultItem, index: number): string {
  return `${getSearchResultUrl(item)}#${index}`
}

async function handleEnqueue(item: SearchResultItem, index: number, mode: IngestVaultMode) {
  const url = getSearchResultUrl(item)
  if (!url) {
    toast.warn('该条目缺少可用链接，无法入库')
    return
  }
  const key = `${getRowKey(item, index)}:${mode}`
  if (enqueuingKey.value !== null) return
  enqueuingKey.value = key
  try {
    const res = await ingestApi.enqueueSearchResult({
      url,
      mode,
      receive_code: item.receive_code || undefined
    })
    if (res.created) {
      const taskHint = res.task_id != null ? `（任务 #${res.task_id}）` : ''
      toast.success(`已加入入库队列${taskHint}`)
    } else {
      toast.info('该链接已在队列中，跳过重复入库')
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`入库失败：${message}`)
  } finally {
    enqueuingKey.value = null
  }
}

onUnmounted(() => {
  searchAbortController?.abort()
})
</script>

<template>
  <div class="space-y-4">
    <!-- 搜索表单 -->
    <form class="rx-card p-5 space-y-3" @submit.prevent="handleSearch">
      <div>
        <h2 class="text-sm font-bold rx-ink">聚合搜索</h2>
        <p class="text-xs rx-ink-3 mt-0.5">
          按片名检索已接入的搜索源，命中结果可直接提交到 115 入库队列。
        </p>
      </div>

      <div class="flex flex-col sm:flex-row items-stretch sm:items-center gap-2.5">
        <div class="flex-1 min-w-0">
          <label for="ingest-search-query" class="sr-only">搜索片名关键词</label>
          <input
            id="ingest-search-query"
            v-model="query"
            type="text"
            placeholder="输入片名或关键词，例如：三体 4K"
            class="rx-input w-full px-3.5 py-2 text-xs"
          />
        </div>

        <div class="sm:w-44 shrink-0">
          <label for="ingest-search-provider" class="sr-only">搜索源</label>
          <select
            id="ingest-search-provider"
            v-model="selectedProvider"
            class="rx-input w-full px-3 py-2 text-xs"
          >
            <option value="">全部搜索源</option>
            <option v-for="p in providers" :key="p" :value="p">
              {{ p }}
            </option>
          </select>
        </div>

        <button
          type="submit"
          :disabled="!canSearch"
          class="rx-btn rx-btn-primary shrink-0"
        >
          <Loader2 v-if="searching" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
          <Search v-else class="w-3.5 h-3.5" aria-hidden="true" />
          <span>{{ searching ? '搜索中…' : '搜索' }}</span>
        </button>
      </div>
    </form>

    <!-- 搜索结果表格 -->
    <div class="rx-card overflow-hidden">
      <div class="px-5 py-3.5 border-b border-[var(--rx-border)] flex items-center justify-between gap-2">
        <span class="text-xs font-semibold rx-ink">搜索结果</span>
        <span class="text-xs font-mono tabular-nums rx-ink-3">
          共 {{ results.length.toLocaleString() }} 条
        </span>
      </div>

      <div
        v-if="searchError"
        role="alert"
        class="mx-5 mt-4 rounded-xl px-4 py-2.5 border border-[var(--rx-danger-border)] bg-[var(--rx-danger-soft)] text-xs rx-danger-text"
      >
        搜索失败：{{ searchError }}
      </div>

      <div tabindex="0" role="region" aria-label="聚合搜索结果列表" class="overflow-x-auto">
        <table class="w-full text-left border-collapse">
          <thead class="bg-[var(--rx-surface-well)] text-xs rx-ink-3 border-b border-[var(--rx-border)]">
            <tr>
              <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap">标题</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">来源</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">链接类型</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">大小</th>
              <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">发布时间</th>
              <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap text-right">直达入库</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-[var(--rx-border)] text-xs">
            <tr v-if="searching">
              <td colspan="6" class="px-5 py-10 text-center rx-ink-3">
                <span class="inline-flex items-center gap-2">
                  <Loader2 class="w-4 h-4 animate-spin rx-primary-text" aria-hidden="true" />
                  <span>正在检索资源…</span>
                </span>
              </td>
            </tr>
            <tr v-else-if="!hasSearched">
              <td colspan="6" class="px-5 py-10 text-center rx-ink-3">
                输入关键词并点击搜索，查看各搜索源返回的可用链接。
              </td>
            </tr>
            <tr v-else-if="results.length === 0">
              <td colspan="6" class="px-5 py-10 text-center rx-ink-3">
                没有找到匹配结果，可以换个关键词或切换搜索源重试。
              </td>
            </tr>

            <tr
              v-for="(item, idx) in results"
              :key="getRowKey(item, idx)"
              class="hover:bg-[var(--rx-hover-wash)] transition-colors align-top"
            >
              <td class="px-4 py-3 min-w-[240px] max-w-[420px]">
                <div class="font-semibold rx-ink break-words leading-snug">
                  {{ item.title || '未命名资源' }}
                </div>
                <div
                  v-if="getSearchResultUrl(item)"
                  class="text-[11px] font-mono rx-ink-3 truncate mt-0.5"
                  :title="getSearchResultUrl(item)"
                >
                  {{ getSearchResultUrl(item) }}
                </div>
              </td>

              <td class="px-3 py-3 whitespace-nowrap font-mono rx-ink-2">
                {{ getSearchResultProvider(item) }}
              </td>

              <td class="px-3 py-3 whitespace-nowrap">
                <span :class="getSearchResultLinkBadge(item).className">
                  {{ getSearchResultLinkBadge(item).label }}
                </span>
              </td>

              <td class="px-3 py-3 whitespace-nowrap font-mono tabular-nums rx-ink-2">
                {{ formatSearchResultSize(item) }}
              </td>

              <td class="px-3 py-3 whitespace-nowrap font-mono tabular-nums rx-ink-2">
                {{ getSearchResultPublishedAt(item) }}
              </td>

              <td class="px-4 py-3 whitespace-nowrap text-right">
                <div class="inline-flex items-center justify-end gap-1.5">
                  <button
                    type="button"
                    :disabled="enqueuingKey !== null || !getSearchResultUrl(item)"
                    class="rx-btn rx-btn-soft px-2.5 py-1 text-[11px]"
                    @click="handleEnqueue(item, idx, 'direct_share')"
                  >
                    <Loader2
                      v-if="enqueuingKey === `${getRowKey(item, idx)}:direct_share`"
                      class="w-3 h-3 animate-spin"
                      aria-hidden="true"
                    />
                    <CloudDownload v-else class="w-3 h-3" aria-hidden="true" />
                    <span>挂分享入库</span>
                  </button>

                  <button
                    type="button"
                    :disabled="enqueuingKey !== null || !getSearchResultUrl(item)"
                    class="rx-btn rx-btn-primary px-2.5 py-1 text-[11px]"
                    @click="handleEnqueue(item, idx, 'permanent_share_purge')"
                  >
                    <Loader2
                      v-if="enqueuingKey === `${getRowKey(item, idx)}:permanent_share_purge`"
                      class="w-3 h-3 animate-spin"
                      aria-hidden="true"
                    />
                    <HardDrive v-else class="w-3 h-3" aria-hidden="true" />
                    <span>无限空间入库</span>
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
