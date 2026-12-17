<script setup>
import { ref, reactive, computed, watch, onMounted, onUnmounted } from 'vue'
import {
  LayoutGrid,
  Film,
  Tv,
  Sparkles,
  Globe,
  Mic,
  CheckCircle2,
  Clock,
  AlertTriangle,
  ShieldAlert,
  Trash2,
  RotateCcw,
  Search,
  X,
  ChevronLeft,
  ChevronRight,
  ArrowUpDown,
  ArrowUp,
  ArrowDown,
  Link2,
  Send,
  Eye,
  EyeOff,
  FolderGit2,
  ExternalLink,
  FileSearch,
  PauseCircle,
  PlayCircle,
  Inbox,
  Ban,
  XCircle
} from 'lucide-vue-next'
import { adminApi } from '../api/admin'
import { useToast } from '../composables/useToast'
import PosterCard from './poster-wall/PosterCard.vue'
import BindTmdbModal from './poster-wall/BindTmdbModal.vue'
import StagingInspectorDrawer, { stagingState, episodeNotice, folderTypeLabel, quickPublishReason } from './poster-wall/StagingInspectorDrawer.vue'

const props = defineProps({
  initialCategory: { type: String, default: '' },
  initialStatus: { type: String, default: '' },
  initialVlibId: { type: [Number, String], default: null }
})

const emit = defineEmits(['open-detail'])

const toast = useToast()
const pageSize = 30
const offset = ref(0)
const total = ref(0)
const loading = ref(false)
const scrapingId = ref(null)
const binding = ref(false)
const items = ref([])
const stagingFolders = ref([])
const virtualLibraries = ref([])

const SEARCH_DEBOUNCE_MS = 300
let listAbortController = null
let searchTimer = null

const categoryTabs = [
  { value: '', label: '全部媒体', icon: LayoutGrid },
  { value: '电影', label: '电影', icon: Film },
  { value: '电视剧', label: '电视剧', icon: Tv },
  { value: '动漫', label: '动漫', icon: Sparkles },
  { value: '纪录片', label: '纪录片', icon: Globe },
  { value: '综艺', label: '综艺', icon: Mic }
]

const stagingStateTabs = [
  { key: 'pending', label: '待刮削及待定性', icon: Clock, isIgnored: 'false', state: 'pending' },
  { key: 'paused', label: stagingState('paused').label, icon: PauseCircle, isIgnored: 'false', state: 'paused' },
  { key: 'conflict', label: stagingState('conflict').label, icon: ShieldAlert, isIgnored: 'false', state: 'conflict' },
  { key: 'failed', label: stagingState('failed').label, icon: AlertTriangle, isIgnored: 'false', state: 'failed' },
  { key: 'no_match', label: stagingState('no_match').label, icon: XCircle, isIgnored: 'false', state: 'no_match' },
  { key: 'ignored', label: '已屏蔽', icon: Trash2, isIgnored: 'true', state: 'all' },
  { key: 'all', label: '全部目录', icon: FolderGit2, isIgnored: 'false', state: 'all' }
]

const sortOptions = [
  { value: 'updated_at', label: '更新时间' },
  { value: 'created_at', label: '入库时间' },
  { value: 'year', label: '发行年份' },
  { value: 'rating', label: 'TMDB 评分' },
  { value: 'title', label: '片名' }
]

const filters = reactive({
  viewMode: 'works', // 'works' | 'staging'
  isIgnored: 'false',
  stagingState: 'pending',
  reasonKind: '',
  category: props.initialCategory || '',
  vlibId: props.initialVlibId ? Number(props.initialVlibId) : null,
  keyword: '',
  sortBy: 'updated_at',
  sortOrder: 'desc'
})

const activeVirtualLibrary = computed(() => {
  if (!filters.vlibId) return null
  return virtualLibraries.value.find((v) => Number(v.id) === Number(filters.vlibId)) || null
})

const reasonCounts = ref(null)
const stateCounts = ref(null)
const stagingSelection = ref([])
const inspectDrawer = reactive({
  folder: null,
  files: [],
  loading: false
})

const bindModal = reactive({
  visible: false,
  mode: 'work', // 'work' | 'staging'
  targetId: null,
  rootDir: '',
  parsedTitle: '',
  parsedYear: null,
  hint_tmdb_id: null,
  tmdbId: '',
  mediaType: ''
})

const currentPage = computed(() => Math.floor(offset.value / pageSize) + 1)
const totalPages = computed(() => Math.max(1, Math.ceil(total.value / pageSize)))

function displayTitle(item) {
  return item.title || item.parsed_title || `#${item.id}`
}

function switchViewMode(mode) {
  filters.viewMode = mode
  if (mode !== 'works') {
    filters.vlibId = null
  }
  resetAndLoad()
}

function selectCategory(val) {
  filters.category = val
  filters.vlibId = null
  resetAndLoad()
}

function selectVirtualLibrary(id) {
  const nextId = id ? Number(id) : null
  filters.vlibId = filters.vlibId === nextId ? null : nextId
  if (filters.vlibId) {
    filters.viewMode = 'works'
    filters.category = ''
  }
  resetAndLoad()
}

async function loadVirtualLibraries() {
  try {
    const res = await adminApi.listVirtualLibraries()
    if (Array.isArray(res?.libraries)) {
      virtualLibraries.value = res.libraries
    } else if (Array.isArray(res)) {
      virtualLibraries.value = res
    }
  } catch {
    // 忽略智能视图列表加载失败
  }
}

function isActiveStagingTab(st) {
  return filters.isIgnored === st.isIgnored && (st.isIgnored === 'true' || filters.stagingState === st.state)
}

function selectStagingTab(st) {
  filters.isIgnored = st.isIgnored
  filters.stagingState = st.state
  filters.reasonKind = ''
  resetAndLoad()
}

function selectReasonKind(kind) {
  filters.reasonKind = filters.reasonKind === kind ? '' : kind
  resetAndLoad()
}

function handleSortFieldChange(val) {
  filters.sortBy = val
  filters.sortOrder = val === 'title' ? 'asc' : 'desc'
  resetAndLoad()
}

function toggleSortOrder() {
  filters.sortOrder = filters.sortOrder === 'asc' ? 'desc' : 'asc'
  resetAndLoad()
}

async function loadData({ silent = false } = {}) {
  const hasExisting =
    filters.viewMode === 'works' ? items.value.length > 0 : stagingFolders.value.length > 0
  // 取消上一次未完成的列表请求，避免快速切换筛选/关键词时旧响应覆盖新结果
  if (listAbortController) listAbortController.abort()
  const controller = new AbortController()
  listAbortController = controller
  const { signal } = controller

  if (!silent && !hasExisting) {
    loading.value = true
  }
  try {
    if (filters.viewMode === 'works') {
      const params = {
        limit: pageSize,
        offset: offset.value,
        sort_by: filters.sortBy,
        sort_order: filters.sortOrder
      }
      if (filters.category !== '') params.category = filters.category
      if (filters.vlibId) params.vlib_id = String(filters.vlibId)
      if (filters.keyword.trim() !== '') params.keyword = filters.keyword.trim()

      const data = await adminApi.listMedia(params, { signal })
      if (signal.aborted) return
      items.value = data.items || []
      total.value = data.total ?? items.value.length
    } else {
      const params = {
        limit: pageSize,
        offset: offset.value,
        is_ignored: filters.isIgnored,
        scrape_state: filters.stagingState
      }
      if (filters.category !== '') params.category = filters.category
      if (filters.vlibId) params.vlib_id = String(filters.vlibId)
      if (filters.keyword.trim() !== '') params.keyword = filters.keyword.trim()
      if (filters.reasonKind !== '') params.reason_kind = filters.reasonKind

      const data = await adminApi.listStagingFolders(params, { signal })
      if (signal.aborted) return
      stagingFolders.value = data.items || []
      total.value = data.total ?? stagingFolders.value.length
      reasonCounts.value = data.reason_counts || null
      stateCounts.value = data.state_counts || null
      stagingSelection.value = []
    }
  } catch (err) {
    // 主动取消的请求静默忽略
    if (err?.name === 'AbortError') return
    toast.error('加载列表失败：' + err.message)
  } finally {
    if (listAbortController === controller) {
      listAbortController = null
      loading.value = false
    }
  }
}

function resetAndLoad() {
  offset.value = 0
  clearSearchTimer()
  loadData()
}

function clearSearchTimer() {
  if (searchTimer) {
    clearTimeout(searchTimer)
    searchTimer = null
  }
}

// 关键词搜索 300ms 防抖：避免逐字符触发列表接口
watch(
  () => filters.keyword,
  () => {
    clearSearchTimer()
    offset.value = 0
    searchTimer = setTimeout(() => {
      searchTimer = null
      loadData()
    }, SEARCH_DEBOUNCE_MS)
  }
)

onUnmounted(() => {
  clearSearchTimer()
  if (listAbortController) {
    listAbortController.abort()
    listAbortController = null
  }
})

function prevPage(scrollTop = false) {
  if (offset.value >= pageSize) {
    offset.value -= pageSize
    loadData()
    if (scrollTop) window.scrollTo({ top: 0, behavior: 'smooth' })
  }
}

function nextPage(scrollTop = false) {
  if (offset.value + pageSize < total.value) {
    offset.value += pageSize
    loadData()
    if (scrollTop) window.scrollTo({ top: 0, behavior: 'smooth' })
  }
}

function scrollToTop() {
  window.scrollTo({ top: 0, behavior: 'smooth' })
}

async function handleScrapeWork(item) {
  scrapingId.value = item.id
  try {
    await adminApi.scrapeOne(item.id)
    toast.success(`《${displayTitle(item)}》分集元数据刷新成功`)
    await loadData({ silent: true })
  } catch (err) {
    toast.error('刷新失败：' + err.message)
  } finally {
    scrapingId.value = null
  }
}

async function handleToggleIgnoreWork(item) {
  try {
    const res = await adminApi.toggleIgnore(item.id, true)
    toast.info(res.message)
    await loadData({ silent: true })
  } catch (err) {
    toast.error('操作失败：' + err.message)
  }
}

async function handleScrapeStagingFolder(folder) {
  scrapingId.value = folder.id
  try {
    const res = await adminApi.scrapeStagingFolder(folder.id)
    if (res.status === 'queued') {
      toast.success(res.message)
      window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
    } else if (res.scrape_state === 'verified') {
      toast.success(res.message)
    } else {
      toast.warn(res.message)
    }
    await loadData({ silent: true })
  } catch (err) {
    toast.error('刮削失败：' + err.message)
  } finally {
    scrapingId.value = null
  }
}

async function handlePublishWithoutTmdb(folder) {
  scrapingId.value = folder.id
  try {
    const res = await adminApi.promoteStagingFolder(folder.id, {
      tmdb_id: null,
      media_type: folder.media_type
    })
    toast.success(res.message)
    await loadData({ silent: true })
  } catch (err) {
    toast.error('发布失败：' + err.message)
  } finally {
    scrapingId.value = null
  }
}

async function handleConvertLocalFolder(folder) {
  scrapingId.value = folder.id
  try {
    const res = await adminApi.convertFolderLocal(folder.id)
    toast.success(res.message || '已转换为本地作品')
    if (inspectDrawer.folder?.id === folder.id) inspectDrawer.folder = null
    await loadData({ silent: true })
  } catch (err) {
    toast.error('转本地失败：' + err.message)
  } finally {
    scrapingId.value = null
  }
}

async function handleBatchConvertLocal(folderIds) {
  if (!folderIds?.length) return
  try {
    const res = await adminApi.batchConvertFoldersLocal(folderIds)
    if (res.converted_count > 0) toast.success(`已转换 ${res.converted_count} 个目录为本地作品`)
    if (res.failed_ids?.length) {
      toast.warn(`${res.failed_ids.length} 个目录转换失败：${res.errors[0]}`)
    }
    inspectDrawer.folder = null
    await loadData({ silent: true })
  } catch (err) {
    toast.error('批量转本地失败：' + err.message)
  }
}

function toggleStagingSelection(id, checked) {
  const next = new Set(stagingSelection.value)
  if (checked) next.add(id)
  else next.delete(id)
  stagingSelection.value = Array.from(next)
}

function handleInspectFilterState(stateKey) {
  filters.viewMode = 'staging'
  filters.isIgnored = 'false'
  filters.stagingState = stateKey
  inspectDrawer.folder = null
  resetAndLoad()
}

async function handleExcludeFolderPrefix(folder) {
  const prefix = String(folder.folder_path || '').replace(/\/[^/]*$/, '')
  if (!prefix) {
    return toast.warn('无法从该目录推断排除前缀')
  }
  try {
    const res = await adminApi.toggleExcludePrefix(prefix, 'add')
    toast.success(`已排除目录 ${res.prefix}`)
    inspectDrawer.folder = null
    await loadData({ silent: true })
  } catch (err) {
    toast.error('排除目录失败：' + err.message)
  }
}

async function handleToggleIgnoreStaging(folder) {
  try {
    const res = await adminApi.toggleIgnoreStagingFolder(folder.id, !folder.is_ignored)
    toast.info(res.message)
    await loadData({ silent: true })
  } catch (err) {
    toast.error('操作失败：' + err.message)
  }
}

async function handleTogglePauseStaging(folder) {
  const nextPaused = folder.scrape_state !== 'paused'
  try {
    const res = await adminApi.pauseStagingFolder(folder.id, nextPaused)
    toast.info(res.message)
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
    await loadData({ silent: true })
  } catch (err) {
    toast.error('操作失败：' + err.message)
  }
}

async function handleBatchPauseCurrentPage(paused) {
  const ids = stagingFolders.value
    .filter(f => !f.is_ignored && f.scrape_state !== 'verified')
    .map(f => f.id)
  if (ids.length === 0) return toast.warn('当前页没有可操作的目录')
  try {
    const res = await adminApi.batchPauseStagingFolders(ids, paused)
    toast.success(res.message)
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
    await loadData({ silent: true })
  } catch (err) {
    toast.error('批量操作失败：' + err.message)
  }
}

async function handleBatchScrapeCurrentPage() {
  const ids = stagingFolders.value.filter(f => !f.is_ignored).map(f => f.id)
  if (ids.length === 0) return toast.warn('当前页没有可刮削目录')
  try {
    const res = await adminApi.batchScrapeStagingFolders(ids)
    if (!res.queued) return toast.warn(res.message)
    if (res.skipped || res.rejected) toast.warn(res.message)
    else toast.success(res.message)
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
  } catch (err) {
    toast.error('批量入队失败：' + err.message)
  }
}

async function handleRetryFailed() {
  try {
    const data = await adminApi.retryFailedScrapes()
    toast.success(data.message)
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
    await loadData({ silent: true })
  } catch (err) {
    toast.error('重置失败：' + err.message)
  }
}

function openBindWorkModal(item) {
  bindModal.mode = 'work'
  bindModal.targetId = item.id
  bindModal.rootDir = `正式作品 #${item.id} · ${item.title}`
  bindModal.parsedTitle = item.title || ''
  bindModal.parsedYear = item.year || null
  bindModal.hint_tmdb_id = item.tmdb_id || null
  bindModal.tmdbId = item.tmdb_id || ''
  bindModal.mediaType = item.media_type || ''
  bindModal.visible = true
}

function openBindStagingModal(folder) {
  bindModal.mode = 'staging'
  bindModal.targetId = folder.id
  bindModal.publishReason = quickPublishReason(folder)
  bindModal.rootDir = folder.folder_path
  bindModal.parsedTitle = folder.parsed_title || ''
  bindModal.parsedYear = folder.parsed_year || null
  bindModal.hint_tmdb_id = folder.hint_tmdb_id || null
  bindModal.tmdbId = folder.hint_tmdb_id || ''
  bindModal.mediaType = folder.media_type || ''
  bindModal.visible = true
}

async function openInspectDrawer(folder) {
  inspectDrawer.folder = folder
  inspectDrawer.files = []
  inspectDrawer.loading = true
  try {
    const data = await adminApi.listStagingFolderFiles(folder.id)
    inspectDrawer.files = data.files || []
  } catch (err) {
    toast.error('加载文件明细失败：' + err.message)
  } finally {
    inspectDrawer.loading = false
  }
}

async function handleAcceptHintTmdb(folder, overrideMediaType = null) {
  if (!folder.hint_tmdb_id) return
  scrapingId.value = folder.id
  try {
    const res = await adminApi.promoteStagingFolder(folder.id, {
      tmdb_id: folder.hint_tmdb_id,
      media_type: overrideMediaType || folder.media_type || null
    })
    toast.success(res.message)
    if (inspectDrawer.folder?.id === folder.id) {
      inspectDrawer.folder = null
    }
    await loadData({ silent: true })
  } catch (err) {
    toast.error('采纳发布失败：' + err.message)
  } finally {
    scrapingId.value = null
  }
}

async function submitBindTmdb(payload) {
  const source = payload?.source || 'tmdb'
  const externalId = String(payload?.external_id || '').trim()
  if (!externalId) {
    return toast.warn('请选择候选条目或填写有效的外部条目 ID')
  }
  binding.value = true
  try {
    let res
    if (bindModal.mode === 'staging') {
      // 中间表目录通过 bind_external 统一支持 TMDB / 豆瓣 / Bangumi 并可选记住纠偏规则
      res = await adminApi.bindFolderExternal(bindModal.targetId, {
        source,
        external_id: externalId,
        media_type: payload.media_type || null,
        remember_rule: payload.remember_rule === true
      })
    } else {
      if (source !== 'tmdb') {
        throw new Error('正式作品换绑暂仅支持 TMDB；豆瓣 / Bangumi 请先解绑并移回待处理目录')
      }
      const tmdbId = parseInt(externalId, 10)
      if (!tmdbId) throw new Error('TMDB ID 必须为数字')
      res = await adminApi.bindTmdb(bindModal.targetId, {
        tmdb_id: tmdbId,
        media_type: payload.media_type || null
      })
    }
    toast.success(res?.message || '已绑定并完成刮削')
    bindModal.visible = false
    await loadData({ silent: true })
  } catch (err) {
    toast.error('绑定失败：' + err.message)
  } finally {
    binding.value = false
  }
}

async function handleConvertLocalFromModal() {
  if (bindModal.mode !== 'staging' || !bindModal.targetId) return
  binding.value = true
  try {
    const res = await adminApi.convertFolderLocal(bindModal.targetId)
    toast.success(res.message || '已转换为本地作品')
    bindModal.visible = false
    await loadData({ silent: true })
  } catch (err) {
    toast.error('转本地失败：' + err.message)
  } finally {
    binding.value = false
  }
}

function applyInitialFilters(cat, st, vlibId) {
  filters.category = cat || ''
  filters.vlibId = vlibId ? Number(vlibId) : null
  if (filters.vlibId) {
    filters.viewMode = 'works'
    filters.category = ''
    return
  }
  if (st === '0' || st === 'pending') {
    filters.viewMode = 'staging'
    filters.stagingState = 'pending'
    filters.isIgnored = 'false'
  } else if (st === '2' || st === 'failed') {
    filters.viewMode = 'staging'
    filters.stagingState = 'failed'
    filters.isIgnored = 'false'
  } else if (st === 'conflict') {
    filters.viewMode = 'staging'
    filters.stagingState = 'conflict'
    filters.isIgnored = 'false'
  } else {
    filters.viewMode = 'works'
  }
}

watch(
  () => [props.initialCategory, props.initialStatus, props.initialVlibId],
  ([cat, st, vlibId]) => {
    applyInitialFilters(cat, st, vlibId)
    resetAndLoad()
  }
)

onMounted(() => {
  loadVirtualLibraries()
  applyInitialFilters(props.initialCategory, props.initialStatus, props.initialVlibId)
  loadData()
})
</script>

<template>
  <section class="space-y-5">
    <!-- 顶部主视图切换：正式作品库 vs 中间表工作台 -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="w-full sm:w-auto grid grid-cols-2 sm:inline-flex items-center gap-1.5 bg-slate-950/90 p-1.5 rounded-2xl border border-slate-800">
        <button
          type="button"
          :aria-pressed="filters.viewMode === 'works'"
          @click="switchViewMode('works')"
          class="cursor-pointer min-h-[40px] lg:min-h-0 px-3 sm:px-4 py-2 rounded-xl text-xs font-semibold transition-colors flex items-center justify-center gap-2"
          :class="
            filters.viewMode === 'works'
              ? 'bg-emerald-600 text-white shadow-sm'
              : 'text-slate-400 hover:text-slate-200 hover:bg-slate-900'
          "
        >
          <CheckCircle2 class="w-4 h-4 shrink-0" aria-hidden="true" />
          <span class="truncate">正式作品库</span>
        </button>
        <button
          type="button"
          :aria-pressed="filters.viewMode === 'staging'"
          @click="switchViewMode('staging')"
          class="cursor-pointer min-h-[40px] lg:min-h-0 px-3 sm:px-4 py-2 rounded-xl text-xs font-semibold transition-colors flex items-center justify-center gap-2"
          :class="
            filters.viewMode === 'staging'
              ? 'bg-indigo-600 text-white rx-on-dark shadow-sm'
              : 'text-slate-400 hover:text-slate-200 hover:bg-slate-900'
          "
        >
          <FolderGit2 class="w-4 h-4 shrink-0" aria-hidden="true" />
          <span class="truncate">待处理目录</span>
        </button>
      </div>
    </div>

    <!-- 过滤控制台 -->
    <div class="card p-3.5 sm:p-5 rounded-2xl space-y-3.5 sm:space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-4">
        <div role="group" aria-label="媒体分类过滤" class="flex flex-wrap items-center gap-1.5 bg-slate-950/80 p-1.5 rounded-xl border border-slate-800/80">
          <button
            v-for="cat in categoryTabs"
            :key="cat.value"
            type="button"
            @click="selectCategory(cat.value)"
            :aria-pressed="!filters.vlibId && filters.category === cat.value"
            class="cursor-pointer px-3 py-1.5 rounded-lg text-xs font-medium transition-colors flex items-center gap-1.5"
            :class="
              !filters.vlibId && filters.category === cat.value
                ? 'bg-emerald-600 text-white shadow-sm'
                : 'text-slate-400 hover:text-slate-200 hover:bg-slate-900'
            "
          >
            <component :is="cat.icon" class="w-3.5 h-3.5 shrink-0" :stroke-width="1.85" aria-hidden="true" />
            <span>{{ cat.label }}</span>
          </button>
        </div>

        <div class="flex items-center gap-2.5 flex-1 sm:flex-initial justify-end">
          <div class="relative w-full sm:w-72">
            <label for="poster-search-input" class="visually-hidden">搜索片名、TMDB ID 或目录路径</label>
            <Search class="w-3.5 h-3.5 text-slate-500 absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" aria-hidden="true" />
            <input
              id="poster-search-input"
              v-model="filters.keyword"
              @keydown.enter="resetAndLoad"
              type="search"
              :placeholder="
                filters.viewMode === 'staging'
                  ? '搜片名 / TMDB ID / 以 / 开头的目录路径'
                  : '搜索片名、TMDB ID 或目录路径…'
              "
              class="w-full bg-slate-950/90 border border-slate-700/80 focus:border-emerald-500 rounded-xl pl-8 pr-8 py-2 text-xs text-slate-100 transition-colors"
            />
            <button
              v-if="filters.keyword"
              type="button"
              aria-label="清空搜索关键词"
              @click="filters.keyword = ''"
              class="cursor-pointer absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-500 hover:text-slate-300 p-0.5 rounded"
            >
              <X class="w-3.5 h-3.5" aria-hidden="true" />
            </button>
          </div>
          <button
            type="button"
            @click="resetAndLoad"
            class="cursor-pointer bg-emerald-600 hover:bg-emerald-500 px-4 py-2 rounded-xl text-xs font-semibold text-white transition-colors shrink-0 flex items-center gap-1.5"
          >
            <Search class="w-3.5 h-3.5" aria-hidden="true" />
            <span>搜索</span>
          </button>
        </div>
      </div>

      <!-- 智能视图快捷过滤条（仅正式作品库模式） -->
      <div
        v-if="filters.viewMode === 'works' && virtualLibraries.length"
        role="group"
        aria-label="智能视图过滤"
        class="flex flex-wrap items-center gap-1.5 pt-3 border-t border-[var(--rx-border)]"
      >
        <span class="text-[11px] rx-ink-3 font-medium inline-flex items-center gap-1 mr-0.5 shrink-0">
          <Sparkles class="w-3.5 h-3.5 rx-primary-text" aria-hidden="true" />
          <span>智能视图</span>
        </span>
        <button
          v-for="v in virtualLibraries"
          :key="v.id"
          type="button"
          @click="selectVirtualLibrary(v.id)"
          :aria-pressed="Number(filters.vlibId) === Number(v.id)"
          class="cursor-pointer px-2.5 py-1 rounded-full text-xs font-medium transition-colors border"
          :class="
            Number(filters.vlibId) === Number(v.id)
              ? 'bg-[var(--rx-primary)] text-[var(--rx-on-primary)] border-transparent shadow-xs'
              : 'bg-[var(--rx-surface-well)] rx-ink-2 border-[var(--rx-border)] hover:border-[var(--rx-primary-border)] hover:text-[var(--rx-primary)]'
          "
        >
          {{ v.name }}
        </button>
        <button
          v-if="filters.vlibId"
          type="button"
          @click="selectVirtualLibrary(null)"
          class="cursor-pointer px-2 py-1 rounded-full text-[11px] rx-ink-3 hover:text-[var(--rx-ink)] inline-flex items-center gap-0.5"
          :title="activeVirtualLibrary ? `退出「${activeVirtualLibrary.name}」视图` : '退出智能视图'"
        >
          <X class="w-3 h-3" aria-hidden="true" />
          <span>清除</span>
        </button>
      </div>

      <!-- 第二行：Staging 子状态筛选 / 排序 / 分页 -->
      <div class="flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-slate-800/70">
        <div v-if="filters.viewMode === 'staging'" class="flex flex-wrap items-center gap-2">
          <button
            v-for="st in stagingStateTabs"
            :key="st.key"
            type="button"
            :aria-pressed="isActiveStagingTab(st)"
            @click="selectStagingTab(st)"
            class="cursor-pointer px-3 py-1 rounded-lg text-xs font-medium border transition-colors flex items-center gap-1.5"
            :class="
              isActiveStagingTab(st)
                ? 'bg-slate-800 border-indigo-500/50 text-indigo-300'
                : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
            "
          >
            <component :is="st.icon" class="w-3.5 h-3.5 shrink-0" :stroke-width="1.85" aria-hidden="true" />
            <span>{{ st.label }}</span>
            <span
              v-if="st.isIgnored === 'false' && st.state !== 'all' && stateCounts && stateCounts[st.state] != null"
              class="text-[11px] font-mono opacity-80"
            >
              ({{ stateCounts[st.state].toLocaleString() }})
            </span>
          </button>

          <button
            type="button"
            @click="handleBatchScrapeCurrentPage"
            class="cursor-pointer ml-1 px-3 py-1 rounded-lg text-xs font-medium bg-emerald-600/20 hover:bg-emerald-600/35 text-emerald-300 border border-emerald-500/30 transition-colors flex items-center gap-1.5"
          >
            <Sparkles class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            <span>批量刮削当前页</span>
          </button>

          <button
            type="button"
            @click="handleRetryFailed"
            class="cursor-pointer px-3 py-1 rounded-lg text-xs font-medium bg-amber-500/15 hover:bg-amber-500/25 text-amber-300 border border-amber-500/30 transition-colors flex items-center gap-1.5"
          >
            <RotateCcw class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            <span>重试全部失败/存疑项</span>
          </button>

          <button
            type="button"
            :disabled="stagingSelection.length === 0"
            title="待定性或集号未定的目录不能批量转为本地作品"
            @click="handleBatchConvertLocal(stagingSelection)"
            class="cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed px-3 py-1 rounded-lg text-xs font-medium bg-emerald-600/15 hover:bg-emerald-600/30 text-emerald-300 border border-emerald-500/30 transition-colors flex items-center gap-1.5"
          >
            <Inbox class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            <span>批量转本地 ({{ stagingSelection.length }})</span>
          </button>

          <button
            v-if="filters.isIgnored === 'false' && filters.stagingState === 'pending'"
            type="button"
            @click="handleBatchPauseCurrentPage(true)"
            class="cursor-pointer px-3 py-1 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-amber-200 border border-slate-700 transition-colors flex items-center gap-1.5"
          >
            <PauseCircle class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            <span>本页移入暂停刮削</span>
          </button>

          <button
            v-if="filters.isIgnored === 'false' && filters.stagingState === 'paused'"
            type="button"
            @click="handleBatchPauseCurrentPage(false)"
            class="cursor-pointer px-3 py-1 rounded-lg text-xs font-medium bg-sky-600/20 hover:bg-sky-600/35 text-sky-200 border border-sky-500/30 transition-colors flex items-center gap-1.5"
          >
            <PlayCircle class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            <span>本页恢复待刮削</span>
          </button>
        </div>
        <div v-else class="text-xs text-slate-400">
          仅展示已通过校验并入库的正式作品（点击卡片可查看关联目录并调整多版本权重）
        </div>

        <div class="flex flex-wrap items-center justify-between sm:justify-end gap-2 sm:gap-3 tabular-nums min-w-0 max-w-full w-full sm:w-auto">
          <div
            v-if="filters.viewMode === 'works'"
            class="flex items-center gap-1.5 bg-slate-950/70 border border-slate-800 rounded-lg px-2 py-1"
          >
            <ArrowUpDown class="w-3.5 h-3.5 text-slate-400 shrink-0" aria-hidden="true" />
            <label for="poster-sort-select" class="visually-hidden">海报排序方式</label>
            <select
              id="poster-sort-select"
              :value="filters.sortBy"
              @change="handleSortFieldChange($event.target.value)"
              class="bg-transparent text-xs text-slate-200 focus:outline-none cursor-pointer pr-1"
            >
              <option v-for="opt in sortOptions" :key="opt.value" :value="opt.value" class="bg-slate-900 text-slate-200">
                {{ opt.label }}
              </option>
            </select>
            <button
              type="button"
              @click="toggleSortOrder"
              class="cursor-pointer p-1 rounded hover:bg-slate-800 text-slate-300 hover:text-emerald-400 transition-colors flex items-center gap-0.5 text-[11px]"
            >
              <ArrowUp v-if="filters.sortOrder === 'asc'" class="w-3.5 h-3.5" aria-hidden="true" />
              <ArrowDown v-else class="w-3.5 h-3.5" aria-hidden="true" />
              <span>{{ filters.sortOrder === 'asc' ? '升序' : '降序' }}</span>
            </button>
          </div>

          <span class="text-xs text-slate-400 whitespace-nowrap">
            共 <strong class="text-white font-mono">{{ total.toLocaleString() }}</strong> 项 · 第
            <strong class="text-emerald-400 font-mono">{{ currentPage }}</strong> / {{ totalPages }} 页
          </span>
          <div class="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              @click="prevPage(false)"
              :disabled="offset === 0"
              class="cursor-pointer bg-slate-900 hover:bg-slate-800 border border-slate-700/80 disabled:opacity-35 disabled:cursor-not-allowed px-2.5 py-1 rounded-lg text-xs transition-colors flex items-center gap-1"
            >
              <ChevronLeft class="w-3.5 h-3.5" aria-hidden="true" />
              <span>上一页</span>
            </button>
            <button
              type="button"
              @click="nextPage(false)"
              :disabled="offset + pageSize >= total"
              class="cursor-pointer bg-slate-900 hover:bg-slate-800 border border-slate-700/80 disabled:opacity-35 disabled:cursor-not-allowed px-2.5 py-1 rounded-lg text-xs transition-colors flex items-center gap-1"
            >
              <span>下一页</span>
              <ChevronRight class="w-3.5 h-3.5" aria-hidden="true" />
            </button>
          </div>
        </div>
      </div>

      <!-- 原因分诊胶囊栏（独立成行，不挤压上方分页控件） -->
      <div
        v-if="
          filters.viewMode === 'staging' &&
          reasonCounts &&
          (filters.stagingState === 'conflict' ||
            filters.stagingState === 'failed' ||
            filters.stagingState === 'no_match')
        "
        class="flex flex-wrap items-center gap-1.5 pt-2.5 border-t border-slate-800/60"
      >
        <span class="text-[11px] text-slate-400 mr-1">原因分诊：</span>
        <button
          type="button"
          @click="selectReasonKind('')"
          class="cursor-pointer px-2.5 py-0.5 rounded-md text-[11px] border transition-colors"
          :class="
            filters.reasonKind === ''
              ? 'bg-indigo-600/25 border-indigo-500/50 text-indigo-200'
              : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
          "
        >
          全部
        </button>
        <template v-if="filters.stagingState === 'conflict'">
          <button
            type="button"
            @click="selectReasonKind('type_conflict')"
            class="cursor-pointer px-2.5 py-0.5 rounded-md text-[11px] border transition-colors tabular-nums"
            :class="
              filters.reasonKind === 'type_conflict'
                ? 'bg-amber-500/20 border-amber-500/50 text-amber-200'
                : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
            "
          >
            类型冲突 ({{ reasonCounts.type_conflict }})
          </button>
          <button
            type="button"
            @click="selectReasonKind('title_conflict')"
            class="cursor-pointer px-2.5 py-0.5 rounded-md text-[11px] border transition-colors tabular-nums"
            :class="
              filters.reasonKind === 'title_conflict'
                ? 'bg-amber-500/20 border-amber-500/50 text-amber-200'
                : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
            "
          >
            片名差异 ({{ reasonCounts.title_conflict }})
          </button>
          <button
            type="button"
            @click="selectReasonKind('year_conflict')"
            class="cursor-pointer px-2.5 py-0.5 rounded-md text-[11px] border transition-colors tabular-nums"
            :class="
              filters.reasonKind === 'year_conflict'
                ? 'bg-amber-500/20 border-amber-500/50 text-amber-200'
                : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
            "
          >
            年份偏差 ({{ reasonCounts.year_conflict }})
          </button>
        </template>
        <button
          type="button"
          @click="selectReasonKind('has_hint')"
          class="cursor-pointer px-2.5 py-0.5 rounded-md text-[11px] border transition-colors tabular-nums"
          :class="
            filters.reasonKind === 'has_hint'
              ? 'bg-sky-500/20 border-sky-500/50 text-sky-200'
              : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
          "
        >
          带提示 TMDB ({{ reasonCounts.has_hint }})
        </button>
        <button
          type="button"
          @click="selectReasonKind('no_hint')"
          class="cursor-pointer px-2.5 py-0.5 rounded-md text-[11px] border transition-colors tabular-nums"
          :class="
            filters.reasonKind === 'no_hint'
              ? 'bg-slate-700/60 border-slate-500/50 text-slate-200'
              : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
          "
        >
          无提示 TMDB ({{ reasonCounts.no_hint }})
        </button>
        <button
          v-if="filters.stagingState === 'failed' && reasonCounts.no_reason > 0"
          type="button"
          @click="selectReasonKind('no_reason')"
          class="cursor-pointer px-2.5 py-0.5 rounded-md text-[11px] border transition-colors tabular-nums"
          :class="
            filters.reasonKind === 'no_reason'
              ? 'bg-rose-500/20 border-rose-500/50 text-rose-200'
              : 'bg-slate-950/50 border-slate-800 text-slate-400 hover:text-slate-200'
          "
        >
          历史无报错记录 ({{ reasonCounts.no_reason }})
        </button>
      </div>
    </div>

    <!-- 内容区：正式作品库海报墙 -->
    <template v-if="filters.viewMode === 'works'">
      <div v-if="loading" class="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 2xl:grid-cols-6 gap-3 sm:gap-4">
        <div
          v-for="n in 12"
          :key="n"
          class="card rounded-2xl overflow-hidden animate-pulse h-72 sm:h-80 bg-slate-900/50"
        ></div>
      </div>
      <div v-else-if="items.length === 0" class="card rounded-2xl text-center py-16 space-y-2.5">
        <div class="w-12 h-12 rounded-2xl bg-slate-900 border border-slate-800 flex items-center justify-center mx-auto text-slate-400">
          <Film class="w-6 h-6" :stroke-width="1.75" aria-hidden="true" />
        </div>
        <div class="text-sm font-medium text-slate-200">未找到已入库的正式作品</div>
        <div class="text-xs text-slate-400">可在「待处理目录」查看待定性、待刮削或未命中的目录。</div>
      </div>
      <div v-else class="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 2xl:grid-cols-6 gap-3 sm:gap-4">
        <PosterCard
          v-for="item in items"
          :key="item.id"
          :item="item"
          :scraping="scrapingId === item.id"
          @open-detail="emit('open-detail', $event)"
          @open-bind="openBindWorkModal"
          @scrape="handleScrapeWork"
          @toggle-ignore="handleToggleIgnoreWork"
        />
      </div>
    </template>

    <!-- 内容区：中间表 (Staging) 目录列表 -->
    <template v-else>
      <div v-if="loading" class="space-y-3">
        <div v-for="n in 6" :key="n" class="card rounded-2xl h-24 animate-pulse bg-slate-900/50"></div>
      </div>
      <div v-else-if="stagingFolders.length === 0" class="card rounded-2xl text-center py-16 space-y-2.5">
        <div class="w-12 h-12 rounded-2xl bg-slate-900 border border-slate-800 flex items-center justify-center mx-auto text-slate-400">
          <FolderGit2 class="w-6 h-6" :stroke-width="1.75" aria-hidden="true" />
        </div>
        <div class="text-sm font-medium text-slate-200">没有符合条件的目录，请调整筛选条件。</div>
      </div>
      <div v-else class="space-y-3">
        <div
          v-for="f in stagingFolders"
          :key="f.id"
          class="card rounded-2xl p-4 flex flex-col lg:flex-row lg:items-center justify-between gap-4"
        >
          <div class="flex items-start gap-3 min-w-0 flex-1">
            <input
              :id="`staging-select-${f.id}`"
              type="checkbox"
              :checked="stagingSelection.includes(f.id)"
              :disabled="!!quickPublishReason(f)"
              :title="quickPublishReason(f)"
              :aria-label="`选择目录 ${f.parsed_title}`"
              class="mt-1 rounded border-slate-600 bg-slate-900 text-emerald-500 shrink-0"
              @change="toggleStagingSelection(f.id, $event.target.checked)"
            />
            <div class="space-y-1.5 min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-semibold text-sm text-white [overflow-wrap:anywhere]">{{ f.parsed_title }}</span>
              <span v-if="f.parsed_year" class="text-xs font-mono text-slate-400">({{ f.parsed_year }})</span>
              <span class="px-2 py-0.5 rounded-md text-[11px] bg-slate-800 text-slate-300 border border-slate-700/60">
                {{ f.category }} · {{ folderTypeLabel(f) }}
              </span>
              <span class="px-2 py-0.5 rounded-md text-[11px] font-mono bg-emerald-950/80 text-emerald-300 border border-emerald-500/30">
                {{ f.file_count }} 个视频
              </span>
              <span
                v-if="f.hint_tmdb_id"
                class="inline-flex items-center rounded-md text-[11px] font-mono bg-sky-950/80 border border-sky-500/30 overflow-hidden"
              >
                <a
                  :href="`https://www.themoviedb.org/${f.media_type === 'tv' ? 'tv' : 'movie'}/${f.hint_tmdb_id}`"
                  target="_blank"
                  rel="noopener noreferrer"
                  class="px-2 py-0.5 text-sky-300 hover:text-sky-200 inline-flex items-center gap-1"
                  title="在 TMDB 查看该候选条目"
                >
                  <span>提示 TMDB #{{ f.hint_tmdb_id }}</span>
                  <ExternalLink class="w-3 h-3" aria-hidden="true" />
                </a>
                <button
                  type="button"
                  @click="handleAcceptHintTmdb(f)"
                  :disabled="scrapingId === f.id || !!quickPublishReason(f)"
                  class="cursor-pointer px-2 py-0.5 bg-sky-600/30 hover:bg-sky-600/50 text-sky-200 border-l border-sky-500/30 font-sans font-medium disabled:opacity-50"
                  :title="quickPublishReason(f) || '直接按该提示 TMDB ID 绑定发布'"
                >
                  采纳
                </button>
              </span>
              <span class="px-2 py-0.5 rounded-md text-[11px] font-medium border" :class="stagingState(f.scrape_state).tone">
                {{ stagingState(f.scrape_state).label }}
              </span>
              <span v-if="f.episodes_unresolved" class="px-2 py-0.5 rounded-md text-[11px] font-medium border bg-amber-950 text-amber-200 border-amber-500/40">
                {{ episodeNotice(f).label }}
              </span>
              <span v-if="f.scrape_state === 'failed' && f.retry_count > 0" class="text-[11px] font-mono text-slate-400">
                已重试 {{ f.retry_count }} 次
              </span>
            </div>

            <div class="text-xs font-mono text-slate-400 break-all">{{ f.folder_path }}</div>

            <p v-if="f.episodes_unresolved" class="text-xs text-amber-200 leading-relaxed">{{ episodeNotice(f).text }}</p>
            <div
              v-else-if="f.conflict_reason || f.scrape_state === 'failed'"
              class="text-xs rounded-xl px-3 py-1.5 border [overflow-wrap:anywhere]"
              :class="
                f.scrape_state === 'failed'
                  ? 'text-rose-200 bg-rose-950/50 border-rose-500/30'
                  : 'text-amber-300 bg-amber-950/50 border-amber-500/30'
              "
            >
              {{ f.scrape_state === 'failed' ? '失败原因：' : '识别说明：' }}
              {{
                f.conflict_reason ||
                  '未记录具体原因。可选择「立即刮削」获取最新结果。'
              }}
            </div>
          </div>
          </div>

          <div class="flex flex-wrap items-center gap-2 lg:max-w-[55%]">
            <button
              type="button"
              @click="openInspectDrawer(f)"
              class="cursor-pointer px-3 py-1.5 rounded-xl bg-slate-800 hover:bg-slate-700 border border-slate-700 text-slate-200 text-xs font-medium flex items-center gap-1.5"
            >
              <FileSearch class="w-3.5 h-3.5" aria-hidden="true" />
              <span>排查文件</span>
            </button>
            <button
              type="button"
              @click="handleScrapeStagingFolder(f)"
              :disabled="scrapingId === f.id"
              class="cursor-pointer px-3 py-1.5 rounded-xl bg-emerald-600/20 hover:bg-emerald-600/35 border border-emerald-500/35 text-emerald-300 text-xs font-medium flex items-center gap-1.5 disabled:opacity-50"
            >
              <Sparkles class="w-3.5 h-3.5" :class="{ 'animate-spin': scrapingId === f.id }" aria-hidden="true" />
              <span>{{ scrapingId === f.id ? '提交中…' : f.scrape_state === 'pending_classify' ? '重新触发定性' : '立即刮削' }}</span>
            </button>

            <button
              type="button"
              @click="openBindStagingModal(f)"
              class="cursor-pointer px-3 py-1.5 rounded-xl bg-indigo-600/20 hover:bg-indigo-600/35 border border-indigo-500/35 text-indigo-300 text-xs font-medium flex items-center gap-1.5"
            >
              <Link2 class="w-3.5 h-3.5" aria-hidden="true" />
              <span>绑定 TMDB 发布</span>
            </button>

            <button
              type="button"
              @click="handlePublishWithoutTmdb(f)"
              :disabled="scrapingId === f.id || !!quickPublishReason(f)"
              :title="quickPublishReason(f)"
              class="cursor-pointer px-3 py-1.5 rounded-xl bg-slate-800 hover:bg-slate-700 border border-slate-700 text-slate-200 text-xs font-medium flex items-center gap-1.5 disabled:opacity-50"
            >
              <Send class="w-3.5 h-3.5" aria-hidden="true" />
              <span>无 TMDB 直接发布</span>
            </button>

            <button
              type="button"
              @click="handleConvertLocalFolder(f)"
              :disabled="scrapingId === f.id || !!quickPublishReason(f)"
              :title="quickPublishReason(f)"
              class="cursor-pointer px-3 py-1.5 rounded-xl bg-emerald-600/15 hover:bg-emerald-600/30 border border-emerald-500/35 text-emerald-300 text-xs font-medium flex items-center gap-1.5 disabled:opacity-50"
            >
              <Inbox class="w-3.5 h-3.5" aria-hidden="true" />
              <span>转本地作品</span>
            </button>

            <button
              type="button"
              @click="handleExcludeFolderPrefix(f)"
              class="cursor-pointer px-3 py-1.5 rounded-xl bg-rose-950/50 hover:bg-rose-900/70 border border-rose-800/60 text-rose-300 text-xs font-medium flex items-center gap-1.5"
            >
              <Ban class="w-3.5 h-3.5" aria-hidden="true" />
              <span>排除上级目录</span>
            </button>

            <button
              v-if="!f.is_ignored && f.scrape_state !== 'verified'"
              type="button"
              @click="handleTogglePauseStaging(f)"
              class="cursor-pointer px-3 py-1.5 rounded-xl text-xs font-medium flex items-center gap-1.5 border transition-colors"
              :class="
                f.scrape_state === 'paused'
                  ? 'bg-sky-600/20 hover:bg-sky-600/35 border-sky-500/35 text-sky-200'
                  : 'bg-slate-800 hover:bg-slate-700 border-slate-700 text-amber-200'
              "
            >
              <PlayCircle v-if="f.scrape_state === 'paused'" class="w-3.5 h-3.5" aria-hidden="true" />
              <PauseCircle v-else class="w-3.5 h-3.5" aria-hidden="true" />
              <span>{{ f.scrape_state === 'paused' ? '恢复待刮削' : '暂停刮削' }}</span>
            </button>

            <button
              type="button"
              @click="handleToggleIgnoreStaging(f)"
              class="cursor-pointer px-3 py-1.5 rounded-xl text-xs font-medium flex items-center gap-1.5"
              :class="
                f.is_ignored
                  ? 'bg-sky-600/25 hover:bg-sky-600/40 text-sky-300 border border-sky-500/30'
                  : 'bg-rose-950/60 hover:bg-rose-900/80 text-rose-300 border border-rose-800/50'
              "
            >
              <Eye v-if="f.is_ignored" class="w-3.5 h-3.5" aria-hidden="true" />
              <EyeOff v-else class="w-3.5 h-3.5" aria-hidden="true" />
              <span>{{ f.is_ignored ? '恢复' : '屏蔽' }}</span>
            </button>
          </div>
        </div>
      </div>
    </template>

    <!-- 底部分页条（长列表无需滚回顶部即可翻页） -->
    <div
      v-if="!loading && total > 0"
      class="card rounded-2xl px-4 py-3 flex flex-wrap items-center justify-between gap-3 tabular-nums"
    >
      <span class="text-xs text-slate-400">
        共 <strong class="text-white font-mono">{{ total.toLocaleString() }}</strong> 项 · 第
        <strong class="text-emerald-400 font-mono">{{ currentPage }}</strong> / {{ totalPages }} 页
      </span>
      <div class="flex items-center gap-2">
        <button
          type="button"
          @click="scrollToTop"
          class="cursor-pointer bg-slate-900 hover:bg-slate-800 border border-slate-700/80 px-2.5 py-1 rounded-lg text-xs text-slate-300 transition-colors flex items-center gap-1"
        >
          <ArrowUp class="w-3.5 h-3.5" aria-hidden="true" />
          <span>返回顶部</span>
        </button>
        <button
          type="button"
          @click="prevPage(true)"
          :disabled="offset === 0"
          class="cursor-pointer bg-slate-900 hover:bg-slate-800 border border-slate-700/80 disabled:opacity-35 disabled:cursor-not-allowed px-2.5 py-1 rounded-lg text-xs transition-colors flex items-center gap-1"
        >
          <ChevronLeft class="w-3.5 h-3.5" aria-hidden="true" />
          <span>上一页</span>
        </button>
        <button
          type="button"
          @click="nextPage(true)"
          :disabled="offset + pageSize >= total"
          class="cursor-pointer bg-slate-900 hover:bg-slate-800 border border-slate-700/80 disabled:opacity-35 disabled:cursor-not-allowed px-2.5 py-1 rounded-lg text-xs transition-colors flex items-center gap-1"
        >
          <span>下一页</span>
          <ChevronRight class="w-3.5 h-3.5" aria-hidden="true" />
        </button>
      </div>
    </div>

    <BindTmdbModal
      :modal="bindModal"
      :binding="binding"
      @close="bindModal.visible = false"
      @submit="submitBindTmdb"
      @convert-local="handleConvertLocalFromModal"
    />

    <StagingInspectorDrawer
      :folder="inspectDrawer.folder"
      :files="inspectDrawer.files"
      :files-loading="inspectDrawer.loading"
      :busy="inspectDrawer.folder ? scrapingId === inspectDrawer.folder.id : false"
      :state-counts="stateCounts"
      @close="inspectDrawer.folder = null"
      @scrape="handleScrapeStagingFolder"
      @open-bind="openBindStagingModal"
      @accept-hint="handleAcceptHintTmdb($event)"
      @accept-hint-movie="handleAcceptHintTmdb($event, 'movie')"
      @publish-without-tmdb="handlePublishWithoutTmdb"
      @convert-local="handleConvertLocalFolder"
      @batch-convert-local="handleBatchConvertLocal"
      @exclude-prefix="handleExcludeFolderPrefix"
      @filter-state="handleInspectFilterState"
    />
  </section>
</template>
