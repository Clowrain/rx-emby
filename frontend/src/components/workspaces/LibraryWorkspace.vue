<script setup>
import { computed, defineAsyncComponent } from 'vue'
import { Film, Sparkles, Image as ImageIcon } from 'lucide-vue-next'
import WorkspaceSegmentedBar from './WorkspaceSegmentedBar.vue'

const PosterWallTab = defineAsyncComponent(() => import('../PosterWallTab.vue'))
const VirtualLibrariesTab = defineAsyncComponent(() => import('../VirtualLibrariesTab.vue'))
const BaseCoversTab = defineAsyncComponent(() => import('../BaseCoversTab.vue'))

const props = defineProps({
  activeSubTab: {
    type: String,
    default: 'poster'
  },
  posterInitialCategory: {
    type: String,
    default: ''
  },
  posterInitialStatus: {
    type: String,
    default: ''
  },
  posterInitialVlibId: {
    type: [Number, String],
    default: null
  },
  mediaCount: {
    type: Number,
    default: null
  },
  vlibCount: {
    type: Number,
    default: null
  }
})

const emit = defineEmits(['update:activeSubTab', 'open-detail', 'open-xiaoya'])

const tabs = computed(() => [
  {
    key: 'poster',
    label: '海报墙',
    icon: Film,
    badge: props.mediaCount
  },
  {
    key: 'vlib',
    label: '自定义栏目',
    icon: Sparkles,
    badge: props.vlibCount
  },
  {
    key: 'covers',
    label: '库封面',
    icon: ImageIcon
  }
])
</script>

<template>
  <section class="space-y-4 min-w-0">
    <WorkspaceSegmentedBar
      :tabs="tabs"
      :model-value="activeSubTab"
      aria-label="片库与栏目切换"
      @update:model-value="emit('update:activeSubTab', $event)"
    />

    <PosterWallTab
      v-if="activeSubTab === 'poster'"
      :initial-category="posterInitialCategory"
      :initial-status="posterInitialStatus"
      :initial-vlib-id="posterInitialVlibId"
      @open-detail="emit('open-detail', $event)"
    />
    <VirtualLibrariesTab
      v-else-if="activeSubTab === 'vlib'"
      @open-tasks="emit('open-xiaoya')"
    />
    <BaseCoversTab v-else-if="activeSubTab === 'covers'" />
  </section>
</template>
