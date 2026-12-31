<script setup>
import { computed, defineAsyncComponent } from 'vue'
import { Users, Activity } from 'lucide-vue-next'
import WorkspaceSegmentedBar from './WorkspaceSegmentedBar.vue'

const UsersAndSessionsTab = defineAsyncComponent(() => import('../UsersAndSessionsTab.vue'))
const ActiveSessionsTab = defineAsyncComponent(() => import('../ActiveSessionsTab.vue'))

const props = defineProps({
  activeSubTab: {
    type: String,
    default: 'accounts'
  },
  activeSessionsCount: {
    type: Number,
    default: 0
  }
})

const emit = defineEmits(['update:activeSubTab'])

const tabs = computed(() => [
  { key: 'accounts', label: '用户与权限', icon: Users },
  {
    key: 'sessions',
    label: '实时会话',
    icon: Activity,
    badge: props.activeSessionsCount > 0 ? props.activeSessionsCount : null,
    badgeActive: props.activeSessionsCount > 0
  }
])
</script>

<template>
  <section class="space-y-4 min-w-0">
    <WorkspaceSegmentedBar
      :tabs="tabs"
      :model-value="activeSubTab"
      aria-label="用户与会话切换"
      @update:model-value="emit('update:activeSubTab', $event)"
    />

    <UsersAndSessionsTab v-if="activeSubTab === 'accounts'" />
    <ActiveSessionsTab v-else-if="activeSubTab === 'sessions'" />
  </section>
</template>
