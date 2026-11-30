<script setup>
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import {
  LayoutDashboard,
  Film,
  Sparkles,
  Users,
  RefreshCw,
  SlidersHorizontal,
  Activity,
  HardDrive,
  ShieldCheck,
  LogOut,
  Image as ImageIcon,
  Radio,
  Server,
  Cpu,
  ListTodo,
  Menu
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
import OverviewDashboard from './components/OverviewDashboard.vue'
import PosterWallTab from './components/PosterWallTab.vue'
import MediaDetailDrawer from './components/MediaDetailDrawer.vue'
import VirtualLibrariesTab from './components/VirtualLibrariesTab.vue'
import BaseCoversTab from './components/BaseCoversTab.vue'
import ActiveSessionsTab from './components/ActiveSessionsTab.vue'
import UsersAndSessionsTab from './components/UsersAndSessionsTab.vue'
import TaskCenterTab from './components/TaskCenterTab.vue'
import SyncAndScrapeTab from './components/SyncAndScrapeTab.vue'
import ImageCacheTab from './components/ImageCacheTab.vue'
import HotConfigTab from './components/HotConfigTab.vue'
import ResourceMonitorTab from './components/ResourceMonitorTab.vue'

const authChecking = ref(true)
const currentUser = ref(null)
const authNotice = ref('')
const activeTab = ref('overview')
const mobileMenuOpen = ref(false)
const drawerMediaId = ref(null)
const overview = ref(null)
const refreshingOverview = ref(false)
const posterInitialCategory = ref('')
const posterInitialStatus = ref('')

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
    subtitle: '配置小雅 / AList 网关、TMDB 密钥与网络代理，以及全库资产数据备份与迁移'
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
  }
  activeTab.value = key
  fetchOverview()
}

function handleDashboardNavigate({ tab, category = '', status = '' }) {
  posterInitialCategory.value = category
  posterInitialStatus.value = status
  activeTab.value = tab
}

async function fetchOverview() {
  refreshingOverview.value = true
  try {
    overview.value = await adminApi.getOverview()
  } catch (_) {
    // 静默忽略首次加载失败
  } finally {
    refreshingOverview.value = false
  }
}

function handleGlobalKeydown(e) {
  if (e.key === 'Escape') {
    if (confirmState.visible) {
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
    authNotice.value = ''
  }
}

watch(
  [mobileMenuOpen, drawerMediaId],
  ([menuOpen, mediaId]) => {
    document.body.style.overflow = menuOpen || mediaId !== null ? 'hidden' : ''
  }
)

onMounted(() => {
  setUnauthorizedHandler(msg => {
    currentUser.value = null
    overview.value = null
    drawerMediaId.value = null
    mobileMenuOpen.value = false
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
  <div v-if="authChecking" class="min-h-dvh bg-[#060911] text-slate-300 flex items-center justify-center">
    <div class="flex flex-col items-center gap-3">
      <div class="w-9 h-9 rounded-xl border-2 border-emerald-500/30 border-t-emerald-400 animate-spin"></div>
      <p class="text-xs text-slate-400">正在校验管理后台会话…</p>
    </div>
  </div>

  <!-- 2. 未登录或非系统管理员 -->
  <LoginView
    v-else-if="!currentUser"
    :notice="authNotice"
    @logged-in="handleLoggedIn"
  />

  <!-- 3. 已登录系统管理员 -->
  <div v-else class="min-h-dvh flex bg-[#060911] text-slate-100">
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
    <div class="flex-1 flex flex-col min-w-0">
      <header class="bg-[#080c16]/85 backdrop-blur-md border-b border-slate-800/80 px-4 sm:px-6 lg:px-8 pt-[max(0.75rem,env(safe-area-inset-top))] pb-3 lg:py-4 flex items-center justify-between gap-3 lg:gap-4 sticky top-0 z-20">
        <div class="flex items-center gap-3 min-w-0">
          <button
            type="button"
            @click="mobileMenuOpen = true"
            class="lg:hidden cursor-pointer w-11 h-11 -ml-1.5 rounded-xl bg-slate-900/90 hover:bg-slate-800 border border-slate-800 text-slate-200 flex items-center justify-center shrink-0 active:scale-95 transition-transform"
            aria-label="打开导航菜单"
          >
            <Menu class="w-5 h-5" aria-hidden="true" />
          </button>
          <div class="min-w-0">
            <h1 id="main-workspace" tabindex="-1" class="text-base sm:text-lg font-bold text-white tracking-tight outline-none truncate">
              {{ currentTabMeta.title }}
            </h1>
            <p class="hidden lg:block text-xs text-slate-400 mt-0.5">{{ currentTabMeta.subtitle }}</p>
          </div>
        </div>

        <div class="flex items-center gap-2 lg:gap-2.5 shrink-0">
          <button
            type="button"
            @click="switchTab('sessions')"
            class="hidden lg:flex cursor-pointer items-center gap-2 px-3 py-1.5 rounded-xl bg-slate-900/90 border border-slate-800 text-xs hover:border-emerald-500/40 transition-colors tabular-nums"
          >
            <Activity
              class="w-3.5 h-3.5"
              :class="(overview?.system?.active_sessions || 0) > 0 ? 'text-emerald-400 animate-pulse' : 'text-slate-500'"
              aria-hidden="true"
            />
            <span class="text-slate-400">并发播放流</span>
            <span class="font-semibold font-mono text-white">{{ overview?.system?.active_sessions || 0 }}</span>
          </button>

          <button
            type="button"
            @click="switchTab('cache')"
            class="hidden lg:flex cursor-pointer items-center gap-2 px-3 py-1.5 rounded-xl bg-slate-900/90 border border-slate-800 text-xs hover:border-cyan-500/40 transition-colors tabular-nums"
          >
            <HardDrive class="w-3.5 h-3.5 text-cyan-400" aria-hidden="true" />
            <span class="text-slate-400">图片缓存</span>
            <span class="font-mono text-emerald-400">
              {{ overview?.cache?.used_mb || 0 }} / {{ overview?.cache?.max_mb || 20480 }} MB
            </span>
          </button>

          <button
            type="button"
            @click="fetchOverview"
            class="cursor-pointer min-h-[44px] min-w-[44px] lg:min-h-0 lg:min-w-0 px-2.5 lg:px-3 py-1.5 rounded-xl bg-slate-800/90 hover:bg-slate-700 border border-slate-700/70 text-xs font-medium text-slate-200 transition-colors flex items-center justify-center gap-1.5 active:scale-95"
            aria-label="刷新数据"
          >
            <RefreshCw class="w-4 h-4 lg:w-3.5 lg:h-3.5 text-slate-300" :class="{ 'animate-spin': refreshingOverview }" aria-hidden="true" />
            <span class="hidden lg:inline">刷新数据</span>
          </button>

          <div class="hidden lg:flex items-center gap-2 pl-2 border-l border-slate-800/80">
            <span class="px-2.5 py-1.5 rounded-xl bg-emerald-500/10 border border-emerald-500/25 text-xs text-emerald-300 font-medium flex items-center gap-1.5">
              <ShieldCheck class="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
              <span>{{ currentUser.username }}</span>
            </span>
            <button
              type="button"
              @click="handleLogout"
              class="cursor-pointer px-2.5 py-1.5 rounded-xl bg-slate-900/90 hover:bg-rose-950/70 border border-slate-800 hover:border-rose-500/40 text-xs font-medium text-slate-300 hover:text-rose-200 transition-colors flex items-center gap-1.5"
              title="退出登录"
            >
              <LogOut class="w-3.5 h-3.5" aria-hidden="true" />
              <span>退出</span>
            </button>
          </div>
        </div>
      </header>

      <ScrapeTaskBanner @completed="fetchOverview" @open-tasks="switchTab('tasks')" />

      <main class="flex-1 p-4 sm:p-6 lg:p-8 pb-[calc(5.25rem+env(safe-area-inset-bottom))] lg:pb-8 max-w-[1600px] w-full mx-auto min-w-0">
        <OverviewDashboard
          v-if="activeTab === 'overview'"
          :overview="overview"
          @navigate="handleDashboardNavigate"
          @refresh="fetchOverview"
        />
        <PosterWallTab
          v-else-if="activeTab === 'poster'"
          :initial-category="posterInitialCategory"
          :initial-status="posterInitialStatus"
          @open-detail="drawerMediaId = $event"
        />
        <VirtualLibrariesTab v-else-if="activeTab === 'vlib'" @open-tasks="switchTab('tasks')" />
        <BaseCoversTab v-else-if="activeTab === 'covers'" />
        <ActiveSessionsTab v-else-if="activeTab === 'sessions'" />
        <UsersAndSessionsTab v-else-if="activeTab === 'users'" />
        <TaskCenterTab v-else-if="activeTab === 'tasks'" />
        <SyncAndScrapeTab v-else-if="activeTab === 'sync'" @saved="fetchOverview" />
        <ImageCacheTab v-else-if="activeTab === 'cache'" @saved="fetchOverview" />
        <ResourceMonitorTab v-else-if="activeTab === 'resources'" />
        <HotConfigTab v-else-if="activeTab === 'config'" @saved="fetchOverview" />
      </main>

      <footer class="hidden lg:block border-t border-slate-800/70 bg-[#080c16]/60 backdrop-blur-sm">
        <div class="max-w-[1600px] w-full mx-auto px-8 py-3.5 flex flex-wrap items-center justify-between gap-x-6 gap-y-2.5">
          <!-- 左侧：302 直链转发引擎运行态 -->
          <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs font-mono tabular-nums text-slate-400 min-w-0">
            <span class="inline-flex items-center gap-2 text-slate-200 font-sans font-medium">
              <Radio class="w-3.5 h-3.5 text-emerald-400 animate-pulse shrink-0" aria-hidden="true" />
              <span>302 直链转发引擎</span>
              <span class="text-[10px] font-mono font-semibold px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-300 border border-emerald-500/25">
                运行中
              </span>
            </span>

            <span class="text-slate-600" aria-hidden="true">·</span>

            <span
              class="inline-flex items-center gap-1.5 max-w-[260px] truncate text-slate-300"
              :title="overview?.system?.alist_base_url || '正在连接网关'"
            >
              <Server class="w-3.5 h-3.5 text-slate-400 shrink-0" aria-hidden="true" />
              <span class="truncate">{{ overview?.system?.alist_base_url || '正在连接网关…' }}</span>
            </span>

            <span class="text-slate-600" aria-hidden="true">·</span>

            <span class="text-slate-400">
              TMDB {{ overview?.system?.tmdb_rate_limit || 8 }} req/s
            </span>

            <span class="text-slate-600" aria-hidden="true">·</span>

            <span class="text-slate-300 font-sans">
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
    <MediaDetailDrawer :media-id="drawerMediaId" @close="drawerMediaId = null" />
    <ToastContainer />
    <ConfirmModal />
  </div>
</template>
