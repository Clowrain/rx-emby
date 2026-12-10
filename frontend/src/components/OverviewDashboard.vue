<template>
  <section class="space-y-4 sm:space-y-5">
    <!-- 刷新失败提示条（已有数据时仍可见，提供一键重试） -->
    <div
      v-if="overview && error"
      role="alert"
      class="rx-card px-4 py-2.5 border-[var(--rx-danger-border)] flex flex-wrap items-center justify-between gap-2 text-xs"
    >
      <span class="rx-danger-text font-medium">刷新总览数据失败：{{ error }}</span>
      <button type="button" @click="$emit('refresh')" class="rx-btn rx-btn-soft px-3 py-1 text-[11px]">
        重试
      </button>
    </div>

    <!-- 方案 A: 非对称 Bento 顶部三栏（左侧 Hero 资产卡 + 实时播放视图卡 + 本地图片缓存卡） -->
    <div class="grid grid-cols-1 lg:grid-cols-[1.55fr_1fr_1fr] gap-3.5 sm:gap-4">
      <!-- Bento Hero: 在库影视资产总览 + SVG 刮削完成度圆环（含独立海报墙与已刮削筛选入口） -->
      <div class="rx-card-hero rx-card-interactive p-5 text-left relative overflow-hidden flex flex-col justify-between gap-4">
        <div class="flex items-start justify-between gap-4">
          <button
            type="button"
            @click="$emit('navigate', { tab: 'poster' })"
            class="min-w-0 flex-1 text-left cursor-pointer group rounded-xl"
            aria-label="查看全部在库影视海报墙"
          >
            <div class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-primary)] transition-colors flex items-center gap-1.5">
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
          </button>

          <!-- TMDB 刮削覆盖率 SVG 进度圆环（点击直达已刮削筛选） -->
          <button
            type="button"
            @click="$emit('navigate', { tab: 'poster', status: '1' })"
            class="shrink-0 flex flex-col items-center justify-center cursor-pointer rounded-full p-1 -m-1 hover:bg-[var(--rx-primary-soft)] hover:scale-105 active:scale-95 transition-all"
            :title="`TMDB 刮削覆盖率 ${scrapeRate}%，点击查看已刮削条目`"
            :aria-label="`TMDB 刮削覆盖率 ${scrapeRate}%，点击查看已刮削影视`"
          >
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
          </button>
        </div>

        <div class="pt-3 border-t border-[var(--rx-border)] flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 text-xs tabular-nums">
          <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
            <button
              type="button"
              @click="$emit('navigate', { tab: 'poster', status: '1' })"
              class="rx-primary-text font-semibold hover:underline cursor-pointer"
            >
              已刮削 {{ formatNum(overview?.media?.verified_folders_count ?? overview?.media?.scraped_count) }}
            </button>
            <span class="rx-ink-3">待刮削 {{ formatNum(overview?.media?.pending_count) }}</span>
            <span class="rx-warn-text">存疑 {{ formatNum(overview?.media?.conflict_count) }}</span>
            <span class="rx-danger-text">未匹配 {{ formatNum(overview?.media?.failed_count) }}</span>
          </div>
          <button
            type="button"
            @click="$emit('navigate', { tab: 'poster' })"
            class="rx-primary-text font-semibold inline-flex items-center gap-1 text-[11px] hover:underline cursor-pointer"
          >
            <span>海报墙</span>
            <ArrowUpRight class="w-3.5 h-3.5 opacity-80" aria-hidden="true" />
          </button>
        </div>
      </div>

      <!-- KPI 2: 当前播放与智能视图（含实时会话与用户设备两个独立入口） -->
      <div class="rx-card rx-card-interactive p-5 text-left relative overflow-hidden flex flex-col justify-between gap-3">
        <button
          type="button"
          @click="$emit('navigate', { tab: 'sessions' })"
          class="w-full text-left cursor-pointer group rounded-xl"
          aria-label="查看当前实时播放会话"
        >
          <div class="flex items-center justify-between gap-2">
            <span class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-primary)] transition-colors">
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
        </button>
        <button
          type="button"
          @click="$emit('navigate', { tab: 'users' })"
          class="pt-3 border-t border-[var(--rx-border)] flex items-center justify-between text-xs tabular-nums cursor-pointer group hover:text-[var(--rx-primary)] transition-colors text-left"
          aria-label="前往用户与设备管理"
        >
          <span class="rx-ink-3 group-hover:text-[var(--rx-ink-2)] transition-colors">智能视图 · 授权账号</span>
          <span class="font-mono font-semibold rx-primary-text inline-flex items-center gap-1">
            <span>{{ overview?.system?.vlib_count || 0 }} 视图 · {{ overview?.system?.user_count || 1 }} 人</span>
            <ArrowUpRight class="w-3.5 h-3.5 opacity-75 group-hover:opacity-100 transition-opacity" aria-hidden="true" />
          </span>
        </button>
      </div>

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

        <div v-if="!overview && loading" class="space-y-3 pt-1">
          <div v-for="n in 4" :key="n" class="rx-skeleton h-11 w-full"></div>
        </div>
        <div v-else-if="!overview && error" class="rx-well p-6 text-center space-y-3">
          <div class="text-xs rx-danger-text font-medium">{{ error }}</div>
          <button type="button" @click="$emit('refresh')" class="rx-btn rx-btn-soft px-3.5 py-1.5 text-xs">
            重试加载
          </button>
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
            class="w-full text-left group cursor-pointer px-3 py-2.5 rounded-xl hover:bg-[var(--rx-hover-wash)] transition-colors space-y-1.5 block"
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

      <!-- 快捷操作与最近同步状态（参考 MoviePilot v3：无嵌套重底色块，采用细线分隔 + 液态玻璃图标块） -->
      <div class="rx-card p-5 sm:p-6 flex flex-col justify-between space-y-5">
        <div class="space-y-3.5">
          <div class="flex items-center justify-between gap-2">
            <h2 class="text-sm sm:text-base font-bold rx-ink">最近一次同步状态</h2>
            <span
              v-if="overview?.last_sync"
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
            <History v-else class="w-4 h-4 rx-ink-3" aria-hidden="true" />
          </div>

          <div
            v-if="overview?.last_sync"
            class="space-y-3 text-xs tabular-nums"
          >
            <div class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-[11.5px] rx-ink-3">
              <span class="inline-flex items-center gap-1.5 rx-ink-2">
                <Clock class="w-3.5 h-3.5 rx-ink-3 shrink-0" aria-hidden="true" />
                <span>{{ new Date(overview.last_sync.started_at).toLocaleString() }}</span>
              </span>
              <span class="font-mono">
                批次 #{{ overview.last_sync.id }} · {{ formatNum(overview.last_sync.total_lines) }} 行 · {{ formatNum(overview.last_sync.duration_ms) }} ms
              </span>
            </div>

            <div class="grid grid-cols-3 divide-x divide-[var(--rx-border)] border-y border-[var(--rx-border)] py-2.5">
              <div
                class="pr-3 min-w-0"
                :title="`新增 ${formatNum(overview.last_sync.added_episodes)} 个视频源`"
              >
                <div class="text-[11px] rx-ink-3 truncate">新增源</div>
                <div
                  class="mt-0.5 font-mono font-bold text-base tabular-nums truncate"
                  :class="(overview.last_sync.added_episodes || 0) > 0 ? 'rx-signal-text' : 'rx-ink'"
                >
                  +{{ formatNum(overview.last_sync.added_episodes) }}
                </div>
              </div>
              <div
                class="px-3 min-w-0"
                :title="`移除 ${formatNum(overview.last_sync.deleted_episodes)} 个失效源`"
              >
                <div class="text-[11px] rx-ink-3 truncate">移除源</div>
                <div
                  class="mt-0.5 font-mono font-bold text-base tabular-nums truncate"
                  :class="(overview.last_sync.deleted_episodes || 0) > 0 ? 'rx-warn-text' : 'rx-ink'"
                >
                  -{{ formatNum(overview.last_sync.deleted_episodes) }}
                </div>
              </div>
              <div
                class="pl-3 min-w-0"
                :title="`新增 ${formatNum(overview.last_sync.new_media_items)} 部影视目录`"
              >
                <div class="text-[11px] rx-ink-3 truncate">新增目录</div>
                <div
                  class="mt-0.5 font-mono font-bold text-base tabular-nums truncate"
                  :class="(overview.last_sync.new_media_items || 0) > 0 ? 'rx-primary-text' : 'rx-ink'"
                >
                  +{{ formatNum(overview.last_sync.new_media_items) }}
                </div>
              </div>
            </div>
          </div>
          <div v-else class="py-5 border-y border-[var(--rx-border)] text-center text-xs rx-ink-3">
            尚无同步记录
          </div>
        </div>

        <div class="space-y-2.5">
          <div class="text-xs font-bold rx-ink-3">快捷运营中心</div>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            <button
              type="button"
              :disabled="syncing"
              @click="handleQuickSync"
              class="cursor-pointer rounded-xl border border-[var(--rx-border)] bg-transparent p-2.5 hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-hover-wash)] disabled:opacity-55 transition-all flex items-center gap-2.5 text-left"
            >
              <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-primary-soft)] border border-[var(--rx-primary-border)] rx-primary-text flex items-center justify-center shrink-0">
                <Zap class="w-4 h-4" aria-hidden="true" />
              </span>
              <span class="min-w-0">
                <span class="block text-xs font-semibold rx-ink truncate">{{ syncing ? '正在触发…' : '立即同步媒体库' }}</span>
                <span class="block text-[10.5px] rx-ink-3 truncate">本地增量解析 0 配额</span>
              </span>
            </button>

            <button
              type="button"
              @click="$emit('navigate', { tab: 'poster', status: '2' })"
              class="cursor-pointer rounded-xl border border-[var(--rx-border)] bg-transparent p-2.5 hover:border-[var(--rx-danger-border)] hover:bg-[var(--rx-hover-wash)] transition-all flex items-center gap-2.5 text-left tabular-nums"
            >
              <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-danger-soft)] border border-[var(--rx-danger-border)] rx-danger-text flex items-center justify-center shrink-0">
                <SearchAlert class="w-4 h-4" aria-hidden="true" />
              </span>
              <span class="min-w-0">
                <span class="block text-xs font-semibold rx-ink truncate">未匹配项 ({{ overview?.media?.failed_count || 0 }})</span>
                <span class="block text-[10.5px] rx-ink-3 truncate">手动修正 TMDB 绑定</span>
              </span>
            </button>

            <button
              type="button"
              @click="$emit('navigate', { tab: 'vlib' })"
              class="cursor-pointer rounded-xl border border-[var(--rx-border)] bg-transparent p-2.5 hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-hover-wash)] transition-all flex items-center gap-2.5 text-left"
            >
              <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-primary-soft)] border border-[var(--rx-primary-border)] rx-primary-text flex items-center justify-center shrink-0">
                <Sparkles class="w-4 h-4" aria-hidden="true" />
              </span>
              <span class="min-w-0">
                <span class="block text-xs font-semibold rx-ink truncate">管理智能视图</span>
                <span class="block text-[10.5px] rx-ink-3 truncate">定制客户端首页栏目</span>
              </span>
            </button>

            <button
              type="button"
              @click="$emit('navigate', { tab: 'config' })"
              class="cursor-pointer rounded-xl border border-[var(--rx-border)] bg-transparent p-2.5 hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-hover-wash)] transition-all flex items-center gap-2.5 text-left"
            >
              <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-warn-soft)] border border-[var(--rx-warn-border)] rx-warn-text flex items-center justify-center shrink-0">
                <SlidersHorizontal class="w-4 h-4" aria-hidden="true" />
              </span>
              <span class="min-w-0">
                <span class="block text-xs font-semibold rx-ink truncate">系统与网关设置</span>
                <span class="block text-[10.5px] rx-ink-3 truncate">网关、TMDB 与热配置</span>
              </span>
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
  },
  loading: {
    type: Boolean,
    default: false
  },
  error: {
    type: String,
    default: ''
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
