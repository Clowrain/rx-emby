<script setup lang="ts">
import { onMounted, onUnmounted, shallowRef } from 'vue'
import { Search, Bell, Radio } from 'lucide-vue-next'
import { ingestApi, type IngestStatus } from '../api/ingest'
import IngestStatusBar from './ingest/IngestStatusBar.vue'
import IngestSearchTab from './ingest/IngestSearchTab.vue'
import IngestSubscriptionsTab from './ingest/IngestSubscriptionsTab.vue'
import IngestChannelsTab from './ingest/IngestChannelsTab.vue'

type DiscoverySubTab = 'search' | 'subscriptions' | 'channels'

const SUB_TABS: ReadonlyArray<{
  key: DiscoverySubTab
  label: string
  icon: typeof Search
}> = [
  { key: 'search', label: '聚合搜索', icon: Search },
  { key: 'subscriptions', label: '追剧与关键词订阅', icon: Bell },
  { key: 'channels', label: 'Telegram 频道监控', icon: Radio }
]

const activeSubTab = shallowRef<DiscoverySubTab>('search')
const status = shallowRef<IngestStatus | null>(null)
const statusLoading = shallowRef(false)
const statusError = shallowRef('')

let statusAbortController: AbortController | null = null

async function fetchStatus() {
  statusAbortController?.abort()
  const controller = new AbortController()
  statusAbortController = controller
  statusLoading.value = true
  statusError.value = ''
  try {
    status.value = await ingestApi.getStatus({ signal: controller.signal })
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return
    statusError.value = err instanceof Error ? err.message : String(err)
  } finally {
    if (statusAbortController === controller) {
      statusAbortController = null
    }
    statusLoading.value = false
  }
}

onMounted(() => {
  fetchStatus()
})

onUnmounted(() => {
  statusAbortController?.abort()
})
</script>

<template>
  <section class="space-y-5">
    <IngestStatusBar
      :status="status"
      :loading="statusLoading"
      :error="statusError"
      @refresh="fetchStatus"
    />

    <div class="flex flex-wrap items-center justify-between gap-3">
      <div role="tablist" aria-label="资源发现与订阅功能标签" class="rx-tabs">
        <button
          v-for="tab in SUB_TABS"
          :key="tab.key"
          type="button"
          role="tab"
          :aria-selected="activeSubTab === tab.key"
          class="rx-tab"
          :class="{ 'rx-tab-active': activeSubTab === tab.key }"
          @click="activeSubTab = tab.key"
        >
          <component :is="tab.icon" class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
          <span>{{ tab.label }}</span>
        </button>
      </div>
    </div>

    <IngestSearchTab
      v-show="activeSubTab === 'search'"
      :providers="status?.search_providers ?? []"
    />

    <IngestSubscriptionsTab
      v-if="activeSubTab === 'subscriptions'"
      @mutated="fetchStatus"
    />

    <IngestChannelsTab
      v-if="activeSubTab === 'channels'"
      @mutated="fetchStatus"
    />
  </section>
</template>
