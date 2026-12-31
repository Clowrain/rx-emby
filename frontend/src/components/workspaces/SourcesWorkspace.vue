<script setup>
import { defineAsyncComponent } from 'vue'
import { CloudDownload, Compass, ListTodo } from 'lucide-vue-next'
import WorkspaceSegmentedBar from './WorkspaceSegmentedBar.vue'

const P115ImportTab = defineAsyncComponent(() => import('../P115ImportTab.vue'))
const IngestDiscoveryTab = defineAsyncComponent(() => import('../IngestDiscoveryTab.vue'))
const TaskCenterTab = defineAsyncComponent(() => import('../TaskCenterTab.vue'))

defineProps({
  activeSubTab: {
    type: String,
    default: 'p115'
  }
})

const emit = defineEmits(['update:activeSubTab'])

const tabs = [
  { key: 'p115', label: '115 导入', icon: CloudDownload },
  { key: 'discovery', label: '发现与订阅', icon: Compass },
  { key: 'xiaoya', label: '小雅同步', icon: ListTodo }
]
</script>

<template>
  <section class="space-y-4 min-w-0">
    <WorkspaceSegmentedBar
      :tabs="tabs"
      :model-value="activeSubTab"
      aria-label="片源接入切换"
      @update:model-value="emit('update:activeSubTab', $event)"
    />

    <P115ImportTab v-if="activeSubTab === 'p115'" />
    <IngestDiscoveryTab v-else-if="activeSubTab === 'discovery'" />
    <TaskCenterTab v-else-if="activeSubTab === 'xiaoya'" />
  </section>
</template>
