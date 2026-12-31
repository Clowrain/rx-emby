<script setup lang="ts">
import { computed, reactive, shallowRef } from 'vue'
import {
  ChevronDown,
  ChevronRight,
  RotateCcw,
  ShieldAlert,
  XCircle,
  RefreshCw,
  Loader2,
  History
} from 'lucide-vue-next'
import {
  p115Api,
  type P115StageFilter,
  type VaultTaskEvent,
  type VaultTaskItem
} from '../../api/p115'
import { useConfirm, useToast } from '../../composables/useToast'
import {
  STAGE_FILTER_OPTIONS,
  canCancelTask,
  canRetryTask,
  formatDateTime,
  getEventStatusBadge,
  getStageBadge,
  getTaskError,
  getTaskKindLabel,
  getTaskModeLabel,
  getTaskObserveUntil,
  getTaskReceiveCode,
  getTaskShareCode,
  getTaskSourceUrl,
  isUncertainTask
} from './p115Formatters'

const {
  items,
  total,
  stage,
  limit,
  offset,
  loading = false,
  error = ''
} = defineProps<{
  items: readonly VaultTaskItem[]
  total: number
  stage: P115StageFilter
  limit: number
  offset: number
  loading?: boolean
  error?: string
}>()

const emit = defineEmits<{
  'update:stage': [stage: P115StageFilter]
  'update:offset': [offset: number]
  refresh: []
  mutated: []
}>()

const toast = useToast()
const confirmModal = useConfirm()

const expandedTaskIds = reactive<Record<number, boolean>>({})
const eventsByTask = reactive<Record<number, VaultTaskEvent[]>>({})
const eventsLoading = reactive<Record<number, boolean>>({})
const eventsError = reactive<Record<number, string>>({})
const busyTaskId = shallowRef<number | null>(null)

const currentPage = computed(() => Math.floor(offset / limit) + 1)
const totalPages = computed(() => Math.max(1, Math.ceil(total / limit)))
const hasPrevPage = computed(() => offset > 0)
const hasNextPage = computed(() => offset + limit < total)

async function loadEvents(taskId: number) {
  eventsLoading[taskId] = true
  eventsError[taskId] = ''
  try {
    const res = await p115Api.listTaskEvents(taskId)
    eventsByTask[taskId] = Array.isArray(res.items) ? res.items : []
  } catch (err) {
    eventsError[taskId] = err instanceof Error ? err.message : String(err)
  } finally {
    eventsLoading[taskId] = false
  }
}

function toggleExpand(taskId: number) {
  const next = !expandedTaskIds[taskId]
  expandedTaskIds[taskId] = next
  if (next && !eventsByTask[taskId] && !eventsLoading[taskId]) {
    loadEvents(taskId)
  }
}

async function handleRetry(task: VaultTaskItem) {
  if (busyTaskId.value !== null) return
  busyTaskId.value = task.id
  try {
    const res = await p115Api.retryTask(task.id, false)
    if (res.ok) {
      toast.success(`任务 #${task.id} 已重新加入队列`)
      if (expandedTaskIds[task.id]) loadEvents(task.id)
      emit('mutated')
    } else {
      toast.warn(`任务 #${task.id} 当前状态不可重试`)
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`重试任务 #${task.id} 失败：${message}`)
  } finally {
    busyTaskId.value = null
  }
}

async function handleForceRetry(task: VaultTaskItem) {
  if (busyTaskId.value !== null) return
  const ok = await confirmModal({
    title: `强制重试任务 #${task.id}`,
    message:
      '该任务上一步的执行结果未确认。强制重试可能重复创建网盘文件或分享链接，请先展开事件日志确认网盘现场后再继续。',
    confirmText: '确认强制重试',
    danger: true
  })
  if (!ok) return

  busyTaskId.value = task.id
  try {
    const res = await p115Api.retryTask(task.id, true)
    if (res.ok) {
      toast.success(`任务 #${task.id} 已强制重新排队`)
      if (expandedTaskIds[task.id]) loadEvents(task.id)
      emit('mutated')
    } else {
      toast.warn(`任务 #${task.id} 强制重试未生效`)
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`强制重试任务 #${task.id} 失败：${message}`)
  } finally {
    busyTaskId.value = null
  }
}

async function handleCancel(task: VaultTaskItem) {
  if (busyTaskId.value !== null) return
  const ok = await confirmModal({
    title: `取消排队任务 #${task.id}`,
    message: '取消后任务将停止调度，不会再执行转存或入库操作。',
    confirmText: '确认取消',
    danger: true
  })
  if (!ok) return

  busyTaskId.value = task.id
  try {
    const res = await p115Api.cancelTask(task.id)
    if (res.ok) {
      toast.info(`任务 #${task.id} 已取消`)
      if (expandedTaskIds[task.id]) loadEvents(task.id)
      emit('mutated')
    } else {
      toast.warn(`任务 #${task.id} 已开始执行或结束，无法取消`)
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    toast.error(`取消任务 #${task.id} 失败：${message}`)
  } finally {
    busyTaskId.value = null
  }
}
</script>

<template>
  <div class="rx-card overflow-hidden">
    <!-- 顶部筛选栏 -->
    <div class="px-5 py-4 border-b border-[var(--rx-border)] flex flex-wrap items-center justify-between gap-3">
      <div class="flex flex-wrap items-center gap-1.5" role="tablist" aria-label="按阶段筛选任务">
        <button
          v-for="opt in STAGE_FILTER_OPTIONS"
          :key="opt.value || 'all'"
          type="button"
          role="tab"
          :aria-selected="stage === opt.value"
          class="rx-btn px-3 py-1.5 text-xs"
          :class="stage === opt.value ? 'rx-btn-primary' : ''"
          @click="emit('update:stage', opt.value)"
        >
          {{ opt.label }}
        </button>
      </div>

      <div class="flex items-center gap-2 text-xs rx-ink-3 font-mono tabular-nums">
        <span>共 {{ total.toLocaleString() }} 条</span>
        <button
          type="button"
          :disabled="loading"
          class="rx-btn px-2.5 py-1.5"
          @click="emit('refresh')"
        >
          <RefreshCw class="w-3.5 h-3.5" :class="{ 'animate-spin': loading }" aria-hidden="true" />
          <span>刷新列表</span>
        </button>
      </div>
    </div>

    <div
      v-if="error"
      role="alert"
      class="mx-5 mt-4 rounded-xl px-4 py-2.5 border border-[var(--rx-danger-border)] bg-[var(--rx-danger-soft)] text-xs rx-danger-text"
    >
      任务列表加载失败：{{ error }}
    </div>

    <!-- 任务队列表格 -->
    <div tabindex="0" role="region" aria-label="115 导入任务队列" class="overflow-x-auto">
      <table class="w-full text-left border-collapse">
        <thead class="bg-[var(--rx-surface-well)] text-xs rx-ink-3 border-b border-[var(--rx-border)]">
          <tr>
            <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap">任务</th>
            <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">模式</th>
            <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">类型</th>
            <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">阶段</th>
            <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">自有分享码</th>
            <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">观察期截止</th>
            <th scope="col" class="px-3 py-3 font-semibold whitespace-nowrap">错误信息</th>
            <th scope="col" class="px-4 py-3 font-semibold whitespace-nowrap text-right">操作</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-[var(--rx-border)] text-xs">
          <tr v-if="loading && items.length === 0">
            <td colspan="8" class="px-5 py-10 text-center rx-ink-3">
              <span class="inline-flex items-center gap-2">
                <Loader2 class="w-4 h-4 animate-spin rx-primary-text" aria-hidden="true" />
                <span>正在加载任务列表…</span>
              </span>
            </td>
          </tr>
          <tr v-else-if="items.length === 0">
            <td colspan="8" class="px-5 py-10 text-center rx-ink-3">
              {{ stage ? '此状态下没有任务。可切换到「全部」查看其他任务。' : '还没有导入任务。粘贴链接后即可提交导入。' }}
            </td>
          </tr>

          <template v-for="task in items" :key="task.id">
            <tr class="hover:bg-[var(--rx-hover-wash)] transition-colors align-top">
              <td class="px-4 py-3 min-w-[200px] max-w-[280px]">
                <button
                  type="button"
                  :aria-expanded="Boolean(expandedTaskIds[task.id])"
                  class="flex items-start gap-2 text-left w-full cursor-pointer group"
                  @click="toggleExpand(task.id)"
                >
                  <ChevronDown
                    v-if="expandedTaskIds[task.id]"
                    class="w-4 h-4 rx-primary-text shrink-0 mt-0.5"
                    aria-hidden="true"
                  />
                  <ChevronRight
                    v-else
                    class="w-4 h-4 rx-ink-3 group-hover:text-[var(--rx-ink)] shrink-0 mt-0.5"
                    aria-hidden="true"
                  />
                  <span class="min-w-0">
                    <span class="block font-mono font-semibold rx-ink tabular-nums">
                      #{{ task.id }}
                      <span v-if="task.title" class="font-sans font-medium ml-1">{{ task.title }}</span>
                    </span>
                    <span
                      v-if="getTaskSourceUrl(task)"
                      class="block text-[11px] font-mono rx-ink-3 truncate mt-0.5"
                      :title="getTaskSourceUrl(task)"
                    >
                      {{ getTaskSourceUrl(task) }}
                    </span>
                  </span>
                </button>
              </td>

              <td class="px-3 py-3 whitespace-nowrap rx-ink-2">
                {{ getTaskModeLabel(task.mode) }}
              </td>

              <td class="px-3 py-3 whitespace-nowrap rx-ink-2">
                {{ getTaskKindLabel(task) }}
              </td>

              <td class="px-3 py-3 whitespace-nowrap">
                <span :class="getStageBadge(task.stage).className">
                  {{ getStageBadge(task.stage).label }}
                </span>
              </td>

              <td class="px-3 py-3 whitespace-nowrap font-mono rx-ink-2">
                <template v-if="getTaskShareCode(task)">
                  <span>{{ getTaskShareCode(task) }}</span>
                  <span v-if="getTaskReceiveCode(task)" class="rx-ink-3 ml-1">
                    ({{ getTaskReceiveCode(task) }})
                  </span>
                </template>
                <span v-else class="rx-ink-3">-</span>
              </td>

              <td class="px-3 py-3 whitespace-nowrap font-mono tabular-nums rx-ink-2">
                {{ formatDateTime(getTaskObserveUntil(task)) }}
              </td>

              <td class="px-3 py-3 min-w-[160px] max-w-[280px]">
                <p
                  v-if="getTaskError(task)"
                  class="text-[11px] font-mono rx-danger-text break-words leading-relaxed"
                >
                  {{ getTaskError(task) }}
                </p>
                <span v-else class="rx-ink-3">-</span>
              </td>

              <td class="px-4 py-3 whitespace-nowrap text-right">
                <div class="inline-flex items-center justify-end gap-1.5">
                  <button
                    v-if="canRetryTask(task.stage)"
                    type="button"
                    :disabled="busyTaskId === task.id"
                    class="rx-btn rx-btn-soft px-2.5 py-1 text-[11px]"
                    @click="handleRetry(task)"
                  >
                    <RotateCcw class="w-3 h-3" aria-hidden="true" />
                    <span>重试</span>
                  </button>

                  <button
                    v-else-if="isUncertainTask(task.stage)"
                    type="button"
                    :disabled="busyTaskId === task.id"
                    class="rx-btn rx-btn-warn px-2.5 py-1 text-[11px]"
                    @click="handleForceRetry(task)"
                  >
                    <ShieldAlert class="w-3 h-3" aria-hidden="true" />
                    <span>强制重试</span>
                  </button>

                  <button
                    v-if="canCancelTask(task.stage)"
                    type="button"
                    :disabled="busyTaskId === task.id"
                    class="rx-btn rx-btn-danger px-2.5 py-1 text-[11px]"
                    @click="handleCancel(task)"
                  >
                    <XCircle class="w-3 h-3" aria-hidden="true" />
                    <span>取消</span>
                  </button>

                  <button
                    type="button"
                    class="rx-btn px-2.5 py-1 text-[11px]"
                    @click="toggleExpand(task.id)"
                  >
                    <History class="w-3 h-3" aria-hidden="true" />
                    <span>{{ expandedTaskIds[task.id] ? '收起日志' : '事件日志' }}</span>
                  </button>
                </div>
              </td>
            </tr>

            <!-- 展开后的不可变事件时间线 -->
            <tr v-if="expandedTaskIds[task.id]" class="bg-[var(--rx-surface-well)]">
              <td colspan="8" class="px-5 py-4">
                <div class="flex items-center justify-between gap-2 mb-3">
                  <div class="text-xs font-semibold rx-ink flex items-center gap-1.5">
                    <History class="w-3.5 h-3.5 rx-primary-text" aria-hidden="true" />
                    <span>任务 #{{ task.id }} 不可变事件时间线</span>
                  </div>
                  <button
                    type="button"
                    :disabled="eventsLoading[task.id]"
                    class="rx-btn px-2.5 py-1 text-[11px]"
                    @click="loadEvents(task.id)"
                  >
                    <RefreshCw
                      class="w-3 h-3"
                      :class="{ 'animate-spin': eventsLoading[task.id] }"
                      aria-hidden="true"
                    />
                    <span>刷新日志</span>
                  </button>
                </div>

                <div v-if="eventsLoading[task.id] && !(eventsByTask[task.id]?.length)" class="py-3 text-xs rx-ink-3 flex items-center gap-2">
                  <Loader2 class="w-3.5 h-3.5 animate-spin rx-primary-text" aria-hidden="true" />
                  <span>正在加载事件日志…</span>
                </div>

                <div
                  v-else-if="eventsError[task.id]"
                  class="text-xs rx-danger-text py-2"
                >
                  事件日志加载失败：{{ eventsError[task.id] }}
                </div>

                <div
                  v-else-if="!eventsByTask[task.id] || eventsByTask[task.id].length === 0"
                  class="text-xs rx-ink-3 py-2"
                >
                  暂无事件记录。
                </div>

                <ol v-else class="space-y-2 border-l-2 border-[var(--rx-border-strong)] pl-4 ml-1.5">
                  <li
                    v-for="ev in eventsByTask[task.id]"
                    :key="ev.id"
                    class="relative text-xs space-y-0.5"
                  >
                    <span
                      class="absolute -left-[21px] top-1.5 w-2 h-2 rounded-full bg-[var(--rx-primary)]"
                      aria-hidden="true"
                    ></span>
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="font-mono font-semibold rx-ink">{{ ev.operation }}</span>
                      <span :class="getEventStatusBadge(ev.status).className">
                        {{ getEventStatusBadge(ev.status).label }}
                      </span>
                      <span class="font-mono text-[11px] rx-ink-3 tabular-nums">
                        {{ formatDateTime(ev.created_at) }}
                      </span>
                    </div>
                    <p v-if="ev.message" class="text-[11px] rx-ink-2 break-words leading-relaxed font-mono">
                      {{ ev.message }}
                    </p>
                  </li>
                </ol>
              </td>
            </tr>
          </template>
        </tbody>
      </table>
    </div>

    <!-- 分页条 -->
    <div
      v-if="total > limit"
      class="px-5 py-3 border-t border-[var(--rx-border)] flex items-center justify-between gap-3 text-xs rx-ink-3"
    >
      <span class="font-mono tabular-nums">
        第 {{ currentPage }} / {{ totalPages }} 页
      </span>
      <div class="flex items-center gap-2">
        <button
          type="button"
          :disabled="!hasPrevPage || loading"
          class="rx-btn px-3 py-1.5 text-xs"
          @click="emit('update:offset', Math.max(0, offset - limit))"
        >
          上一页
        </button>
        <button
          type="button"
          :disabled="!hasNextPage || loading"
          class="rx-btn px-3 py-1.5 text-xs"
          @click="emit('update:offset', offset + limit)"
        >
          下一页
        </button>
      </div>
    </div>
  </div>
</template>
