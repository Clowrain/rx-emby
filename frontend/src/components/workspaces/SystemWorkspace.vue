<script setup>
import { computed, defineAsyncComponent } from 'vue'
import { Server, Cpu, HardDrive } from 'lucide-vue-next'
import WorkspaceSegmentedBar from './WorkspaceSegmentedBar.vue'

const HotConfigTab = defineAsyncComponent(() => import('../HotConfigTab.vue'))
const ResourceMonitorTab = defineAsyncComponent(() => import('../ResourceMonitorTab.vue'))
const ImageCacheTab = defineAsyncComponent(() => import('../ImageCacheTab.vue'))

const props = defineProps({
  activeSubTab: {
    type: String,
    default: 'config'
  },
  cacheUsedMb: {
    type: Number,
    default: null
  }
})

const emit = defineEmits(['update:activeSubTab', 'saved'])

const tabs = computed(() => [
  { key: 'config', label: '系统设置', icon: Server },
  { key: 'resources', label: '资源与存储', icon: Cpu },
  {
    key: 'cache',
    label: '图片缓存',
    icon: HardDrive,
    badge: props.cacheUsedMb !== null && props.cacheUsedMb > 0 ? `${props.cacheUsedMb} MB` : null
  }
])
</script>

<template>
  <section class="space-y-4 min-w-0">
    <WorkspaceSegmentedBar
      :tabs="tabs"
      :model-value="activeSubTab"
      aria-label="系统与维护切换"
      @update:model-value="emit('update:activeSubTab', $event)"
    />

    <HotConfigTab v-if="activeSubTab === 'config'" @saved="emit('saved')" />
    <ResourceMonitorTab v-else-if="activeSubTab === 'resources'" />
    <ImageCacheTab v-else-if="activeSubTab === 'cache'" @saved="emit('saved')" />
  </section>
</template>
