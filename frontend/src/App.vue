<script setup>
import { ref, computed, watch, onMounted, onUnmounted, defineAsyncComponent } from 'vue'
import {
  LayoutDashboard,
  Film,
  Sparkles,
  Users,
  RefreshCw,
  SlidersHorizontal,
  Activity,
  HardDrive,
  LogOut,
  Image as ImageIcon,
  Server,
  Cpu,
  ListTodo,
  CloudDownload,
  Compass,
  Menu,
  Search
} from 'lucide-vue-next'
import {
  adminApi,
  getAdminToken,
  clearAdminToken,
  setUnauthorizedHandler
} from './api/admin'
import { confirmState, resolveConfirm } from './composables/useToast'
import LoginView from './components/LoginView.vue'
import AdminSidebar from './components/layout/AdminSidebar.vue'
import MobileBottomNav from './components/layout/MobileBottomNav.vue'
import BuildVersionBadge from './components/layout/BuildVersionBadge.vue'
import ScrapeTaskBanner from './components/layout/ScrapeTaskBanner.vue'
import ToastContainer from './components/layout/ToastContainer.vue'
import ConfirmModal from './components/layout/ConfirmModal.vue'
import CommandPalette from './components/layout/CommandPalette.vue'
import OverviewDashboard from './components/OverviewDashboard.vue'

const PosterWallTab = defineAsyncComponent(() => import('./components/PosterWallTab.vue'))
const MediaDetailDrawer = defineAsyncComponent(() => import('./components/MediaDetailDrawer.vue'))
const VirtualLibrariesTab = defineAsyncComponent(() => import('./components/VirtualLibrariesTab.vue'))
const BaseCoversTab = defineAsyncComponent(() => import('./components/BaseCoversTab.vue'))
const ActiveSessionsTab = defineAsyncComponent(() => import('./components/ActiveSessionsTab.vue'))
const UsersAndSessionsTab = defineAsyncComponent(() => import('./components/UsersAndSessionsTab.vue'))
const TaskCenterTab = defineAsyncComponent(() => import('./components/TaskCenterTab.vue'))
const P115ImportTab = defineAsyncComponent(() => import('./components/P115ImportTab.vue'))
const IngestDiscoveryTab = defineAsyncComponent(() => import('./components/IngestDiscoveryTab.vue'))
const SyncAndScrapeTab = defineAsyncComponent(() => import('./components/SyncAndScrapeTab.vue'))
const ImageCacheTab = defineAsyncComponent(() => import('./components/ImageCacheTab.vue'))
const HotConfigTab = defineAsyncComponent(() => import('./components/HotConfigTab.vue'))
const ResourceMonitorTab = defineAsyncComponent(() => import('./components/ResourceMonitorTab.vue'))

const authChecking = ref(true)
const currentUser = ref(null)
const authNotice = ref('')
const activeTab = ref('overview')
const mobileMenuOpen = ref(false)
const commandPaletteOpen = ref(false)
const drawerMediaId = ref(null)
const overview = ref(null)
const refreshingOverview = ref(false)
const overviewError = ref('')
const posterInitialCategory = ref('')
const posterInitialStatus = ref('')
const posterInitialVlibId = ref(null)

const tabMetas = {
  overview: {
    title: '数据总览',
    subtitle: '实时查看媒体库规模、TMDB 元数据刮削进度、当前播放会话与缓存占用'
  },
  poster: {
    title: '媒体库海报墙',
    subtitle: '浏览海报墙、查看多版本片源、手动修正 TMDB 匹配或屏蔽指定条目'
  },
  vlib: {
    title: '智能视图',
    subtitle: '按评分、地区、平台或流派组合规则，在 VidHub / Infuse 客户端首页生成专属分类栏目'
  },
  covers: {
    title: '基础库封面',
    subtitle: '自定义电影、电视剧、动漫、纪录片与综艺的 16:9 客户端首页封面'
  },
  sessions: {
    title: '实时会话',
    subtitle: '监控当前活跃播放流、播放进度心跳与下一集直链预热状态'
  },
  users: {
    title: '用户与设备',
    subtitle: '管理家庭成员账号与分类访问权限，管理客户端已登录设备令牌'
  },
  tasks: {
    title: '任务中心',
    subtitle: '执行增量同步、全量原地重解析与增量刮削，实时跟踪后台任务进度与日志'
  },
  p115: {
    title: '115 导入',
    subtitle: '批量提交 115 分享、磁力或 ED2K 链接，管理直挂分享与观察期删源任务'
  },
  discovery: {
    title: '资源发现与订阅',
    subtitle: '聚合搜索 115、磁力与 ED2K 资源，管理追剧订阅与 Telegram 频道自动入库规则'
  },
  sync: {
    title: '识别与过滤',
    subtitle: '逐级浏览网盘目录并一键排除、维护 MoviePilot 识别词，支持实时沙盒与变更预演'
  },
  cache: {
    title: '图片缓存',
    subtitle: '监控本地磁盘图片缓存水位，一键清理过期缓存并配置空间配额上限'
  },
  resources: {
    title: '资源监控与审计',
    subtitle: '实时观测应用与数据库 CPU、内存、磁盘水位，按日归档峰值场景与日常均值'
  },
  config: {
    title: '系统设置',
    subtitle: '外观主题配色、小雅 / AList 网关、TMDB 密钥与网络代理，以及全库资产数据备份与迁移'
  }
}

const currentTabMeta = computed(() => tabMetas[activeTab.value] || tabMetas.overview)

watch(
  [currentTabMeta, currentUser],
  ([meta, user]) => {
    document.title = user
      ? `${meta.title} | RX-Emby 管理后台`
      : '登录 | RX-Emby 管理后台'
  },
  { immediate: true }
)

const navGroups = computed(() => [
  {
    title: '媒体库',
    items: [
      { key: 'overview', label: '数据总览', icon: LayoutDashboard },
      {
        key: 'poster',
        label: '海报墙',
        icon: Film,
        badge: overview.value?.media?.total_media ?? null
      },
      {
        key: 'vlib',
        label: '智能视图',
        icon: Sparkles,
        badge: overview.value?.system?.vlib_count ?? null
      },
      { key: 'covers', label: '库封面', icon: ImageIcon }
    ]
  },
  {
    title: '入库与识别',
    items: [
      { key: 'tasks', label: '任务中心', icon: ListTodo },
      { key: 'p115', label: '115 导入', icon: CloudDownload },
      { key: 'discovery', label: '发现与订阅', icon: Compass },
      { key: 'sync', label: '识别与过滤', icon: SlidersHorizontal }
    ]
  },
  {
    title: '用户与播放',
    items: [
      {
        key: 'sessions',
        label: '实时会话',
        icon: Activity,
        badge: overview.value?.system?.active_sessions || null,
        badgeActive: (overview.value?.system?.active_sessions || 0) > 0
      },
      { key: 'users', label: '用户与设备', icon: Users }
    ]
  },
  {
    title: '系统运维',
    items: [
      { key: 'cache', label: '图片缓存', icon: HardDrive },
      { key: 'resources', label: '资源监控', icon: Cpu },
      { key: 'config', label: '系统设置', icon: Server }
    ]
  }
])

function switchTab(key) {
  if (key !== 'poster') {
    posterInitialCategory.value = ''
    posterInitialStatus.value = ''
    posterInitialVlibId.value = null
  }
  activeTab.value = key
  fetchOverview()
}

function handleDashboardNavigate({ tab, category = '', status = '', vlibId = null }) {
  posterInitialCategory.value = category
  posterInitialStatus.value = status
  posterInitialVlibId.value = vlibId
  activeTab.value = tab
}

async function fetchOverview() {
  refreshingOverview.value = true
  overviewError.value = ''
  try {
    overview.value = await adminApi.getOverview()
  } catch (err) {
    overviewError.value = err?.message || '总览数据加载失败，请稍后重试'
  } finally {
    refreshingOverview.value = false
  }
}

function handleGlobalKeydown(e) {
  if (currentUser.value && (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
    if (!commandPaletteOpen.value && (confirmState.visible || drawerMediaId.value)) {
      return
    }
    e.preventDefault()
    commandPaletteOpen.value = !commandPaletteOpen.value
    return
  }
  if (e.key === 'Escape') {
    if (commandPaletteOpen.value) {
      commandPaletteOpen.value = false
    } else if (confirmState.visible) {
      resolveConfirm(false)
    } else if (drawerMediaId.value) {
      drawerMediaId.value = null
    } else if (mobileMenuOpen.value) {
      mobileMenuOpen.value = false
    }
  }
}

async function verifySession() {
  authChecking.value = true
  const token = getAdminToken()
  if (!token) {
    currentUser.value = null
    authChecking.value = false
    return
  }

  try {
    const res = await adminApi.getMe()
    if (res?.user?.is_admin) {
      currentUser.value = res.user
      authNotice.value = ''
      fetchOverview()
    } else {
      clearAdminToken()
      currentUser.value = null
      authNotice.value = '无权访问：仅系统管理员权限角色可登录管理后台'
    }
  } catch (err) {
    clearAdminToken()
    currentUser.value = null
    authNotice.value = err?.message || ''
  } finally {
    authChecking.value = false
  }
}

function userInitials(username) {
  const text = String(username || 'AD').trim()
  return text.slice(0, 2).toUpperCase()
}

function handleLoggedIn(user) {
  currentUser.value = user
  authNotice.value = ''
  activeTab.value = 'overview'
  fetchOverview()
}

async function handleLogout() {
  try {
    await adminApi.logout()
  } catch (_) {
    // 忽略退出请求异常，本地仍清理凭证
  } finally {
    clearAdminToken()
    currentUser.value = null
    overview.value = null
    drawerMediaId.value = null
    mobileMenuOpen.value = false
    commandPaletteOpen.value = false
    authNotice.value = ''
  }
}

watch(
  [mobileMenuOpen, drawerMediaId, commandPaletteOpen],
  ([menuOpen, mediaId, cmdOpen]) => {
    document.body.style.overflow = menuOpen || mediaId !== null || cmdOpen ? 'hidden' : ''
  }
)

onMounted(() => {
  setUnauthorizedHandler(msg => {
    currentUser.value = null
    overview.value = null
    drawerMediaId.value = null
    mobileMenuOpen.value = false
    commandPaletteOpen.value = false
    authNotice.value = msg || '登录已失效，请重新登录'
  })
  verifySession()
  window.addEventListener('keydown', handleGlobalKeydown)
})

onUnmounted(() => {
  document.body.style.overflow = ''
  window.removeEventListener('keydown', handleGlobalKeydown)
})
</script>

<template>
  <!-- 1. 鉴权检查中 -->
  <div v-if="authChecking" class="min-h-dvh flex items-center justify-center">
    <div class="rx-card px-8 py-6 flex flex-col items-center gap-3">
      <div
        class="w-9 h-9 rounded-xl border-2 animate-spin"
        style="border-color: var(--rx-primary-soft); border-top-color: var(--rx-primary)"
      ></div>
      <p class="text-xs rx-ink-3">正在校验管理后台会话…</p>
    </div>
  </div>

  <!-- 2. 未登录或非系统管理员 -->
  <LoginView
    v-else-if="!currentUser"
    :notice="authNotice"
    @logged-in="handleLoggedIn"
  />

  <!-- 3. 已登录系统管理员 · 方案 A 悬浮液态玻璃壳层 -->
  <div v-else class="min-h-dvh flex lg:p-3 lg:gap-3">
    <a href="#main-workspace" class="skip-link visually-hidden">跳转到主工作区</a>

    <AdminSidebar
      :nav-groups="navGroups"
      :active-tab="activeTab"
      :mobile-open="mobileMenuOpen"
      :current-user="currentUser"
      :overview="overview"
      @switch-tab="switchTab"
      @close="mobileMenuOpen = false"
      @logout="handleLogout"
    />

    <!-- 右侧主工作区 -->
    <div class="flex-1 flex flex-col min-w-0 lg:gap-3">
      <!-- 悬浮液态玻璃顶栏 -->
      <header class="rx-topbar rounded-none lg:rounded-[18px] border-x-0 border-t-0 lg:border px-4 sm:px-5 lg:px-5 pt-[max(0.75rem,env(safe-area-inset-top))] pb-3 lg:py-3 flex items-center justify-between gap-3 sticky top-0 lg:top-3 z-20">
        <div class="flex items-center gap-3 min-w-0">
          <button
            type="button"
            @click="mobileMenuOpen = true"
            class="lg:hidden rx-icon-btn w-10 h-10 -ml-1 shrink-0 active:scale-95"
            aria-label="打开导航菜单"
          >
            <Menu class="w-5 h-5" aria-hidden="true" />
          </button>
          <div class="min-w-0">
            <h1 id="main-workspace" tabindex="-1" class="text-[15px] sm:text-base font-extrabold rx-ink tracking-tight outline-none truncate">
              {{ currentTabMeta.title }}
            </h1>
            <p class="hidden xl:block text-[11px] rx-ink-3 mt-0.5 truncate max-w-[360px]">
              {{ currentTabMeta.subtitle }}
            </p>
          </div>
        </div>

        <!-- ⌘K 全局直达触发胶囊（加宽参考 MoviePilot v3 顶栏搜索条） -->
        <button
          type="button"
          @click="commandPaletteOpen = true"
          class="hidden md:inline-flex flex-1 max-w-[460px] xl:max-w-[540px] items-center justify-between gap-4 px-4 py-2 rounded-full bg-[var(--rx-surface-well)] border border-[var(--rx-border)] hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-hover-wash)] rx-ink-3 hover:text-[var(--rx-ink-2)] text-xs cursor-pointer transition-colors"
        >
          <span class="flex items-center gap-2.5 truncate">
            <Search class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            <span class="truncate">全局直达：搜索影视条目、功能页面…</span>
          </span>
          <span class="px-2 py-0.5 rounded-full text-[10px] font-mono font-semibold bg-[var(--rx-surface-solid)] border border-[var(--rx-border)] rx-ink-3 shrink-0">
            ⌘K
          </span>
        </button>

        <div class="flex items-center gap-1.5 sm:gap-2 shrink-0">
          <button
            type="button"
            @click="switchTab('sessions')"
            class="hidden lg:inline-flex cursor-pointer items-center gap-1.5 px-2.5 py-1.5 rounded-full bg-[var(--rx-surface-well)] border border-[var(--rx-border)] hover:border-[var(--rx-primary-border)] text-[11px] rx-ink-2 transition-colors tabular-nums"
          >
            <span
              class="rx-pulse-dot"
              :class="{ 'opacity-40 shadow-none': (overview?.system?.active_sessions || 0) === 0 }"
            ></span>
            <span>播放</span>
            <strong class="font-mono rx-ink">{{ overview?.system?.active_sessions || 0 }}</strong>
          </button>

          <button
            type="button"
            @click="switchTab('cache')"
            class="hidden 2xl:inline-flex cursor-pointer items-center gap-1.5 px-2.5 py-1.5 rounded-full bg-[var(--rx-surface-well)] border border-[var(--rx-border)] hover:border-[var(--rx-primary-border)] text-[11px] rx-ink-2 transition-colors tabular-nums"
          >
            <HardDrive class="w-3.5 h-3.5 rx-accent-2-text" aria-hidden="true" />
            <span class="font-mono rx-primary-text font-semibold">
              {{ overview?.cache?.used_mb || 0 }} MB
            </span>
          </button>

          <button
            type="button"
            @click="commandPaletteOpen = true"
            class="md:hidden rx-icon-btn w-9 h-9"
            aria-label="全局直达搜索"
          >
            <Search class="w-4 h-4" aria-hidden="true" />
          </button>

          <button
            type="button"
            @click="fetchOverview"
            class="rx-icon-btn w-9 h-9"
            aria-label="刷新数据"
            title="刷新数据"
          >
            <RefreshCw class="w-4 h-4" :class="{ 'animate-spin rx-primary-text': refreshingOverview }" aria-hidden="true" />
          </button>

          <!-- 右上角管理员身份胶囊 + 退出 -->
          <div
            v-if="currentUser"
            class="hidden lg:inline-flex items-center gap-1 pl-1.5 pr-1 py-1 rounded-full bg-[var(--rx-surface-well)] border border-[var(--rx-border)]"
          >
            <button
              type="button"
              @click="switchTab('users')"
              class="inline-flex items-center gap-2 pr-1.5 rounded-full hover:text-[var(--rx-primary)] transition-colors cursor-pointer"
              :title="`当前管理员：${currentUser.username}（点击管理用户与设备）`"
            >
              <span class="rx-brand-icon w-6 h-6 rounded-full flex items-center justify-center text-[10px] font-bold shrink-0">
                {{ userInitials(currentUser.username) }}
              </span>
              <span class="text-xs font-semibold rx-ink max-w-[96px] truncate">
                {{ currentUser.username }}
              </span>
            </button>
            <button
              type="button"
              @click="handleLogout"
              class="rx-icon-btn w-7 h-7 hover:text-[var(--rx-danger)] hover:border-[var(--rx-danger-border)]"
              aria-label="退出登录"
              title="退出登录"
            >
              <LogOut class="w-3.5 h-3.5" aria-hidden="true" />
            </button>
          </div>
        </div>
      </header>

      <ScrapeTaskBanner @completed="fetchOverview" @open-tasks="switchTab('tasks')" />

      <main class="flex-1 px-4 py-4 sm:px-6 lg:px-0.5 lg:py-0.5 pb-[calc(6rem+env(safe-area-inset-bottom))] lg:pb-2 max-w-[1600px] w-full mx-auto min-w-0">
        <OverviewDashboard
          v-if="activeTab === 'overview'"
          :overview="overview"
          :loading="refreshingOverview"
          :error="overviewError"
          @navigate="handleDashboardNavigate"
          @refresh="fetchOverview"
          @open-detail="drawerMediaId = $event"
        />
        <PosterWallTab
          v-else-if="activeTab === 'poster'"
          :initial-category="posterInitialCategory"
          :initial-status="posterInitialStatus"
          :initial-vlib-id="posterInitialVlibId"
          @open-detail="drawerMediaId = $event"
        />
        <VirtualLibrariesTab v-else-if="activeTab === 'vlib'" @open-tasks="switchTab('tasks')" />
        <BaseCoversTab v-else-if="activeTab === 'covers'" />
        <ActiveSessionsTab v-else-if="activeTab === 'sessions'" />
        <UsersAndSessionsTab v-else-if="activeTab === 'users'" />
        <TaskCenterTab v-else-if="activeTab === 'tasks'" />
        <P115ImportTab v-else-if="activeTab === 'p115'" />
        <IngestDiscoveryTab v-else-if="activeTab === 'discovery'" />
        <SyncAndScrapeTab v-else-if="activeTab === 'sync'" @saved="fetchOverview" />
        <ImageCacheTab v-else-if="activeTab === 'cache'" @saved="fetchOverview" />
        <ResourceMonitorTab v-else-if="activeTab === 'resources'" />
        <HotConfigTab v-else-if="activeTab === 'config'" @saved="fetchOverview" />
      </main>

      <!-- 悬浮液态玻璃底栏 -->
      <footer class="hidden lg:block rx-footer rounded-[16px] px-5 py-3">
        <div class="flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
          <!-- 左侧：302 直链转发引擎运行态（仅 7px 绿色语义状态圆点） -->
          <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs font-mono tabular-nums rx-ink-3 min-w-0">
            <span class="inline-flex items-center gap-2 rx-ink font-sans font-semibold">
              <span class="rx-pulse-dot" aria-hidden="true"></span>
              <span>302 直链转发引擎</span>
              <span class="rx-badge rx-badge-live text-[10px] py-0 px-1.5 font-mono">
                运行中
              </span>
            </span>

            <span class="opacity-40" aria-hidden="true">·</span>

            <span
              class="inline-flex items-center gap-1.5 max-w-[260px] truncate rx-ink-2"
              :title="overview?.system?.alist_base_url || '正在连接网关'"
            >
              <Server class="w-3.5 h-3.5 rx-ink-3 shrink-0" aria-hidden="true" />
              <span class="truncate">{{ overview?.system?.alist_base_url || '正在连接网关…' }}</span>
            </span>

            <span class="opacity-40" aria-hidden="true">·</span>

            <span>
              TMDB {{ overview?.system?.tmdb_rate_limit || 8 }} req/s
            </span>

            <span class="opacity-40" aria-hidden="true">·</span>

            <span class="rx-ink-2 font-sans">
              {{ overview?.system?.auto_background_scraper ? '自动刮削' : '按需刮削' }}
            </span>
          </div>

          <!-- 右侧：版本号、GitHub Commit 链接与构建时间 -->
          <BuildVersionBadge variant="footer" />
        </div>
      </footer>
    </div>

    <MobileBottomNav
      :active-tab="activeTab"
      :menu-open="mobileMenuOpen"
      @switch-tab="switchTab"
      @open-menu="mobileMenuOpen = true"
    />
    <CommandPalette
      :open="commandPaletteOpen"
      :nav-groups="navGroups"
      @close="commandPaletteOpen = false"
      @switch-tab="switchTab"
      @open-media="drawerMediaId = $event"
    />
    <MediaDetailDrawer :media-id="drawerMediaId" @close="drawerMediaId = null" />
    <ToastContainer />
    <ConfirmModal />
  </div>
</template>
