<script setup lang="ts">
import { computed } from 'vue'
import {
  Bot,
  Bell,
  Radio,
  Clock,
  RefreshCw,
  Search
} from 'lucide-vue-next'
import type { IngestStatus } from '../../api/ingest'
import { formatDateTime } from './ingestFormatters'

const {
  status,
  loading = false,
  error = ''
} = defineProps<{
  status: IngestStatus | null
  loading?: boolean
  error?: string
}>()

const emit = defineEmits<{
  refresh: []
}>()

const botBadge = computed(() => {
  if (!status) {
    return { label: 'Telegram Bot：读取中', className: 'rx-badge' }
  }
  if (!status.telegram_enabled) {
    return { label: 'Telegram Bot：未启用', className: 'rx-badge' }
  }
  if (status.bot_running) {
    return { label: 'Telegram Bot：运行中', className: 'rx-badge rx-badge-live' }
  }
  return { label: 'Telegram Bot：未运行', className: 'rx-badge rx-badge-warn' }
})

const providers = computed(() => status?.search_providers ?? [])

const lastPollText = computed(() =>
  status?.last_poll_at ? formatDateTime(status.last_poll_at) : '尚未巡检'
)
</script>

<template>
  <div class="rx-card p-5 space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex flex-wrap items-center gap-2 min-w-0">
        <span :class="botBadge.className">
          <Bot class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
          <span>{{ botBadge.label }}</span>
        </span>

        <span class="inline-flex items-center gap-1.5 text-xs rx-ink-3">
          <Search class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
          <span>搜索源：</span>
        </span>

        <template v-if="providers.length > 0">
          <span
            v-for="provider in providers"
            :key="provider"
            class="rx-badge rx-badge-primary font-mono"
          >
            {{ provider }}
          </span>
        </template>
        <span v-else class="rx-badge">未接入搜索源</span>
      </div>

      <button
        type="button"
        :disabled="loading"
        class="rx-btn"
        @click="emit('refresh')"
      >
        <RefreshCw class="w-3.5 h-3.5" :class="{ 'animate-spin': loading }" aria-hidden="true" />
        <span>刷新状态</span>
      </button>
    </div>

    <div
      v-if="error"
      role="alert"
      class="rounded-xl px-4 py-2.5 border border-[var(--rx-danger-border)] bg-[var(--rx-danger-soft)] text-xs rx-danger-text"
    >
      状态加载失败：{{ error }}
    </div>

    <div class="grid grid-cols-1 sm:grid-cols-3 gap-3">
      <div class="rx-well px-4 py-3 flex items-center justify-between gap-3">
        <div class="min-w-0">
          <div class="text-[11px] rx-ink-3">启用订阅</div>
          <div class="text-xl font-bold font-mono tabular-nums rx-ink mt-0.5">
            {{ (status?.active_subscriptions ?? 0).toLocaleString() }}
          </div>
        </div>
        <Bell class="w-5 h-5 rx-primary-text shrink-0" aria-hidden="true" />
      </div>

      <div class="rx-well px-4 py-3 flex items-center justify-between gap-3">
        <div class="min-w-0">
          <div class="text-[11px] rx-ink-3">频道监控规则</div>
          <div class="text-xl font-bold font-mono tabular-nums rx-ink mt-0.5">
            {{ (status?.active_channel_rules ?? 0).toLocaleString() }}
          </div>
        </div>
        <Radio class="w-5 h-5 rx-accent-2-text shrink-0" aria-hidden="true" />
      </div>

      <div class="rx-well px-4 py-3 flex items-center justify-between gap-3">
        <div class="min-w-0">
          <div class="text-[11px] rx-ink-3">上次巡检</div>
          <div class="text-sm font-semibold font-mono tabular-nums rx-ink mt-1 truncate" :title="lastPollText">
            {{ lastPollText }}
          </div>
        </div>
        <Clock class="w-5 h-5 rx-ink-3 shrink-0" aria-hidden="true" />
      </div>
    </div>
  </div>
</template>
