<script setup lang="ts">
import { computed } from 'vue'
import {
  ShieldCheck,
  ShieldAlert,
  Clock,
  AlertTriangle,
  RefreshCw,
  HardDrive,
  Eye,
  ListChecks,
  UserCheck
} from 'lucide-vue-next'
import type { P115Status } from '../../api/p115'
import {
  formatDateTime,
  formatRemainingCooldown,
  isCooldownActive
} from './p115Formatters'

const {
  status,
  loading = false,
  error = ''
} = defineProps<{
  status: P115Status | null
  loading?: boolean
  error?: string
}>()

const emit = defineEmits<{
  refresh: []
}>()

const inCooldown = computed(() => isCooldownActive(status?.cooldown_until))
const cooldownRemaining = computed(() => formatRemainingCooldown(status?.cooldown_until))

const metrics = computed(() => [
  {
    key: 'pending',
    label: '排队中',
    value: status?.pending_count ?? 0,
    icon: ListChecks,
    toneClass: 'rx-primary-text'
  },
  {
    key: 'observing',
    label: '观察中',
    value: status?.observing_count ?? 0,
    icon: Eye,
    toneClass: 'rx-accent-2-text'
  },
  {
    key: 'manual_review',
    label: '待人工处理',
    value: status?.manual_review_count ?? 0,
    icon: AlertTriangle,
    toneClass: (status?.manual_review_count ?? 0) > 0 ? 'rx-warn-text' : 'rx-ink-3'
  },
  {
    key: 'temp_files',
    label: '临时周转文件',
    value: status?.temp_files_count ?? 0,
    icon: HardDrive,
    toneClass: 'rx-ink-2'
  }
])
</script>

<template>
  <div class="rx-card p-5 space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex flex-wrap items-center gap-2">
        <span
          class="rx-badge"
          :class="status?.configured ? 'rx-badge-live' : 'rx-badge-danger'"
        >
          <ShieldCheck v-if="status?.configured" class="w-3.5 h-3.5" aria-hidden="true" />
          <ShieldAlert v-else class="w-3.5 h-3.5" aria-hidden="true" />
          <span>VIP 账号：{{ status?.configured ? '已配置' : '未配置' }}</span>
        </span>

        <span
          class="rx-badge"
          :class="status?.has_browse_account ? 'rx-badge-primary' : ''"
        >
          <UserCheck class="w-3.5 h-3.5" aria-hidden="true" />
          <span>辅助只读号：{{ status?.has_browse_account ? '已配置' : '未配置' }}</span>
        </span>

        <span
          v-if="inCooldown"
          class="rx-badge rx-badge-warn"
        >
          <Clock class="w-3.5 h-3.5" aria-hidden="true" />
          <span>115 暂停接收任务</span>
        </span>
        <span
          v-else-if="status"
          class="rx-badge rx-badge-live"
        >
          <span>可以接收任务</span>
        </span>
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
      v-if="inCooldown"
      role="alert"
      class="rounded-xl px-4 py-3 border border-[var(--rx-warn-border)] bg-[var(--rx-warn-soft)] flex flex-wrap items-start justify-between gap-2 text-xs"
    >
      <div class="flex items-start gap-2.5 min-w-0">
        <AlertTriangle class="w-4 h-4 rx-warn-text shrink-0 mt-0.5" aria-hidden="true" />
        <div class="space-y-0.5 min-w-0">
          <div class="font-semibold rx-ink">
            115 暂停接收任务，预计恢复时间 {{ formatDateTime(status?.cooldown_until) }}（剩余 {{ cooldownRemaining }}）
          </div>
          <p class="rx-ink-2 break-words">
            冷却原因：{{ status?.cooldown_reason || '触发 115 频控保护，到期后自动恢复调度' }}
          </p>
        </div>
      </div>
    </div>

    <div
      v-if="error"
      role="alert"
      class="rounded-xl px-4 py-2.5 border border-[var(--rx-danger-border)] bg-[var(--rx-danger-soft)] text-xs rx-danger-text"
    >
      状态加载失败：{{ error }}
    </div>

    <div class="grid grid-cols-2 lg:grid-cols-4 gap-3">
      <div
        v-for="item in metrics"
        :key="item.key"
        class="rx-well px-4 py-3 flex items-center justify-between gap-3"
      >
        <div class="min-w-0">
          <div class="text-[11px] rx-ink-3">{{ item.label }}</div>
          <div class="text-xl font-bold font-mono tabular-nums rx-ink mt-0.5">
            {{ item.value.toLocaleString() }}
          </div>
        </div>
        <component :is="item.icon" class="w-5 h-5 shrink-0" :class="item.toneClass" aria-hidden="true" />
      </div>
    </div>
  </div>
</template>
