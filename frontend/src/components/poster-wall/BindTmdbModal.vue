<script setup>
import { ref, reactive, computed, watch } from 'vue'
import {
  Link2,
  X,
  Search,
  Loader2,
  Star,
  Film,
  Inbox,
  CheckCircle2,
  AlertTriangle
} from 'lucide-vue-next'
import { adminApi } from '../../api/admin'

const props = defineProps({
  modal: { type: Object, required: true },
  binding: { type: Boolean, default: false },
  fromUnclassified: { type: Boolean, default: false }
})

const emit = defineEmits(['close', 'submit', 'convert-local'])

const SOURCES = [
  { key: 'tmdb', label: 'TMDB' },
  { key: 'douban', label: '豆瓣' },
  { key: 'bangumi', label: 'Bangumi' },
  { key: 'manual', label: '手填 ID' }
]

const source = ref('tmdb')
const query = ref('')
const year = ref('')
const mediaType = ref('')
const manualId = ref('')

const searching = ref(false)
const candidates = ref([])
const searchError = ref('')
const searched = ref(false)
const selected = ref(null)

const rules = reactive({ remember: false })

// 弹窗对象由父组件复用，visible 打开时按当前目标目录重置检索状态
watch(
  () => props.modal.visible,
  visible => {
    if (!visible) return
    source.value = props.modal.hint_tmdb_id ? 'tmdb' : 'tmdb'
    query.value = props.modal.parsedTitle || ''
    year.value = props.modal.parsedYear ?? ''
    mediaType.value = props.modal.mediaType || ''
    manualId.value = props.modal.hint_tmdb_id ? String(props.modal.hint_tmdb_id) : ''
    candidates.value = []
    selected.value = null
    searched.value = false
    searchError.value = ''
    rules.remember = false
  },
  { immediate: true }
)

const title = computed(() => {
  if (props.fromUnclassified) return '归入海报墙'
  return props.modal.mode === 'staging' ? '匹配目录作品' : '更换作品资料'
})
const isStaging = computed(() => props.modal.mode === 'staging')

function switchSource(next) {
  if (source.value === next) return
  source.value = next
  candidates.value = []
  selected.value = null
  searched.value = false
  searchError.value = ''
}

async function handleSearch() {
  if (source.value === 'manual') return
  const q = query.value.trim()
  if (!q) {
    searchError.value = '请填写检索关键词'
    return
  }
  searching.value = true
  searchError.value = ''
  try {
    const params = { source: source.value, query: q }
    const parsedYear = parseInt(year.value, 10)
    if (Number.isFinite(parsedYear)) params.year = parsedYear
    if (mediaType.value) params.media_type = mediaType.value
    const data = await adminApi.searchExternalScraper(params)
    candidates.value = data.items || []
    searched.value = true
    selected.value = null
  } catch (err) {
    searchError.value = err.message
  } finally {
    searching.value = false
  }
}

function candidateRating(c) {
  const r = Number(c.rating)
  return Number.isFinite(r) && r > 0 ? r.toFixed(1) : null
}

function posterUrl(c) {
  const p = c.poster_path
  if (!p) return null
  if (p.startsWith('http://') || p.startsWith('https://')) return p
  const path = p.startsWith('/') ? p : `/${p}`
  return `https://image.tmdb.org/t/p/w185${path}`
}

function mediaTypeLabel(type) {
  return type === 'movie' ? '电影' : '剧集'
}

function selectCandidate(c) {
  selected.value = c
}

function submit() {
  if (source.value === 'manual') {
    const id = String(manualId.value).trim()
    if (!id) {
      searchError.value = '请填写有效的外部条目 ID'
      return
    }
    emit('submit', {
      source: 'tmdb',
      external_id: id,
      media_type: mediaType.value || null,
      remember_rule: rules.remember
    })
    return
  }
  if (!selected.value) {
    searchError.value = '请先从候选中点选一个条目'
    return
  }
  emit('submit', {
    source: selected.value.source,
    external_id: selected.value.external_id,
    media_type: selected.value.media_type || mediaType.value || null,
    remember_rule: rules.remember
  })
}

function requestConvertLocal() {
  emit('convert-local')
}
</script>

<template>
  <div
    v-if="modal.visible"
    role="dialog"
    aria-modal="true"
    aria-labelledby="bind-modal-title"
    class="fixed inset-0 bg-black/75 backdrop-blur-xs flex items-start sm:items-center justify-center z-50 p-3 sm:p-4 overflow-y-auto"
    @click.self="emit('close')"
  >
    <div class="card rounded-2xl w-full max-w-3xl my-auto flex flex-col max-h-[92vh]">
      <div class="px-5 py-4 border-b border-slate-800 flex items-start justify-between gap-3">
        <div class="min-w-0">
          <h3 id="bind-modal-title" class="text-base font-bold text-white flex items-center gap-2">
            <Link2 class="w-4 h-4 text-emerald-400 shrink-0" aria-hidden="true" />
            <span class="truncate">{{ title }}</span>
          </h3>
          <p class="text-xs font-mono text-slate-400 break-all mt-1">{{ modal.rootDir }}</p>
        </div>
        <button
          type="button"
          aria-label="关闭绑定弹窗"
          @click="emit('close')"
          class="cursor-pointer shrink-0 text-slate-400 hover:text-white w-10 h-10 sm:w-8 sm:h-8 rounded-xl hover:bg-slate-800 flex items-center justify-center transition-colors"
        >
          <X class="w-4 h-4" aria-hidden="true" />
        </button>
      </div>

      <div class="flex-1 overflow-y-auto px-5 py-4 space-y-4 min-h-0">
        <p class="text-sm rx-ink-2">
          {{ fromUnclassified
            ? `将《${modal.parsedTitle}》添加为本地作品。当前版本暂不支持从 TMDB 等来源获取资料。`
            : '当前版本暂不支持从 TMDB 等来源搜索或绑定作品资料。' }}
        </p>
        <details v-if="!fromUnclassified" class="text-xs rx-ink-2">
          <summary class="cursor-pointer">查看外部匹配选项</summary>
          <fieldset disabled class="mt-3 space-y-4 opacity-70">
            <!-- 源切换 -->
            <div role="group" aria-label="作品资料来源" class="grid grid-cols-4 gap-1 bg-slate-950/90 p-1 rounded-xl border border-slate-800">
              <button
                v-for="s in SOURCES"
                :key="s.key"
                type="button"
                :aria-pressed="source === s.key"
                @click="switchSource(s.key)"
                class="cursor-pointer px-2 py-1.5 rounded-lg text-xs font-semibold transition-colors"
                :class="source === s.key ? 'bg-emerald-600 text-white' : 'text-slate-400 hover:text-slate-200'"
              >
                {{ s.label }}
              </button>
            </div>

            <!-- 检索条件 -->
            <div v-if="source !== 'manual'" class="space-y-2.5">
              <div class="grid grid-cols-1 sm:grid-cols-12 gap-2">
                <div class="sm:col-span-6">
                  <label for="bind-query" class="block text-[11px] text-slate-400 mb-1">关键词</label>
                  <input
                    id="bind-query"
                    v-model="query"
                    type="search"
                    placeholder="输入片名 / 原名"
                    @keydown.enter="handleSearch"
                    class="w-full bg-slate-950 border border-slate-700 focus:border-emerald-500 rounded-xl px-3 py-2 text-xs text-slate-100"
                  />
                </div>
                <div class="sm:col-span-2">
                  <label for="bind-year" class="block text-[11px] text-slate-400 mb-1">年份</label>
                  <input
                    id="bind-year"
                    v-model="year"
                    type="number"
                    inputmode="numeric"
                    placeholder="可选"
                    class="w-full bg-slate-950 border border-slate-700 focus:border-emerald-500 rounded-xl px-3 py-2 text-xs font-mono text-slate-100"
                  />
                </div>
                <div class="sm:col-span-2">
                  <label for="bind-type" class="block text-[11px] text-slate-400 mb-1">类型</label>
                  <select
                    id="bind-type"
                    v-model="mediaType"
                    class="w-full bg-slate-950 border border-slate-700 focus:border-emerald-500 rounded-xl px-2 py-2 text-xs cursor-pointer"
                  >
                    <option value="">不限</option>
                    <option value="movie">电影</option>
                    <option value="tv">剧集</option>
                  </select>
                </div>
                <div class="sm:col-span-2 flex items-end">
                  <button
                    type="button"
                    :disabled="searching"
                    @click="handleSearch"
                    class="cursor-pointer w-full disabled:opacity-50 px-3 py-2 rounded-xl bg-slate-800 hover:bg-slate-700 text-slate-100 text-xs font-medium flex items-center justify-center gap-1.5 transition-colors"
                  >
                    <Loader2 v-if="searching" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                    <Search v-else class="w-3.5 h-3.5" aria-hidden="true" />
                    <span>检索</span>
                  </button>
                </div>
              </div>
            </div>

            <!-- 手填 ID -->
            <div v-else class="space-y-2">
              <label for="bind-manual-id" class="block text-[11px] text-slate-400">TMDB 数字编号</label>
              <div class="grid grid-cols-1 sm:grid-cols-12 gap-2">
                <input
                  id="bind-manual-id"
                  v-model="manualId"
                  type="text"
                  inputmode="numeric"
                  placeholder="例如：279593"
                  class="sm:col-span-8 w-full bg-slate-950 border border-slate-700 focus:border-emerald-500 rounded-xl px-3 py-2 text-xs font-mono text-slate-100"
                />
                <select
                  v-model="mediaType"
                  aria-label="手填 ID 的媒体类型"
                  class="sm:col-span-4 w-full bg-slate-950 border border-slate-700 focus:border-emerald-500 rounded-xl px-2 py-2 text-xs cursor-pointer"
                >
                  <option value="">自动识别</option>
                  <option value="movie">电影</option>
                  <option value="tv">剧集</option>
                </select>
              </div>
            </div>

            <p v-if="searchError" role="alert" class="rounded-lg bg-rose-950/50 border border-rose-500/40 px-3 py-2 text-[11px] text-rose-200 break-all">
              {{ searchError }}
            </p>

            <!-- 候选卡片列表 -->
            <div v-if="source !== 'manual'" class="space-y-2">
              <div class="flex items-center justify-between">
                <span class="text-[11px] font-semibold text-slate-300">候选条目</span>
                <span class="text-[11px] font-mono text-slate-500 tabular-nums">{{ candidates.length }} 条</span>
              </div>

              <div v-if="searching" class="grid grid-cols-1 sm:grid-cols-2 gap-2">
                <div v-for="n in 4" :key="n" class="h-20 rounded-xl bg-slate-900/60 animate-pulse"></div>
              </div>

              <div
                v-else-if="candidates.length === 0"
                class="rounded-xl border border-slate-800 bg-slate-950/60 p-6 text-center text-xs text-slate-400 space-y-1.5"
              >
                <Inbox class="w-5 h-5 text-slate-500 mx-auto" :stroke-width="1.6" aria-hidden="true" />
                <p>{{ searched ? '没有找到候选，请更换关键词、来源或调整年份。' : '输入关键词后点击「检索」获取候选。' }}</p>
              </div>

              <div v-else class="grid grid-cols-1 sm:grid-cols-2 gap-2 max-h-72 overflow-y-auto pr-1">
                <button
                  v-for="c in candidates"
                  :key="`${c.source}-${c.external_id}`"
                  type="button"
                  :aria-pressed="selected?.external_id === c.external_id"
                  @click="selectCandidate(c)"
                  class="cursor-pointer text-left rounded-xl border p-2.5 flex gap-2.5 transition-colors"
                  :class="
                    selected?.external_id === c.external_id
                      ? 'bg-emerald-600/15 border-emerald-500/50'
                      : 'bg-slate-950/70 border-slate-800 hover:border-slate-700'
                  "
                >
                  <div class="w-12 h-[4.5rem] shrink-0 rounded-lg overflow-hidden bg-slate-900 border border-slate-800 flex items-center justify-center">
                    <img
                      v-if="posterUrl(c)"
                      :src="posterUrl(c)"
                      :alt="`${c.title} 海报`"
                      width="48"
                      height="72"
                      loading="lazy"
                      class="w-full h-full object-cover"
                      referrerpolicy="no-referrer"
                      @error="$event.target.style.display = 'none'"
                    />
                    <Film v-else class="w-5 h-5 text-slate-600" :stroke-width="1.6" aria-hidden="true" />
                  </div>
                  <div class="min-w-0 flex-1 space-y-1">
                    <div class="flex items-start justify-between gap-1.5">
                      <span class="text-xs font-semibold text-slate-100 line-clamp-2 break-words">{{ c.title }}</span>
                      <CheckCircle2
                        v-if="selected?.external_id === c.external_id"
                        class="w-3.5 h-3.5 text-emerald-400 shrink-0"
                        aria-hidden="true"
                      />
                    </div>
                    <div class="flex flex-wrap items-center gap-1.5 text-[10px] font-mono text-slate-400">
                      <span>{{ c.year || '年份未知' }}</span>
                      <span class="px-1 rounded bg-slate-900 border border-slate-800">{{ mediaTypeLabel(c.media_type) }}</span>
                      <span
                        v-if="candidateRating(c)"
                        class="text-amber-300 flex items-center gap-0.5"
                      >
                        <Star class="w-2.5 h-2.5 fill-amber-400 text-amber-400" aria-hidden="true" />
                        {{ candidateRating(c) }}
                      </span>
                      <span class="text-slate-500">{{ c.source }}</span>
                    </div>
                    <p v-if="c.original_title" class="text-[10px] text-slate-500 truncate">{{ c.original_title }}</p>
                  </div>
                </button>
              </div>
            </div>

            <!-- 纠偏规则 & 转本地 -->
            <div class="rounded-xl border border-slate-800 bg-slate-950/60 p-3 space-y-2.5">
              <label class="flex items-start gap-2 text-xs text-slate-300 cursor-pointer">
                <input
                  v-model="rules.remember"
                  type="checkbox"
                  class="mt-0.5 rounded border-slate-600 bg-slate-900 text-emerald-500"
                />
                <span class="leading-relaxed">
                  记住此目录纠偏规则
                  <span class="block text-[11px] text-slate-500">后续同步遇到相同目录时自动复用本次绑定结果。</span>
                </span>
              </label>

            </div>
            <button type="button" class="rx-btn" @click="submit">绑定作品资料</button>
          </fieldset>
        </details>
        <div v-if="isStaging && modal.publishReason" class="text-xs rx-ink-2 flex items-start gap-2">
          <AlertTriangle class="w-4 h-4 text-amber-400 shrink-0" aria-hidden="true" />
          <span>{{ modal.publishReason }}</span>
        </div>
      </div>

      <div class="px-5 py-3.5 border-t border-slate-800 flex items-center justify-end gap-2.5">
        <button type="button" @click="emit('close')" class="rx-btn">取消</button>
        <button
          v-if="isStaging"
          type="button"
          :disabled="binding || !!modal.publishReason"
          @click="requestConvertLocal"
          class="rx-btn rx-btn-primary"
        >
          <Loader2 v-if="binding" class="w-4 h-4 animate-spin" aria-hidden="true" />
          <Inbox v-else class="w-4 h-4" aria-hidden="true" />
          <span>{{ binding ? '正在添加…' : '添加为本地作品' }}</span>
        </button>
      </div>
    </div>
  </div>
</template>
