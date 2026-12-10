<template>
  <section class="space-y-5">
    <!-- 方案 A 原生：外观与主题色板设置卡 -->
    <div class="rx-card p-5 sm:p-6 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 class="text-sm sm:text-base font-bold rx-ink flex items-center gap-2">
            <Palette class="w-4 h-4 rx-primary-text" aria-hidden="true" />
            <span>外观与主题配色</span>
          </h2>
          <p class="text-xs rx-ink-3 mt-0.5">
            自由切换明暗模式与 5 套非翡翠绿主题色板，自动持久化保存并全站实时生效。
          </p>
        </div>

        <!-- 三段明暗模式开关 -->
        <div class="rx-tabs" role="radiogroup" aria-label="明暗主题模式">
          <button
            v-for="mode in themeModes"
            :key="mode.key"
            type="button"
            role="radio"
            :aria-checked="themeMode === mode.key"
            @click="setThemeMode(mode.key)"
            class="rx-tab inline-flex items-center gap-1.5"
            :class="{ 'rx-tab-active': themeMode === mode.key }"
          >
            <Monitor v-if="mode.key === 'system'" class="w-3.5 h-3.5" aria-hidden="true" />
            <Moon v-else-if="mode.key === 'dark'" class="w-3.5 h-3.5" aria-hidden="true" />
            <Sun v-else class="w-3.5 h-3.5" aria-hidden="true" />
            <span>{{ mode.label }}</span>
          </button>
        </div>
      </div>

      <!-- 5 套精选色板预览卡 -->
      <div class="grid grid-cols-2 sm:grid-cols-5 gap-2.5" role="radiogroup" aria-label="主题色板预设">
        <button
          v-for="p in palettes"
          :key="p.key"
          type="button"
          role="radio"
          :aria-checked="palette === p.key"
          @click="setPalette(p.key)"
          class="cursor-pointer rounded-2xl border p-3 text-left transition-all flex flex-col gap-2"
          :class="
            palette === p.key
              ? 'bg-[var(--rx-primary-soft)] border-[var(--rx-primary)] shadow-sm'
              : 'bg-[var(--rx-surface-well)] border-[var(--rx-border)] hover:border-[var(--rx-border-strong)]'
          "
        >
          <div class="flex items-center justify-between gap-2">
            <span
              class="w-7 h-7 rounded-full shadow-md shrink-0 ring-1 ring-white/25"
              :style="{ background: p.orb }"
            ></span>
            <span
              v-if="palette === p.key"
              class="rx-badge rx-badge-primary text-[10px] py-0 px-1.5"
            >
              当前
            </span>
          </div>
          <div>
            <div class="text-xs font-bold" :class="palette === p.key ? 'rx-primary-text' : 'rx-ink'">
              {{ p.name }}
            </div>
            <div class="text-[10.5px] rx-ink-3 mt-0.5 truncate">{{ p.note }}</div>
          </div>
        </button>
      </div>
    </div>

    <!-- 系统核心热配置分组切换 -->
    <div class="rx-card p-3.5 sm:p-4 flex flex-wrap gap-2 items-center">
      <div role="tablist" aria-label="系统核心设置分组" class="rx-tabs">
        <button
          v-for="sec in sections"
          :key="sec.key"
          type="button"
          role="tab"
          :aria-selected="activeSection === sec.key"
          @click="activeSection = sec.key"
          class="rx-tab inline-flex items-center gap-2"
          :class="{ 'rx-tab-active': activeSection === sec.key }"
        >
          <component :is="sec.icon" class="w-3.5 h-3.5 shrink-0" :stroke-width="1.9" aria-hidden="true" />
          <span>{{ sec.title }}</span>
        </button>
      </div>
    </div>

    <AssetMigrationPanel v-if="activeSection === 'migration'" />

    <ConfigGroupPanel
      v-else
      :key="currentSectionMeta.key"
      :prefix="currentSectionMeta.prefix"
      :title="currentSectionMeta.title"
      :description="currentSectionMeta.desc"
      :icon="currentSectionMeta.icon"
      @saved="$emit('saved')"
    />
  </section>
</template>

<script setup>
import { ref, computed } from 'vue'
import { Link2, Crosshair, FileJson, Palette, Sun, Moon, Monitor } from 'lucide-vue-next'
import { useTheme } from '../composables/useTheme'
import ConfigGroupPanel from './ConfigGroupPanel.vue'
import AssetMigrationPanel from './recognizer/AssetMigrationPanel.vue'

defineEmits(['saved'])

const { themeMode, themeModes, palette, palettes, setThemeMode, setPalette } = useTheme()

const activeSection = ref('alist')

const sections = [
  {
    key: 'alist',
    icon: Link2,
    title: '小雅 / AList 网关',
    prefix: 'alist.',
    desc: '配置内网小雅或 AList 服务地址、自动登录凭据以及 302 网盘直链内存缓存有效期。'
  },
  {
    key: 'tmdb',
    icon: Crosshair,
    title: 'TMDB 与网络代理',
    prefix: 'tmdb.',
    desc: '配置 TMDB API 密钥、HTTP/SOCKS5 代理、自定义镜像域名与令牌桶限流速率。'
  },
  {
    key: 'migration',
    icon: FileJson,
    title: '数据备份与迁移',
    prefix: '',
    desc: '导出或导入全库已刮削元数据、用户播放进度与历史绑定快照，实现大版本零 API 无损迁移。'
  }
]

const currentSectionMeta = computed(
  () => sections.find(s => s.key === activeSection.value) || sections[0]
)
</script>
