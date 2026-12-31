import { requestJson } from './admin'

export type P115ImportMode = 'direct_share' | 'permanent_share_purge'

export type P115StageFilter =
  | ''
  | 'active'
  | 'observing'
  | 'completed'
  | 'manual_review'
  | 'failed'

export interface P115Status {
  configured: boolean
  has_browse_account: boolean
  cooldown_until: string | null
  cooldown_reason: string | null
  pending_count: number
  observing_count: number
  manual_review_count: number
  temp_files_count: number
}

export interface VaultTaskItem {
  id: number
  mode: P115ImportMode | string
  input_kind?: string | null
  source_type?: string | null
  kind?: string | null
  input_raw?: string | null
  source_url?: string | null
  title?: string | null
  stage: string
  own_share_code?: string | null
  share_code?: string | null
  own_receive_code?: string | null
  receive_code?: string | null
  observe_until?: string | number | null
  observation_until?: string | number | null
  last_error?: string | null
  error_message?: string | null
  error?: string | null
  attempt_count?: number
  created_at?: string | number | null
  updated_at?: string | number | null
}

export interface VaultTaskEvent {
  id: number
  operation: string
  status: string
  message: string
  created_at: string | number
}

export interface P115TasksResponse {
  items: VaultTaskItem[]
  total: number
}

export interface P115ImportRequest {
  urls: string[]
  mode: P115ImportMode
  receive_code?: string
}

export interface P115ImportResponse {
  created: number
  skipped: number
  task_ids: number[]
}

export interface P115EventsResponse {
  items: VaultTaskEvent[]
}

export interface P115ActionResponse {
  ok: boolean
}

export const p115Api = {
  getStatus(options?: { signal?: AbortSignal }): Promise<P115Status> {
    return requestJson('/api/admin/p115/status', { signal: options?.signal })
  },

  listTasks(
    params: { stage?: string; limit?: number; offset?: number } = {},
    options?: { signal?: AbortSignal }
  ): Promise<P115TasksResponse> {
    const qs = new URLSearchParams()
    if (params.stage) qs.set('stage', params.stage)
    if (params.limit != null) qs.set('limit', String(params.limit))
    if (params.offset != null) qs.set('offset', String(params.offset))
    const query = qs.toString()
    return requestJson(`/api/admin/p115/tasks${query ? `?${query}` : ''}`, {
      signal: options?.signal
    })
  },

  importLinks(payload: P115ImportRequest): Promise<P115ImportResponse> {
    const body: P115ImportRequest = {
      urls: payload.urls,
      mode: payload.mode
    }
    if (payload.receive_code) {
      body.receive_code = payload.receive_code
    }
    return requestJson('/api/admin/p115/import', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body)
    })
  },

  listTaskEvents(taskId: number, options?: { signal?: AbortSignal }): Promise<P115EventsResponse> {
    return requestJson(`/api/admin/p115/tasks/${taskId}/events`, { signal: options?.signal })
  },

  retryTask(taskId: number, force = false): Promise<P115ActionResponse> {
    return requestJson(`/api/admin/p115/tasks/${taskId}/retry`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(force ? { force: true } : {})
    })
  },

  cancelTask(taskId: number): Promise<P115ActionResponse> {
    return requestJson(`/api/admin/p115/tasks/${taskId}/cancel`, {
      method: 'POST'
    })
  }
}
