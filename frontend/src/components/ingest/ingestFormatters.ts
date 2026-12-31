import type {
  IngestVaultMode,
  SearchResultItem,
  SubscriptionKind,
  SubscriptionMediaType
} from '../../api/ingest'

export interface BadgeMeta {
  label: string
  className: string
}

export const VAULT_MODE_OPTIONS: ReadonlyArray<{
  value: IngestVaultMode
  label: string
  shortLabel: string
}> = [
  { value: 'direct_share', label: '挂分享入库（不占网盘空间）', shortLabel: '挂分享入库' },
  { value: 'permanent_share_purge', label: '无限空间入库（永久分享 + 观察期删源）', shortLabel: '无限空间入库' }
]

export const SUBSCRIPTION_KIND_OPTIONS: ReadonlyArray<{
  value: SubscriptionKind
  label: string
}> = [
  { value: 'tmdb_work', label: 'TMDB 作品' },
  { value: 'keyword', label: '关键词' },
  { value: 'chart', label: '榜单' }
]

export const MEDIA_TYPE_OPTIONS: ReadonlyArray<{
  value: SubscriptionMediaType
  label: string
}> = [
  { value: 'tv', label: '剧集' },
  { value: 'movie', label: '电影' }
]

const VAULT_MODE_LABELS: Record<string, string> = {
  direct_share: '挂分享入库',
  permanent_share_purge: '无限空间入库'
}

const SUBSCRIPTION_KIND_LABELS: Record<string, string> = {
  tmdb_work: 'TMDB 作品',
  tmdb: 'TMDB 作品',
  keyword: '关键词',
  chart: '榜单'
}

const MEDIA_TYPE_LABELS: Record<string, string> = {
  tv: '剧集',
  movie: '电影'
}

const LINK_KIND_BADGES: Record<string, BadgeMeta> = {
  share: { label: '115 分享', className: 'rx-badge rx-badge-primary' },
  p115_share: { label: '115 分享', className: 'rx-badge rx-badge-primary' },
  '115': { label: '115 分享', className: 'rx-badge rx-badge-primary' },
  '115_share': { label: '115 分享', className: 'rx-badge rx-badge-primary' },
  magnet: { label: '磁力', className: 'rx-badge rx-badge-warn' },
  ed2k: { label: 'ED2K', className: 'rx-badge' }
}

export function parseKeywordInput(raw: string): string[] {
  return raw
    .split(/[,，\n]+/)
    .map(part => part.trim())
    .filter(Boolean)
}

export function normalizeKeywordList(value?: string[] | string | null): string[] {
  if (!value) return []
  if (Array.isArray(value)) {
    return value.map(item => String(item).trim()).filter(Boolean)
  }
  return parseKeywordInput(value)
}

export function getVaultModeLabel(mode?: string | null): string {
  if (!mode) return '-'
  return VAULT_MODE_LABELS[mode] || mode
}

export function getSubscriptionKindLabel(kind?: string | null): string {
  if (!kind) return '-'
  return SUBSCRIPTION_KIND_LABELS[kind] || kind
}

export function getMediaTypeLabel(mediaType?: string | null): string {
  if (!mediaType) return ''
  return MEDIA_TYPE_LABELS[mediaType] || mediaType
}

export function getSearchResultUrl(item: SearchResultItem): string {
  return (item.url || item.link || '').trim()
}

export function getSearchResultProvider(item: SearchResultItem): string {
  return item.provider || item.source || '-'
}

export function getSearchResultLinkBadge(item: SearchResultItem): BadgeMeta {
  const rawKind = (item.link_kind || item.link_type || item.kind || '').trim().toLowerCase()
  if (rawKind && LINK_KIND_BADGES[rawKind]) {
    return LINK_KIND_BADGES[rawKind]
  }
  const url = getSearchResultUrl(item).toLowerCase()
  if (url.startsWith('magnet:')) return LINK_KIND_BADGES.magnet
  if (url.startsWith('ed2k://')) return LINK_KIND_BADGES.ed2k
  if (url.includes('115.com/s/') || url.includes('115cdn.com/s/') || url.includes('anxia.com/s/')) {
    return LINK_KIND_BADGES.share
  }
  return rawKind ? { label: rawKind, className: 'rx-badge' } : { label: '未知', className: 'rx-badge' }
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '-'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let size = bytes
  let unitIndex = 0
  while (size >= 1024 && unitIndex < units.length - 1) {
    size /= 1024
    unitIndex += 1
  }
  return `${size >= 10 || unitIndex === 0 ? size.toFixed(0) : size.toFixed(2)} ${units[unitIndex]}`
}

export function formatSearchResultSize(item: SearchResultItem): string {
  if (item.size_text) return item.size_text
  if (typeof item.size === 'string' && item.size.trim()) return item.size.trim()
  if (typeof item.size_bytes === 'number' && item.size_bytes > 0) {
    return formatBytes(item.size_bytes)
  }
  if (typeof item.size === 'number' && item.size > 0) {
    return formatBytes(item.size)
  }
  return '-'
}

function parseTimestampMs(value?: string | number | null): number | null {
  if (value === null || value === undefined || value === '') return null
  if (typeof value === 'number') {
    if (!Number.isFinite(value) || value <= 0) return null
    return value < 1e12 ? value * 1000 : value
  }
  const trimmed = value.trim()
  if (!trimmed) return null
  if (/^\d+$/.test(trimmed)) {
    const numeric = Number(trimmed)
    return numeric < 1e12 ? numeric * 1000 : numeric
  }
  const ms = new Date(trimmed).getTime()
  return Number.isNaN(ms) ? null : ms
}

export function formatDateTime(value?: string | number | null): string {
  if (value === null || value === undefined || value === '') return '-'
  const ms = parseTimestampMs(value)
  if (ms === null) return String(value)
  return new Date(ms).toLocaleString('zh-CN', { hour12: false })
}

export function getSearchResultPublishedAt(item: SearchResultItem): string {
  return formatDateTime(item.published_at ?? item.pub_date ?? item.created_at ?? null)
}
