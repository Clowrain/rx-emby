<script setup lang="ts">
import { computed, onMounted, onUnmounted, shallowRef } from 'vue'
import {
  p115Api,
  type P115StageFilter,
  type P115Status,
  type VaultTaskItem
} from '../api/p115'
import P115StatusBar from './p115/P115StatusBar.vue'
import P115ImportForm from './p115/P115ImportForm.vue'
import P115TaskList from './p115/P115TaskList.vue'
import { isCooldownActive } from './p115/p115Formatters'

const PAGE_LIMIT = 20
const POLL_INTERVAL_MS = 5000

const status = shallowRef<P115Status | null>(null)
const statusLoading = shallowRef(false)
const statusError = shallowRef('')

const tasks = shallowRef<readonly VaultTaskItem[]>([])
const total = shallowRef(0)
const stage = shallowRef<P115StageFilter>('')
const offset = shallowRef(0)
const tasksLoading = shallowRef(false)
const tasksError = shallowRef('')

let pollTimer: ReturnType<typeof setTimeout> | null = null
let tasksAbortController: AbortController | null = null
let statusAbortController: AbortController | null = null
let isDisposed = false

const shouldPoll = computed(() => {
  const s = status.value
  if (!s) return false
  return s.pending_count > 0 || s.observing_count > 0 || isCooldownActive(s.cooldown_until)
})

function clearPollTimer() {
  if (pollTimer !== null) {
    clearTimeout(pollTimer)
    pollTimer = null
  }
}

function scheduleNextPoll() {
  clearPollTimer()
  if (isDisposed || document.hidden || !shouldPoll.value) return
  pollTimer = setTimeout(async () => {
    pollTimer = null
    if (isDisposed || document.hidden) return
    await refreshAll(true)
    scheduleNextPoll()
  }, POLL_INTERVAL_MS)
}

async function fetchStatus(silent = false) {
  statusAbortController?.abort()
  const controller = new AbortController()
  statusAbortController = controller
  if (!silent) statusLoading.value = true
  statusError.value = ''
  try {
    status.value = await p115Api.getStatus({ signal: controller.signal })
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

async function fetchTasks(silent = false) {
  tasksAbortController?.abort()
  const controller = new AbortController()
  tasksAbortController = controller
  if (!silent) tasksLoading.value = true
  tasksError.value = ''
  try {
    const res = await p115Api.listTasks(
      {
        stage: stage.value || undefined,
        limit: PAGE_LIMIT,
        offset: offset.value
      },
      { signal: controller.signal }
    )
    tasks.value = Array.isArray(res.items) ? res.items : []
    total.value = typeof res.total === 'number' ? res.total : tasks.value.length
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return
    tasksError.value = err instanceof Error ? err.message : String(err)
  } finally {
    if (tasksAbortController === controller) {
      tasksAbortController = null
    }
    tasksLoading.value = false
  }
}

async function refreshAll(silent = false) {
  await Promise.all([fetchStatus(silent), fetchTasks(silent)])
  scheduleNextPoll()
}

function handleStageChange(nextStage: P115StageFilter) {
  if (stage.value === nextStage) return
  stage.value = nextStage
  offset.value = 0
  fetchTasks()
}

function handleOffsetChange(nextOffset: number) {
  offset.value = nextOffset
  fetchTasks()
}

function handleVisibilityChange() {
  if (document.hidden) {
    clearPollTimer()
    return
  }
  refreshAll(true)
}

onMounted(() => {
  document.addEventListener('visibilitychange', handleVisibilityChange)
  refreshAll()
})

onUnmounted(() => {
  isDisposed = true
  clearPollTimer()
  statusAbortController?.abort()
  tasksAbortController?.abort()
  document.removeEventListener('visibilitychange', handleVisibilityChange)
})
</script>

<template>
  <section aria-label="115 导入" class="space-y-5">
    <P115StatusBar
      :status="status"
      :loading="statusLoading"
      :error="statusError"
      @refresh="refreshAll()"
    />

    <P115ImportForm
      :configured="status ? status.configured : true"
      @imported="refreshAll()"
    />

    <P115TaskList
      :items="tasks"
      :total="total"
      :stage="stage"
      :limit="PAGE_LIMIT"
      :offset="offset"
      :loading="tasksLoading"
      :error="tasksError"
      @update:stage="handleStageChange"
      @update:offset="handleOffsetChange"
      @refresh="fetchTasks()"
      @mutated="refreshAll()"
    />
  </section>
</template>
