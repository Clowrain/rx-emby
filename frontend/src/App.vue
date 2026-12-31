<script setup>
import { ref, reactive, computed, watch, onMounted, onUnmounted, defineAsyncComponent } from 'vue'
import {
  RefreshCw,
  HardDrive,
  LogOut,
  Server,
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
import {
  WORKSPACES,
  DEFAULT_SUB_TABS,
  COMMAND_PALETTE_ENTRIES,
  resolveNavigationTarget,
  parseHashRoute,
  formatHashRoute,
  getActiveMeta
} from './components/workspaces/workspaceConfig'

const LibraryWorkspace = defineAsyncComponent(() => import('./components/workspaces/LibraryWorkspace.vue'))
const SourcesWorkspace = defineAsyncComponent(() => import('./components/workspaces/SourcesWorkspace.vue'))
const UsersWorkspace = defineAsyncComponent(() => import('./components/workspaces/UsersWorkspace.vue'))
const SystemWorkspace = defineAsyncComponent(() => import('./components/workspaces/SystemWorkspace.vue'))
const SyncAndScrapeTab = defineAsyncComponent(() => import('./components/SyncAndScrapeTab.vue'))
const MediaDetailDrawer = defineAsyncComponent(() => import('./components/MediaDetailDrawer.vue'))

const authChecking = ref(true)
const currentUser = ref(null)
const authNotice = ref('')
const activeWorkspace = ref('overview')
const subTabs = reactive({ ...DEFAULT_SUB_TABS })
const mobileMenuOpen = ref(false)
const commandPaletteOpen = ref(false)
const drawerMediaId = ref(null)
const overview = ref(null)
const refreshingOverview = ref(false)
const overviewError = ref('')
const posterInitialCategory = ref('')
const posterInitialStatus = ref('')
const posterInitialVlibId = ref(null)

const currentSubTab = computed(() => subTabs[activeWorkspace.value] || null)

const currentMeta = computed(() => getActiveMeta(activeWorkspace.value, currentSubTab.value))

watch(
  [currentMeta, currentUser],
  ([meta, user]) => {
    document.title = user
      ? `${meta.documentTitle} | RX-Emby 管理后台`
      : '登录 | RX-Emby 管理后台'
  },
  { immediate: true }
)

const navItems = computed(() =>
  WORKSPACES.map((ws) => {
    if (ws.key === 'library') {
      return {
        ...ws,
        badge: overview.value?.media?.total_media ?? null
      }
    }
    if (ws.key === 'users') {
      const activeSessions = overview.value?.system?.active_sessions || 0
      return {
        ...ws,
        badge: activeSessions > 0 ? activeSessions : null,
        badgeActive: activeSessions > 0
      }
    }
    return ws
  })
)

function syncHash(workspace, subTab) {
  if (typeof window === 'undefined') return
  const nextHash = formatHashRoute(workspace, subTab)
  if (window.location.hash !== nextHash) {
    window.history.replaceState(null, '', nextHash)
  }
}

function applyHashRoute() {
  if (typeof window === 'undefined') return
  const parsed = parseHashRoute(window.location.hash, subTabs)
  if (!parsed) return
  activeWorkspace.value = parsed.workspace
  if (parsed.subTab) {
    subTabs[parsed.workspace] = parsed.subTab
  }
}

function clearPosterFilters() {
  posterInitialCategory.value = ''
  posterInitialStatus.value = ''
  posterInitialVlibId.value = null
}

function navigateTo(target, { refresh = true } = {}) {
  const resolved = resolveNavigationTarget(target, subTabs)
  const isPosterTarget = resolved.workspace === 'library' && resolved.subTab === 'poster'
  const hasFilters =
    target &&
    typeof target === 'object' &&
    (target.category !== undefined || target.status !== undefined || target.vlibId !== undefined)

  if (isPosterTarget && hasFilters) {
    posterInitialCategory.value = target.category || ''
    posterInitialStatus.value = target.status || ''
    posterInitialVlibId.value = target.vlibId ?? null
  } else if (!isPosterTarget || !hasFilters) {
    clearPosterFilters()
  }

  const workspaceChanged = activeWorkspace.value !== resolved.workspace
  activeWorkspace.value = resolved.workspace
  if (resolved.subTab) {
    subTabs[resolved.workspace] = resolved.subTab
  }
  syncHash(resolved.workspace, resolved.subTab)

  if (refresh && workspaceChanged) {
    fetchOverview()
  }
}

function handleSubTabChange(workspaceKey, nextSubTab) {
  if (workspaceKey === 'library' && nextSubTab !== 'poster') {
    clearPosterFilters()
  }
  subTabs[workspaceKey] = nextSubTab
  syncHash(workspaceKey, nextSubTab)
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
      applyHashRoute()
      syncHash(activeWorkspace.value, currentSubTab.value)
      fetchOverview()
    } else {
      clearAdminToken()
      currentUser.value = null
      authNotice.value = '仅管理员账号可登录管理后台'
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
  const parsed = parseHashRoute(window.location.hash, subTabs)
  if (parsed) {
    navigateTo(parsed, { refresh: false })
  } else {
    navigateTo('overview', { refresh: false })
  }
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
  setUnauthorizedHandler((msg) => {
    currentUser.value = null
    overview.value = null
    drawerMediaId.value = null
    mobileMenuOpen.value = false
    commandPaletteOpen.value = false
    authNotice.value = msg || '登录已失效，请重新登录'
  })
  applyHashRoute()
  verifySession()
  window.addEventListener('keydown', handleGlobalKeydown)
  window.addEventListener('hashchange', applyHashRoute)
})

onUnmounted(() => {
  document.body.style.overflow = ''
  window.removeEventListener('keydown', handleGlobalKeydown)
  window.removeEventListener('hashchange', applyHashRoute)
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

  <!-- 3. 已登录系统管理员 · 6 工作台悬浮液态玻璃壳层 -->
  <div v-else class="min-h-dvh flex lg:p-3 lg:gap-3">
    <a href="#main-workspace" class="skip-link visually-hidden">跳转到主工作区</a>

    <AdminSidebar
      :nav-items="navItems"
      :active-workspace="activeWorkspace"
      :mobile-open="mobileMenuOpen"
      :current-user="currentUser"
      :overview="overview"
      @navigate="navigateTo"
      @close="mobileMenuOpen = false"
      @logout="handleLogout"
    />

    <!-- 右侧主工作区 -->
    <div class="flex-1 flex flex-col min-w-0 lg:gap-3">
      <!-- 悬浮液态玻璃顶栏 -->
      <header class="rx-topbar rounded-none lg:rounded-[18px] border-x-0 border-t-0 lg:border px-4 sm:px-5 py-3 pt-[max(0.75rem,env(safe-area-inset-top))] lg:py-3 flex items-center justify-between gap-3 sticky top-0 lg:top-3 z-20">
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
            <h1
              id="main-workspace"
              tabindex="-1"
              class="text-[15px] sm:text-base font-extrabold rx-ink tracking-tight outline-none truncate"
            >
              {{ currentMeta.title }}
            </h1>
            <p class="hidden xl:block text-[11px] rx-ink-3 mt-0.5 truncate max-w-[400px]">
              {{ currentMeta.subtitle }}
            </p>
          </div>
        </div>

        <!-- ⌘K 全局直达搜索触发条 -->
        <button
          type="button"
          @click="commandPaletteOpen = true"
          class="hidden md:inline-flex flex-1 max-w-[460px] xl:max-w-[540px] items-center justify-between gap-4 px-4 py-2 rounded-full bg-[var(--rx-surface-well)] border border-[var(--rx-border)] hover:border-[var(--rx-primary-border)] hover:bg-[var(--rx-hover-wash)] rx-ink-3 hover:text-[var(--rx-ink-2)] text-xs cursor-pointer transition-colors"
        >
          <span class="flex items-center gap-2.5 truncate">
            <Search class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            <span class="truncate">搜作品名，或直达 115、PanSou、图片缓存…</span>
          </span>
          <span class="px-2 py-0.5 rounded-full text-[10px] font-mono font-semibold bg-[var(--rx-surface-solid)] border border-[var(--rx-border)] rx-ink-3 shrink-0">
            ⌘K
          </span>
        </button>

        <div class="flex items-center gap-1.5 sm:gap-2 shrink-0">
          <button
            type="button"
            @click="navigateTo({ workspace: 'users', subTab: 'sessions' })"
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
            @click="navigateTo({ workspace: 'system', subTab: 'cache' })"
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
              @click="navigateTo({ workspace: 'users', subTab: 'accounts' })"
              class="inline-flex items-center gap-2 pr-1.5 rounded-full hover:text-[var(--rx-primary)] transition-colors cursor-pointer"
              :title="`当前管理员：${currentUser.username}（点击管理用户与权限）`"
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

      <ScrapeTaskBanner
        @completed="fetchOverview"
        @open-tasks="navigateTo({ workspace: 'sources', subTab: 'xiaoya' })"
      />

      <main class="flex-1 px-4 py-4 sm:px-6 lg:px-0.5 lg:py-0.5 pb-[calc(6rem+env(safe-area-inset-bottom))] lg:pb-2 max-w-[1600px] w-full mx-auto min-w-0">
        <OverviewDashboard
          v-if="activeWorkspace === 'overview'"
          :overview="overview"
          :loading="refreshingOverview"
          :error="overviewError"
          @navigate="navigateTo"
          @refresh="fetchOverview"
          @open-detail="drawerMediaId = $event"
        />
        <LibraryWorkspace
          v-else-if="activeWorkspace === 'library'"
          :active-sub-tab="subTabs.library"
          :poster-initial-category="posterInitialCategory"
          :poster-initial-status="posterInitialStatus"
          :poster-initial-vlib-id="posterInitialVlibId"
          :media-count="overview?.media?.total_media ?? null"
          :vlib-count="overview?.system?.vlib_count ?? null"
          @update:active-sub-tab="handleSubTabChange('library', $event)"
          @open-detail="drawerMediaId = $event"
          @open-xiaoya="navigateTo({ workspace: 'sources', subTab: 'xiaoya' })"
        />
        <SourcesWorkspace
          v-else-if="activeWorkspace === 'sources'"
          :active-sub-tab="subTabs.sources"
          @update:active-sub-tab="handleSubTabChange('sources', $event)"
        />
        <SyncAndScrapeTab
          v-else-if="activeWorkspace === 'directory'"
          @saved="fetchOverview"
        />
        <UsersWorkspace
          v-else-if="activeWorkspace === 'users'"
          :active-sub-tab="subTabs.users"
          :active-sessions-count="overview?.system?.active_sessions || 0"
          @update:active-sub-tab="handleSubTabChange('users', $event)"
        />
        <SystemWorkspace
          v-else-if="activeWorkspace === 'system'"
          :active-sub-tab="subTabs.system"
          :cache-used-mb="overview?.cache?.used_mb ?? null"
          @update:active-sub-tab="handleSubTabChange('system', $event)"
          @saved="fetchOverview"
        />
      </main>

      <!-- 悬浮液态玻璃底栏 -->
      <footer class="hidden lg:block rx-footer rounded-[16px] px-5 py-3">
        <div class="flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
          <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs font-mono tabular-nums rx-ink-3 min-w-0">
            <span class="inline-flex items-center gap-2 rx-ink font-sans font-semibold">
              <span class="rx-pulse-dot" aria-hidden="true"></span>
              <span>直链播放服务</span>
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
              {{ overview?.system?.auto_background_scraper ? '自动匹配海报' : '手动匹配海报' }}
            </span>
          </div>

          <BuildVersionBadge variant="footer" />
        </div>
      </footer>
    </div>

    <MobileBottomNav
      :active-workspace="activeWorkspace"
      :menu-open="mobileMenuOpen"
      @navigate="navigateTo"
      @open-menu="mobileMenuOpen = true"
    />
    <CommandPalette
      :open="commandPaletteOpen"
      :entries="COMMAND_PALETTE_ENTRIES"
      @close="commandPaletteOpen = false"
      @navigate="navigateTo"
      @open-media="drawerMediaId = $event"
    />
    <MediaDetailDrawer :media-id="drawerMediaId" @close="drawerMediaId = null" />
    <ToastContainer />
    <ConfirmModal />
  </div>
</template>
