<script setup>
import { ref, computed, watch, nextTick, onBeforeUnmount } from 'vue'
import { Search, ArrowRight, Film, Loader2 } from 'lucide-vue-next'
import { adminApi } from '../../api/admin'
import { COMMAND_PALETTE_ENTRIES } from '../workspaces/workspaceConfig'

const props = defineProps({
  open: { type: Boolean, default: false },
  entries: {
    type: Array,
    default: () => COMMAND_PALETTE_ENTRIES
  }
})

const emit = defineEmits(['close', 'navigate', 'open-media'])

const query = ref('')
const inputRef = ref(null)
const modalRef = ref(null)
const mediaResults = ref([])
const searchingMedia = ref(false)
const searchError = ref('')
let searchTimer = null
let searchAbortController = null
let searchSeq = 0
let previouslyFocusedEl = null

function cancelPendingSearch() {
  searchSeq += 1
  if (searchTimer) {
    clearTimeout(searchTimer)
    searchTimer = null
  }
  if (searchAbortController) {
    searchAbortController.abort()
    searchAbortController = null
  }
}

function getFocusableElements() {
  if (!modalRef.value) return []
  return Array.from(
    modalRef.value.querySelectorAll(
      'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
    )
  ).filter((el) => el.offsetParent !== null)
}

function handleDialogKeydown(e) {
  if (e.key === 'Escape') {
    e.stopPropagation()
    emit('close')
    return
  }
  if (e.key !== 'Tab') return
  const focusables = getFocusableElements()
  if (!focusables.length) {
    e.preventDefault()
    return
  }
  const first = focusables[0]
  const last = focusables[focusables.length - 1]
  if (e.shiftKey) {
    if (document.activeElement === first || !modalRef.value?.contains(document.activeElement)) {
      e.preventDefault()
      last.focus()
    }
  } else if (document.activeElement === last || !modalRef.value?.contains(document.activeElement)) {
    e.preventDefault()
    first.focus()
  }
}

function runMediaSearch(trimmed) {
  cancelPendingSearch()
  if (!props.open || !trimmed) {
    mediaResults.value = []
    searchError.value = ''
    searchingMedia.value = false
    return
  }
  const seq = searchSeq
  mediaResults.value = []
  searchError.value = ''
  searchingMedia.value = true
  searchTimer = setTimeout(async () => {
    const controller = new AbortController()
    searchAbortController = controller
    try {
      const res = await adminApi.listMedia(
        { keyword: trimmed, limit: 5, offset: 0 },
        { signal: controller.signal }
      )
      if (seq !== searchSeq || !props.open) return
      mediaResults.value = Array.isArray(res?.items) ? res.items : []
      searchError.value = ''
    } catch (err) {
      if (err?.name === 'AbortError' || seq !== searchSeq || !props.open) return
      mediaResults.value = []
      searchError.value = err?.message || '作品搜索失败，请稍后重试'
    } finally {
      if (seq === searchSeq && props.open) {
        searchingMedia.value = false
      }
      if (searchAbortController === controller) {
        searchAbortController = null
      }
    }
  }, 220)
}

const filteredPages = computed(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return props.entries
  return props.entries.filter((entry) => {
    const haystack = [
      entry.label,
      entry.groupTitle,
      entry.description || '',
      ...(entry.keywords || [])
    ]
      .join(' ')
      .toLowerCase()
    return haystack.includes(q)
  })
})

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      previouslyFocusedEl = document.activeElement instanceof HTMLElement ? document.activeElement : null
      cancelPendingSearch()
      query.value = ''
      mediaResults.value = []
      searchError.value = ''
      searchingMedia.value = false
      nextTick(() => {
        inputRef.value?.focus()
      })
    } else {
      cancelPendingSearch()
      searchingMedia.value = false
      if (previouslyFocusedEl && previouslyFocusedEl.isConnected) {
        previouslyFocusedEl.focus()
      }
      previouslyFocusedEl = null
    }
  }
)

watch(query, (val) => {
  runMediaSearch(val.trim())
})

onBeforeUnmount(() => {
  cancelPendingSearch()
})

function handleSelectEntry(entry) {
  emit('navigate', { workspace: entry.workspace, subTab: entry.subTab })
  emit('close')
}

function handleSelectMedia(media) {
  emit('open-media', media.id)
  emit('close')
}
</script>

<template>
  <div
    v-if="open"
    role="dialog"
    aria-modal="true"
    aria-label="全局直达搜索"
    class="rx-overlay fixed inset-0 z-50 flex items-start justify-center pt-[10vh] px-4"
    @click.self="emit('close')"
    @keydown="handleDialogKeydown"
  >
    <div
      ref="modalRef"
      class="rx-modal w-full max-w-xl rounded-[20px] overflow-hidden flex flex-col max-h-[76vh]"
    >
      <!-- 搜索输入栏 -->
      <div class="flex items-center gap-3 px-4 py-3.5 border-b border-[var(--rx-border)] focus-within:border-[var(--rx-primary)] transition-colors">
        <Search class="w-4 h-4 rx-ink-3 shrink-0" aria-hidden="true" />
        <input
          ref="inputRef"
          v-model="query"
          type="text"
          aria-label="搜索作品名称或直达功能"
          placeholder="搜作品名或功能（如：115、PanSou、图片缓存、自定义栏目）…"
          class="rx-input-frameless flex-1 bg-transparent border-0 outline-none focus-visible:outline-none text-sm rx-ink placeholder:text-[var(--rx-ink-3)]"
        />
        <Loader2 v-if="searchingMedia" class="w-4 h-4 rx-primary-text animate-spin shrink-0" aria-hidden="true" />
        <button
          type="button"
          aria-label="关闭全局搜索"
          @click="emit('close')"
          class="px-2 py-0.5 rounded-md text-[10px] font-mono font-semibold rx-well rx-ink-3 hover:text-[var(--rx-ink)] cursor-pointer"
        >
          ESC
        </button>
      </div>

      <!-- 搜索结果列表 -->
      <div class="overflow-y-auto p-2.5 space-y-3">
        <!-- 匹配作品 -->
        <div v-if="mediaResults.length" class="space-y-1">
          <div class="px-2.5 text-[10px] font-bold uppercase tracking-wider rx-ink-3">
            匹配作品
          </div>
          <button
            v-for="item in mediaResults"
            :key="item.id"
            type="button"
            @click="handleSelectMedia(item)"
            class="w-full flex items-center justify-between gap-3 px-3 py-2.5 rounded-xl text-left hover:bg-[var(--rx-primary-soft)] transition-colors cursor-pointer group"
          >
            <div class="flex items-center gap-2.5 min-w-0">
              <Film class="w-4 h-4 rx-primary-text shrink-0" aria-hidden="true" />
              <div class="min-w-0">
                <div class="text-xs font-semibold rx-ink truncate">
                  {{ item.title }}
                  <span v-if="item.year" class="font-normal rx-ink-3 ml-1">({{ item.year }})</span>
                </div>
                <div class="text-[11px] rx-ink-3 font-mono truncate">
                  {{ item.category || '影视' }} · {{ item.tmdb_id ? `TMDB #${item.tmdb_id}` : '未匹配 TMDB' }}
                </div>
              </div>
            </div>
            <ArrowRight class="w-3.5 h-3.5 rx-ink-3 group-hover:text-[var(--rx-primary)] shrink-0" aria-hidden="true" />
          </button>
        </div>

        <!-- 工作台与子功能直达 -->
        <div v-if="filteredPages.length" class="space-y-1">
          <div class="px-2.5 text-[10px] font-bold uppercase tracking-wider rx-ink-3">
            功能直达
          </div>
          <button
            v-for="page in filteredPages"
            :key="page.id"
            type="button"
            @click="handleSelectEntry(page)"
            class="w-full flex items-center justify-between gap-3 px-3 py-2 rounded-xl text-left hover:bg-[var(--rx-primary-soft)] transition-colors cursor-pointer group"
          >
            <div class="flex items-center gap-2.5 min-w-0">
              <component
                :is="page.icon"
                class="w-4 h-4 rx-ink-3 group-hover:text-[var(--rx-primary)] shrink-0"
                aria-hidden="true"
              />
              <div class="min-w-0">
                <div class="text-xs font-semibold rx-ink truncate">{{ page.label }}</div>
                <div v-if="page.description" class="text-[11px] rx-ink-3 truncate">
                  {{ page.description }}
                </div>
              </div>
            </div>
            <span class="rx-badge text-[10px] shrink-0">{{ page.groupTitle }}</span>
          </button>
        </div>

        <div aria-live="polite" class="space-y-1">
          <div v-if="searchingMedia" class="px-2.5 py-2 text-xs rx-ink-3 flex items-center gap-2">
            <Loader2 class="w-3.5 h-3.5 rx-primary-text animate-spin shrink-0" aria-hidden="true" />
            <span>正在检索「{{ query.trim() }}」相关作品…</span>
          </div>
          <div
            v-else-if="searchError"
            class="rx-well px-3 py-2.5 flex items-center justify-between gap-3 text-xs"
          >
            <span class="rx-danger-text truncate">作品搜索失败：{{ searchError }}</span>
            <button
              type="button"
              @click="runMediaSearch(query.trim())"
              class="rx-btn rx-btn-soft px-2.5 py-1 text-[11px] shrink-0"
            >
              重试
            </button>
          </div>
          <div
            v-else-if="!filteredPages.length && !mediaResults.length"
            class="py-8 text-center text-xs rx-ink-3"
          >
            未找到与「{{ query }}」匹配的功能或作品
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
