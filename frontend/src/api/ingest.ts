import { requestJson } from './admin'

export type IngestVaultMode = 'direct_share' | 'permanent_share_purge'

export type SubscriptionKind = 'tmdb_work' | 'keyword' | 'chart'

export type SubscriptionMediaType = 'movie' | 'tv'

export interface IngestStatus {
  telegram_enabled: boolean
  bot_running: boolean
  search_providers: string[]
  active_subscriptions: number
  active_channel_rules: number
  last_poll_at: string | null
}

export interface SubscriptionItem {
  id: number
  kind: SubscriptionKind | string
  title: string
  tmdb_id?: number | null
  media_type?: SubscriptionMediaType | string | null
  query?: string | null
  vault_mode: IngestVaultMode | string
  quality_keywords?: string[] | string | null
  exclude_keywords?: string[] | string | null
  enabled: boolean
  last_checked_at?: string | number | null
  last_matched_at?: string | number | null
  last_run_at?: string | number | null
  matched_count?: number
  created_at?: string | number | null
  updated_at?: string | number | null
}

export interface CreateSubscriptionPayload {
  kind: SubscriptionKind
  title: string
  tmdb_id?: number
  media_type?: SubscriptionMediaType
  query: string
  vault_mode: IngestVaultMode
  quality_keywords?: string[]
  exclude_keywords?: string[]
}

export interface UpdateSubscriptionPayload {
  enabled?: boolean
  vault_mode?: IngestVaultMode
  quality_keywords?: string[]
  exclude_keywords?: string[]
}

export interface ChannelRuleItem {
  id: number
  chat_id: string
  name: string
  include_keywords?: string[] | string | null
  exclude_keywords?: string[] | string | null
  vault_mode: IngestVaultMode | string
  enabled?: boolean
  matched_count?: number
  created_at?: string | number | null
  updated_at?: string | number | null
}

export interface CreateChannelRulePayload {
  chat_id: string
  name: string
  include_keywords?: string[]
  exclude_keywords?: string[]
  vault_mode: IngestVaultMode
}

export interface SearchResultItem {
  title: string
  provider?: string | null
  source?: string | null
  url?: string | null
  link?: string | null
  receive_code?: string | null
  link_kind?: string | null
  link_type?: string | null
  kind?: string | null
  size?: string | number | null
  size_bytes?: number | null
  size_text?: string | null
  published_at?: string | number | null
  pub_date?: string | number | null
  created_at?: string | number | null
}

export interface SearchEnqueuePayload {
  url: string
  mode: IngestVaultMode
  receive_code?: string
}

export interface SearchEnqueueResponse {
  created: boolean
  task_id: number | null
}

export interface IngestSubscriptionsResponse {
  items: SubscriptionItem[]
}

export interface IngestSubscriptionResponse {
  item: SubscriptionItem
}

export interface IngestRunSubscriptionResponse {
  ok: boolean
  enqueued: number
}

export interface IngestChannelsResponse {
  items: ChannelRuleItem[]
}

export interface IngestChannelResponse {
  item: ChannelRuleItem
}

export interface SearchProviderError {
  provider: string
  message: string
}

export interface IngestSearchResponse {
  items: SearchResultItem[]
  providers_count?: number
  errors?: SearchProviderError[]
}

export interface IngestOkResponse {
  ok: boolean
}

const JSON_HEADERS = { 'Content-Type': 'application/json' }

export const ingestApi = {
  getStatus(options?: { signal?: AbortSignal }): Promise<IngestStatus> {
    return requestJson('/api/admin/ingest/status', { signal: options?.signal })
  },

  listSubscriptions(options?: { signal?: AbortSignal }): Promise<IngestSubscriptionsResponse> {
    return requestJson('/api/admin/ingest/subscriptions', { signal: options?.signal })
  },

  createSubscription(payload: CreateSubscriptionPayload): Promise<IngestSubscriptionResponse> {
    return requestJson('/api/admin/ingest/subscriptions', {
      method: 'POST',
      headers: JSON_HEADERS,
      body: JSON.stringify(payload)
    })
  },

  updateSubscription(
    id: number,
    payload: UpdateSubscriptionPayload
  ): Promise<IngestSubscriptionResponse> {
    return requestJson(`/api/admin/ingest/subscriptions/${id}`, {
      method: 'PATCH',
      headers: JSON_HEADERS,
      body: JSON.stringify(payload)
    })
  },

  deleteSubscription(id: number): Promise<IngestOkResponse> {
    return requestJson(`/api/admin/ingest/subscriptions/${id}`, {
      method: 'DELETE'
    })
  },

  runSubscription(id: number): Promise<IngestRunSubscriptionResponse> {
    return requestJson(`/api/admin/ingest/subscriptions/${id}/run`, {
      method: 'POST'
    })
  },

  listChannels(options?: { signal?: AbortSignal }): Promise<IngestChannelsResponse> {
    return requestJson('/api/admin/ingest/channels', { signal: options?.signal })
  },

  createChannel(payload: CreateChannelRulePayload): Promise<IngestChannelResponse> {
    return requestJson('/api/admin/ingest/channels', {
      method: 'POST',
      headers: JSON_HEADERS,
      body: JSON.stringify(payload)
    })
  },

  deleteChannel(id: number): Promise<IngestOkResponse> {
    return requestJson(`/api/admin/ingest/channels/${id}`, {
      method: 'DELETE'
    })
  },

  search(
    payload: { query: string; provider?: string },
    options?: { signal?: AbortSignal }
  ): Promise<IngestSearchResponse> {
    const body: { query: string; provider?: string } = { query: payload.query }
    if (payload.provider) {
      body.provider = payload.provider
    }
    return requestJson('/api/admin/ingest/search', {
      method: 'POST',
      headers: JSON_HEADERS,
      body: JSON.stringify(body),
      signal: options?.signal
    })
  },

  enqueueSearchResult(payload: SearchEnqueuePayload): Promise<SearchEnqueueResponse> {
    const body: SearchEnqueuePayload = {
      url: payload.url,
      mode: payload.mode
    }
    if (payload.receive_code) {
      body.receive_code = payload.receive_code
    }
    return requestJson('/api/admin/ingest/search/enqueue', {
      method: 'POST',
      headers: JSON_HEADERS,
      body: JSON.stringify(body)
    })
  }
}
