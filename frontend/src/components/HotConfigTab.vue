<template>
  <section class="space-y-5">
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
import { Link2, Crosshair, FileJson } from 'lucide-vue-next'
import ConfigGroupPanel from './ConfigGroupPanel.vue'
import AssetMigrationPanel from './recognizer/AssetMigrationPanel.vue'

defineEmits(['saved'])

const activeSection = ref('alist')

const sections = [
  {
    key: 'alist',
    icon: Link2,
    title: '小雅 / AList 网关',
    prefix: 'alist.',
    desc: '设置小雅或 AList 服务地址、登录凭据以及网盘直链缓存时长。'
  },
  {
    key: 'tmdb',
    icon: Crosshair,
    title: 'TMDB 与网络代理',
    prefix: 'tmdb.',
    desc: '设置 TMDB API 密钥、网络代理、镜像地址与请求频率上限。'
  },
  {
    key: 'migration',
    icon: FileJson,
    title: '数据备份与迁移',
    prefix: '',
    desc: '导出或导入已匹配作品信息、播放进度与手动绑定记录，换机或升级时无需重新匹配。'
  }
]

const currentSectionMeta = computed(
  () => sections.find(s => s.key === activeSection.value) || sections[0]
)
</script>
