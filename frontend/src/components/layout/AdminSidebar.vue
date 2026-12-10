<script setup>
import { ref, onMounted, onBeforeUnmount } from 'vue'
import { Play, X, Activity, HardDrive, ShieldCheck, LogOut } from 'lucide-vue-next'
import BuildVersionBadge from './BuildVersionBadge.vue'
import ThemeDockControl from './ThemeDockControl.vue'

defineProps({
  navGroups: { type: Array, required: true },
  activeTab: { type: String, required: true },
  mobileOpen: { type: Boolean, default: false },
  currentUser: { type: Object, default: null },
  overview: { type: Object, default: null }
})

const emit = defineEmits(['switch-tab', 'close', 'logout'])

const isDesktop = ref(typeof window === 'undefined' ? true : window.innerWidth >= 1024)
let desktopMql = null

function updateIsDesktop(e) {
  isDesktop.value = e.matches
}

onMounted(() => {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return
  desktopMql = window.matchMedia('(min-width: 1024px)')
  isDesktop.value = desktopMql.matches
  desktopMql.addEventListener?.('change', updateIsDesktop)
})

onBeforeUnmount(() => {
  desktopMql?.removeEventListener?.('change', updateIsDesktop)
})

function handleSelectTab(key) {
  emit('switch-tab', key)
  emit('close')
}

function userInitials(username) {
  const text = String(username || 'AD').trim()
  return text.slice(0, 2).toUpperCase()
}
</script>

<template>
  <!-- 移动端遮罩 -->
  <div
    v-if="mobileOpen"
    class="rx-overlay lg:hidden fixed inset-0 z-40"
    aria-hidden="true"
    @click="emit('close')"
  ></div>

  <!-- 桌面端悬浮液态玻璃侧边栏 + 移动端滑出抽屉 -->
  <aside
    aria-label="导航菜单"
    :inert="!isDesktop && !mobileOpen"
    :aria-hidden="!isDesktop && !mobileOpen ? 'true' : undefined"
    class="rx-sidebar w-72 lg:w-[232px] shrink-0 flex flex-col fixed lg:sticky inset-y-0 left-0 lg:top-3 h-dvh lg:h-[calc(100dvh-1.5rem)] lg:rounded-[22px] z-50 lg:z-30 transition-transform duration-200 ease-out overscroll-contain pt-[env(safe-area-inset-top)] lg:pt-0 pb-[env(safe-area-inset-bottom)] lg:pb-0"
    :class="mobileOpen ? 'translate-x-0 shadow-2xl' : '-translate-x-full lg:translate-x-0'"
  >
    <!-- 品牌 Logo 区 -->
    <div class="px-4 lg:px-4 py-4 border-b border-[var(--rx-border)] flex items-center justify-between gap-3 shrink-0">
      <div class="flex items-center gap-3 min-w-0">
        <div class="rx-brand-icon w-9 h-9 rounded-[11px] flex items-center justify-center shrink-0">
          <Play class="w-4 h-4 fill-current ml-0.5" aria-hidden="true" />
        </div>
        <div class="min-w-0">
          <div class="flex items-center gap-1.5">
            <span class="font-extrabold text-[15px] tracking-tight rx-ink">RX-Emby</span>
            <span class="rx-badge-primary px-1.5 py-0.5 text-[9.5px] font-bold font-mono rounded-md leading-none">
              PRO
            </span>
          </div>
          <p class="text-[10.5px] rx-ink-3 mt-0.5 truncate">零落盘直链流媒体服务</p>
        </div>
      </div>

      <button
        type="button"
        @click="emit('close')"
        class="lg:hidden rx-icon-btn w-9 h-9 shrink-0"
        aria-label="关闭导航菜单"
      >
        <X class="w-4 h-4" aria-hidden="true" />
      </button>
    </div>

    <!-- 移动端实时运行态摘要 -->
    <div class="lg:hidden px-3.5 py-3 border-b border-[var(--rx-border)] grid grid-cols-2 gap-2 shrink-0">
      <button
        type="button"
        @click="handleSelectTab('sessions')"
        class="rx-well cursor-pointer flex items-center gap-2 px-3 py-2 text-xs text-left tabular-nums hover:border-[var(--rx-primary-border)] transition-colors"
      >
        <Activity
          class="w-3.5 h-3.5 shrink-0"
          :class="(overview?.system?.active_sessions || 0) > 0 ? 'rx-signal-text animate-pulse' : 'rx-ink-3'"
          aria-hidden="true"
        />
        <div class="min-w-0">
          <div class="text-[10px] rx-ink-3">并发播放流</div>
          <div class="font-semibold font-mono rx-ink">{{ overview?.system?.active_sessions || 0 }}</div>
        </div>
      </button>

      <button
        type="button"
        @click="handleSelectTab('cache')"
        class="rx-well cursor-pointer flex items-center gap-2 px-3 py-2 text-xs text-left tabular-nums hover:border-[var(--rx-primary-border)] transition-colors"
      >
        <HardDrive class="w-3.5 h-3.5 rx-accent-2-text shrink-0" aria-hidden="true" />
        <div class="min-w-0">
          <div class="text-[10px] rx-ink-3">图片缓存</div>
          <div class="font-mono rx-primary-text font-semibold truncate">
            {{ overview?.cache?.used_mb || 0 }} MB
          </div>
        </div>
      </button>
    </div>

    <!-- 分组菜单 -->
    <nav aria-label="主导航" class="flex-1 p-3 space-y-3.5 overflow-y-auto overscroll-contain">
      <div v-for="group in navGroups" :key="group.title" class="space-y-1">
        <div class="px-2.5 flex items-center gap-2 text-[10px] font-bold uppercase tracking-wider rx-ink-3 mb-1">
          <span class="shrink-0">{{ group.title }}</span>
          <span class="h-px flex-1 bg-[var(--rx-border)]" aria-hidden="true"></span>
        </div>
        <button
          v-for="item in group.items"
          :key="item.key"
          type="button"
          @click="handleSelectTab(item.key)"
          :aria-current="activeTab === item.key ? 'page' : undefined"
          class="rx-nav-item"
          :class="{ 'rx-nav-item-active': activeTab === item.key }"
        >
          <span class="flex items-center gap-2.5 min-w-0">
            <component
              :is="item.icon"
              class="w-4 h-4 shrink-0 transition-colors"
              :class="activeTab === item.key ? 'rx-primary-text' : 'rx-ink-3'"
              :stroke-width="1.9"
              aria-hidden="true"
            />
            <span class="truncate">{{ item.label }}</span>
          </span>
          <span
            v-if="item.badge !== undefined && item.badge !== null"
            class="px-1.5 py-0.5 text-[10px] rounded-full font-mono tabular-nums shrink-0"
            :class="
              item.badgeActive
                ? 'rx-badge-primary'
                : 'bg-[var(--rx-surface-well)] text-[var(--rx-ink-3)] border border-[var(--rx-border)]'
            "
          >
            {{ item.badge }}
          </span>
        </button>
      </div>
    </nav>

    <!-- 左下角单行紧凑外观栏：取色盘触发球 + 自动/深色/浅色切换 -->
    <div class="px-3 py-2 border-t border-[var(--rx-border)] shrink-0">
      <ThemeDockControl placement="top" />
    </div>

    <!-- 桌面端底部：管理员身份芯片 -->
    <div v-if="currentUser" class="hidden lg:flex px-3.5 py-2.5 border-t border-[var(--rx-border)] items-center justify-between gap-2 shrink-0">
      <div class="flex items-center gap-2.5 min-w-0">
        <div class="rx-brand-icon w-7 h-7 rounded-full flex items-center justify-center text-[11px] font-bold shrink-0">
          {{ userInitials(currentUser.username) }}
        </div>
        <div class="min-w-0">
          <div class="text-xs font-bold rx-ink truncate">{{ currentUser.username }}</div>
          <div class="text-[10px] rx-ink-3">系统管理员</div>
        </div>
      </div>
    </div>

    <!-- 移动端抽屉底部：账号退出 + 版本号 -->
    <div v-if="currentUser" class="lg:hidden px-3.5 py-3 border-t border-[var(--rx-border)] space-y-2.5 shrink-0">
      <div class="flex items-center justify-between gap-2">
        <span class="rx-badge-primary px-2.5 py-1.5 rounded-xl text-xs font-medium flex items-center gap-1.5 min-w-0">
          <ShieldCheck class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
          <span class="truncate">{{ currentUser.username }}</span>
        </span>
        <button
          type="button"
          @click="emit('logout')"
          class="rx-btn rx-btn-danger min-h-[36px] px-3 py-1.5 text-xs shrink-0"
        >
          <LogOut class="w-3.5 h-3.5" aria-hidden="true" />
          <span>退出</span>
        </button>
      </div>
      <BuildVersionBadge variant="footer" />
    </div>
  </aside>
</template>
