<script setup>
import { ref, computed, onMounted } from 'vue'
import {
  FolderTree,
  Folder,
  FolderOpen,
  ChevronRight,
  ArrowLeft,
  Home,
  Ban,
  RefreshCw,
  Film
} from 'lucide-vue-next'
import { adminApi } from '../../api/admin'
import { useToast } from '../../composables/useToast'

const toast = useToast()

const currentParent = ref('')
const serverBreadcrumbs = ref([])
const items = ref([])
const directFileCount = ref(0)
const parentExcluded = ref(false)
const parentExactExcluded = ref(false)
const loading = ref(false)
const busyPrefix = ref(null)
const keyword = ref('')

const breadcrumbs = computed(() => {
  if (serverBreadcrumbs.value.length > 0) return serverBreadcrumbs.value
  if (!currentParent.value) return []
  const segs = currentParent.value.split('/').filter(Boolean)
  return segs.map((name, idx) => ({
    name,
    repaired_name: null,
    path: '/' + segs.slice(0, idx + 1).join('/')
  }))
})

const filtered = computed(() => {
  const kw = keyword.value.trim().toLowerCase()
  const rows = items.value
  return kw
    ? rows.filter(
        r =>
          (r.repaired_name || '').toLowerCase().includes(kw) ||
          (r.name || '').toLowerCase().includes(kw) ||
          (r.prefix || '').toLowerCase().includes(kw)
      )
    : rows
})

const totals = computed(() => {
  return items.value.reduce(
    (acc, row) => {
      acc.files += row.file_count || 0
      acc.folders += row.folder_count || 0
      acc.failed += row.failed_count || 0
      return acc
    },
    { files: directFileCount.value, folders: 0, failed: 0 }
  )
})

async function load(parentPath = currentParent.value) {
  loading.value = true
  try {
    const data = await adminApi.listRecognizerDirectories(parentPath, 200)
    currentParent.value = data.parent || ''
    serverBreadcrumbs.value = data.breadcrumbs || []
    items.value = data.items || []
    directFileCount.value = data.direct_file_count || 0
    parentExcluded.value = Boolean(data.parent_excluded)
    parentExactExcluded.value = Boolean(data.parent_exact_excluded)
  } catch (err) {
    toast.error('加载目录透视失败：' + err.message)
  } finally {
    loading.value = false
  }
}

function enterDirectory(path) {
  keyword.value = ''
  load(path)
}

function goUp() {
  if (!currentParent.value) return
  const segs = currentParent.value.split('/').filter(Boolean)
  segs.pop()
  enterDirectory(segs.length ? '/' + segs.join('/') : '')
}

async function toggleExcludePath(prefix, isExactExcluded) {
  const action = isExactExcluded ? 'remove' : 'add'
  busyPrefix.value = prefix
  try {
    const res = await adminApi.toggleExcludePrefix(prefix, action)
    toast.success(
      action === 'add'
        ? `已排除目录 ${res.prefix}`
        : `已恢复目录 ${res.prefix}`
    )
    await load(currentParent.value)
  } catch (err) {
    toast.error('操作失败：' + err.message)
  } finally {
    busyPrefix.value = null
  }
}

function barClass(rate) {
  if (rate >= 60) return 'bg-rose-500'
  if (rate >= 25) return 'bg-amber-400'
  return 'bg-emerald-500'
}

function barWidth(rate) {
  return `${Math.min(100, Math.max(rate > 0 ? 3 : 0, rate))}%`
}

onMounted(() => load(''))
</script>

<template>
  <section class="card p-6 rounded-2xl space-y-5">
    <!-- 标题栏 -->
    <div class="flex flex-wrap items-start justify-between gap-3 border-b border-slate-800 pb-4">
      <div class="space-y-1">
        <h2 class="text-base font-bold text-white flex items-center gap-2">
          <FolderTree class="w-4 h-4 text-indigo-400" aria-hidden="true" />
          <span>资源目录透视 & 一键排除（右侧真实 AList 路径）</span>
        </h2>
        <p class="text-xs text-slate-400 leading-relaxed max-w-2xl">
          从最顶级目录开始逐级点击浏览<strong>右侧真实网盘文件夹</strong>，实时查看各目录文件数与刮削失败率；点击「排除」会精准写入
          <code class="font-mono text-slate-300">sync.path_exclude_prefixes</code> 并即时热更新。
        </p>
      </div>
      <div class="flex items-center gap-2">
        <button
          v-if="currentParent"
          type="button"
          :disabled="loading"
          @click="goUp"
          class="cursor-pointer disabled:opacity-50 px-3 py-2 rounded-xl bg-slate-900 hover:bg-slate-800 border border-slate-700/80 text-slate-200 text-xs flex items-center gap-1.5 transition-colors"
        >
          <ArrowLeft class="w-3.5 h-3.5" aria-hidden="true" />
          <span>返回上一级</span>
        </button>
        <button
          type="button"
          :disabled="loading"
          @click="load(currentParent)"
          class="cursor-pointer disabled:opacity-50 px-3 py-2 rounded-xl bg-slate-800 hover:bg-slate-700 text-slate-200 text-xs flex items-center gap-1.5 transition-colors"
        >
          <RefreshCw class="w-3.5 h-3.5" :class="{ 'animate-spin': loading }" aria-hidden="true" />
          <span>刷新</span>
        </button>
      </div>
    </div>

    <!-- 面包屑导航栏 -->
    <div class="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5 rounded-xl bg-slate-950/90 border border-slate-800">
      <nav aria-label="目录路径导航" class="flex flex-wrap items-center gap-1 text-xs min-w-0">
        <button
          type="button"
          @click="enterDirectory('')"
          class="cursor-pointer inline-flex items-center gap-1.5 px-2 py-1 rounded-lg transition-colors"
          :class="!currentParent ? 'bg-indigo-500/20 text-indigo-300 font-semibold' : 'text-slate-400 hover:text-white hover:bg-slate-800/80'"
        >
          <Home class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
          <span>根目录</span>
        </button>
        <template v-for="(crumb, idx) in breadcrumbs" :key="crumb.path">
          <ChevronRight class="w-3.5 h-3.5 text-slate-600 shrink-0" aria-hidden="true" />
          <button
            type="button"
            @click="enterDirectory(crumb.path)"
            class="cursor-pointer px-2 py-1 rounded-lg transition-colors max-w-[220px] truncate"
            :title="crumb.repaired_name ? `${crumb.repaired_name}（原路径：${crumb.path}）` : crumb.path"
            :class="idx === breadcrumbs.length - 1 ? 'bg-indigo-500/20 text-indigo-300 font-semibold' : 'text-slate-400 hover:text-white hover:bg-slate-800/80'"
          >
            {{ crumb.repaired_name || crumb.name }}
          </button>
        </template>
      </nav>

      <div v-if="currentParent" class="flex items-center gap-2 shrink-0">
        <span
          v-if="parentExcluded && !parentExactExcluded"
          class="px-2 py-1 rounded-lg bg-rose-950/80 text-rose-300 border border-rose-500/30 text-[11px]"
        >
          已被上级目录排除
        </span>
        <button
          v-else
          type="button"
          :disabled="busyPrefix === currentParent"
          @click="toggleExcludePath(currentParent, parentExactExcluded)"
          class="cursor-pointer disabled:opacity-50 px-2.5 py-1 rounded-lg text-[11px] font-medium flex items-center gap-1 border transition-colors"
          :class="
            parentExactExcluded
              ? 'bg-emerald-950/70 hover:bg-emerald-900/70 border-emerald-500/40 text-emerald-300'
              : 'bg-rose-950/60 hover:bg-rose-900/60 border-rose-500/40 text-rose-300'
          "
        >
          <Ban class="w-3 h-3" aria-hidden="true" />
          <span>{{ parentExactExcluded ? '恢复当前目录' : '排除当前目录' }}</span>
        </button>
      </div>
    </div>

    <!-- 汇总统计 -->
    <div class="grid grid-cols-2 sm:grid-cols-4 gap-3">
      <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-3">
        <div class="text-[11px] text-slate-400">当前层子文件夹</div>
        <div class="text-lg font-bold text-white font-mono tabular-nums mt-0.5">{{ items.length }}</div>
      </div>
      <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-3">
        <div class="text-[11px] text-slate-400">范围内视频文件</div>
        <div class="text-lg font-bold text-sky-300 font-mono tabular-nums mt-0.5">{{ totals.files.toLocaleString() }}</div>
      </div>
      <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-3">
        <div class="text-[11px] text-slate-400">子目录作品组</div>
        <div class="text-lg font-bold text-indigo-300 font-mono tabular-nums mt-0.5">{{ totals.folders.toLocaleString() }}</div>
      </div>
      <div class="bg-slate-950/70 border border-slate-800 rounded-xl p-3">
        <div class="text-[11px] text-slate-400">失败/存疑</div>
        <div class="text-lg font-bold text-amber-300 font-mono tabular-nums mt-0.5">{{ totals.failed.toLocaleString() }}</div>
      </div>
    </div>

    <!-- 过滤框 + 直属文件提示 -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="relative w-full max-w-sm">
        <label for="dir-perspective-search" class="visually-hidden">过滤当前层文件夹</label>
        <input
          id="dir-perspective-search"
          v-model="keyword"
          type="search"
          placeholder="筛选当前层文件夹名称…"
          class="w-full bg-slate-950/90 border border-slate-700/80 focus:border-indigo-500 rounded-xl px-3.5 py-2 text-xs text-slate-100"
        />
      </div>
      <div
        v-if="directFileCount > 0"
        class="inline-flex items-center gap-1.5 text-xs text-slate-400 bg-slate-950/80 border border-slate-800 px-3 py-1.5 rounded-xl"
      >
        <Film class="w-3.5 h-3.5 text-sky-400" aria-hidden="true" />
        <span>当前目录直属 <strong class="text-slate-200 font-mono">{{ directFileCount.toLocaleString() }}</strong> 个视频文件</span>
      </div>
    </div>

    <!-- 加载骨架 -->
    <div v-if="loading" class="space-y-2">
      <div v-for="n in 5" :key="n" class="h-16 rounded-xl bg-slate-900/60 animate-pulse"></div>
    </div>

    <!-- 空状态 -->
    <div
      v-else-if="filtered.length === 0"
      class="rounded-xl border border-slate-800 bg-slate-950/60 p-8 text-center text-xs text-slate-400 space-y-2"
    >
      <p v-if="currentParent && directFileCount > 0">
        已到达最底层文件夹，当前目录下包含 {{ directFileCount.toLocaleString() }} 个视频文件（无更深子文件夹）。
      </p>
      <p v-else>
        当前层级暂无子文件夹数据，请先完成一次 strm.txt 同步或更换筛选关键词。
      </p>
    </div>

    <!-- 文件夹列表 -->
    <ul v-else class="space-y-2">
      <li
        v-for="row in filtered"
        :key="row.prefix"
        class="rounded-xl border bg-slate-950/70 p-3 flex flex-col sm:flex-row sm:items-center gap-3 transition-colors"
        :class="
          row.is_excluded
            ? 'border-slate-800/60 opacity-75'
            : 'border-slate-800 hover:border-indigo-500/45 hover:bg-slate-900/70'
        "
      >
        <!-- 左侧可点击文件夹主体 -->
        <button
          type="button"
          @click="enterDirectory(row.prefix)"
          class="min-w-0 flex-1 text-left flex items-start gap-3 cursor-pointer group"
          :title="row.has_children ? `点击进入 ${row.prefix}` : `查看目录 ${row.prefix}`"
        >
          <div
            class="mt-0.5 w-9 h-9 rounded-xl flex items-center justify-center shrink-0 border transition-colors"
            :class="
              row.is_excluded
                ? 'bg-slate-900 border-slate-800 text-slate-500'
                : row.has_children
                  ? 'bg-indigo-500/15 border-indigo-500/30 text-indigo-300 group-hover:bg-indigo-500/25'
                  : 'bg-slate-900 border-slate-700/80 text-sky-300 group-hover:border-sky-500/40'
            "
          >
            <FolderOpen v-if="row.has_children" class="w-4 h-4" aria-hidden="true" />
            <Folder v-else class="w-4 h-4" aria-hidden="true" />
          </div>

          <div class="min-w-0 flex-1 space-y-1.5">
            <div class="flex items-center gap-2 flex-wrap">
              <span class="text-sm font-semibold text-slate-100 group-hover:text-indigo-200 break-all transition-colors">
                {{ row.repaired_name || row.name }}
              </span>
              <span
                v-if="row.repaired_name"
                class="px-1.5 py-0.5 rounded bg-slate-900/90 text-slate-500 border border-slate-800 text-[10px] font-mono max-w-[160px] truncate"
                :title="`原始网盘乱码目录名：${row.name}（播放与排除均精准绑定原路径）`"
              >
                原名: {{ row.name }}
              </span>
              <span
                v-if="row.has_children"
                class="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-slate-800/90 text-slate-400 text-[10px]"
              >
                <span>可展开</span>
                <ChevronRight class="w-3 h-3" aria-hidden="true" />
              </span>
              <span
                v-if="row.is_exact_excluded"
                class="px-1.5 py-0.5 rounded bg-rose-950 text-rose-300 border border-rose-500/40 text-[10px] font-medium"
              >
                已排除
              </span>
              <span
                v-else-if="row.is_excluded"
                class="px-1.5 py-0.5 rounded bg-rose-950/60 text-rose-300/80 border border-rose-500/30 text-[10px] font-medium"
              >
                上级已排除
              </span>
            </div>

            <div class="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] font-mono text-slate-400 tabular-nums">
              <span>{{ row.file_count.toLocaleString() }} 文件</span>
              <span>{{ row.folder_count.toLocaleString() }} 作品</span>
              <span :class="row.failed_count > 0 ? 'text-amber-300' : 'text-slate-500'">
                失败 {{ row.failed_count.toLocaleString() }}
              </span>
              <span class="text-slate-500">{{ row.failure_rate }}%</span>
            </div>

            <div class="h-1.5 w-full max-w-md rounded-full bg-slate-900 overflow-hidden border border-slate-800">
              <div
                class="h-full rounded-full transition-all duration-300"
                :class="row.is_excluded ? 'bg-slate-700' : barClass(row.failure_rate)"
                :style="{ width: barWidth(row.failure_rate) }"
              ></div>
            </div>
          </div>
        </button>

        <!-- 右侧排除操作 -->
        <div class="shrink-0 flex items-center gap-2 self-end sm:self-center">
          <span
            v-if="row.is_excluded && !row.is_exact_excluded"
            class="px-3 py-1.5 rounded-xl text-[11px] text-slate-500 border border-slate-800 bg-slate-900/50"
          >
            由上级排除
          </span>
          <button
            v-else
            type="button"
            :disabled="busyPrefix === row.prefix"
            @click.stop="toggleExcludePath(row.prefix, row.is_exact_excluded)"
            class="cursor-pointer disabled:opacity-50 px-3 py-1.5 rounded-xl text-xs font-medium flex items-center gap-1.5 border transition-colors"
            :class="
              row.is_exact_excluded
                ? 'bg-emerald-950/70 hover:bg-emerald-900/70 border-emerald-500/40 text-emerald-300'
                : 'bg-rose-950/60 hover:bg-rose-900/60 border-rose-500/40 text-rose-300'
            "
          >
            <Ban class="w-3.5 h-3.5" aria-hidden="true" />
            <span>{{ row.is_exact_excluded ? '恢复挂载' : '排除目录' }}</span>
          </button>
        </div>
      </li>
    </ul>
  </section>
</template>
