<template>
  <section class="space-y-4">
    <!-- 刷新失败提示条 -->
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

    <!-- 条件横幅：仅当有正在播放的 302 会话时显示，平时零占位 -->
    <div
      v-if="activeSessions.length"
      class="rx-card px-4 py-3 border-[var(--rx-signal-border)] flex flex-wrap items-center justify-between gap-3 text-xs tabular-nums"
    >
      <div class="flex flex-wrap items-center gap-x-4 gap-y-1.5 min-w-0">
        <span class="inline-flex items-center gap-2 font-bold rx-signal-text shrink-0">
          <span class="rx-pulse-dot" aria-hidden="true"></span>
          <span>正在播放 ({{ activeSessions.length }})</span>
        </span>
        <div
          v-for="s in activeSessions.slice(0, 2)"
          :key="s.session_id"
          class="inline-flex items-center gap-2 min-w-0 max-w-full"
        >
          <span class="font-semibold rx-ink truncate max-w-[220px]">{{ s.playing_title }}</span>
          <span class="font-mono rx-ink-3 shrink-0">{{ s.username || s.user_id }} · {{ s.client_name }}</span>
          <span
            v-if="s.duration_sec > 0"
            class="rx-badge rx-badge-primary font-mono text-[10px] py-0"
          >
            {{ Math.min(100, Math.round((s.position_sec / s.duration_sec) * 100)) }}%
          </span>
        </div>
      </div>
      <button
        type="button"
        @click="$emit('navigate', { tab: 'sessions' })"
        class="text-[11px] font-semibold rx-primary-text hover:underline inline-flex items-center gap-1 cursor-pointer shrink-0"
      >
        <span>实时会话</span>
        <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
      </button>
    </div>

    <!-- ====================================================================
         Row 1: 4 等宽极简 KPI 卡
         ==================================================================== -->
    <div class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">
      <!-- KPI 1: 在库影视 -->
      <button
        type="button"
        @click="$emit('navigate', { tab: 'poster' })"
        class="rx-card rx-card-interactive p-5 flex flex-col justify-between gap-3 text-left cursor-pointer group tabular-nums"
      >
        <div class="flex items-center justify-between gap-2 w-full">
          <span class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-primary)] transition-colors">
            在库影视
          </span>
          <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-primary-soft)] border border-[var(--rx-primary-border)] rx-primary-text flex items-center justify-center shrink-0">
            <Film class="w-4 h-4" :stroke-width="1.9" aria-hidden="true" />
          </span>
        </div>
        <div class="text-3xl font-extrabold rx-ink tracking-tight leading-none">
          {{ formatNum(overview?.media?.total_media) }}
        </div>
        <div class="text-xs rx-ink-3 truncate">
          <span class="font-mono rx-ink-2 font-medium">{{ formatNum(overview?.media?.total_episodes) }}</span>
          个物理文件 ·
          <span class="font-mono rx-ink-2 font-medium">{{ overview?.system?.vlib_count || 0 }}</span>
          个视图
        </div>
      </button>

      <!-- KPI 2: TMDB 刮削 -->
      <button
        type="button"
        @click="$emit('navigate', (overview?.media?.failed_count || 0) > 0 ? { tab: 'poster', status: '2' } : { tab: 'poster', status: '1' })"
        class="rx-card rx-card-interactive p-5 flex flex-col justify-between gap-3 text-left cursor-pointer group tabular-nums"
      >
        <div class="flex items-center justify-between gap-2 w-full">
          <span class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-primary)] transition-colors">
            TMDB 刮削
          </span>
          <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-signal-soft)] border border-[var(--rx-signal-border)] rx-signal-text flex items-center justify-center shrink-0">
            <CheckCircle2 class="w-4 h-4" :stroke-width="1.9" aria-hidden="true" />
          </span>
        </div>
        <div class="space-y-2 w-full">
          <div class="text-3xl font-extrabold rx-ink tracking-tight leading-none">
            {{ scrapeRate }}<span class="text-base font-bold rx-ink-2 ml-0.5">%</span>
          </div>
          <div class="rx-progress-track h-1.5 w-full">
            <div class="rx-progress-fill h-full transition-all duration-500" :style="{ width: `${scrapeRate}%` }"></div>
          </div>
        </div>
        <div class="text-xs rx-ink-3 flex items-center justify-between gap-2 w-full">
          <span class="truncate">已匹配 {{ formatNum(overview?.media?.verified_folders_count ?? overview?.media?.scraped_count) }}</span>
          <span
            v-if="(overview?.media?.failed_count || 0) > 0"
            class="rx-danger-text font-medium shrink-0"
          >
            未匹配 {{ formatNum(overview?.media?.failed_count) }}
          </span>
          <span v-else class="shrink-0">待刮削 {{ formatNum(overview?.media?.pending_count) }}</span>
        </div>
      </button>

      <!-- KPI 3: 存储与缓存 -->
      <button
        type="button"
        @click="$emit('navigate', { tab: 'cache' })"
        class="rx-card rx-card-interactive p-5 flex flex-col justify-between gap-3 text-left cursor-pointer group tabular-nums"
      >
        <div class="flex items-center justify-between gap-2 w-full">
          <span class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-primary)] transition-colors">
            存储与缓存
          </span>
          <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-warn-soft)] border border-[var(--rx-warn-border)] rx-warn-text flex items-center justify-center shrink-0">
            <HardDrive class="w-4 h-4" :stroke-width="1.9" aria-hidden="true" />
          </span>
        </div>
        <div class="space-y-2 w-full">
          <div class="flex items-baseline gap-1.5">
            <span class="text-3xl font-extrabold rx-ink tracking-tight leading-none">
              <template v-if="resCurrent && resCurrent.disk_total_gb > 0">
                {{ fmtNum(resCurrent.disk_used_gb, 1) }}
              </template>
              <template v-else>
                {{ overview?.cache?.used_mb || 0 }}
              </template>
            </span>
            <span class="text-sm font-bold rx-ink-2">
              {{ resCurrent && resCurrent.disk_total_gb > 0 ? 'GB' : 'MB' }}
            </span>
          </div>
          <div class="rx-progress-track h-1.5 w-full">
            <div
              class="h-full rounded-full transition-all duration-500"
              :class="storageBarClass"
              :style="{ width: `${storageBarPercent}%` }"
            ></div>
          </div>
        </div>
        <div class="text-xs rx-ink-3 truncate w-full">
          <template v-if="resCurrent && resCurrent.disk_total_gb > 0">
            磁盘 {{ fmtNum(resCurrent.disk_usage_pct, 1) }}% · 缓存 {{ overview?.cache?.used_mb || 0 }} MB
          </template>
          <template v-else>
            本地图片缓存 {{ formatNum(overview?.cache?.file_count) }} 张
          </template>
        </div>
      </button>

      <!-- KPI 4: 服务状态 -->
      <button
        type="button"
        @click="$emit('navigate', { tab: 'resources' })"
        class="rx-card rx-card-interactive p-5 flex flex-col justify-between gap-3 text-left cursor-pointer group tabular-nums"
      >
        <div class="flex items-center justify-between gap-2 w-full">
          <span class="text-xs font-semibold rx-ink-3 group-hover:text-[var(--rx-primary)] transition-colors">
            服务状态
          </span>
          <span class="w-8 h-8 rounded-[10px] bg-[var(--rx-surface-well)] border border-[var(--rx-border-strong)] rx-accent-2-text flex items-center justify-center shrink-0">
            <Activity class="w-4 h-4" :stroke-width="1.9" aria-hidden="true" />
          </span>
        </div>
        <div class="flex items-baseline gap-2.5 flex-wrap">
          <span class="text-3xl font-extrabold rx-ink tracking-tight leading-none">
            {{ fmtNum(resCurrent?.app_mem_mb, 1) }}<span class="text-sm font-bold rx-ink-2 ml-1">MB</span>
          </span>
          <span class="text-xs font-mono rx-ink-3">CPU {{ fmtNum(resCurrent?.app_cpu_pct, 1) }}%</span>
        </div>
        <div class="text-xs rx-ink-3 truncate w-full">
          运行 {{ uptimeText }} · {{ activeSessions.length }} 路播放
        </div>
      </button>
    </div>

    <!-- ====================================================================
         Row 2: 我的媒体（16:9 动态封面画廊，支持「基础媒体库 / 智能视图」切换）
         ==================================================================== -->
    <div class="rx-card p-5 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-2.5">
        <div class="flex flex-wrap items-center gap-3">
          <h2 class="text-sm font-bold rx-ink">我的媒体</h2>
          <div
            role="tablist"
            aria-label="媒体库视图切换"
            class="inline-flex items-center p-0.5 rounded-full bg-[var(--rx-surface-well)] border border-[var(--rx-border)] text-[11px]"
          >
            <button
              type="button"
              role="tab"
              :aria-selected="mediaShelfTab === 'base'"
              @click="mediaShelfTab = 'base'"
              class="px-2.5 py-1 rounded-full font-semibold transition-all cursor-pointer"
              :class="
                mediaShelfTab === 'base'
                  ? 'bg-[var(--rx-primary-soft)] text-[var(--rx-primary)] shadow-xs'
                  : 'rx-ink-3 hover:text-[var(--rx-ink)]'
              "
            >
              基础媒体库 ({{ baseLibraryCards.length }})
            </button>
            <button
              type="button"
              role="tab"
              :aria-selected="mediaShelfTab === 'vlib'"
              @click="mediaShelfTab = 'vlib'"
              class="px-2.5 py-1 rounded-full font-semibold transition-all cursor-pointer"
              :class="
                mediaShelfTab === 'vlib'
                  ? 'bg-[var(--rx-primary-soft)] text-[var(--rx-primary)] shadow-xs'
                  : 'rx-ink-3 hover:text-[var(--rx-ink)]'
              "
            >
              智能视图 ({{ virtualLibraries.length }})
            </button>
          </div>
        </div>

        <button
          type="button"
          @click="$emit('navigate', { tab: mediaShelfTab === 'base' ? 'covers' : 'vlib' })"
          class="text-xs font-semibold rx-primary-text hover:underline inline-flex items-center gap-1 cursor-pointer"
        >
          <span>{{ mediaShelfTab === 'base' ? '封面设置' : '管理视图' }}</span>
          <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
        </button>
      </div>

      <!-- 基础媒体库：5 张 16:9 封面横排 -->
      <div
        v-if="mediaShelfTab === 'base'"
        class="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-5 gap-3.5"
      >
        <button
          v-for="lib in baseLibraryCards"
          :key="lib.id"
          type="button"
          @click="$emit('navigate', { tab: 'poster', category: lib.name })"
          class="group relative aspect-video rounded-xl overflow-hidden bg-slate-950 border border-[var(--rx-border)] hover:border-[var(--rx-primary-border)] transition-all text-left cursor-pointer rx-on-dark"
        >
          <img
            :src="coverImageUrl(lib.id, lib.cover_image, lib.id, coverBust)"
            :alt="lib.name"
            loading="lazy"
            decoding="async"
            class="w-full h-full object-cover transition-transform duration-300 group-hover:scale-105"
          />
          <div
            class="absolute inset-0 bg-gradient-to-t from-black/80 via-black/25 to-transparent"
            aria-hidden="true"
          ></div>
          <div class="absolute inset-x-3 bottom-2.5 flex items-end justify-between gap-2 tabular-nums">
            <span class="text-sm font-bold text-white drop-shadow-xs truncate">
              {{ lib.name }}
            </span>
            <span class="px-2 py-0.5 rounded-full bg-black/55 backdrop-blur-xs border border-white/15 text-[11px] font-mono font-semibold text-white/95 shrink-0">
              {{ formatNum(lib.count) }}
            </span>
          </div>
        </button>
      </div>

      <!-- 智能视图：前 5 张 16:9 封面横排 -->
      <div v-else>
        <div
          v-if="featuredVirtualLibraries.length"
          class="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-5 gap-3.5"
        >
          <button
            v-for="v in featuredVirtualLibraries"
            :key="v.id"
            type="button"
            @click="$emit('navigate', { tab: 'poster', vlibId: v.id })"
            class="group relative aspect-video rounded-xl overflow-hidden bg-slate-950 border border-[var(--rx-border)] hover:border-[var(--rx-primary-border)] transition-all text-left cursor-pointer rx-on-dark"
          >
            <img
              :src="coverImageUrl(v.view_id, v.cover_image, v.resolved_cover || 'vlib_default_tv', coverBust)"
              :alt="v.name"
              loading="lazy"
              decoding="async"
              class="w-full h-full object-cover transition-transform duration-300 group-hover:scale-105"
              :class="!v.is_enabled ? 'opacity-65 grayscale-[30%]' : ''"
            />
            <div
              class="absolute inset-0 bg-gradient-to-t from-black/80 via-black/25 to-transparent"
              aria-hidden="true"
            ></div>
            <div class="absolute inset-x-3 bottom-2.5 flex items-center justify-between gap-2">
              <span class="text-xs sm:text-sm font-bold text-white drop-shadow-xs truncate">
                {{ v.name }}
              </span>
              <span
                class="w-2 h-2 rounded-full shrink-0"
                :class="v.is_enabled ? 'bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.8)]' : 'bg-slate-400'"
                :title="v.is_enabled ? '已在客户端首页挂载' : '已停用'"
              ></span>
            </div>
          </button>
        </div>
        <div v-else class="py-8 text-center text-xs rx-ink-3">
          尚未配置智能视图，点击右上角「管理视图」即可创建
        </div>
      </div>
    </div>

    <!-- ====================================================================
         Row 3: 通栏「近期入库」紧凑竖版海报条（8 列，2/4/8 断点全满无孤儿）
         ==================================================================== -->
    <div class="rx-card p-4 sm:p-5 space-y-3">
      <div class="flex items-center justify-between gap-2">
        <h2 class="text-sm font-bold rx-ink">近期入库</h2>
        <button
          type="button"
          @click="$emit('navigate', { tab: 'poster' })"
          class="text-xs font-semibold rx-primary-text hover:underline inline-flex items-center gap-1 cursor-pointer"
        >
          <span>查看全部</span>
          <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
        </button>
      </div>

      <div v-if="widgetsLoading && !recentMedia.length" class="grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-8 gap-3">
        <div v-for="n in 8" :key="n" class="space-y-1.5">
          <div class="rx-skeleton aspect-[2/3] w-full rounded-lg"></div>
          <div class="rx-skeleton h-3 w-3/4"></div>
        </div>
      </div>

      <div
        v-else-if="recentMedia.length"
        class="grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-8 gap-3"
      >
        <button
          v-for="item in recentMedia"
          :key="item.id"
          type="button"
          @click="$emit('open-detail', item.id)"
          class="group text-left cursor-pointer min-w-0 focus:outline-none"
        >
          <div class="relative aspect-[2/3] w-full rounded-lg overflow-hidden bg-[var(--rx-surface-well)] border border-[var(--rx-border)] group-hover:border-[var(--rx-primary-border)] transition-colors flex items-center justify-center">
            <img
              v-if="item.poster_path"
              :src="embyImageUrl(`/emby/Items/work_${item.id}/Images/Primary`)"
              :alt="item.title || '海报'"
              loading="lazy"
              decoding="async"
              class="w-full h-full object-cover transition-transform duration-300 group-hover:scale-[1.04]"
            />
            <div v-else class="flex flex-col items-center justify-center gap-1 rx-ink-3 px-2 text-center">
              <Film class="w-5 h-5 opacity-50" aria-hidden="true" />
              <span class="text-[10px] truncate max-w-full">{{ item.category || '影视' }}</span>
            </div>
          </div>
          <div class="mt-1.5 px-0.5 space-y-0.5">
            <div class="text-xs font-semibold rx-ink group-hover:text-[var(--rx-primary)] transition-colors truncate">
              {{ item.title || `作品 #${item.id}` }}
            </div>
            <div class="text-[10px] rx-ink-3 truncate tabular-nums">
              <template v-if="item.year">{{ item.year }} · </template>{{ item.category || '影视' }}
            </div>
          </div>
        </button>
      </div>

      <div v-else class="py-8 text-center text-xs rx-ink-3">
        暂无已入库影视，请先执行一次媒体库同步
      </div>
    </div>

    <!-- ====================================================================
         Row 4: 等宽对称双卡（50% / 50%，与顶部 4 栏中轴严格对齐）
         ==================================================================== -->
    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <!-- 左卡: 活跃客户端设备 -->
      <div class="rx-card p-5 flex flex-col gap-4 min-w-0">
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-2 min-w-0">
            <h2 class="text-sm font-bold rx-ink truncate">客户端设备</h2>
            <span class="text-[11px] font-mono rx-ink-3 shrink-0">
              {{ usersCount }} 账号 · {{ clientTokens.length }} 设备
            </span>
          </div>
          <button
            type="button"
            @click="$emit('navigate', { tab: 'users' })"
            class="text-xs font-semibold rx-primary-text hover:underline inline-flex items-center gap-0.5 cursor-pointer shrink-0"
          >
            <span>管理</span>
            <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
          </button>
        </div>

        <div v-if="widgetsLoading && !recentDevices.length" class="space-y-3">
          <div v-for="n in 4" :key="n" class="rx-skeleton h-11 w-full"></div>
        </div>
        <div v-else-if="recentDevices.length" class="divide-y divide-[var(--rx-border)] flex-1">
          <button
            v-for="dev in recentDevices"
            :key="dev.token_id"
            type="button"
            @click="$emit('navigate', { tab: 'users' })"
            class="w-full py-2.5 first:pt-0.5 last:pb-0.5 flex items-center justify-between gap-3 text-xs text-left cursor-pointer group tabular-nums"
          >
            <div class="flex items-center gap-2.5 min-w-0">
              <span
                class="w-8 h-8 rounded-xl border flex items-center justify-center shrink-0"
                :class="
                  dev.isPlaying
                    ? 'bg-[var(--rx-signal-soft)] border-[var(--rx-signal-border)] rx-signal-text'
                    : 'bg-[var(--rx-surface-well)] border-[var(--rx-border)] rx-ink-2'
                "
              >
                <MonitorSmartphone class="w-4 h-4" :stroke-width="1.8" aria-hidden="true" />
              </span>
              <div class="min-w-0">
                <div class="font-semibold rx-ink group-hover:text-[var(--rx-primary)] transition-colors truncate flex items-center gap-1.5">
                  <span class="truncate">{{ dev.client_name || '未知客户端' }}</span>
                  <span
                    v-if="dev.isPlaying"
                    class="rx-badge rx-badge-primary text-[10px] py-0 shrink-0"
                  >
                    播放中
                  </span>
                </div>
                <div class="text-[11px] rx-ink-3 truncate">
                  账号 {{ dev.username || '默认用户' }}
                </div>
              </div>
            </div>
            <span class="text-[11px] font-mono rx-ink-3 shrink-0">
              {{ formatShortTime(dev.last_used_at) }}
            </span>
          </button>
        </div>
        <div v-else class="py-10 text-center text-xs rx-ink-3 flex flex-col items-center justify-center gap-2 flex-1">
          <MonitorSmartphone class="w-6 h-6 opacity-40" aria-hidden="true" />
          <span>暂无已登录的 Emby / Infuse 客户端设备</span>
        </div>
      </div>

      <!-- 右卡: 最近同步与后台任务 -->
      <div class="rx-card p-5 flex flex-col gap-4 min-w-0">
        <div class="flex items-center justify-between gap-2">
          <h2 class="text-sm font-bold rx-ink">最近同步</h2>
          <div class="flex items-center gap-3 shrink-0">
            <button
              type="button"
              :disabled="syncing"
              @click="handleQuickSync"
              class="rx-btn rx-btn-primary px-3 py-1 text-[11px] rounded-full"
            >
              <Zap class="w-3 h-3" :class="{ 'animate-pulse': syncing }" aria-hidden="true" />
              <span>{{ syncing ? '同步中…' : '立即同步' }}</span>
            </button>
            <button
              type="button"
              @click="$emit('navigate', { tab: 'tasks' })"
              class="text-xs font-semibold rx-primary-text hover:underline inline-flex items-center gap-0.5 cursor-pointer"
            >
              <span>全部</span>
              <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
            </button>
          </div>
        </div>

        <div class="space-y-2.5 flex-1">
          <!-- 当前刮削任务实时进度 -->
          <div
            v-if="scrapeStatus && (scrapeStatus.status === 'running' || scrapeStatus.status === 'paused')"
            class="rounded-xl border border-[var(--rx-primary-border)] bg-[var(--rx-primary-soft)] p-3 space-y-2 text-xs tabular-nums"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="font-semibold rx-primary-text truncate">
                {{ scrapeStatus.status === 'paused' ? '刮削任务已暂停' : '后台刮削进行中' }}
              </span>
              <span class="font-mono font-bold rx-ink shrink-0">
                {{ scrapeStatus.batch_done || 0 }} / {{ scrapeStatus.batch_total || 0 }}
              </span>
            </div>
            <div class="rx-progress-track h-1.5 w-full">
              <div class="rx-progress-fill h-full" :style="{ width: `${scrapeTaskPercent}%` }"></div>
            </div>
          </div>

          <!-- 最近 4 条同步批次 -->
          <div v-if="syncRecords.length" class="divide-y divide-[var(--rx-border)]">
            <div
              v-for="log in syncRecords"
              :key="log.id"
              class="py-2.5 first:pt-0.5 last:pb-0.5 flex items-center justify-between gap-3 text-xs tabular-nums"
            >
              <div class="flex items-center gap-2.5 min-w-0">
                <span
                  class="w-7 h-7 rounded-full border flex items-center justify-center shrink-0"
                  :class="
                    log.status === 'success'
                      ? 'bg-[var(--rx-signal-soft)] border-[var(--rx-signal-border)] rx-signal-text'
                      : log.status === 'running'
                        ? 'bg-[var(--rx-primary-soft)] border-[var(--rx-primary-border)] rx-primary-text'
                        : 'bg-[var(--rx-danger-soft)] border-[var(--rx-danger-border)] rx-danger-text'
                  "
                >
                  <CheckCircle2 v-if="log.status === 'success'" class="w-3.5 h-3.5" aria-hidden="true" />
                  <RefreshCw v-else-if="log.status === 'running'" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                  <AlertCircle v-else class="w-3.5 h-3.5" aria-hidden="true" />
                </span>
                <div class="min-w-0">
                  <div class="font-semibold rx-ink truncate">
                    批次 #{{ log.id }} · {{ syncStatusText(log.status) }}{{ log.status === 'failed' && Number(log.repeat_count) > 1 ? ` ×${log.repeat_count}` : '' }}
                  </div>
                  <div class="text-[11px] rx-ink-3 font-mono truncate">
                    {{ formatShortTime(log.started_at) }} · {{ formatNum(log.duration_ms) }} ms
                  </div>
                </div>
              </div>
              <div class="text-right font-mono text-[11px] shrink-0">
                <span :class="(log.added_episodes || 0) > 0 ? 'rx-signal-text font-semibold' : 'rx-ink-3'">
                  +{{ formatNum(log.added_episodes) }}
                </span>
                <span class="rx-ink-3 mx-0.5">/</span>
                <span :class="(log.deleted_episodes || 0) > 0 ? 'rx-warn-text font-semibold' : 'rx-ink-3'">
                  -{{ formatNum(log.deleted_episodes) }}
                </span>
              </div>
            </div>
          </div>
          <div v-else class="py-10 text-center text-xs rx-ink-3">
            尚无同步记录
          </div>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup>
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import {
  HardDrive,
  Film,
  ArrowUpRight,
  Zap,
  RefreshCw,
  CheckCircle2,
  AlertCircle,
  Activity,
  MonitorSmartphone
} from 'lucide-vue-next'
import { adminApi, embyImageUrl } from '../api/admin'
import { coverImageUrl } from '../utils/smartViewLabels'
import { useToast } from '../composables/useToast'
import { useScrapeStatus } from '../composables/useScrapeStatus'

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

const emit = defineEmits(['navigate', 'refresh', 'open-detail'])
const toast = useToast()
const { status: scrapeStatus } = useScrapeStatus()

const DASHBOARD_POLL_MS = 15000
const syncing = ref(false)
const widgetsLoading = ref(true)
const mediaShelfTab = ref('base')
const coverBust = ref(Date.now())

const recentMedia = ref([])
const syncLogs = ref([])
const activeSessions = ref([])
const clientTokens = ref([])
const usersList = ref([])
const resourceData = ref(null)
const baseLibraries = ref([
  { id: 'lib_movie', name: '电影', cover_image: null },
  { id: 'lib_tv', name: '电视剧', cover_image: null },
  { id: 'lib_anime', name: '动漫', cover_image: null },
  { id: 'lib_doc', name: '纪录片', cover_image: null },
  { id: 'lib_variety', name: '综艺', cover_image: null }
])
const virtualLibraries = ref([])
let pollTimer = null
let polling = false
let fetchInflight = null

async function loadStaticShelf() {
  const [coversRes, vlibsRes] = await Promise.all([
    adminApi.listBaseLibraryCovers().catch(() => null),
    adminApi.listVirtualLibraries().catch(() => null)
  ])
  if (Array.isArray(coversRes?.libraries) && coversRes.libraries.length > 0) {
    baseLibraries.value = coversRes.libraries
  }
  if (Array.isArray(vlibsRes?.libraries)) {
    virtualLibraries.value = vlibsRes.libraries
  } else if (Array.isArray(vlibsRes)) {
    virtualLibraries.value = vlibsRes
  }
}

async function loadDashboardWidgets() {
  // inFlight 守卫：手动刷新与定时轮询共用同一请求，避免并发叠加
  if (fetchInflight) return fetchInflight
  fetchInflight = (async () => {
    try {
      const [mediaRes, logsRes, sessionsRes, metricsRes] = await Promise.all([
        adminApi.listMedia({ limit: 8, offset: 0 }).catch(() => null),
        adminApi.listSyncLogs().catch(() => null),
        adminApi.listUsersAndSessions().catch(() => null),
        adminApi.getResourceMetrics().catch(() => null)
      ])
      if (Array.isArray(mediaRes?.items)) recentMedia.value = mediaRes.items
      if (Array.isArray(logsRes?.logs)) syncLogs.value = logsRes.logs
      if (Array.isArray(sessionsRes?.active_sessions)) activeSessions.value = sessionsRes.active_sessions
      if (Array.isArray(sessionsRes?.tokens)) clientTokens.value = sessionsRes.tokens
      if (Array.isArray(sessionsRes?.users)) usersList.value = sessionsRes.users
      if (metricsRes) resourceData.value = metricsRes
    } finally {
      widgetsLoading.value = false
      fetchInflight = null
    }
  })()
  return fetchInflight
}

// 串行 setTimeout 链 + 切后台暂停
function scheduleNextPoll() {
  if (pollTimer) clearTimeout(pollTimer)
  pollTimer = null
  if (!polling || document.hidden) return
  pollTimer = setTimeout(async () => {
    pollTimer = null
    if (!polling || document.hidden) return
    await loadDashboardWidgets()
    scheduleNextPoll()
  }, DASHBOARD_POLL_MS)
}

function handleVisibilityChange() {
  if (document.hidden) {
    if (pollTimer) {
      clearTimeout(pollTimer)
      pollTimer = null
    }
    return
  }
  if (polling) loadDashboardWidgets().then(scheduleNextPoll)
}

onMounted(() => {
  document.addEventListener('visibilitychange', handleVisibilityChange)
  loadStaticShelf()
  loadDashboardWidgets()
  polling = true
  scheduleNextPoll()
})

onBeforeUnmount(() => {
  polling = false
  document.removeEventListener('visibilitychange', handleVisibilityChange)
  if (pollTimer) {
    clearTimeout(pollTimer)
    pollTimer = null
  }
  fetchInflight = null
})

const resCurrent = computed(() => resourceData.value?.current || null)

const usersCount = computed(() => {
  return usersList.value.length || props.overview?.system?.user_count || 1
})

const baseLibraryCards = computed(() => {
  const catMap = new Map()
  for (const c of props.overview?.media?.categories || []) {
    catMap.set(c.category, Number(c.count || 0))
  }
  return baseLibraries.value.map((lib) => ({
    ...lib,
    count: catMap.get(lib.name) || 0
  }))
})

const featuredVirtualLibraries = computed(() => {
  const enabled = virtualLibraries.value.filter((v) => v.is_enabled)
  const pool = enabled.length ? enabled : virtualLibraries.value
  return pool.slice(0, 5)
})

const recentDevices = computed(() => {
  const activeKeySet = new Set(
    activeSessions.value.map((s) => `${s.username || ''}::${s.client_name || ''}`)
  )
  return [...clientTokens.value]
    .sort((a, b) => new Date(b.last_used_at || 0).getTime() - new Date(a.last_used_at || 0).getTime())
    .slice(0, 4)
    .map((t) => ({
      ...t,
      isPlaying: activeKeySet.has(`${t.username || ''}::${t.client_name || ''}`)
    }))
})

const uptimeText = computed(() => {
  const sec = resourceData.value?.uptime_sec || 0
  if (!sec) return '刚刚启动'
  const days = Math.floor(sec / 86400)
  const hours = Math.floor((sec % 86400) / 3600)
  const mins = Math.floor((sec % 3600) / 60)
  if (days > 0) return `${days}天 ${hours}小时`
  if (hours > 0) return `${hours}小时 ${mins}分`
  return `${Math.max(1, mins)} 分钟`
})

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

const storageBarPercent = computed(() => {
  if (resCurrent.value && resCurrent.value.disk_total_gb > 0) {
    return Math.min(100, Math.max(2, Math.round(resCurrent.value.disk_usage_pct || 0)))
  }
  const used = Number(props.overview?.cache?.used_mb || 0)
  const max = Number(props.overview?.cache?.max_mb || 20480)
  if (!max) return 0
  return Math.min(100, Math.max(used > 0 ? 3 : 0, Math.round((used / max) * 100)))
})

const storageBarClass = computed(() => {
  const pct = resCurrent.value?.disk_usage_pct || 0
  if (pct >= 90) return 'bg-gradient-to-r from-rose-500 to-amber-500'
  if (pct >= 75) return 'bg-gradient-to-r from-amber-500 to-yellow-400'
  return 'rx-progress-fill'
})

const scrapeTaskPercent = computed(() => {
  const total = scrapeStatus.batch_total || 0
  const done = scrapeStatus.batch_done || 0
  if (!total) return 0
  return Math.min(100, Math.round((done / total) * 100))
})

const syncRecords = computed(() => {
  if (syncLogs.value.length) return syncLogs.value.slice(0, 4)
  return props.overview?.last_sync ? [props.overview.last_sync] : []
})

function formatNum(n) {
  return Number(n || 0).toLocaleString()
}

function fmtNum(n, digits = 1) {
  const num = Number(n)
  if (!Number.isFinite(num)) return '0'
  return num.toFixed(digits)
}

function formatShortTime(ts) {
  if (!ts) return '-'
  const d = new Date(ts)
  if (Number.isNaN(d.getTime())) return '-'
  const pad = (n) => String(n).padStart(2, '0')
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`
}

function syncStatusText(status) {
  return { success: '成功', running: '同步中', failed: '失败' }[status] || status
}

async function handleQuickSync() {
  if (syncing.value) return
  syncing.value = true
  try {
    const res = await adminApi.triggerSync()
    toast.success(res.message)
    setTimeout(() => {
      emit('refresh')
      loadDashboardWidgets()
    }, 1200)
  } catch (err) {
    toast.error('触发同步失败：' + err.message)
  } finally {
    syncing.value = false
  }
}
</script>
