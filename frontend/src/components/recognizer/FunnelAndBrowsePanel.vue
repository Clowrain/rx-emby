<script setup>
import { ref, reactive, onMounted, onUnmounted } from 'vue'
import {
  Layers,
  BookOpen,
  Bot,
  FolderOpen,
  Folder,
  Film,
  Tv,
  ChevronRight,
  Home,
  ArrowLeft,
  RefreshCw,
  Download,
  Search,
  Sparkles,
  Play,
  FlaskConical,
  Link2,
  EyeOff,
  Archive,
  CheckCircle2
} from 'lucide-vue-next'
import { adminApi } from '../../api/admin'
import { useToast } from '../../composables/useToast'
import BindTmdbModal from '../poster-wall/BindTmdbModal.vue'

const toast = useToast()

const status = ref(null)
const loadingStatus = ref(false)
const syncingCatalog = ref(false)
let catalogPollTimer = null

// LLM 模型拉取与 10 条试跑
const models = ref([])
const loadingModels = ref(false)
const applyingModel = ref(false)
const dryRunning = ref(false)
const runningBatch = ref(false)
const dryRunReport = ref(null)

// Tier 4 网盘目录树（O(1) 懒加载；64-bit node_id 用字符串传递防 JS 浮点精度丢失）
const parentId = ref('0')
const breadcrumbs = ref([])
const browseItems = ref([])
const browseTotal = ref(0)
const browseKeyword = ref('')
const loadingBrowse = ref(false)
const archivingNoMatch = ref(false)
const busyFolderId = ref(null)

// 转正入海报墙弹窗（复用 BindTmdbModal）
const binding = ref(false)
const promoteModal = reactive({
  visible: false,
  mode: 'staging',
  targetId: null,
  rootDir: '',
  parsedTitle: '',
  parsedYear: null,
  hint_tmdb_id: null,
  tmdbId: '',
  mediaType: '',
  category: ''
})

async function loadStatus() {
  loadingStatus.value = true
  try {
    status.value = await adminApi.getFunnelStatus()
    if (status.value?.catalog?.sync?.running) {
      scheduleCatalogPoll()
    } else {
      stopCatalogPoll()
    }
  } catch (err) {
    toast.error('加载识别漏斗状态失败：' + err.message)
  } finally {
    loadingStatus.value = false
  }
}

function scheduleCatalogPoll() {
  if (catalogPollTimer) return
  catalogPollTimer = setInterval(() => {
    loadStatus()
  }, 2000)
}

function stopCatalogPoll() {
  if (catalogPollTimer) {
    clearInterval(catalogPollTimer)
    catalogPollTimer = null
  }
}

async function handleSyncCatalog(force = false) {
  syncingCatalog.value = true
  try {
    const res = await adminApi.syncCatalog(force)
    toast.success(res.message || '已开始同步预构建词典包')
    await loadStatus()
    scheduleCatalogPoll()
  } catch (err) {
    toast.error('触发词典同步失败：' + err.message)
  } finally {
    syncingCatalog.value = false
  }
}

function formatCatalogProgress(sync) {
  if (!sync) return ''
  if (sync.stage === 'downloading') {
    const dlMb = ((sync.downloaded_bytes || 0) / 1024 / 1024).toFixed(1)
    if (sync.total_bytes) {
      const totalMb = (sync.total_bytes / 1024 / 1024).toFixed(1)
      return `下载中 ${dlMb} / ${totalMb} MB`
    }
    return `下载中 ${dlMb} MB`
  }
  if (sync.stage === 'importing') {
    return `流式导入中 ${(sync.imported_rows || 0).toLocaleString()} 条…`
  }
  return '同步中…'
}

async function loadBrowseNodes(nextParentId = parentId.value) {
  loadingBrowse.value = true
  try {
    const res = await adminApi.listBrowseNodes({
      parent_id: nextParentId,
      q: browseKeyword.value.trim(),
      offset: 0,
      limit: 120
    })
    parentId.value = String(res.parent_id ?? '0')
    breadcrumbs.value = res.breadcrumbs || []
    browseItems.value = res.items || []
    browseTotal.value = res.total || 0
  } catch (err) {
    toast.error('加载网盘目录树失败：' + err.message)
  } finally {
    loadingBrowse.value = false
  }
}

async function fetchModels() {
  loadingModels.value = true
  try {
    const res = await adminApi.listLlmModels()
    models.value = res.models || []
    if (models.value.length === 0) {
      toast.info('网关未返回可用模型列表')
    } else {
      toast.success(`已拉取 ${models.value.length} 个可用模型`)
    }
  } catch (err) {
    toast.error('拉取模型失败：' + err.message)
  } finally {
    loadingModels.value = false
  }
}

async function selectModel(modelId) {
  if (!modelId) return
  applyingModel.value = true
  try {
    await adminApi.updateConfigs({ 'scraper.llm_model': modelId })
    toast.success(`已切换 LLM 模型为 ${modelId}`)
    await loadStatus()
  } catch (err) {
    toast.error('切换模型失败：' + err.message)
  } finally {
    applyingModel.value = false
  }
}

async function handleDryRun() {
  dryRunning.value = true
  try {
    dryRunReport.value = await adminApi.dryRunLlm(10)
    toast.success(
      `试跑完成：${dryRunReport.value.sample_count} 条样本，可入库 ${dryRunReport.value.eligible_count} 条（${dryRunReport.value.elapsed_ms}ms）`
    )
  } catch (err) {
    toast.error('LLM 试跑失败：' + err.message)
  } finally {
    dryRunning.value = false
  }
}

async function handleRunBatch() {
  runningBatch.value = true
  try {
    const res = await adminApi.runLlmBatch()
    if (res.skipped_reason) {
      toast.info(res.skipped_reason)
    } else {
      toast.success(
        `LLM 批处理完成：处理 ${res.processed} 条，送入 TMDB 校验 ${res.eligible_requeued} 条，直达网盘目录 ${res.ineligible_routed} 条`
      )
    }
    await Promise.all([loadStatus(), loadBrowseNodes(parentId.value)])
  } catch (err) {
    toast.error('LLM 批处理失败：' + err.message)
  } finally {
    runningBatch.value = false
  }
}

async function handleArchiveNoMatch() {
  archivingNoMatch.value = true
  try {
    const res = await adminApi.archiveNoMatchToBrowse(300)
    toast.success(`已将 ${res.converted} 个未命中目录归入「网盘目录」树`)
    await Promise.all([loadStatus(), loadBrowseNodes(parentId.value)])
  } catch (err) {
    toast.error('归入网盘目录失败：' + err.message)
  } finally {
    archivingNoMatch.value = false
  }
}

function openPromoteModal(node) {
  promoteModal.targetId = node.folder_id
  promoteModal.rootDir = node.full_path
  promoteModal.parsedTitle = node.clean_title || node.name
  promoteModal.parsedYear = node.year ?? null
  promoteModal.hint_tmdb_id = null
  promoteModal.tmdbId = ''
  promoteModal.mediaType = node.inferred_media_type || ''
  promoteModal.category = node.category || ''
  promoteModal.visible = true
}

async function handlePromoteLocal() {
  if (!promoteModal.targetId) return
  binding.value = true
  try {
    const res = await adminApi.promoteBrowseFolderLocal(promoteModal.targetId, {
      title: promoteModal.parsedTitle || undefined,
      category: promoteModal.category || undefined,
      media_type: promoteModal.mediaType || undefined,
      year: promoteModal.parsedYear ?? undefined
    })
    toast.success(res.message || '已作为本地作品转入海报墙并移出网盘目录树')
    promoteModal.visible = false
    await Promise.all([loadStatus(), loadBrowseNodes(parentId.value)])
  } catch (err) {
    toast.error('转入海报墙失败：' + err.message)
  } finally {
    binding.value = false
  }
}

async function handlePromoteSubmit(payload) {
  if (!promoteModal.targetId) return
  binding.value = true
  try {
    await adminApi.promoteBrowseFolder(promoteModal.targetId, {
      source: payload.source,
      external_id: payload.external_id,
      media_type: payload.media_type,
      remember_rule: payload.remember_rule ?? true
    })
    toast.success('已转正进入海报墙，并自动清理网盘目录树节点')
    promoteModal.visible = false
    await Promise.all([loadStatus(), loadBrowseNodes(parentId.value)])
  } catch (err) {
    toast.error('转正失败：' + err.message)
  } finally {
    binding.value = false
  }
}

async function handleIgnoreLeaf(node) {
  if (!node.folder_id) return
  busyFolderId.value = node.folder_id
  try {
    await adminApi.ignoreBrowseFolder(node.folder_id)
    toast.success(`已屏蔽目录「${node.name}」`)
    await Promise.all([loadStatus(), loadBrowseNodes(parentId.value)])
  } catch (err) {
    toast.error('屏蔽失败：' + err.message)
  } finally {
    busyFolderId.value = null
  }
}

function enterDir(nodeId) {
  browseKeyword.value = ''
  loadBrowseNodes(nodeId)
}

function goUp() {
  if (breadcrumbs.value.length <= 1) {
    enterDir('0')
  } else {
    enterDir(breadcrumbs.value[breadcrumbs.value.length - 2].node_id)
  }
}

function tierSummary(tier) {
  const rows = (status.value?.tiers || []).filter(r => r.match_tier === tier)
  const folders = rows.reduce((a, b) => a + (b.folders || 0), 0)
  const files = rows.reduce((a, b) => a + (b.files || 0), 0)
  return { folders, files }
}

onMounted(() => {
  loadStatus()
  loadBrowseNodes('0')
})

onUnmounted(() => {
  stopCatalogPoll()
})
</script>

<template>
  <div class="space-y-5">
    <!-- 顶部 4 级识别漏斗概览卡 -->
    <div class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-3.5">
      <div class="rx-card p-4 space-y-1.5">
        <div class="flex items-center justify-between text-xs text-slate-400">
          <span class="inline-flex items-center gap-1.5 font-semibold text-slate-200">
            <Layers class="w-3.5 h-3.5 text-emerald-400" />
            Tier 1 · 极简规则
          </span>
          <span class="font-mono text-[11px] text-emerald-400">已冻结防回归</span>
        </div>
        <div class="text-xl font-bold text-white tabular-nums">
          {{ tierSummary(1).folders.toLocaleString() }}
          <span class="text-xs font-normal text-slate-400">目录</span>
        </div>
        <p class="text-[11px] text-slate-500">
          命中文件 {{ tierSummary(1).files.toLocaleString() }} · 高置信直接送 TMDB
        </p>
      </div>

      <div class="rx-card p-4 space-y-1.5">
        <div class="flex items-center justify-between text-xs text-slate-400">
          <span class="inline-flex items-center gap-1.5 font-semibold text-slate-200">
            <BookOpen class="w-3.5 h-3.5 text-sky-400" />
            Tier 2 · 离线权威词典
          </span>
          <button
            type="button"
            @click="handleSyncCatalog(false)"
            :disabled="syncingCatalog || status?.catalog?.sync?.running"
            class="cursor-pointer inline-flex items-center gap-1 px-2 py-0.5 rounded-lg text-[11px] bg-sky-500/15 border border-sky-500/30 text-sky-300 hover:bg-sky-500/25 disabled:opacity-50"
          >
            <Download class="w-3 h-3" :class="{ 'animate-bounce': status?.catalog?.sync?.running }" />
            <span>{{ status?.catalog?.sync?.running ? '同步中' : '同步词典包' }}</span>
          </button>
        </div>
        <div class="text-xl font-bold text-white tabular-nums">
          {{ (status?.catalog?.total || 0).toLocaleString() }}
          <span class="text-xs font-normal text-slate-400">词条</span>
        </div>
        <p v-if="status?.catalog?.sync?.running" class="text-[11px] text-sky-300 font-mono">
          {{ formatCatalogProgress(status.catalog.sync) }}
        </p>
        <p v-else-if="status?.catalog?.sync?.last_error" class="text-[11px] text-rose-400 truncate" :title="status.catalog.sync.last_error">
          {{ status.catalog.sync.last_error }}
        </p>
        <p v-else class="text-[11px] text-slate-500 truncate" :title="status?.catalog?.sync?.last_result || ''">
          {{ status?.catalog?.sync?.last_result || `反向捞回 ${tierSummary(2).folders.toLocaleString()} 目录 · 自动更新${status?.catalog?.auto_sync ? '开' : '关'}` }}
        </p>
      </div>

      <div class="rx-card p-4 space-y-1.5">
        <div class="flex items-center justify-between text-xs text-slate-400">
          <span class="inline-flex items-center gap-1.5 font-semibold text-slate-200">
            <Bot class="w-3.5 h-3.5 text-violet-400" />
            Tier 3 · LLM 长尾兜底
          </span>
          <span
            class="font-mono text-[11px]"
            :class="status?.llm?.enabled ? 'text-violet-400' : 'text-slate-500'"
          >
            {{ status?.llm?.enabled ? status?.llm?.model || '未选模型' : '已关闭' }}
          </span>
        </div>
        <div class="text-xl font-bold text-white tabular-nums">
          {{ (status?.llm?.cache_count || 0).toLocaleString() }}
          <span class="text-xs font-normal text-slate-400">永久缓存</span>
        </div>
        <p class="text-[11px] text-slate-500">
          今日额度 {{ status?.llm?.throttle?.daily_used || 0 }} / {{ status?.llm?.daily_limit || '∞' }}
          · 命中 {{ tierSummary(3).folders.toLocaleString() }} 目录
        </p>
      </div>

      <div class="rx-card p-4 space-y-1.5">
        <div class="flex items-center justify-between text-xs text-slate-400">
          <span class="inline-flex items-center gap-1.5 font-semibold text-slate-200">
            <FolderOpen class="w-3.5 h-3.5 text-amber-400" />
            Tier 4 · 网盘目录树
          </span>
          <span class="font-mono text-[11px] text-amber-400">
            {{ status?.browse?.policy || 'archive' }}
          </span>
        </div>
        <div class="text-xl font-bold text-white tabular-nums">
          {{ (status?.browse?.leaf_folders || 0).toLocaleString() }}
          <span class="text-xs font-normal text-slate-400">可播目录</span>
        </div>
        <p class="text-[11px] text-slate-500">
          覆盖 {{ (status?.browse?.total_files || 0).toLocaleString() }} 文件 · Emby 独立视图零扫描
        </p>
      </div>
    </div>

    <!-- Tier 3 CPAMC / LLM 模型调试与试跑控制栏 -->
    <div class="rx-card p-5 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h3 class="text-sm font-bold text-white flex items-center gap-2">
            <Sparkles class="w-4 h-4 text-violet-400" />
            <span>Tier 3 · LLM 控制台（CPAMC / OpenAI 兼容）</span>
          </h3>
          <p class="text-xs text-slate-400 mt-0.5">
            先在「同步源与兜底」填入 API 地址与密钥，在此拉取模型列表并运行 10 条只读试跑验证效果，再决定是否放量。
          </p>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            @click="fetchModels"
            :disabled="loadingModels"
            class="rx-btn rx-btn-secondary px-3 py-1.5 text-xs"
          >
            <RefreshCw class="w-3.5 h-3.5" :class="{ 'animate-spin': loadingModels }" />
            <span>拉取可用模型</span>
          </button>
          <button
            type="button"
            @click="handleDryRun"
            :disabled="dryRunning"
            class="rx-btn rx-btn-secondary px-3 py-1.5 text-xs border-violet-500/40 text-violet-200"
          >
            <FlaskConical class="w-3.5 h-3.5" />
            <span>{{ dryRunning ? '正在试跑 10 条…' : '10 条样本试跑（只读）' }}</span>
          </button>
          <button
            type="button"
            @click="handleRunBatch"
            :disabled="runningBatch || !status?.llm?.enabled"
            class="rx-btn rx-btn-primary px-3 py-1.5 text-xs"
          >
            <Play class="w-3.5 h-3.5" />
            <span>{{ runningBatch ? '执行中…' : '执行 1 批真实解析' }}</span>
          </button>
        </div>
      </div>

      <!-- 动态拉取的模型快选标签 -->
      <div v-if="models.length > 0" class="flex flex-wrap items-center gap-1.5 pt-1">
        <span class="text-[11px] text-slate-400 mr-1">点击一键应用模型：</span>
        <button
          v-for="m in models"
          :key="m"
          type="button"
          :disabled="applyingModel"
          @click="selectModel(m)"
          class="cursor-pointer px-2.5 py-1 rounded-lg text-[11px] font-mono border transition-colors"
          :class="
            status?.llm?.model === m
              ? 'bg-violet-600/30 border-violet-500 text-violet-100'
              : 'bg-slate-900 border-slate-700 text-slate-300 hover:border-violet-400'
          "
        >
          {{ m }}
        </button>
      </div>

      <!-- 10 条试跑结果对比表 -->
      <div v-if="dryRunReport" class="rounded-xl border border-slate-800 overflow-x-auto">
        <div class="px-3.5 py-2 bg-slate-900/80 border-b border-slate-800 flex flex-wrap items-center justify-between gap-2 text-xs">
          <span class="text-slate-200 font-semibold">
            试跑结果 · 模型 <code class="text-violet-300">{{ dryRunReport.model }}</code>
            <span v-if="dryRunReport.reasoning_effort" class="text-slate-400">
              (reasoning_effort={{ dryRunReport.reasoning_effort }})
            </span>
          </span>
          <span class="text-slate-400 font-mono">
            耗时 {{ dryRunReport.elapsed_ms }}ms · 可进 TMDB {{ dryRunReport.eligible_count }} / 放网盘目录 {{ dryRunReport.ineligible_count }}
          </span>
        </div>
        <table class="w-full text-left text-xs">
          <thead class="bg-slate-950/60 text-slate-400">
            <tr>
              <th class="px-3 py-2">原目录与样片</th>
              <th class="px-3 py-2">旧解析名</th>
              <th class="px-3 py-2">LLM 判定</th>
              <th class="px-3 py-2">提取片名 / 英文名 / 年份</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-slate-800/70">
            <tr v-for="it in dryRunReport.items" :key="it.folder_id" class="hover:bg-slate-900/40">
              <td class="px-3 py-2 max-w-xs">
                <div class="text-slate-200 truncate" :title="it.root_dir">{{ it.root_dir }}</div>
                <div class="text-[11px] text-slate-500 truncate">{{ it.sample_file }} ({{ it.file_count }}文件)</div>
              </td>
              <td class="px-3 py-2 text-slate-400 font-mono">
                {{ it.current_clean_title }}
                <span v-if="it.current_year" class="text-slate-500">({{ it.current_year }})</span>
              </td>
              <td class="px-3 py-2">
                <span
                  v-if="it.parsed?.eligible"
                  class="px-2 py-0.5 rounded-full text-[11px] bg-emerald-500/15 text-emerald-300 border border-emerald-500/30"
                >
                  可刮削 ({{ it.parsed.media_type }})
                </span>
                <span
                  v-else
                  class="px-2 py-0.5 rounded-full text-[11px] bg-amber-500/15 text-amber-300 border border-amber-500/30"
                >
                  转网盘目录
                </span>
              </td>
              <td class="px-3 py-2 text-slate-100">
                <span v-if="it.parsed?.eligible">
                  {{ it.parsed.title_zh || '-' }}
                  <span v-if="it.parsed.title_en" class="text-slate-400"> / {{ it.parsed.title_en }}</span>
                  <span v-if="it.parsed.year" class="text-emerald-400 font-mono ml-1">({{ it.parsed.year }})</span>
                </span>
                <span v-else class="text-slate-500">非标准影视 / 无法识别</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <!-- Tier 4 网盘目录树管理（一键转正入海报墙） -->
    <div class="rx-card p-5 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h3 class="text-sm font-bold text-white flex items-center gap-2">
            <FolderOpen class="w-4 h-4 text-amber-400" />
            <span>Tier 4 · 网盘目录树管理（Emby 独立「网盘目录」视图）</span>
          </h3>
          <p class="text-xs text-slate-400 mt-0.5">
            基于预计算索引分层懒加载（零全盘扫描）。客户端可直接按目录播放；若其中有正规影视，点「转正入海报墙」立即绑定 TMDB 并记忆规则。
          </p>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            @click="handleArchiveNoMatch"
            :disabled="archivingNoMatch"
            class="rx-btn rx-btn-secondary px-3 py-1.5 text-xs"
          >
            <Archive class="w-3.5 h-3.5" />
            <span>{{ archivingNoMatch ? '归入中…' : '将现有未命中归入目录树' }}</span>
          </button>
          <button
            type="button"
            @click="loadBrowseNodes(parentId)"
            :disabled="loadingBrowse"
            class="rx-btn rx-btn-secondary px-3 py-1.5 text-xs"
          >
            <RefreshCw class="w-3.5 h-3.5" :class="{ 'animate-spin': loadingBrowse }" />
            <span>刷新</span>
          </button>
        </div>
      </div>

      <!-- 面包屑 + 搜索栏 -->
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex flex-wrap items-center gap-1 text-xs">
          <button
            type="button"
            @click="enterDir('0')"
            class="cursor-pointer inline-flex items-center gap-1 px-2 py-1 rounded-lg bg-slate-900 border border-slate-800 text-slate-300 hover:text-white"
          >
            <Home class="w-3.5 h-3.5" />
            <span>根目录</span>
          </button>
          <button
            v-if="parentId !== '0'"
            type="button"
            @click="goUp"
            class="cursor-pointer inline-flex items-center gap-1 px-2 py-1 rounded-lg bg-slate-900 border border-slate-800 text-slate-300 hover:text-white"
          >
            <ArrowLeft class="w-3.5 h-3.5" />
            <span>上级</span>
          </button>
          <template v-for="bc in breadcrumbs" :key="bc.node_id">
            <ChevronRight class="w-3.5 h-3.5 text-slate-600" />
            <button
              type="button"
              @click="enterDir(bc.node_id)"
              class="cursor-pointer px-2 py-1 rounded-lg text-slate-300 hover:bg-slate-900 hover:text-white"
            >
              {{ bc.name }}
            </button>
          </template>
        </div>

        <form @submit.prevent="loadBrowseNodes(parentId)" class="flex items-center gap-1.5">
          <div class="relative">
            <Search class="w-3.5 h-3.5 text-slate-500 absolute left-2.5 top-1/2 -translate-y-1/2" />
            <input
              v-model="browseKeyword"
              type="text"
              placeholder="搜索网盘目录路径…"
              class="bg-slate-900 border border-slate-700 focus:border-emerald-500 rounded-xl pl-8 pr-3 py-1.5 text-xs text-slate-100 w-52"
            />
          </div>
          <button type="submit" class="rx-btn rx-btn-secondary px-3 py-1.5 text-xs">查找</button>
        </form>
      </div>

      <!-- 目录与叶节点列表 -->
      <div v-if="loadingBrowse" class="py-10 text-center text-xs text-slate-400">正在加载目录节点…</div>
      <div v-else-if="browseItems.length === 0" class="py-10 text-center text-xs text-slate-500 space-y-2">
        <CheckCircle2 class="w-6 h-6 mx-auto text-slate-600" />
        <p>当前层级暂无网盘目录节点。若需启用方案 4B，请先在「同步源与兜底」将未命中策略设为「网盘目录直播」或点击上方按钮归入。</p>
      </div>
      <div v-else class="rounded-xl border border-slate-800 divide-y divide-slate-800/80 overflow-hidden">
        <div
          v-for="node in browseItems"
          :key="node.node_id"
          class="px-4 py-3 flex flex-wrap items-center justify-between gap-3 hover:bg-slate-900/50 transition-colors"
        >
          <!-- 虚拟目录节点 -->
          <button
            v-if="node.node_kind === 0"
            type="button"
            @click="enterDir(node.node_id)"
            class="cursor-pointer flex items-center gap-3 text-left flex-1 min-w-0"
          >
            <Folder class="w-4 h-4 text-amber-400 shrink-0" />
            <div class="min-w-0">
              <div class="text-sm font-medium text-slate-100 truncate">{{ node.name }}</div>
              <div class="text-[11px] text-slate-500 font-mono truncate">
                {{ node.child_dir_count }} 个子项 · {{ node.file_count }} 个视频文件
              </div>
            </div>
          </button>

          <!-- 可播叶目录节点 -->
          <div v-else class="flex items-center gap-3 flex-1 min-w-0">
            <Tv v-if="node.inferred_media_type === 'tv'" class="w-4 h-4 text-sky-400 shrink-0" />
            <Film v-else class="w-4 h-4 text-emerald-400 shrink-0" />
            <div class="min-w-0">
              <div class="text-sm font-medium text-slate-100 truncate" :title="node.full_path">
                {{ node.name }}
              </div>
              <div class="text-[11px] text-slate-500 truncate">
                {{ node.full_path }} · {{ node.file_count }} 文件
                <span v-if="node.category" class="ml-1 text-slate-400">[{{ node.category }}]</span>
              </div>
            </div>
          </div>

          <div v-if="node.node_kind === 1 && node.folder_id" class="flex items-center gap-2 shrink-0">
            <button
              type="button"
              @click="openPromoteModal(node)"
              :disabled="busyFolderId === node.folder_id"
              class="rx-btn rx-btn-primary px-2.5 py-1 text-xs"
            >
              <Link2 class="w-3.5 h-3.5" />
              <span>转正入海报墙</span>
            </button>
            <button
              type="button"
              @click="handleIgnoreLeaf(node)"
              :disabled="busyFolderId === node.folder_id"
              class="rx-btn rx-btn-secondary px-2.5 py-1 text-xs text-slate-400 hover:text-rose-300"
            >
              <EyeOff class="w-3.5 h-3.5" />
              <span>屏蔽</span>
            </button>
          </div>
          <ChevronRight v-else class="w-4 h-4 text-slate-600 shrink-0" />
        </div>
      </div>

      <div v-if="browseTotal > browseItems.length" class="text-right text-[11px] text-slate-500">
        当前显示前 {{ browseItems.length }} 项，共 {{ browseTotal }} 项（可通过搜索框精确定位）
      </div>
    </div>

    <BindTmdbModal
      :modal="promoteModal"
      :binding="binding"
      @close="promoteModal.visible = false"
      @submit="handlePromoteSubmit"
      @convert-local="handlePromoteLocal"
    />
  </div>
</template>
