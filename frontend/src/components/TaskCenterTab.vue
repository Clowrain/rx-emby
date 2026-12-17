<template>
  <section class="space-y-5">
    <!-- 核心双任务工作流：左=索引同步与重解析（0 API），右=元数据刮削调度（外部 API） -->
    <div class="grid grid-cols-1 xl:grid-cols-2 gap-4">
      <!-- 1. 索引同步与重解析 -->
      <div class="card p-5 rounded-2xl flex flex-col justify-between gap-4">
        <div class="space-y-3">
          <div class="flex items-center justify-between gap-2">
            <h2 class="text-sm font-bold text-white flex items-center gap-2 min-w-0">
              <Database class="w-4 h-4 text-sky-400 shrink-0" aria-hidden="true" />
              <span class="truncate">索引同步与重解析</span>
            </h2>
            <span class="shrink-0 px-2 py-0.5 text-[11px] font-mono rounded-full border bg-emerald-950/70 text-emerald-300 border-emerald-500/35">
              本地解析
            </span>
          </div>

          <p class="text-xs text-slate-400 leading-relaxed">
            默认按 # 右侧的物理播放路径识别片名、季集和版本。同步会复用已匹配的作品，不消耗 TMDB 配额。
          </p>

          <div v-if="activeProgress" class="space-y-1.5 pt-0.5">
            <div class="flex items-center justify-between text-[11px] text-sky-300 font-mono tabular-nums">
              <span class="min-w-0 [overflow-wrap:anywhere]">{{ activeProgress.message }}</span>
              <span>{{ activeProgress.percent }}%</span>
            </div>
            <div class="rx-progress-track h-1.5 w-full">
              <div
                class="rx-progress-fill h-full"
                :style="{ width: `${activeProgress.percent}%` }"
              ></div>
            </div>
          </div>
          <p v-else-if="logs.length > 0" class="text-[11px] text-slate-500 tabular-nums font-mono">
            上次同步：{{ formatDateTime(logs[0].started_at) }} · 扫描 {{ Number(logs[0].total_lines).toLocaleString() }} 行
          </p>
        </div>

        <div class="flex flex-wrap items-center gap-2 pt-1">
          <button
            type="button"
            @click="handleTriggerSync"
            :disabled="isSyncActive"
            class="cursor-pointer disabled:opacity-50 bg-emerald-600 hover:bg-emerald-500 text-white px-4 py-2 rounded-xl text-xs font-semibold transition-colors flex items-center gap-1.5"
          >
            <Zap class="w-3.5 h-3.5 shrink-0" :class="{ 'animate-pulse': isSyncActive }" aria-hidden="true" />
            <span>{{ syncButtonLabel }}</span>
          </button>
          <button
            type="button"
            @click="handleFullReparse"
            :disabled="reparsing || isSyncActive"
            title="按最新识别词与路径排除规则原地重算全库条目，不删除已有作品"
            class="cursor-pointer disabled:opacity-50 bg-slate-800 hover:bg-slate-700 border border-slate-700/80 text-slate-100 px-3.5 py-2 rounded-xl text-xs font-medium transition-colors flex items-center gap-1.5"
          >
            <ScanSearch class="w-3.5 h-3.5 text-indigo-400 shrink-0" :class="{ 'animate-pulse': reparsing }" aria-hidden="true" />
            <span>{{ reparsing ? '正在提交…' : '全量重解析' }}</span>
          </button>
        </div>
      </div>

      <!-- 2. 元数据刮削调度 -->
      <div class="card p-5 rounded-2xl flex flex-col justify-between gap-4">
        <div class="space-y-3">
          <div class="flex items-center justify-between gap-2">
            <h2 class="text-sm font-bold text-white flex items-center gap-2 min-w-0">
              <Sparkles class="w-4 h-4 text-emerald-400 shrink-0" aria-hidden="true" />
              <span class="truncate">元数据刮削调度</span>
            </h2>
            <div class="flex items-center gap-1.5 shrink-0">
              <span class="px-2 py-0.5 text-[10px] font-mono rounded-full border bg-amber-950/70 text-amber-300 border-amber-500/30">
                外部 API
              </span>
              <span
                class="px-2.5 py-0.5 text-[11px] font-semibold rounded-full border"
                :class="scrapeBadgeClass"
              >
                {{ scrapeBadgeLabel }}
              </span>
            </div>
          </div>

          <div class="space-y-1.5 text-xs text-slate-400">
            <div class="flex items-center justify-between gap-2 tabular-nums">
              <span class="truncate text-slate-200 font-medium">
                {{ scrapeTaskLabel }}
              </span>
              <span v-if="scrapeStatus.batch_total > 0" class="font-mono text-emerald-300 shrink-0">
                {{ scrapeStatus.batch_done }} / {{ scrapeStatus.batch_total }} ({{ scrapePercent }}%)
              </span>
            </div>
            <div class="rx-progress-track w-full h-1.5">
              <div
                v-if="scrapeStatus.batch_total > 0"
                class="h-full rounded-full transition-all duration-300"
                :class="scrapeStatus.status === 'paused' ? 'bg-[var(--rx-warn)]' : 'rx-progress-fill'"
                :style="{ width: `${scrapePercent}%` }"
              ></div>
              <div
                v-else-if="scrapeStatus.status === 'running'"
                class="rx-progress-fill h-full w-1/3 animate-pulse"
              ></div>
            </div>
            <div class="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] font-mono tabular-nums">
              <span class="text-slate-400">待处理 {{ scrapeStatus.pending_remaining || 0 }}</span>
              <span class="text-indigo-300">待定性 {{ scrapeStatus.pending_classify_count || 0 }}</span>
              <span class="text-emerald-400">成功 {{ scrapeStatus.batch_succeeded || 0 }}</span>
              <span class="text-amber-400">失败/存疑 {{ scrapeStatus.batch_failed || 0 }}</span>
              <span v-if="scrapeStatus.current_item" class="min-w-0 text-slate-400 [overflow-wrap:anywhere]" :title="scrapeStatus.current_item">
                · {{ scrapeStatus.current_item }}
              </span>
            </div>
            <p v-if="scrapeStatus.pending_classify_count && !scrapeStatus.llm_enabled && !scrapeStatus.pending_remaining && !scrapeStatus.running" class="text-xs text-indigo-200">
              另有 {{ scrapeStatus.pending_classify_count }} 个待定性目录，开启 LLM 后将自动定性
            </p>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2 pt-1">
          <button
            v-if="scrapeStatus.status === 'running'"
            type="button"
            :disabled="busyScrapeAction !== null"
            @click="handlePauseScrape"
            class="cursor-pointer disabled:opacity-50 px-3.5 py-2 rounded-xl bg-amber-500/15 hover:bg-amber-500/25 border border-amber-500/35 text-amber-200 text-xs font-semibold flex items-center gap-1.5 transition-colors"
          >
            <Pause class="w-3.5 h-3.5" aria-hidden="true" />
            <span>暂停</span>
          </button>
          <button
            v-if="scrapeStatus.status === 'paused' || scrapeStatus.can_resume_auto"
            type="button"
            :disabled="busyScrapeAction !== null"
            @click="handleResumeScrape"
            class="cursor-pointer disabled:opacity-50 px-3.5 py-2 rounded-xl bg-emerald-600 hover:bg-emerald-500 text-white text-xs font-semibold flex items-center gap-1.5 transition-colors"
          >
            <Play class="w-3.5 h-3.5" aria-hidden="true" />
            <span>{{ scrapeStatus.status === 'paused' ? '继续' : '开始刮削' }}</span>
          </button>
          <button
            v-if="scrapeStatus.status === 'running' || scrapeStatus.status === 'paused'"
            type="button"
            :disabled="busyScrapeAction !== null"
            @click="handleCancelScrape"
            class="cursor-pointer disabled:opacity-50 px-3.5 py-2 rounded-xl bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/35 text-rose-200 text-xs font-semibold flex items-center gap-1.5 transition-colors"
          >
            <X class="w-3.5 h-3.5" aria-hidden="true" />
            <span>取消刮削</span>
          </button>
          <button
            type="button"
            @click="handleRetryFailed"
            :disabled="retrying"
            class="cursor-pointer disabled:opacity-50 px-3.5 py-2 rounded-xl bg-slate-800 hover:bg-slate-700 border border-slate-700/80 text-slate-200 text-xs font-medium flex items-center gap-1.5 transition-colors"
          >
            <RotateCcw class="w-3.5 h-3.5 text-amber-300" :class="{ 'animate-spin': retrying }" aria-hidden="true" />
            <span>{{ retrying ? '正在重新排队…' : '重试失败和存疑目录' }}</span>
          </button>
        </div>
      </div>
    </div>

    <!-- 低频维护工具条（收敛原多张运维卡，避免首屏视觉拥挤） -->
    <div class="card px-4 py-3 rounded-2xl flex flex-wrap items-center justify-between gap-3">
      <div class="flex flex-wrap items-center gap-2 text-xs">
        <span class="text-slate-400 font-medium flex items-center gap-1.5 mr-1">
          <Layers class="w-3.5 h-3.5 text-cyan-400" aria-hidden="true" />
          <span>低频维护</span>
        </span>
        <button
          type="button"
          @click="handleBackfill"
          :disabled="backfilling"
          title="为已刮削作品补齐语言、评分人数、时长与播出平台等扩展信息"
          class="cursor-pointer disabled:opacity-50 px-3 py-1.5 rounded-xl bg-slate-900 hover:bg-slate-800 border border-slate-700/80 text-slate-200 text-xs font-medium flex items-center gap-1.5 transition-colors"
        >
          <Sparkles class="w-3.5 h-3.5 text-cyan-400" aria-hidden="true" />
          <span>{{ backfilling ? '加入队列中…' : '补齐 TMDB 扩展信息' }}</span>
          <span v-if="metadataStats" class="font-mono text-[10px] text-cyan-300/90 tabular-nums">
            ({{ metadataPercent }}%)
          </span>
        </button>
        <button
          type="button"
          @click="handleCleanupOrphan"
          :disabled="cleaningOrphan"
          title="删除没有目录、缓存或播放记录引用的作品"
          class="cursor-pointer disabled:opacity-50 px-3 py-1.5 rounded-xl bg-rose-950/50 hover:bg-rose-900/60 border border-rose-500/35 text-rose-200 text-xs font-medium flex items-center gap-1.5 transition-colors"
        >
          <Trash2 class="w-3.5 h-3.5 text-rose-400" aria-hidden="true" />
          <span>{{ cleaningOrphan ? '清理中…' : '删除孤立作品' }}</span>
        </button>
        <span v-if="orphanResult" class="text-[11px] font-mono text-emerald-300 tabular-nums">
          已清理 {{ orphanResult }} 条
        </span>
      </div>

      <button
        type="button"
        @click="loadAll"
        class="cursor-pointer px-3 py-1.5 rounded-xl bg-slate-800 hover:bg-slate-700 text-slate-200 text-xs font-medium flex items-center gap-1.5 transition-colors"
      >
        <RefreshCw class="w-3.5 h-3.5 text-slate-300" aria-hidden="true" />
        <span>刷新状态</span>
      </button>
    </div>

    <!-- 任务执行记录切换区 -->
    <div class="card rounded-2xl overflow-hidden">
      <div class="px-6 py-4 border-b border-slate-800 flex flex-wrap items-center justify-between gap-3">
        <div role="tablist" aria-label="任务执行记录分类" class="flex flex-wrap gap-2">
          <button
            type="button"
            role="tab"
            :aria-selected="recordTab === 'scrape'"
            @click="recordTab = 'scrape'"
            class="cursor-pointer px-3.5 py-1.5 rounded-xl text-xs font-semibold transition-colors flex items-center gap-1.5"
            :class="
              recordTab === 'scrape'
                ? 'bg-emerald-600 text-white'
                : 'bg-slate-900/90 text-slate-400 hover:text-slate-200 border border-slate-800'
            "
          >
            <Sparkles class="w-3.5 h-3.5" aria-hidden="true" />
            <span>刮削任务记录 ({{ scrapeHistory.length }})</span>
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="recordTab === 'sync'"
            @click="recordTab = 'sync'"
            class="cursor-pointer px-3.5 py-1.5 rounded-xl text-xs font-semibold transition-colors flex items-center gap-1.5"
            :class="
              recordTab === 'sync'
                ? 'bg-emerald-600 text-white'
                : 'bg-slate-900/90 text-slate-400 hover:text-slate-200 border border-slate-800'
            "
          >
            <History class="w-3.5 h-3.5" aria-hidden="true" />
            <span>媒体库同步记录 ({{ displayedLogs.length }})</span>
          </button>
        </div>
        <span class="text-xs text-slate-400 whitespace-nowrap">按执行时间倒序排列</span>
      </div>

      <!-- 刮削任务记录表 -->
      <div v-if="recordTab === 'scrape'" tabindex="0" role="region" aria-label="刮削任务记录" class="table-wrapper">
        <table
          class="w-full text-sm text-left"
          style="--label-2: '任务名称'; --label-3: '开始时间'; --label-4: '结束时间'; --label-5: '进度'; --label-6: '成功'; --label-7: '失败/存疑'; --label-8: '状态'"
        >
          <thead class="bg-[var(--rx-surface-well)] text-xs rx-ink-3 border-b border-[var(--rx-border)]">
            <tr>
              <th scope="col" class="px-5 py-3.5 font-semibold whitespace-nowrap">任务序号</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap">任务名称</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap">开始时间</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap">结束时间</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">进度</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">成功</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">失败/存疑</th>
              <th scope="col" class="px-5 py-3.5 font-semibold whitespace-nowrap">状态</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-slate-800/70">
            <tr v-if="scrapeHistory.length === 0">
              <td colspan="8" class="px-6 py-8 text-center text-xs text-slate-500">
                本次运行期间暂无刮削记录。开始刮削、重试或补齐元数据后，批次进度会显示在这里。
              </td>
            </tr>
            <tr v-for="rec in scrapeHistory" :key="rec.id" class="hover:bg-slate-900/40 transition-colors tabular-nums">
              <th scope="row" class="px-5 py-3.5 font-mono text-xs text-slate-400 font-normal whitespace-nowrap">
                #{{ rec.id }}
              </th>
              <td class="px-4 py-3.5 text-xs font-medium text-slate-100 whitespace-nowrap">{{ rec.task_name }}</td>
              <td class="px-4 py-3.5 font-mono text-xs text-slate-300 whitespace-nowrap">{{ formatDateTime(rec.started_at) }}</td>
              <td class="px-4 py-3.5 font-mono text-xs text-slate-400 whitespace-nowrap">
                {{ rec.finished_at ? formatDateTime(rec.finished_at) : '进行中…' }}
              </td>
              <td class="px-4 py-3.5 font-mono text-xs text-slate-200 whitespace-nowrap text-right">
                {{ rec.done }} / {{ rec.total }}
              </td>
              <td class="px-4 py-3.5 font-mono text-xs text-emerald-400 whitespace-nowrap text-right">
                {{ rec.succeeded }}
              </td>
              <td class="px-4 py-3.5 font-mono text-xs text-amber-400 whitespace-nowrap text-right">
                {{ rec.failed }}
              </td>
              <td class="px-5 py-3.5 text-xs whitespace-nowrap">
                <span class="px-2 py-0.5 rounded-md font-medium font-mono border" :class="scrapeHistoryClass(rec.status)">
                  {{ scrapeHistoryLabel(rec.status) }}
                </span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 媒体库同步记录表 -->
      <div v-else tabindex="0" role="region" aria-label="媒体库同步执行记录" class="table-wrapper">
        <table
          class="w-full text-sm text-left"
          style="--label-2: '启动时间'; --label-3: '总耗时'; --label-4: '扫描行数'; --label-5: '新增视频源'; --label-6: '移除失效源'; --label-7: '新增影视条目'; --label-8: '执行状态'"
        >
          <thead class="bg-[var(--rx-surface-well)] text-xs rx-ink-3 border-b border-[var(--rx-border)]">
            <tr>
              <th scope="col" class="px-5 py-3.5 font-semibold whitespace-nowrap">批次号</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap">启动时间</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">总耗时</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">扫描行数</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">新增视频源</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">移除失效源</th>
              <th scope="col" class="px-4 py-3.5 font-semibold whitespace-nowrap text-right">新增影视条目</th>
              <th scope="col" class="px-5 py-3.5 font-semibold whitespace-nowrap">执行状态</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-slate-800/70">
            <tr v-if="displayedLogs.length === 0">
              <td colspan="8" class="px-6 py-8 text-center text-xs text-slate-500">
                尚无同步记录。选择「立即增量同步」开始首次同步。
              </td>
            </tr>
            <tr v-for="l in displayedLogs" :key="l.id" class="hover:bg-slate-900/40 transition-colors tabular-nums">
              <th scope="row" class="px-5 py-3.5 font-mono text-xs text-slate-400 font-normal whitespace-nowrap">
                {{ l.id > 0 ? `#${l.id}` : '启动中' }}
              </th>
              <td class="px-4 py-3.5 text-xs text-slate-200 whitespace-nowrap font-mono">{{ formatDateTime(l.started_at) }}</td>
              <td class="px-4 py-3.5 font-mono text-xs text-slate-300 whitespace-nowrap text-right">
                {{ l.duration_ms != null ? `${l.duration_ms.toLocaleString()} ms` : '同步中…' }}
              </td>
              <td class="px-4 py-3.5 font-mono text-xs text-slate-200 whitespace-nowrap text-right">
                {{ Number(l.status === 'running' && activeProgress?.scanned_lines ? activeProgress.scanned_lines : l.total_lines).toLocaleString() }}
              </td>
              <td class="px-4 py-3.5 font-mono text-xs text-emerald-400 whitespace-nowrap text-right">+{{ Number(l.added_episodes).toLocaleString() }}</td>
              <td class="px-4 py-3.5 font-mono text-xs text-amber-400 whitespace-nowrap text-right">-{{ Number(l.deleted_episodes).toLocaleString() }}</td>
              <td class="px-4 py-3.5 font-mono text-xs text-cyan-400 whitespace-nowrap text-right">+{{ Number(l.new_media_items).toLocaleString() }}</td>
              <td class="px-5 py-3.5 text-xs">
                <div class="flex flex-col gap-1.5 min-w-[180px]">
                  <div class="flex items-center gap-2.5 min-w-0">
                    <span
                      class="shrink-0 whitespace-nowrap px-2 py-0.5 rounded-md font-medium font-mono"
                      :class="syncStatusClass(l.status)"
                    >
                      {{ l.status === 'running' && activeProgress ? `同步中 · ${activeProgress.percent}%` : syncStatusText(l.status) }}
                    </span>
                    <span
                      v-if="l.status === 'failed' && Number(l.repeat_count) > 1"
                      class="shrink-0 whitespace-nowrap px-2 py-0.5 rounded-md font-medium font-mono bg-rose-500/20 text-rose-200 border border-rose-500/40"
                      :title="`连续相同错误已合并 ${l.repeat_count} 次`"
                    >
                      ×{{ l.repeat_count }}
                    </span>
                    <span
                      v-if="l.status === 'running' && activeProgress"
                      class="min-w-0 text-[11px] text-sky-300 [overflow-wrap:anywhere]"
                      :title="activeProgress.message"
                    >
                      {{ activeProgress.message }}
                    </span>
                    <div
                      v-if="l.error_message"
                      class="whitespace-normal [overflow-wrap:anywhere] max-w-[260px] lg:max-w-[360px] xl:max-w-[460px] text-rose-300/95 bg-rose-950/35 border border-rose-800/40 px-2.5 py-1 rounded-lg font-mono text-[11px]"
                    >
                      <span>{{ l.error_message }}</span>
                    </div>
                  </div>
                  <div
                    v-if="l.status === 'running' && activeProgress"
                    class="h-1.5 w-full bg-slate-900 rounded-full overflow-hidden border border-slate-800"
                  >
                    <div
                      class="h-full bg-gradient-to-r from-sky-500 to-emerald-400 rounded-full transition-all duration-300"
                      :style="{ width: `${activeProgress.percent}%` }"
                    ></div>
                  </div>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
  </section>
</template>

<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import {
  Database,
  Zap,
  RefreshCw,
  History,
  Sparkles,
  RotateCcw,
  Pause,
  Play,
  X,
  Layers,
  ScanSearch,
  Trash2
} from 'lucide-vue-next'
import { adminApi } from '../api/admin'
import { useToast, useConfirm } from '../composables/useToast'
import { useScrapeStatus } from '../composables/useScrapeStatus'

const toast = useToast()
const confirmModal = useConfirm()
const {
  status: scrapeStatus,
  refreshStatus: refreshScrapeStatus,
  applyStatus: applyScrapeStatus
} = useScrapeStatus()

const recordTab = ref('scrape')
const logs = ref([])
const activeProgress = ref(null)
const metadataStats = ref(null)

const syncing = ref(false)
const retrying = ref(false)
const backfilling = ref(false)
const busyScrapeAction = ref(null)
const reparsing = ref(false)
const cleaningOrphan = ref(false)
const orphanResult = ref(null)

const SYNC_POLL_MS = 2000
let pollTimer = null
let polling = false
let loadPromise = null

const isSyncActive = computed(() => {
  return syncing.value || activeProgress.value !== null || logs.value.some(l => l.status === 'running')
})

const syncButtonLabel = computed(() => {
  if (!isSyncActive.value) return '立即增量同步'
  const percent = activeProgress.value?.percent
  return percent == null ? '同步中…' : `同步中（${percent}%）`
})

const scrapeTaskLabel = computed(() => {
  if (scrapeStatus.task_name) return scrapeStatus.task_name
  return scrapeStatus.pending_remaining > 0 ? '等待处理' : '暂无刮削任务'
})

const displayedLogs = computed(() => {
  if (!activeProgress.value) return logs.value
  const hasRunning = logs.value.some(l => l.status === 'running')
  if (hasRunning) return logs.value
  return [
    {
      id: 0,
      started_at: new Date().toISOString(),
      duration_ms: null,
      total_lines: activeProgress.value.scanned_lines || 0,
      added_episodes: 0,
      deleted_episodes: 0,
      new_media_items: 0,
      status: 'running',
      error_message: '',
      repeat_count: 1
    },
    ...logs.value
  ]
})

const scrapeHistory = computed(() => scrapeStatus.history || [])

const scrapePercent = computed(() => {
  if (typeof scrapeStatus.percent === 'number') {
    return Math.min(100, Math.max(0, scrapeStatus.percent))
  }
  if (scrapeStatus.batch_total > 0) {
    return Math.round((scrapeStatus.batch_done / scrapeStatus.batch_total) * 1000) / 10
  }
  return 0
})

const scrapeBadgeLabel = computed(() => {
  if (scrapeStatus.status === 'running') return '运行中'
  if (scrapeStatus.status === 'paused') return '已暂停'
  if (scrapeStatus.can_resume_auto) return '已中止'
  return '空闲'
})

const scrapeBadgeClass = computed(() => {
  if (scrapeStatus.status === 'running') {
    return 'bg-emerald-500/15 text-emerald-300 border-emerald-500/35'
  }
  if (scrapeStatus.status === 'paused') {
    return 'bg-amber-500/15 text-amber-300 border-amber-500/35'
  }
  if (scrapeStatus.can_resume_auto) {
    return 'bg-rose-500/15 text-rose-300 border-rose-500/35'
  }
  return 'bg-slate-800 text-slate-300 border-slate-700'
})

const metadataPercent = computed(() => {
  const s = metadataStats.value
  if (!s || !s.total) return 0
  return Math.min(100, Math.round(((s.enriched || 0) / s.total) * 100))
})

async function loadAll(silent = false) {
  // inFlight 守卫：轮询与手动刷新共用同一请求，避免并发叠加
  if (loadPromise) return loadPromise
  loadPromise = (async () => {
    try {
      const logData = await adminApi.listSyncLogs()
      logs.value = logData.logs || []
      activeProgress.value = logData.active_progress || logData.progress || null
      if (logData.metadata) {
        metadataStats.value = logData.metadata
      }
      // 刮削状态由共享单实例轮询源维护；手动刷新时顺带强制同步一次快照
      if (!silent) await refreshScrapeStatus(true)
      if (activeProgress.value || logs.value.some(l => l.status === 'running')) {
        syncing.value = true
        ensurePolling()
      } else {
        syncing.value = false
        stopPolling()
      }
    } catch (err) {
      if (!silent) toast.error('加载任务状态失败：' + err.message)
    } finally {
      loadPromise = null
    }
  })()
  return loadPromise
}

// 串行 setTimeout 链 + 切后台暂停，卸载时彻底清理
function scheduleNextPoll() {
  if (pollTimer) clearTimeout(pollTimer)
  pollTimer = null
  if (!polling || document.hidden) return
  pollTimer = setTimeout(runPoll, SYNC_POLL_MS)
}

async function runPoll() {
  pollTimer = null
  if (!polling || document.hidden) return
  await loadAll(true)
  scheduleNextPoll()
}

function ensurePolling() {
  polling = true
  if (!pollTimer) scheduleNextPoll()
}

function stopPolling() {
  polling = false
  if (pollTimer) {
    clearTimeout(pollTimer)
    pollTimer = null
  }
}

function handleVisibilityChange() {
  if (document.hidden) {
    if (pollTimer) {
      clearTimeout(pollTimer)
      pollTimer = null
    }
    return
  }
  if (polling) loadAll(true).then(scheduleNextPoll)
}

async function handlePauseScrape() {
  if (busyScrapeAction.value) return
  busyScrapeAction.value = 'pause'
  try {
    const res = await adminApi.pauseScrapeTask()
    applyScrapeStatus(res)
    toast.info(res.message || '已暂停刮削任务')
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
  } catch (err) {
    toast.error('暂停失败：' + err.message)
  } finally {
    busyScrapeAction.value = null
  }
}

async function handleResumeScrape() {
  if (busyScrapeAction.value) return
  busyScrapeAction.value = 'resume'
  try {
    const res = await adminApi.resumeScrapeTask()
    applyScrapeStatus(res)
    toast.success(res.message || '已恢复刮削任务')
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
  } catch (err) {
    toast.error('恢复失败：' + err.message)
  } finally {
    busyScrapeAction.value = null
  }
}

async function handleCancelScrape() {
  if (busyScrapeAction.value) return
  const ok = await confirmModal({
    title: '取消刮削任务',
    message: '取消后会保留已完成的结果，当前批次不再处理剩余目录。',
    confirmText: '取消刮削',
    danger: true
  })
  if (!ok) return
  busyScrapeAction.value = 'cancel'
  try {
    const res = await adminApi.cancelScrapeTask()
    applyScrapeStatus(res)
    toast.info(res.message || '已取消当前刮削队列')
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
  } catch (err) {
    toast.error('取消失败：' + err.message)
  } finally {
    busyScrapeAction.value = null
  }
}

async function handleTriggerSync() {
  if (isSyncActive.value) return
  syncing.value = true
  try {
    const data = await adminApi.triggerSync()
    toast.info(data.message || '增量同步已启动')
    ensurePolling()
    await loadAll(true)
  } catch (err) {
    toast.error('启动同步失败：' + err.message)
    syncing.value = false
  }
}

async function handleRetryFailed() {
  if (retrying.value) return
  retrying.value = true
  try {
    const res = await adminApi.retryFailedScrapes()
    toast.success(res.message)
    ensurePolling()
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
    await loadAll(true)
  } catch (err) {
    toast.error('重试失败：' + err.message)
  } finally {
    retrying.value = false
  }
}

async function handleBackfill() {
  if (backfilling.value) return
  const ok = await confirmModal({
    title: '补齐 TMDB 扩展信息',
    message: '要为本地已刮削且未锁定的影视补齐语言、投票数、时长等扩展信息吗？任务会分批请求 TMDB，可在关闭全库自动刮削时执行。',
    confirmText: '开始补齐'
  })
  if (!ok) return
  backfilling.value = true
  try {
    const res = await adminApi.backfillSmartViewMetadata()
    toast.success(res.message)
    ensurePolling()
    window.dispatchEvent(new CustomEvent('rx-scrape-task-started'))
    await loadAll(true)
  } catch (err) {
    toast.error('补齐失败：' + err.message)
  } finally {
    backfilling.value = false
  }
}

async function handleFullReparse() {
  if (reparsing.value) return
  const ok = await confirmModal({
    title: '全量重解析',
    message: '将按已保存的路径和识别规则重新解析全部条目的片名、季集与版本。重解析期间无法启动增量同步。',
    confirmText: '开始重解析'
  })
  if (!ok) return
  reparsing.value = true
  try {
    const res = await adminApi.triggerFullReparse()
    if (res.status === 'triggered') {
      toast.success(res.message || '已启动后台全量重解析任务')
      ensurePolling()
    } else {
      toast.info(res.message || '重解析任务已在运行')
    }
    await loadAll(true)
  } catch (err) {
    toast.error('全量重解析失败：' + err.message)
  } finally {
    reparsing.value = false
  }
}

async function handleCleanupOrphan() {
  if (cleaningOrphan.value) return
  const ok = await confirmModal({
    title: '删除孤立作品',
    message: '将永久删除没有目录、缓存或播放记录引用的作品。此操作无法撤销。',
    confirmText: '删除孤立作品',
    danger: true
  })
  if (!ok) return
  cleaningOrphan.value = true
  try {
    const res = await adminApi.cleanupOrphanCache()
    orphanResult.value = res.deleted_count ?? 0
    toast.success(`已清理 ${orphanResult.value} 个孤立作品`)
    await loadAll(true)
  } catch (err) {
    toast.error('清理失败：' + err.message)
  } finally {
    cleaningOrphan.value = false
  }
}

function syncStatusClass(status) {
  if (status === 'success') return 'bg-emerald-950 text-emerald-300 border border-emerald-700/40'
  if (status === 'running') return 'bg-sky-950 text-sky-300 border border-sky-700/40'
  return 'bg-rose-950 text-rose-300 border border-rose-700/40'
}

function syncStatusText(status) {
  if (status === 'success') return '已完成'
  if (status === 'running') return '同步中'
  if (status === 'failed') return '同步失败'
  return '未知状态'
}

function scrapeHistoryLabel(status) {
  if (status === 'running') return '进行中'
  if (status === 'paused') return '已暂停'
  if (status === 'completed') return '已完成'
  if (status === 'cancelled') return '已取消'
  if (status === 'failed') return '刮削失败'
  return '未知状态'
}

function scrapeHistoryClass(status) {
  if (status === 'completed') return 'bg-emerald-950 text-emerald-300 border-emerald-700/40'
  if (status === 'running') return 'bg-sky-950 text-sky-300 border-sky-700/40'
  if (status === 'paused') return 'bg-amber-950 text-amber-300 border-amber-700/40'
  if (status === 'cancelled' || status === 'failed') return 'bg-rose-950 text-rose-300 border-rose-700/40'
  return 'bg-slate-800 text-slate-300 border-slate-700'
}

function formatDateTime(iso) {
  if (!iso) return '-'
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  return d.toLocaleString('zh-CN', { hour12: false })
}

onMounted(() => {
  document.addEventListener('visibilitychange', handleVisibilityChange)
  loadAll()
})

onUnmounted(() => {
  document.removeEventListener('visibilitychange', handleVisibilityChange)
  stopPolling()
  loadPromise = null
})
</script>
