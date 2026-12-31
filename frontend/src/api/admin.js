const TOKEN_KEY = 'rx_emby_admin_token'
let unauthorizedHandler = null

export function getAdminToken() {
  try {
    return localStorage.getItem(TOKEN_KEY) || ''
  } catch {
    return ''
  }
}

export function setAdminToken(token) {
  try {
    localStorage.setItem(TOKEN_KEY, token)
  } catch {
    // 忽略隐私模式存储限制
  }
}

export function embyImageUrl(path) {
  const token = getAdminToken()
  if (!token) return path
  const sep = path.includes('?') ? '&' : '?'
  return `${path}${sep}api_key=${encodeURIComponent(token)}`
}

export function clearAdminToken() {
  try {
    localStorage.removeItem(TOKEN_KEY)
  } catch {
    // 忽略隐私模式存储限制
  }
}

export function setUnauthorizedHandler(handler) {
  unauthorizedHandler = handler
}

export async function requestJson(url, options = {}) {
  const token = getAdminToken()
  const headers = new Headers(options.headers || {})
  if (token) {
    headers.set('Authorization', `Bearer ${token}`)
  }

  // options.signal 由调用方通过 AbortController 传入，随展开透传给 fetch 以便取消过期请求
  const res = await fetch(url, { ...options, headers })
  if (!res.ok) {
    const errText = await res.text()
    if ((res.status === 401 || res.status === 403) && !url.startsWith('/api/admin/auth/login')) {
      clearAdminToken()
      if (unauthorizedHandler) {
        unauthorizedHandler(errText || '登录已失效，请重新登录')
      }
    }
    throw new Error(errText || `HTTP ${res.status}`)
  }
  return res.json()
}

export const adminApi = {
  // 鉴权与会话
  login(username, password) {
    return requestJson('/api/admin/auth/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username, password })
    })
  },
  logout() {
    return requestJson('/api/admin/auth/logout', { method: 'POST' })
  },
  getMe() {
    return requestJson('/api/admin/auth/me')
  },

  // 0. 全局概览仪表盘
  getOverview() {
    return requestJson('/api/admin/overview')
  },
  getResourceMetrics() {
    return requestJson('/api/admin/resources')
  },
  sampleResourceMetrics() {
    return requestJson('/api/admin/resources/sample', { method: 'POST' })
  },

  // 1. 海报墙与刮削纠偏
  listMedia(params, { signal } = {}) {
    const qs = new URLSearchParams(params).toString()
    return requestJson(`/api/admin/media?${qs}`, { signal })
  },
  getMediaDetail(id) {
    return requestJson(`/api/admin/media/${id}/detail`)
  },
  prewarmMediaDirs(id) {
    return requestJson(`/api/admin/media/${id}/prewarm_dirs`, { method: 'POST' })
  },
  scrapeOne(id) {
    return requestJson(`/api/admin/media/${id}/scrape`, { method: 'POST' })
  },
  toggleIgnore(id, ignore) {
    return requestJson(`/api/admin/media/${id}/ignore`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ignore })
    })
  },
  bindTmdb(id, payload) {
    return requestJson(`/api/admin/media/${id}/bind_tmdb`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  updateMediaMetadata(id, payload) {
    return requestJson(`/api/admin/media/${id}/metadata`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  unbindMediaTmdb(id, payload = {}) {
    return requestJson(`/api/admin/media/${id}/unbind_tmdb`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  splitFolder(folderId) {
    return requestJson(`/api/admin/folders/${folderId}/split`, {
      method: 'POST'
    })
  },
  updateFileEpisode(fileId, payload) {
    return requestJson(`/api/admin/files/${fileId}/episode`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  splitWorkEpisodes(workId, payload) {
    return requestJson(`/api/admin/media/${workId}/split_episodes`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  previewReparseStrm(workId) {
    return requestJson(`/api/admin/media/${workId}/reparse_strm/preview`, {
      method: 'POST'
    })
  },
  applyReparseStrm(workId, payload) {
    return requestJson(`/api/admin/media/${workId}/reparse_strm/apply`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  retryFailedScrapes() {
    return requestJson('/api/admin/staging/retry_failed', { method: 'POST' })
  },
  getScrapeStatus() {
    return requestJson('/api/admin/scrape/status')
  },
  pauseScrapeTask() {
    return requestJson('/api/admin/scrape/pause', { method: 'POST' })
  },
  resumeScrapeTask() {
    return requestJson('/api/admin/scrape/resume', { method: 'POST' })
  },
  cancelScrapeTask() {
    return requestJson('/api/admin/scrape/cancel', { method: 'POST' })
  },
  updateFolderPriority(folderId, priorityBoost) {
    return requestJson(`/api/admin/folders/${folderId}/priority`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ priority_boost: priorityBoost })
    })
  },
  updateFilePriority(fileId, priorityOverride) {
    return requestJson(`/api/admin/files/${fileId}/priority`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ priority_override: priorityOverride })
    })
  },

  // 1c. 识别规则沙盒 / 目录透视 / 资产迁移 / 外部多源检索
  testRecognizer(payload) {
    return requestJson('/api/admin/recognizer/test', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  dryRunRecognizer(payload = {}) {
    return requestJson('/api/admin/recognizer/dry_run', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  triggerFullReparse() {
    return requestJson('/api/admin/sync/reparse', { method: 'POST' })
  },
  listRecognizerDirectories(parent = '', limit = 200) {
    const params = { limit: String(limit) }
    if (parent) params.parent = parent
    const qs = new URLSearchParams(params).toString()
    return requestJson(`/api/admin/recognizer/directories?${qs}`)
  },
  toggleExcludePrefix(prefix, action = 'add') {
    return requestJson('/api/admin/recognizer/exclude_prefix', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ prefix, action })
    })
  },
  cleanupOrphanCache() {
    return requestJson('/api/admin/media/cleanup_orphan_cache', { method: 'POST' })
  },
  // 1d. 4 级识别漏斗 / 离线词典 / CPAMC LLM / Tier 4 网盘目录树
  getFunnelStatus() {
    return requestJson('/api/admin/funnel/status')
  },
  syncCatalog(force = false) {
    return requestJson('/api/admin/catalog/sync', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ force })
    })
  },
  listLlmModels() {
    return requestJson('/api/admin/llm/models')
  },
  dryRunLlm(limit = 10) {
    return requestJson('/api/admin/llm/dry-run', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ limit })
    })
  },
  runLlmBatch() {
    return requestJson('/api/admin/llm/run-batch', { method: 'POST' })
  },
  listBrowseNodes({ parent_id = 0, q = '', offset = 0, limit = 100 } = {}) {
    const params = new URLSearchParams({
      parent_id: String(parent_id),
      offset: String(offset),
      limit: String(limit)
    })
    if (q) params.set('q', q)
    return requestJson(`/api/admin/browse-nodes?${params.toString()}`)
  },
  promoteBrowseFolder(folderId, payload) {
    return requestJson(`/api/admin/browse-nodes/${folderId}/promote`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  promoteBrowseFolderLocal(folderId, payload = {}) {
    return requestJson(`/api/admin/browse-nodes/${folderId}/promote-local`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  ignoreBrowseFolder(folderId) {
    return requestJson(`/api/admin/browse-nodes/${folderId}/ignore`, {
      method: 'POST'
    })
  },
  archiveNoMatchToBrowse(limit = 300) {
    return requestJson('/api/admin/browse-nodes/archive-no-match', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ limit })
    })
  },
  searchExternalScraper({ source, query, year, media_type }) {
    const params = new URLSearchParams({ source: source || '', query: query || '' })
    if (year) params.set('year', String(year))
    if (media_type) params.set('media_type', media_type)
    return requestJson(`/api/admin/scraper/search?${params.toString()}`)
  },
  bindFolderExternal(folderId, payload) {
    return requestJson(`/api/admin/folders/${folderId}/bind_external`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  convertFolderLocal(folderId) {
    return requestJson(`/api/admin/folders/${folderId}/convert_local`, { method: 'POST' })
  },
  batchConvertFoldersLocal(folderIds) {
    return requestJson('/api/admin/folders/batch_convert_local', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ folder_ids: folderIds })
    })
  },
  batchAdjustEpisodes(workId, payload) {
    return requestJson(`/api/admin/media/${workId}/batch_adjust_episodes`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  async exportAssets() {
    const token = getAdminToken()
    const headers = new Headers()
    if (token) headers.set('Authorization', `Bearer ${token}`)
    const res = await fetch('/api/admin/assets/export', { headers })
    if (!res.ok) {
      const errText = await res.text()
      if (res.status === 401 || res.status === 403) {
        clearAdminToken()
        if (unauthorizedHandler) unauthorizedHandler(errText || '登录已失效，请重新登录')
      }
      throw new Error(errText || `HTTP ${res.status}`)
    }
    const disposition = res.headers.get('Content-Disposition') || ''
    const match = /filename="?([^";]+)"?/.exec(disposition)
    return { blob: await res.blob(), filename: match ? match[1] : 'rx-emby-assets.json' }
  },
  // 直接发送 File.text() 原始字符串，禁止 JSON.parse 后重编码，避免 64 位 path_hash 精度丢失
  previewImportAssets(rawText) {
    return requestJson('/api/admin/assets/import/preview', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: rawText
    })
  },
  applyImportAssets(rawText, resetSyncTables = false) {
    const qs = new URLSearchParams({ reset_sync_tables: String(Boolean(resetSyncTables)) }).toString()
    return requestJson(`/api/admin/assets/import/apply?${qs}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: rawText
    })
  },

  // 1b. 中间表 (Staging) 工作台
  listStagingFolders(params, { signal } = {}) {
    const qs = new URLSearchParams(params).toString()
    return requestJson(`/api/admin/staging/folders?${qs}`, { signal })
  },
  listStagingFolderFiles(folderId) {
    return requestJson(`/api/admin/staging/folders/${folderId}/files`)
  },
  scrapeStagingFolder(folderId) {
    return requestJson(`/api/admin/staging/folders/${folderId}/scrape`, { method: 'POST' })
  },
  promoteStagingFolder(folderId, payload) {
    return requestJson(`/api/admin/staging/folders/${folderId}/promote`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  toggleIgnoreStagingFolder(folderId, ignore) {
    return requestJson(`/api/admin/staging/folders/${folderId}/ignore`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ignore })
    })
  },
  pauseStagingFolder(folderId, paused) {
    return requestJson(`/api/admin/staging/folders/${folderId}/pause`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ paused })
    })
  },
  batchPauseStagingFolders(folderIds, paused) {
    return requestJson('/api/admin/staging/pause_batch', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ folder_ids: folderIds, paused })
    })
  },
  batchScrapeStagingFolders(folderIds) {
    return requestJson('/api/admin/staging/scrape_batch', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ folder_ids: folderIds })
    })
  },

  // 2. 自定义虚拟媒体库 (Smart Views)
  listVirtualLibraries() {
    return requestJson('/api/admin/virtual_libraries')
  },
  smartViewOptions() { return requestJson('/api/admin/virtual_libraries/options') },
  searchSmartViewFacets(params = {}) {
    const query = new URLSearchParams({ kind: params.kind })
    if (params.q) query.set('q', params.q)
    if (params.ids) query.set('ids', params.ids)
    if (params.limit != null) query.set('limit', String(params.limit))
    return requestJson(`/api/admin/virtual_libraries/facet_search?${query.toString()}`)
  },
  previewSmartView(rules) {
    return requestJson('/api/admin/virtual_libraries/preview', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(rules) })
  },
  backfillSmartViewMetadata() { return requestJson('/api/admin/virtual_libraries/backfill', { method: 'POST' }) },
  saveVirtualLibrary(payload) {
    return requestJson('/api/admin/virtual_libraries', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  reorderVirtualLibraries(ids) {
    return requestJson('/api/admin/virtual_libraries/reorder', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ids })
    })
  },
  async exportVirtualLibrariesBundle() {
    const token = getAdminToken()
    const headers = new Headers()
    if (token) {
      headers.set('Authorization', `Bearer ${token}`)
    }
    const res = await fetch('/api/admin/virtual_libraries/export', { headers })
    if (!res.ok) {
      const errText = await res.text()
      if (res.status === 401 || res.status === 403) {
        clearAdminToken()
        if (unauthorizedHandler) {
          unauthorizedHandler(errText || '登录已失效，请重新登录')
        }
      }
      throw new Error(errText || `HTTP ${res.status}`)
    }
    return res.blob()
  },
  previewImportVirtualLibraries(bytes) {
    return requestJson('/api/admin/virtual_libraries/import/preview', {
      method: 'POST',
      headers: { 'Content-Type': 'application/octet-stream' },
      body: bytes
    })
  },
  applyImportVirtualLibraries(bytes, pruneMissing = false) {
    const qs = pruneMissing ? '?prune_missing=true' : '?prune_missing=false'
    return requestJson(`/api/admin/virtual_libraries/import/apply${qs}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/octet-stream' },
      body: bytes
    })
  },
  deleteVirtualLibrary(id) {
    return requestJson(`/api/admin/virtual_libraries/${id}`, { method: 'DELETE' })
  },
  listBaseLibraryCovers() {
    return requestJson('/api/admin/base_libraries/covers')
  },
  saveBaseLibraryCover(payload) {
    return requestJson('/api/admin/base_libraries/covers', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  refreshDynamicCovers() {
    return requestJson('/api/admin/covers/refresh', { method: 'POST' })
  },

  // 3. 多用户账号、分类权限与在线会话
  listUsersAndSessions() {
    return requestJson('/api/admin/users')
  },
  saveUser(payload) {
    return requestJson('/api/admin/users', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
  },
  async listUsers() {
    const data = await requestJson('/api/admin/users')
    return data.users || []
  },
  deleteUser(uid) {
    return requestJson(`/api/admin/users/${encodeURIComponent(uid)}`, { method: 'DELETE' })
  },
  revokeToken(token) {
    return requestJson(`/api/admin/tokens/${encodeURIComponent(token)}`, { method: 'DELETE' })
  },

  // 4. 增量同步与图片 LRU 缓存
  getCacheStats() {
    return requestJson('/api/admin/cache/stats')
  },
  triggerCacheEvict() {
    return requestJson('/api/admin/cache/evict', { method: 'POST' })
  },
  listSyncLogs() {
    return requestJson('/api/admin/sync/logs')
  },
  triggerSync() {
    return requestJson('/api/admin/sync/trigger', { method: 'POST' })
  },

  // 5. 全局动态热配置
  listConfigs() {
    return requestJson('/api/admin/configs')
  },
  revealConfig(configKey) {
    return requestJson('/api/admin/configs/reveal', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ config_key: configKey })
    })
  },
  updateConfigs(updates) {
    return requestJson('/api/admin/configs', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ updates })
    })
  }
}
