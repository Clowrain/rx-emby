<script>
const stagingStates = {
  pending: { label: '待刮削', tone: 'bg-sky-950 text-sky-300 border-sky-500/40' },
  pending_classify: { label: '待定性', tone: 'bg-indigo-950 text-indigo-200 border-indigo-500/40' },
  conflict: { label: '校验存疑', tone: 'bg-amber-950 text-amber-300 border-amber-500/40' },
  failed: { label: '刮削失败', tone: 'bg-rose-950 text-rose-300 border-rose-500/40' },
  no_match: { label: '未命中', tone: 'bg-orange-950 text-orange-300 border-orange-500/40' },
  paused: { label: '已暂停', tone: 'bg-slate-800 text-slate-300 border-slate-600' },
  verified: { label: '已校验', tone: 'bg-emerald-950 text-emerald-300 border-emerald-500/40' },
  local_verified: { label: '本地已确认', tone: 'bg-teal-950 text-teal-300 border-teal-500/40' }
}

export function stagingState(key) {
  return stagingStates[key] || { label: '未知状态', tone: 'bg-slate-800 text-slate-300 border-slate-600' }
}

export function folderTypeLabel(folder) {
  if (folder.scrape_state === 'pending_classify') return '类型待确认'
  if (folder.parse_reason === '非影视合集目录') return '非影视'
  return folder.media_type === 'movie' ? '电影' : '剧集'
}

export function quickPublishReason(folder) {
  if (folder?.scrape_state === 'pending_classify' || (!folder?.work_id && folder?.parse_reason === '目录形态待定性' && !folder.episodes_unresolved)) {
    return '请先完成目录定性，或手动绑定 TMDB'
  }
  if (folder?.episodes_unresolved) return '请先解决集号冲突，或手动绑定 TMDB'
  return ''
}

export function episodeNotice(folder) {
  if (folder.scrape_state === 'local_verified' && folder.is_browse_folder) {
    return { label: '集号未定 · 已归入网盘目录', text: '按原文件名顺序逐文件展示。' }
  }
  if (['verified', 'local_verified'].includes(folder.scrape_state)) {
    return { label: '集号未定', text: '请核对文件名和当前绑定的作品。' }
  }
  return {
    label: '集号未定 · 禁止直绑海报墙',
    text: folder.scrape_state === 'no_match'
      ? '已按未命中策略保留在待处理目录。'
      : '将按未命中策略归档。'
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="folder"
      class="rx-overlay fixed inset-0 z-50 flex justify-end"
      @click.self="emit('close')"
    >
      <aside
        class="rx-drawer w-full max-w-2xl sm:border-l h-full flex flex-col overscroll-contain"
        role="dialog"
        aria-modal="true"
        aria-label="目录刮削与校验排查"
      >
        <div class="px-4 sm:px-5 pt-[max(1rem,env(safe-area-inset-top))] pb-3.5 sm:py-4 border-b border-slate-800 flex items-start justify-between gap-3">
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <h3 class="text-base font-bold text-white truncate">
                {{ folder.parsed_title }}
              </h3>
              <span v-if="folder.parsed_year" class="text-xs font-mono text-slate-400">
                ({{ folder.parsed_year }})
              </span>
              <span
                class="px-2 py-0.5 rounded-md text-[11px] font-medium border"
                :class="currentState.tone"
              >
                {{ currentState.label }}
              </span>
              <span v-if="notice" class="px-2 py-0.5 rounded-md text-[11px] font-medium border bg-amber-950 text-amber-200 border-amber-500/40">
                {{ notice.label }}
              </span>
            </div>
            <p class="text-xs font-mono text-slate-400 break-all mt-1">{{ folder.folder_path }}</p>
          </div>
          <button
            type="button"
            @click="emit('close')"
            class="cursor-pointer w-10 h-10 sm:w-8 sm:h-8 rounded-xl bg-slate-800/80 hover:bg-slate-700 text-slate-300 flex items-center justify-center shrink-0"
            aria-label="关闭排查抽屉"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <!-- 状态分栏 -->
        <div class="px-4 sm:px-5 py-2.5 border-b border-slate-800 bg-slate-950/50">
          <div role="group" aria-label="按目录状态筛选" class="flex flex-wrap gap-1.5">
            <button
              v-for="tab in stateTabs"
              :key="tab.key"
              type="button"
              :aria-pressed="activeState === tab.key"
              @click="emit('filter-state', tab.key)"
              class="cursor-pointer px-2.5 py-1 rounded-lg text-[11px] font-medium border transition-colors flex items-center gap-1.5"
              :class="
                activeState === tab.key
                  ? 'bg-indigo-600/20 border-indigo-500/50 text-indigo-200'
                  : 'bg-slate-950/60 border-slate-800 text-slate-400 hover:text-slate-200'
              "
            >
              <component :is="tab.icon" class="w-3 h-3 shrink-0" :stroke-width="1.85" aria-hidden="true" />
              <span>{{ tab.label }}</span>
              <span
                v-if="tab.badge != null"
                class="px-1 rounded bg-slate-800 text-[10px] font-mono tabular-nums text-slate-300"
              >
                {{ tab.badge }}
              </span>
            </button>
          </div>
        </div>

        <div class="flex-1 overflow-y-auto overscroll-contain p-4 sm:p-5 pb-[max(1.25rem,env(safe-area-inset-bottom))] space-y-5">
          <!-- 诊断原因 -->
          <div
            v-if="notice || folder.conflict_reason || ['failed', 'conflict', 'pending_classify'].includes(folder.scrape_state)"
            class="rounded-xl px-4 py-3 border text-xs space-y-1.5"
            :class="
              folder.scrape_state === 'failed'
                ? 'bg-rose-950/50 border-rose-500/40 text-rose-200'
                : 'bg-amber-950/50 border-amber-500/40 text-amber-200'
            "
          >
            <div class="font-semibold flex items-center justify-between gap-2">
              <span>{{ notice ? '集号未定原因' : currentState.label }}</span>
              <span v-if="folder.retry_count > 0" class="font-mono text-[11px] opacity-80">
                已重试 {{ folder.retry_count }} 次
              </span>
            </div>
            <p v-if="notice" class="leading-relaxed">{{ notice.label }}。{{ notice.text }}</p>
            <p v-else-if="folder.scrape_state === 'pending_classify'" class="leading-relaxed">
              还需判断该目录属于同一部剧、电影合集还是非影视内容。
            </p>
            <p v-else class="leading-relaxed [overflow-wrap:anywhere]">
              {{ folder.conflict_reason || '未记录具体原因。可选择「立即重新刮削」获取最新结果。' }}
            </p>
            <p
              v-if="!publishReason && hasS0MultiFiles && folder.hint_tmdb_id && folder.media_type !== 'movie'"
              class="text-[11px] text-amber-300/90 pt-1 border-t border-amber-500/20"
            >
              多个文件被归入第 0 季。如果它们是同一部电影的不同版本，可选择「按电影绑定」。
            </p>
          </div>

          <!-- 解析元数据摘要 -->
          <div class="grid grid-cols-2 sm:grid-cols-4 gap-2.5 text-xs">
            <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-2.5">
              <div class="text-[11px] text-slate-400">推断类型</div>
              <div class="font-medium text-white mt-0.5">
                {{ typeLabel }}
              </div>
            </div>
            <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-2.5">
              <div class="text-[11px] text-slate-400">所属分类</div>
              <div class="font-medium text-white mt-0.5">{{ folder.category }}</div>
            </div>
            <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-2.5">
              <div class="text-[11px] text-slate-400">提示 TMDB</div>
              <div class="mt-0.5">
                <a
                  v-if="folder.hint_tmdb_id"
                  :href="tmdbUrl(folder)"
                  target="_blank"
                  rel="noopener noreferrer"
                  class="font-mono text-sky-300 hover:underline inline-flex items-center gap-1"
                >
                  <span>#{{ folder.hint_tmdb_id }}</span>
                  <ExternalLink class="w-3 h-3" aria-hidden="true" />
                </a>
                <span v-else class="text-slate-500">无</span>
              </div>
            </div>
            <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-2.5">
              <div class="text-[11px] text-slate-400">视频文件数</div>
              <div class="font-mono font-medium text-emerald-300 mt-0.5">
                {{ folder.file_count }} 个
              </div>
            </div>
          </div>

          <!-- 行内快捷操作 -->
          <div class="flex flex-wrap items-center gap-2 rounded-xl border border-slate-800 bg-slate-950/60 p-2.5">
            <span class="text-[11px] font-semibold text-slate-300 mr-1">目录操作</span>
            <button
              type="button"
              @click="emit('open-bind', folder)"
              class="cursor-pointer px-2.5 py-1.5 rounded-lg bg-indigo-600/20 hover:bg-indigo-600/35 border border-indigo-500/35 text-indigo-300 text-[11px] font-medium flex items-center gap-1.5"
            >
              <Link2 class="w-3 h-3" aria-hidden="true" />
              <span>多源搜索绑定</span>
            </button>
            <button
              type="button"
              @click="emit('convert-local', folder)"
              :disabled="busy || !!publishReason"
              :title="publishReason"
              class="cursor-pointer disabled:opacity-50 px-2.5 py-1.5 rounded-lg bg-emerald-600/20 hover:bg-emerald-600/35 border border-emerald-500/35 text-emerald-300 text-[11px] font-medium flex items-center gap-1.5"
            >
              <Inbox class="w-3 h-3" aria-hidden="true" />
              <span>转本地作品</span>
            </button>
            <button
              type="button"
              @click="emit('exclude-prefix', folder)"
              class="cursor-pointer px-2.5 py-1.5 rounded-lg bg-rose-950/50 hover:bg-rose-900/70 border border-rose-800/60 text-rose-300 text-[11px] font-medium flex items-center gap-1.5"
            >
              <Ban class="w-3 h-3" aria-hidden="true" />
              <span>排除上级目录</span>
            </button>
          </div>

          <!-- 目录内视频文件明细 -->
          <div class="space-y-2">
            <div class="flex items-center justify-between gap-2">
              <h4 class="text-xs font-semibold text-slate-200 min-w-0 truncate">
                目录内文件解析明细（最多展示 500 条）
              </h4>
              <span class="text-[11px] text-slate-400 font-mono shrink-0">
                {{ filesLoading ? '加载中…' : `${files.length} 个文件` }}
              </span>
            </div>

            <div v-if="selectedIds.size > 0" class="flex flex-wrap items-center gap-2 rounded-xl border border-indigo-500/30 bg-indigo-950/25 px-3 py-2">
              <span class="text-[11px] text-indigo-200 font-mono tabular-nums">
                已选 {{ selectedIds.size }} 个文件
              </span>
              <button
                type="button"
                :disabled="busy || !!publishReason"
                :title="publishReason"
                @click="emit('batch-convert-local', [folder.id])"
                class="cursor-pointer disabled:opacity-50 ml-auto px-2.5 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 text-white text-[11px] font-semibold flex items-center gap-1.5"
              >
                <Inbox class="w-3 h-3" aria-hidden="true" />
                <span>将整个目录转为本地作品</span>
              </button>
            </div>

            <div v-if="filesLoading" class="space-y-2">
              <div v-for="n in 3" :key="n" class="h-12 rounded-xl bg-slate-800/60 animate-pulse"></div>
            </div>

            <div
              v-else-if="files.length === 0"
              class="rounded-xl border border-slate-800 bg-slate-950/60 p-6 text-center text-xs text-slate-400"
            >
              该目录下暂无视频文件记录
            </div>

            <div v-else class="space-y-2">
              <label
                class="flex items-center gap-2 rounded-xl border border-slate-800 bg-slate-950/50 px-3 py-2 text-[11px] text-slate-300 cursor-pointer"
              >
                <input
                  type="checkbox"
                  :checked="allSelected"
                  class="rounded border-slate-600 bg-slate-900 text-indigo-500"
                  @change="toggleAll($event.target.checked)"
                />
                <span>全选当前目录文件</span>
              </label>

              <div
                v-for="file in files"
                :key="file.id"
                class="rounded-xl border p-3 space-y-1.5 transition-colors"
                :class="
                  selectedIds.has(file.id)
                    ? 'border-indigo-500/50 bg-indigo-950/20'
                    : 'border-slate-800 bg-slate-950/70'
                "
              >
                <div class="flex items-start gap-2">
                  <input
                    :id="`file-select-${file.id}`"
                    type="checkbox"
                    :checked="selectedIds.has(file.id)"
                    class="mt-0.5 rounded border-slate-600 bg-slate-900 text-indigo-500 shrink-0"
                    :aria-label="`选择文件 ${file.file_name}`"
                    @change="toggleFile(file.id, $event.target.checked)"
                  />
                  <label :for="`file-select-${file.id}`" class="text-xs font-medium text-slate-100 break-all flex-1 cursor-pointer">
                    {{ file.file_name }}
                  </label>
                  <span v-if="!notice" class="px-1.5 py-0.5 rounded bg-slate-800 text-[10px] font-mono text-sky-300 shrink-0">
                    S{{ String(file.season_number).padStart(2, '0') }}E{{ String(file.episode_number).padStart(2, '0') }}
                  </span>
                </div>
                <div class="text-[11px] font-mono text-slate-400 bg-slate-900/80 border border-slate-800/80 rounded-lg px-2.5 py-1.5 break-all select-all">
                  {{ file.alist_path }}
                </div>
                <div class="flex flex-wrap items-center gap-2 text-[11px] text-slate-400">
                  <span class="px-1.5 py-0.5 rounded bg-slate-900 border border-slate-800 text-slate-300">
                    {{ file.version_tag }}
                  </span>
                  <span class="font-mono uppercase">{{ file.container }}</span>
                  <span v-if="file.file_size_bytes" class="font-mono">
                    {{ formatBytes(file.file_size_bytes) }}
                  </span>
                  <span v-if="file.subtitles?.length" class="text-emerald-300">
                    外挂字幕 {{ file.subtitles.length }} 条
                  </span>
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- 底部快捷处置操作 -->
        <div class="px-5 py-3.5 border-t border-slate-800 bg-slate-950/80 flex flex-wrap items-center gap-2">
          <button
            v-if="folder.hint_tmdb_id"
            type="button"
            @click="emit('accept-hint', folder)"
            :disabled="busy || !!publishReason"
            :title="publishReason"
            class="cursor-pointer px-3 py-1.5 rounded-xl bg-sky-600/25 hover:bg-sky-600/40 border border-sky-500/40 text-sky-200 text-xs font-medium flex items-center gap-1.5 disabled:opacity-50"
          >
            <CheckCircle2 class="w-3.5 h-3.5" aria-hidden="true" />
            <span>采纳 TMDB #{{ folder.hint_tmdb_id }} 发布</span>
          </button>

          <button
            v-if="folder.hint_tmdb_id && folder.media_type !== 'movie'"
            type="button"
            @click="emit('accept-hint-movie', folder)"
            :disabled="busy || !!publishReason"
            :title="publishReason"
            class="cursor-pointer px-3 py-1.5 rounded-xl bg-amber-600/20 hover:bg-amber-600/35 border border-amber-500/40 text-amber-200 text-xs font-medium flex items-center gap-1.5 disabled:opacity-50"
          >
            <Film class="w-3.5 h-3.5" aria-hidden="true" />
            <span>按电影绑定 #{{ folder.hint_tmdb_id }}</span>
          </button>

          <button
            type="button"
            @click="emit('scrape', folder)"
            :disabled="busy"
            class="cursor-pointer px-3 py-1.5 rounded-xl bg-emerald-600/20 hover:bg-emerald-600/35 border border-emerald-500/35 text-emerald-300 text-xs font-medium flex items-center gap-1.5 disabled:opacity-50"
          >
            <Sparkles class="w-3.5 h-3.5" :class="{ 'animate-spin': busy }" aria-hidden="true" />
            <span>{{ folder.scrape_state === 'pending_classify' ? '重新触发定性' : '立即重新刮削' }}</span>
          </button>

          <button
            type="button"
            @click="emit('publish-without-tmdb', folder)"
            :disabled="busy || !!publishReason"
            :title="publishReason"
            class="cursor-pointer px-3 py-1.5 rounded-xl bg-slate-800 hover:bg-slate-700 border border-slate-700 text-slate-200 text-xs font-medium flex items-center gap-1.5 disabled:opacity-50"
          >
            <Send class="w-3.5 h-3.5" aria-hidden="true" />
            <span>无 TMDB 发布</span>
          </button>
        </div>
      </aside>
    </div>
  </Teleport>
</template>

<script setup>
import { ref, computed, watch } from 'vue'
import {
  X,
  ExternalLink,
  CheckCircle2,
  Film,
  Sparkles,
  Link2,
  Send,
  Inbox,
  Ban,
  Clock,
  ShieldAlert,
  AlertTriangle,
  Layers,
  XCircle
} from 'lucide-vue-next'

const props = defineProps({
  folder: { type: Object, default: null },
  files: { type: Array, default: () => [] },
  filesLoading: { type: Boolean, default: false },
  busy: { type: Boolean, default: false },
  stateCounts: { type: Object, default: null }
})

const emit = defineEmits([
  'close',
  'scrape',
  'open-bind',
  'accept-hint',
  'accept-hint-movie',
  'publish-without-tmdb',
  'convert-local',
  'batch-convert-local',
  'exclude-prefix',
  'filter-state'
])

const selectedIds = ref(new Set())

const allSelected = computed(
  () => props.files.length > 0 && props.files.every(f => selectedIds.value.has(f.id))
)

const typeLabel = computed(() => folderTypeLabel(props.folder))
const currentState = computed(() => stagingState(props.folder?.scrape_state))
const activeState = computed(() => {
  const state = props.folder?.scrape_state
  return state === 'pending_classify' ? 'pending' : state
})
const publishReason = computed(() => quickPublishReason(props.folder))
const notice = computed(() => props.folder?.episodes_unresolved ? episodeNotice(props.folder) : null)

const stateTabs = computed(() => {
  const counts = props.stateCounts || {}
  const total = Object.values(counts).reduce((sum, v) => sum + Number(v || 0), 0)
  return [
    { key: 'all', label: '全部', icon: Layers, badge: total || null },
    { key: 'pending', label: '待刮削及待定性', icon: Clock, badge: counts.pending ?? null },
    { key: 'conflict', label: stagingState('conflict').label, icon: ShieldAlert, badge: counts.conflict ?? null },
    { key: 'failed', label: stagingState('failed').label, icon: AlertTriangle, badge: counts.failed ?? null },
    { key: 'no_match', label: stagingState('no_match').label, icon: XCircle, badge: counts.no_match ?? null }
  ]
})

const hasS0MultiFiles = computed(() => {
  return props.files.filter((f) => f.season_number === 0).length > 1
})

watch(
  () => props.folder?.id,
  () => {
    selectedIds.value = new Set()
  }
)

function toggleFile(id, checked) {
  const next = new Set(selectedIds.value)
  if (checked) next.add(id)
  else next.delete(id)
  selectedIds.value = next
}

function toggleAll(checked) {
  selectedIds.value = checked ? new Set(props.files.map(f => f.id)) : new Set()
}

function tmdbUrl(folder) {
  const kind = folder.media_type === 'tv' ? 'tv' : 'movie'
  return `https://www.themoviedb.org/${kind}/${folder.hint_tmdb_id}`
}

function formatBytes(bytes) {
  const gb = bytes / (1024 * 1024 * 1024)
  if (gb >= 1) return `${gb.toFixed(2)} GB`
  return `${(bytes / (1024 * 1024)).toFixed(0)} MB`
}
</script>