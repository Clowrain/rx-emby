import { reactive, getCurrentInstance, onMounted, onUnmounted } from 'vue'
import { adminApi } from '../api/admin'

function emptyStatus() {
  return {
    status: 'idle',
    running: false,
    paused: false,
    can_resume_auto: false,
    task_name: null,
    current_item: null,
    batch_total: 0,
    batch_done: 0,
    batch_succeeded: 0,
    batch_failed: 0,
    pending_remaining: 0,
    percent: null,
    history: []
  }
}

// 全局唯一的刮削状态快照：所有页面共享，避免多组件各自轮询同一接口
export const scrapeStatusState = reactive(emptyStatus())

let subscribers = 0
let timer = null
let inflight = null

function isActive() {
  return subscribers > 0
}

function resolveDelay() {
  if (scrapeStatusState.status === 'running') return 2000
  if (scrapeStatusState.status === 'paused') return 4000
  return 10000
}

function clearTimer() {
  if (timer) {
    clearTimeout(timer)
    timer = null
  }
}

// 串行 setTimeout 链：每次请求结束后才调度下一次，避免请求堆积
function schedule(delay) {
  clearTimer()
  if (!isActive() || document.hidden) return
  timer = setTimeout(runPoll, delay ?? resolveDelay())
}

async function runPoll() {
  timer = null
  if (!isActive() || document.hidden) return
  await refreshStatus()
}

function fetchStatus() {
  if (inflight) return inflight
  inflight = adminApi
    .getScrapeStatus()
    .then((res) => {
      applyStatus(res)
      return res
    })
    .finally(() => {
      inflight = null
    })
  return inflight
}

// 供暂停/恢复/取消/启动等外部操作立即同步共享状态
export function applyStatus(next) {
  if (!next || typeof next !== 'object') return scrapeStatusState
  Object.assign(scrapeStatusState, next)
  if (isActive()) schedule()
  return scrapeStatusState
}

// force 为 true 时即使当前无订阅者也会请求一次（手动刷新场景）
export async function refreshStatus(force = false) {
  if (!isActive() && !force) return null
  try {
    return await fetchStatus()
  } catch {
    return null
  } finally {
    if (isActive()) schedule()
  }
}

function handleVisibilityChange() {
  if (document.hidden) {
    clearTimer()
    return
  }
  if (isActive()) refreshStatus(true)
}

function subscribe() {
  subscribers += 1
  if (subscribers === 1) {
    document.addEventListener('visibilitychange', handleVisibilityChange)
    refreshStatus(true)
  }
}

function unsubscribe() {
  subscribers = Math.max(0, subscribers - 1)
  if (subscribers === 0) {
    clearTimer()
    document.removeEventListener('visibilitychange', handleVisibilityChange)
  }
}

export function useScrapeStatus() {
  if (getCurrentInstance()) {
    let bound = false
    onMounted(() => {
      bound = true
      subscribe()
    })
    onUnmounted(() => {
      if (!bound) return
      bound = false
      unsubscribe()
    })
  } else {
    subscribe()
  }

  return {
    status: scrapeStatusState,
    refreshStatus,
    applyStatus
  }
}