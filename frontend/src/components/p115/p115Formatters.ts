import type { P115StageFilter, VaultTaskItem } from '../../api/p115'

export interface StageFilterOption {
  value: P115StageFilter
  label: string
}

export interface BadgeMeta {
  label: string
  className: string
}

export const STAGE_FILTER_OPTIONS: readonly StageFilterOption[] = [
  { value: '', label: '全部' },
  { value: 'active', label: '进行中' },
  { value: 'observing', label: '观察中' },
  { value: 'completed', label: '已完成' },
  { value: 'manual_review', label: '需人工处理' },
  { value: 'failed', label: '失败' }
]

export const DIRECT_SHARE_NOTE = '直接使用已有的 115 分享，不占个人网盘空间。'
export const PERMANENT_SHARE_NOTE = '创建永久分享后，观察期满复检无违规才删除源文件，发现违规会自动保留源文件。'

const MODE_LABELS: Record<string, string> = {
  direct_share: '直接使用分享',
  permanent_share_purge: '永久分享并自动清理源文件'
}

const KIND_LABELS: Record<string, string> = {
  share: '115 分享',
  p115_share: '115 分享',
  magnet: '磁力链接',
  ed2k: 'ED2K',
  offline: '离线下载'
}

const STAGE_BADGES: Record<string, BadgeMeta> = {
  queued: { label: '排队中', className: 'rx-badge' },
  pending: { label: '排队中', className: 'rx-badge' },
  active: { label: '进行中', className: 'rx-badge rx-badge-primary' },
  running: { label: '进行中', className: 'rx-badge rx-badge-primary' },
  receiving: { label: '转存中', className: 'rx-badge rx-badge-primary' },
  offline_downloading: { label: '离线下载中', className: 'rx-badge rx-badge-primary' },
  downloading: { label: '离线下载中', className: 'rx-badge rx-badge-primary' },
  sharing: { label: '生成分享中', className: 'rx-badge rx-badge-primary' },
  indexing: { label: '正在加入媒体库', className: 'rx-badge rx-badge-primary' },
  verifying: { label: '核验中', className: 'rx-badge rx-badge-primary' },
  purging: { label: '清理源文件中', className: 'rx-badge rx-badge-primary' },
  observing: { label: '观察中', className: 'rx-badge rx-badge-warn' },
  ingested: { label: '已入库', className: 'rx-badge rx-badge-live' },
  purged: { label: '已删除源文件', className: 'rx-badge rx-badge-live' },
  completed: { label: '已完成', className: 'rx-badge rx-badge-live' },
  done: { label: '已完成', className: 'rx-badge rx-badge-live' },
  manual_review: { label: '需人工处理', className: 'rx-badge rx-badge-warn' },
  uncertain: { label: '状态存疑', className: 'rx-badge rx-badge-warn' },
  failed: { label: '失败', className: 'rx-badge rx-badge-danger' },
  cancelled: { label: '已取消', className: 'rx-badge' }
}

const EVENT_STATUS_BADGES: Record<string, BadgeMeta> = {
  ok: { label: '成功', className: 'rx-badge rx-badge-live' },
  success: { label: '成功', className: 'rx-badge rx-badge-live' },
  completed: { label: '完成', className: 'rx-badge rx-badge-live' },
  started: { label: '开始', className: 'rx-badge rx-badge-primary' },
  running: { label: '执行中', className: 'rx-badge rx-badge-primary' },
  skipped: { label: '跳过', className: 'rx-badge' },
  warn: { label: '告警', className: 'rx-badge rx-badge-warn' },
  uncertain: { label: '存疑', className: 'rx-badge rx-badge-warn' },
  failed: { label: '失败', className: 'rx-badge rx-badge-danger' },
  error: { label: '错误', className: 'rx-badge rx-badge-danger' }
}

export function parseImportUrls(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map(line => line.trim())
    .filter(Boolean)
}

function parseTimestampMs(value?: string | number | null): number | null {
  if (value === null || value === undefined || value === '') return null
  if (typeof value === 'number') {
    if (!Number.isFinite(value) || value <= 0) return null
    return value < 1e12 ? value * 1000 : value
  }
  const numeric = Number(value)
  if (!Number.isNaN(numeric) && /^\d+$/.test(value.trim())) {
    return numeric < 1e12 ? numeric * 1000 : numeric
  }
  const ms = new Date(value).getTime()
  return Number.isNaN(ms) ? null : ms
}

export function formatDateTime(value?: string | number | null): string {
  if (value === null || value === undefined || value === '') return '-'
  const ms = parseTimestampMs(value)
  if (ms === null) return String(value)
  return new Date(ms).toLocaleString('zh-CN', { hour12: false })
}

export function formatRemainingCooldown(value?: string | number | null, nowMs = Date.now()): string {
  const targetMs = parseTimestampMs(value)
  if (targetMs === null) return ''
  const diffSec = Math.max(0, Math.floor((targetMs - nowMs) / 1000))
  if (diffSec === 0) return '即将结束'
  const hours = Math.floor(diffSec / 3600)
  const minutes = Math.floor((diffSec % 3600) / 60)
  const seconds = diffSec % 60
  if (hours > 0) return `约 ${hours} 小时 ${minutes} 分`
  if (minutes > 0) return `约 ${minutes} 分 ${seconds} 秒`
  return `${seconds} 秒`
}

export function isCooldownActive(value?: string | number | null, nowMs = Date.now()): boolean {
  if (value === null || value === undefined || value === '') return false
  const targetMs = parseTimestampMs(value)
  if (targetMs === null) return true
  return targetMs > nowMs
}

export function getTaskModeLabel(mode: string): string {
  return MODE_LABELS[mode] || mode || '-'
}

export function getTaskKindLabel(task: VaultTaskItem): string {
  const raw = task.input_kind || task.source_type || task.kind || ''
  if (!raw) return '-'
  return KIND_LABELS[raw.toLowerCase()] || raw
}

export function getTaskSourceUrl(task: VaultTaskItem): string {
  return task.source_url || task.input_raw || ''
}

export function getStageBadge(stage: string): BadgeMeta {
  return STAGE_BADGES[stage] || { label: stage || '未知', className: 'rx-badge' }
}

export function getEventStatusBadge(status: string): BadgeMeta {
  return EVENT_STATUS_BADGES[status] || { label: status || '记录', className: 'rx-badge' }
}

export function canRetryTask(stage: string): boolean {
  return stage === 'failed' || stage === 'manual_review'
}

export function isUncertainTask(stage: string): boolean {
  return stage === 'uncertain'
}

export function canCancelTask(stage: string): boolean {
  return stage === 'queued' || stage === 'pending'
}

export function getTaskShareCode(task: VaultTaskItem): string {
  return task.own_share_code || task.share_code || ''
}

export function getTaskReceiveCode(task: VaultTaskItem): string {
  return task.own_receive_code || task.receive_code || ''
}

export function getTaskObserveUntil(task: VaultTaskItem): string | number | null {
  return task.observe_until ?? task.observation_until ?? null
}

export function getTaskError(task: VaultTaskItem): string {
  return task.last_error || task.error_message || task.error || ''
}
