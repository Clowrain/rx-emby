<template>
  <section class="space-y-4 sm:space-y-5">
    <!-- 方案 A: 非对称 Bento 顶部三栏（左侧 Hero 资产卡 + 实时播放视图卡 + 本地图片缓存卡） -->
    <div class="grid grid-cols-1 lg:grid-cols-[1.55fr_1fr_1fr] gap-3.5 sm:gap-4">
      <!-- Bento Hero: 在库影视资产总览 + SVG 刮削完成度圆环 -->
      <button
        type="button"
        @click="$emit('navigate', { tab: 'poster' })"
        class="rx-card-hero rx-card-interactive p-5 text-left cursor-pointer relative overflow-hidden group flex flex-col justify-between gap-4"
      >
        <div class="flex items-start justify-between gap-4">
          <div class="min-w-0">
            <div class="text-xs font-semibold rx-ink-3 flex items-center gap-1.5">
              <span>在库影视资产总览 · 跨目录自动去重</span>
            </div>
            <div class="mt-2.5 flex flex-wrap items-baseline gap-x-2.5 gap-y-1 tabular-nums">
              <span class="text-3xl sm:text-[34px] font-extrabold rx-ink tracking-tight leading-none">
                {{ formatNum(overview?.media?.total_media) }}
              </span>
              <span class="text-xs rx-ink-3">
                部影视 ·
                <strong class="font-mono rx-ink font-semibold">{{ formatNum(overview?.media?.total_episodes) }}</strong>
                个物理文件
              </span>
            </div>
          </div>

          <!-- TMDB 刮削覆盖率 SVG 进度圆环 -->
          <div class="shrink-0 flex flex-col items-center gap-1" :title="`TMDB 刮削覆盖率 ${scrapeRate}%`">
            <svg width="56" height="56" viewBox="0 0 44 44" aria-hidden="true">
              <circle
                cx="22"
                cy="22"
                r="18"
                fill="none"
                stroke="var(--rx-border-strong)"
                stroke-width="4"
              />
              <circle
                cx="22"
                cy="22"
                r="18"
                fill="none"
                stroke="var(--rx-primary)"
                stroke-width="4"
                stroke-linecap="round"
                :stroke-dasharray="RING_CIRCUMFERENCE"
                :stroke-dashoffset="ringDashOffset"
                transform="rotate(-90 22 22)"
                class="transition-all duration-500"
              />
              <text
                x="22"
                y="25.5"
                text-anchor="middle"
                fill="var(--rx-ink)"
                font-size="9.5"
                font-weight="800"
                class="font-mono tabular-nums"
              >
                {{ scrapeRate }}%
              </text>
            </svg>
          </div>
        </div>

        <div class="pt-3 border-t border-[var(--rx-border)] flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 text-xs tabular-nums">
          <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span class="rx-primary-text font-semibold">
              已刮削 {{ formatNum(overview?.media?.verified_folders_count ?? overview?.media?.scraped_count) }}
            </span>
            <span class="rx-ink-3">待刮削 {{ formatNum(overview?.media?.pending_count) }}</span>
            <span class="rx-warn-text">存疑 {{ formatNum(overview?.media?.conflict_count) }}</span>
            <span class="rx-danger-text">未匹配 {{ formatNum(overview?.media?.failed_count) }}</span>
          </div>
          <span class="rx-primary-text font-semibold inline-flex items-center gap-1 text-[11px]">
            <span>海报墙</span>
            <ArrowUpRight class="w-3.5 h-3.5 opacity-70 group-hover:opacity-100 transition-opacity" aria-hidden="true" />
          </span>
        </div>
      </button>

      <!-- KPI 2: 当前播放与智能视图 -->
      <button
        type="button"
        @click="$emit('navigate', { tab: 'sessions' })"
        class="rx-card rx-card-interactive p-5 text-left cursor-pointer relative overflow-hidden group flex flex-col justify-between gap-3"
      >
        <div>
          <div class="flex items-center justify-between gap-2">
            <span class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-ink-2)] transition-colors">
              当前播放与智能视图
            </span>
            <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-primary-soft)] border border-[var(--rx-primary-border)] rx-primary-text flex items-center justify-center shrink-0">
              <Activity class="w-4 h-4" :stroke-width="1.9" aria-hidden="true" />
            </span>
          </div>
          <div class="mt-3 flex items-baseline gap-2 tabular-nums">
            <span class="text-3xl font-extrabold rx-ink tracking-tight leading-none">
              {{ overview?.system?.active_sessions || 0 }}
            </span>
            <span class="text-xs rx-ink-3">路活跃 302 直链流</span>
          </div>
        </div>
        <div class="pt-3 border-t border-[var(--rx-border)] flex items-center justify-between text-xs tabular-nums">
          <span class="rx-ink-3">智能视图 · 授权账号</span>
          <span class="font-mono font-semibold rx-primary-text">
            {{ overview?.system?.vlib_count || 0 }} 视图 · {{ overview?.system?.user_count || 1 }} 人
          </span>
        </div>
      </button>

      <!-- KPI 3: 本地图片缓存水位 -->
      <button
        type="button"
        @click="$emit('navigate', { tab: 'cache' })"
        class="rx-card rx-card-interactive p-5 text-left cursor-pointer relative overflow-hidden group flex flex-col justify-between gap-3"
      >
        <div>
          <div class="flex items-center justify-between gap-2">
            <span class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-ink-2)] transition-colors">
              本地图片缓存占用
            </span>
            <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-warn-soft)] border border-[var(--rx-warn-border)] rx-warn-text flex items-center justify-center shrink-0">
              <HardDrive class="w-4 h-4" :stroke-width="1.9" aria-hidden="true" />
            </span>
          </div>
          <div class="mt-3 flex items-baseline gap-2 tabular-nums">
            <span class="text-3xl font-extrabold rx-ink tracking-tight leading-none">
              {{ overview?.cache?.used_mb || 0 }}
            </span>
            <span class="text-xs rx-ink-3">/ {{ overview?.cache?.max_mb || 20480 }} MB</span>
          </div>
          <div class="mt-3 rx-progress-track h-1.5 w-full">
            <div class="rx-progress-fill h-full" :style="{ width: `${cacheUsagePercent}%` }"></div>
          </div>
        </div>
        <div class="pt-2.5 border-t border-[var(--rx-border)] flex items-center justify-between text-xs tabular-nums">
          <span class="rx-ink-3">已缓存海报剧照</span>
          <span class="font-mono font-semibold rx-warn-text">
            {{ formatNum(overview?.cache?.file_count) }} 张图片
          </span>
        </div>
      </button>
    </div>

    <!-- 中部非对称双栏（1.45fr : 1fr）：五大分类容量分布 + 最近同步状态与快捷运营 -->
    <div class="grid grid-cols-1 lg:grid-cols-[1.45fr_1fr] gap-3.5 sm:gap-4">
      <!-- 五大分类容量占比 -->
      <div class="rx-card p-5 sm:p-6 space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 class="text-sm sm:text-base font-bold rx-ink">媒体库内容分类分布</h2>
            <p class="text-xs rx-ink-3 mt-0.5">点击任意分类可直达对应海报墙</p>
          </div>
          <span class="rx-badge font-mono text-[11px]">
            同 TMDB 跨目录自动去重
          </span>
        </div>

        <div v-if="!overview" class="space-y-3 pt-1">
          <div v-for="n in 4" :key="n" class="rx-skeleton h-11 w-full"></div>
        </div>
        <div v-else-if="!overview?.media?.categories?.length" class="py-12 text-center text-xs rx-ink-3">
          暂无分类统计数据，请先执行一次媒体库增量同步
        </div>
        <div v-else class="space-y-2 pt-1">
          <button
            v-for="cat in overview.media.categories"
            :key="cat.category"
            type="button"
            @click="$emit('navigate', { tab: 'poster', category: cat.category })"
            class="w-full text-left group cursor-pointer px-3 py-2.5 rounded-xl hover:bg-[var(--rx-surface-hover)] transition-colors space-y-1.5 block"
          >
            <div class="flex items-center justify-between text-xs tabular-nums">
              <span class="font-semibold rx-ink-2 group-hover:text-[var(--rx-primary)] transition-colors flex items-center gap-2">
                <component
                  :is="categoryIconComponent(cat.category)"
                  class="w-4 h-4 rx-primary-text shrink-0"
                  :stroke-width="1.9"
                  aria-hidden="true"
                />
                <span>{{ cat.category }}</span>
              </span>
              <span class="font-mono rx-ink-3">
                <strong class="rx-ink">{{ formatNum(cat.count) }}</strong> 部 ({{ categoryPercent(cat.count) }}%)
              </span>
            </div>
            <div class="rx-progress-track h-1.5 w-full">
              <div
                class="rx-progress-fill h-full"
                :style="{ width: `${Math.max(categoryPercent(cat.count), 2)}%` }"
              ></div>
            </div>
          </button>
        </div>
      </div>

      <!-- 快捷操作与最近同步状态 -->
      <div class="rx-card p-5 sm:p-6 flex flex-col justify-between space-y-5">
        <div class="space-y-3">
          <div class="flex items-center justify-between">
            <h2 class="text-sm sm:text-base font-bold rx-ink">最近一次同步状态</h2>
            <History class="w-4 h-4 rx-ink-3" aria-hidden="true" />
          </div>
          <div
            v-if="overview?.last_sync"
            class="rx-well p-4 space-y-2.5 text-xs tabular-nums"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="rx-ink-3 font-mono">批次 #{{ overview.last_sync.id }}</span>
              <span
                class="rx-badge font-mono text-[10.5px]"
                :class="
                  overview.last_sync.status === 'success'
                    ? 'rx-badge-live'
                    : overview.last_sync.status === 'running'
                      ? 'rx-badge-primary'
                      : 'rx-badge-danger'
                "
              >
                {{ syncStatusText(overview.last_sync.status) }}{{ overview.last_sync.status === 'failed' && Number(overview.last_sync.repeat_count) > 1 ? ` ×${overview.last_sync.repeat_count}` : '' }}
              </span>
            </div>
            <div class="rx-ink-2 flex items-center gap-1.5">
              <Clock class="w-3.5 h-3.5 rx-ink-3 shrink-0" aria-hidden="true" />
              <span>{{ new Date(overview.last_sync.started_at).toLocaleString() }}</span>
            </div>
            <div class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 rx-ink-3 pt-2 border-t border-[var(--rx-border)]">
              <span>读取行数: <strong class="font-mono font-semibold rx-ink-2">{{ formatNum(overview.last_sync.total_lines) }}</strong></span>
              <span>耗时: <strong class="font-mono font-semibold rx-ink-2">{{ formatNum(overview.last_sync.duration_ms) }} ms</strong></span>
            </div>
            <div class="grid grid-cols-3 gap-2 pt-1">
              <div
                class="rounded-xl bg-[var(--rx-surface)] border border-[var(--rx-border)] px-2.5 py-2 min-w-0"
                :title="`新增 ${formatNum(overview.last_sync.added_episodes)} 个视频源`"
              >
                <div class="text-[10.5px] rx-ink-3 truncate">新增源</div>
                <div class="mt-0.5 font-mono font-bold text-sm rx-primary-text tabular-nums truncate">
                  +{{ formatNum(overview.last_sync.added_episodes) }}
                </div>
              </div>
              <div
                class="rounded-xl bg-[var(--rx-surface)] border border-[var(--rx-border)] px-2.5 py-2 min-w-0"
                :title="`移除 ${formatNum(overview.last_sync.deleted_episodes)} 个失效源`"
              >
                <div class="text-[10.5px] rx-ink-3 truncate">移除源</div>
                <div class="mt-0.5 font-mono font-bold text-sm rx-warn-text tabular-nums truncate">
                  -{{ formatNum(overview.last_sync.deleted_episodes) }}
                </div>
              </div>
              <div
                class="rounded-xl bg-[var(--rx-surface)] border border-[var(--rx-border)] px-2.5 py-2 min-w-0"
                :title="`新增 ${formatNum(overview.last_sync.new_media_items)} 部影视目录`"
              >
                <div class="text-[10.5px] rx-ink-3 truncate">新增目录</div>
                <div class="mt-0.5 font-mono font-bold text-sm rx-accent-2-text tabular-nums truncate">
                  +{{ formatNum(overview.last_sync.new_media_items) }}
                </div>
              </div>
            </div>
          </div>
          <div v-else class="rx-well py-6 text-center text-xs rx-ink-3">尚无同步记录</div>
        </div>

        <div class="space-y-2.5 pt-1">
          <div class="text-xs font-bold rx-ink-3">快捷运营中心</div>
          <div class="grid grid-cols-2 gap-2.5">
            <button
              type="button"
              :disabled="syncing"
              @click="handleQuickSync"
              class="rx-well cursor-pointer p-3 hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-surface-hover)] disabled:opacity-55 transition-all flex flex-col gap-1 text-left"
            >
              <span class="flex items-center gap-1.5 text-xs font-bold rx-primary-text">
                <Zap class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                <span>{{ syncing ? '正在触发…' : '立即同步媒体库' }}</span>
              </span>
              <span class="text-[10.5px] rx-ink-3">本地增量解析 0 配额</span>
            </button>

            <button
              type="button"
              @click="$emit('navigate', { tab: 'poster', status: '2' })"
              class="rx-well cursor-pointer p-3 hover:border-[var(--rx-danger-border)] hover:bg-[var(--rx-surface-hover)] transition-all flex flex-col gap-1 text-left tabular-nums"
            >
              <span class="flex items-center gap-1.5 text-xs font-bold rx-danger-text">
                <SearchAlert class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                <span class="truncate">未匹配项 ({{ overview?.media?.failed_count || 0 }})</span>
              </span>
              <span class="text-[10.5px] rx-ink-3">手动修正 TMDB 绑定</span>
            </button>

            <button
              type="button"
              @click="$emit('navigate', { tab: 'vlib' })"
              class="rx-well cursor-pointer p-3 hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-surface-hover)] transition-all flex flex-col gap-1 text-left"
            >
              <span class="flex items-center gap-1.5 text-xs font-bold rx-ink">
                <Sparkles class="w-3.5 h-3.5 rx-primary-text shrink-0" aria-hidden="true" />
                <span>管理智能视图</span>
              </span>
              <span class="text-[10.5px] rx-ink-3">定制客户端首页栏目</span>
            </button>

            <button
              type="button"
              @click="$emit('navigate', { tab: 'config' })"
              class="rx-well cursor-pointer p-3 hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-surface-hover)] transition-all flex flex-col gap-1 text-left"
            >
              <span class="flex items-center gap-1.5 text-xs font-bold rx-ink">
                <SlidersHorizontal class="w-3.5 h-3.5 rx-accent-2-text shrink-0" aria-hidden="true" />
                <span>外观与系统设置</span>
              </span>
              <span class="text-[10.5px] rx-ink-3">色板、网关与热配置</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup>
import { ref, computed } from 'vue'
import {
  Activity,
  HardDrive,
  Film,
  Tv,
  Sparkles,
  Globe,
  Mic,
  Folder,
  ArrowUpRight,
  History,
  Clock,
  Zap,
  SearchAlert,
  SlidersHorizontal
} from 'lucide-vue-next'
import { adminApi } from '../api/admin'
import { useToast } from '../composables/useToast'

const props = defineProps({
  overview: {
    type: Object,
    default: null
  }
})

const emit = defineEmits(['navigate', 'refresh'])
const toast = useToast()
const syncing = ref(false)

const RING_CIRCUMFERENCE = 2 * Math.PI * 18

const scrapeRate = computed(() => {
  const m = props.overview?.media
  if (!m) return 0
  const verified = m.verified_folders_count ?? m.scraped_count ?? 0
  const pending = m.pending_count || 0
  const conflict = m.conflict_count || 0
  const failed = m.failed_count || 0
  const totalFolders = verified + pending + conflict + failed
  if (!totalFolders) return 0
  return Math.min(100, Math.round((verified / totalFolders) * 100))
})

const ringDashOffset = computed(() => {
  const ratio = Math.max(0, Math.min(100, scrapeRate.value)) / 100
  return Number((RING_CIRCUMFERENCE * (1 - ratio)).toFixed(2))
})

const cacheUsagePercent = computed(() => {
  const used = Number(props.overview?.cache?.used_mb || 0)
  const max = Number(props.overview?.cache?.max_mb || 20480)
  if (!max) return 0
  return Math.min(100, Math.max(used > 0 ? 3 : 0, Math.round((used / max) * 100)))
})

function formatNum(n) {
  return Number(n || 0).toLocaleString()
}

function syncStatusText(status) {
  return { success: '成功', running: '同步中', failed: '失败' }[status] || status
}

function categoryIconComponent(cat) {
  return (
    {
      电影: Film,
      电视剧: Tv,
      动漫: Sparkles,
      纪录片: Globe,
      综艺: Mic
    }[cat] || Folder
  )
}

function categoryPercent(count) {
  const total = props.overview?.media?.total_media || 0
  if (!total) return 0
  return Math.round((count / total) * 100)
}

async function handleQuickSync() {
  if (syncing.value) return
  syncing.value = true
  try {
    const res = await adminApi.triggerSync()
    toast.success(res.message)
    setTimeout(() => emit('refresh'), 1200)
  } catch (err) {
    toast.error('触发同步失败：' + err.message)
  } finally {
    syncing.value = false
  }
}
</script>
