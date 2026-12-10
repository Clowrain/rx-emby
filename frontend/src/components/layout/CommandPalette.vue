<script setup>
import { ref, computed, watch, nextTick } from 'vue'
import { Search, Sun, Moon, Monitor, Palette, ArrowRight, Film, Loader2 } from 'lucide-vue-next'
import { useTheme } from '../../composables/useTheme'
import { adminApi } from '../../api/admin'

const props = defineProps({
  open: { type: Boolean, default: false },
  navGroups: { type: Array, required: true }
})

const emit = defineEmits(['close', 'switch-tab', 'open-media'])

const { palette, palettes, themeMode, setPalette, setThemeMode } = useTheme()

const query = ref('')
const inputRef = ref(null)
const mediaResults = ref([])
const searchingMedia = ref(false)
let searchTimer = null

const allPages = computed(() =>
  props.navGroups.flatMap((group) =>
    group.items.map((item) => ({
      ...item,
      groupTitle: group.title
    }))
  )
)

const filteredPages = computed(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return allPages.value
  return allPages.value.filter(
    (p) =>
      p.label.toLowerCase().includes(q) ||
      p.groupTitle.toLowerCase().includes(q) ||
      p.key.toLowerCase().includes(q)
  )
})

const filteredPalettes = computed(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return palettes
  return palettes.filter(
    (p) =>
      p.name.toLowerCase().includes(q) ||
      p.en.toLowerCase().includes(q) ||
      p.note.toLowerCase().includes(q) ||
      '主题'.includes(q) ||
      '配色'.includes(q)
  )
})

const showThemeModes = computed(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return true
  return ['深色', '浅色', '暗色', '亮色', '明暗', '模式', '跟随系统', '外观', 'dark', 'light', 'system', 'theme'].some(
    (kw) => kw.includes(q) || q.includes(kw)
  )
})

const hasUpperSections = computed(
  () => mediaResults.value.length > 0 || filteredPages.value.length > 0 || filteredPalettes.value.length > 0
)

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      query.value = ''
      mediaResults.value = []
      searchingMedia.value = false
      nextTick(() => {
        inputRef.value?.focus()
      })
    } else if (searchTimer) {
      clearTimeout(searchTimer)
      searchTimer = null
    }
  }
)

watch(query, (val) => {
  if (searchTimer) clearTimeout(searchTimer)
  const trimmed = val.trim()
  if (!props.open || trimmed.length < 2) {
    mediaResults.value = []
    searchingMedia.value = false
    return
  }
  searchingMedia.value = true
  searchTimer = setTimeout(async () => {
    try {
      const res = await adminApi.listMedia({ keyword: trimmed, limit: 5, offset: 0 })
      mediaResults.value = Array.isArray(res?.items) ? res.items : []
    } catch {
      mediaResults.value = []
    } finally {
      searchingMedia.value = false
    }
  }, 220)
})

function handleSelectTab(key) {
  emit('switch-tab', key)
  emit('close')
}

function handleSelectMedia(media) {
  emit('open-media', media.id)
  emit('close')
}

function handleSelectPalette(key) {
  setPalette(key)
  emit('close')
}

function handleSelectThemeMode(mode) {
  setThemeMode(mode)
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
  >
    <div class="rx-modal w-full max-w-xl rounded-[20px] overflow-hidden flex flex-col max-h-[76vh]">
      <!-- Search Input -->
      <div class="flex items-center gap-3 px-4 py-3.5 border-b border-[var(--rx-border)] focus-within:border-[var(--rx-primary)] transition-colors">
        <Search class="w-4 h-4 rx-ink-3 shrink-0" aria-hidden="true" />
        <input
          ref="inputRef"
          v-model="query"
          type="text"
          placeholder="输入影视名称、功能页或主题色板（如：海报墙、任务、冰川钴蓝）…"
          class="rx-input-frameless flex-1 bg-transparent border-0 outline-none focus-visible:outline-none text-sm rx-ink placeholder:text-[var(--rx-ink-3)]"
          @keydown.esc.stop="emit('close')"
        />
        <Loader2 v-if="searchingMedia" class="w-4 h-4 rx-primary-text animate-spin shrink-0" aria-hidden="true" />
        <button
          type="button"
          @click="emit('close')"
          class="px-2 py-0.5 rounded-md text-[10px] font-mono font-semibold rx-well rx-ink-3 hover:text-[var(--rx-ink)] cursor-pointer"
        >
          ESC
        </button>
      </div>

      <!-- Results -->
      <div class="overflow-y-auto p-2.5 space-y-3">
        <!-- Media search matches -->
        <div v-if="mediaResults.length" class="space-y-1">
          <div class="px-2.5 text-[10px] font-bold uppercase tracking-wider rx-ink-3">
            匹配影视条目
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

        <!-- Module pages -->
        <div v-if="filteredPages.length" class="space-y-1">
          <div class="px-2.5 text-[10px] font-bold uppercase tracking-wider rx-ink-3">
            功能页面直达
          </div>
          <button
            v-for="page in filteredPages"
            :key="page.key"
            type="button"
            @click="handleSelectTab(page.key)"
            class="w-full flex items-center justify-between gap-3 px-3 py-2 rounded-xl text-left hover:bg-[var(--rx-primary-soft)] transition-colors cursor-pointer group"
          >
            <div class="flex items-center gap-2.5 min-w-0">
              <component :is="page.icon" class="w-4 h-4 rx-ink-3 group-hover:text-[var(--rx-primary)] shrink-0" aria-hidden="true" />
              <span class="text-xs font-semibold rx-ink truncate">{{ page.label }}</span>
            </div>
            <span class="rx-badge text-[10px]">{{ page.groupTitle }}</span>
          </button>
        </div>

        <!-- Theme Palettes -->
        <div v-if="filteredPalettes.length" class="space-y-1.5">
          <div class="px-2.5 text-[10px] font-bold uppercase tracking-wider rx-ink-3 flex items-center gap-1.5">
            <Palette class="w-3 h-3" aria-hidden="true" />
            <span>快速切换主题色板</span>
          </div>
          <div class="grid grid-cols-2 sm:grid-cols-5 gap-1.5 px-1">
            <button
              v-for="p in filteredPalettes"
              :key="p.key"
              type="button"
              @click="handleSelectPalette(p.key)"
              class="flex items-center gap-2 px-2.5 py-2 rounded-xl border text-left text-xs font-semibold transition-all cursor-pointer"
              :class="
                palette === p.key
                  ? 'bg-[var(--rx-primary-soft)] border-[var(--rx-primary)] text-[var(--rx-primary)]'
                  : 'bg-[var(--rx-surface-well)] border-[var(--rx-border)] text-[var(--rx-ink-2)] hover:border-[var(--rx-border-strong)]'
              "
            >
              <span class="w-3.5 h-3.5 rounded-full shrink-0" :style="{ background: p.orb }"></span>
              <span class="truncate">{{ p.name }}</span>
            </button>
          </div>
        </div>

        <!-- Light / Dark / System Mode -->
        <div
          v-if="showThemeModes"
          class="space-y-1.5"
          :class="{ 'pt-2 border-t border-[var(--rx-border)]': hasUpperSections }"
        >
          <div class="px-2.5 text-[10px] font-bold uppercase tracking-wider rx-ink-3">
            外观明暗模式
          </div>
          <div class="grid grid-cols-3 gap-1.5 px-1">
            <button
              type="button"
              @click="handleSelectThemeMode('system')"
              class="flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-xl border text-xs font-semibold cursor-pointer transition-colors"
              :class="
                themeMode === 'system'
                  ? 'bg-[var(--rx-primary-soft)] border-[var(--rx-primary)] text-[var(--rx-primary)]'
                  : 'bg-[var(--rx-surface-well)] border-[var(--rx-border)] text-[var(--rx-ink-2)] hover:border-[var(--rx-border-strong)]'
              "
            >
              <Monitor class="w-3.5 h-3.5" aria-hidden="true" />
              <span>跟随系统</span>
            </button>
            <button
              type="button"
              @click="handleSelectThemeMode('dark')"
              class="flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-xl border text-xs font-semibold cursor-pointer transition-colors"
              :class="
                themeMode === 'dark'
                  ? 'bg-[var(--rx-primary-soft)] border-[var(--rx-primary)] text-[var(--rx-primary)]'
                  : 'bg-[var(--rx-surface-well)] border-[var(--rx-border)] text-[var(--rx-ink-2)] hover:border-[var(--rx-border-strong)]'
              "
            >
              <Moon class="w-3.5 h-3.5" aria-hidden="true" />
              <span>深色模式</span>
            </button>
            <button
              type="button"
              @click="handleSelectThemeMode('light')"
              class="flex items-center justify-center gap-1.5 px-2.5 py-2 rounded-xl border text-xs font-semibold cursor-pointer transition-colors"
              :class="
                themeMode === 'light'
                  ? 'bg-[var(--rx-primary-soft)] border-[var(--rx-primary)] text-[var(--rx-primary)]'
                  : 'bg-[var(--rx-surface-well)] border-[var(--rx-border)] text-[var(--rx-ink-2)] hover:border-[var(--rx-border-strong)]'
              "
            >
              <Sun class="w-3.5 h-3.5" aria-hidden="true" />
              <span>浅色模式</span>
            </button>
          </div>
        </div>

        <div
          v-if="!filteredPages.length && !filteredPalettes.length && !mediaResults.length && !showThemeModes && !searchingMedia"
          class="py-8 text-center text-xs rx-ink-3"
        >
          未找到与「{{ query }}」匹配的页面、色板或影视条目
        </div>
      </div>
    </div>
  </div>
</template>
