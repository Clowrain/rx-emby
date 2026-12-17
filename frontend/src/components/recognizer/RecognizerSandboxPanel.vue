<script setup>
import { ref, computed } from 'vue'
import {
  FlaskConical,
  Play,
  Loader2,
  CheckCircle2,
  XCircle,
  Sparkles,
  AlertTriangle,
  Scan,
  Wand2
} from 'lucide-vue-next'
import { adminApi } from '../../api/admin'
import { useToast } from '../../composables/useToast'

const toast = useToast()

const mode = ref('sandbox') // 'sandbox' | 'dryrun'
const rawText = ref('')
const running = ref(false)
const results = ref([])
const errorMessage = ref('')
const filterMode = ref('all')

const dryRunning = ref(false)
const dryReport = ref(null)

const SAMPLE_LINES = [
  '115/IMAX/信条 - IMAX (2020)/{tmdb-577922}/信条.2020.strm#http://xiaoya.host:5678/d/🏷️我的115分享/电影/原盘/004K REMUX/Tenet.2020.IMAX.2160p.BluRay.REMUX.HEVC.DTS-HD.MA.5.1-FGT.mkv',
  '刮削失败/综艺/国内综艺/现在就出发 (2023)/Season 3/20251105_王安宇直拍.strm#http://xiaoya.host:5678/d/综艺/国内综艺/X 现在就出发/S03/20251105_王安宇直拍.mp4',
  '动漫/儿童/猫和老鼠 (1975)/{tmdb-7842}/Season 1960/猫和老鼠.1975.S1960E28.strm#http://xiaoya.host:5678/d/动漫/儿童/猫和老鼠/猫和老鼠 电视剧/1-161/Tom and Jerry (1940) - S1960E28 - The Cat\'s Me-Ouch (1080p AMZN WEB-DL x265 Ghost).mkv'
].join('\n')

const lines = computed(() =>
  rawText.value
    .split(/\r?\n/)
    .map(line => line.trim())
    .filter(Boolean)
)

const stats = computed(() => {
  const total = results.value.length
  const matched = results.value.filter(r => r.record).length
  const excluded = total - matched
  const localHits = results.value.filter(r => r.local_match).length
  return { total, matched, excluded, localHits }
})

const visibleResults = computed(() => {
  if (filterMode.value === 'matched') return results.value.filter(r => r.record)
  if (filterMode.value === 'excluded') return results.value.filter(r => !r.record)
  if (filterMode.value === 'local') return results.value.filter(r => r.local_match)
  return results.value
})

const dryCards = computed(() => {
  const r = dryReport.value
  if (!r) return []
  return [
    { key: 'total_lines', label: '索引总行数', value: r.total_lines, tone: 'text-slate-100' },
    { key: 'excluded', label: '规则排除', value: r.excluded, tone: 'text-slate-400' },
    { key: 'corrected', label: '季集修正', value: r.corrected, tone: 'text-amber-300' },
    { key: 'local_relinks', label: '复用本地作品', value: r.local_relinks, tone: 'text-indigo-300' },
    { key: 'needs_scrape', label: '需刮削', value: r.needs_scrape, tone: 'text-emerald-300' }
  ]
})

function fillSamples() {
  rawText.value = SAMPLE_LINES
}

async function runSandbox() {
  if (lines.value.length === 0) {
    toast.warn('请先粘贴至少一行 strm.txt 内容')
    return
  }
  if (lines.value.length > 5000) {
    toast.warn('单次最多测试 5000 行，请先精简样本')
    return
  }
  running.value = true
  errorMessage.value = ''
  try {
    const data = await adminApi.testRecognizer({ lines: lines.value })
    results.value = data.items || []
    filterMode.value = 'all'
    if (results.value.length === 0) {
      toast.info('识别完成，但没有返回结果')
    }
  } catch (err) {
    errorMessage.value = err.message
    toast.error('沙盒测试失败：' + err.message)
  } finally {
    running.value = false
  }
}

async function runDryRun() {
  if (dryRunning.value) return
  dryRunning.value = true
  try {
    const data = await adminApi.dryRunRecognizer({})
    dryReport.value = data.report || null
    toast.success('全库变更预演完成，未修改任何数据')
  } catch (err) {
    toast.error('变更预演失败：' + err.message)
  } finally {
    dryRunning.value = false
  }
}

const actionLabels = {
  manual: '保留人工绑定',
  reuse: '复用本地作品',
  verify: '校验作品信息',
  exact: '仅精确匹配',
  classify: '待定目录形态',
  llm: 'LLM 清洗路径',
  browse: '归入网盘目录',
  archive: '保留待处理'
}

const confidenceLabels = { 1: '低', 2: '中', 3: '高' }

function mediaTypeLabel(item) {
  if (item.record.is_non_film) return '非影视'
  if (item.record.needs_dir_classify || item.parse_confidence === 1) return '类型待确认'
  return item.record.inferred_media_type === 'movie' ? '电影' : '剧集'
}

function hasEpisodeNumber(record) {
  return record?.inferred_media_type === 'tv' && !record.episodes_unresolved && !record.needs_dir_classify && !record.is_non_film
}

function seasonEpisode(record) {
  const s = String(record.season_number ?? 0).padStart(2, '0')
  const e = String(record.episode_number ?? 1).padStart(2, '0')
  return `S${s}E${e}`
}
</script>

<template>
  <section class="card p-5 rounded-2xl space-y-4">
    <!-- 顶部栏 + 模式切换 -->
    <div class="flex flex-wrap items-center justify-between gap-3 border-b border-slate-800 pb-4">
      <div class="flex flex-wrap items-center gap-2">
        <div role="tablist" aria-label="测试模式切换" class="inline-flex p-1 rounded-xl bg-slate-950/90 border border-slate-800">
          <button
            type="button"
            role="tab"
            :aria-selected="mode === 'sandbox'"
            @click="mode = 'sandbox'"
            class="cursor-pointer px-3 py-1.5 rounded-lg text-xs font-semibold flex items-center gap-1.5 transition-colors"
            :class="mode === 'sandbox' ? 'bg-emerald-600 text-white' : 'text-slate-400 hover:text-slate-200'"
          >
            <FlaskConical class="w-3.5 h-3.5" aria-hidden="true" />
            <span>样本识别</span>
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="mode === 'dryrun'"
            @click="mode = 'dryrun'"
            class="cursor-pointer px-3 py-1.5 rounded-lg text-xs font-semibold flex items-center gap-1.5 transition-colors"
            :class="mode === 'dryrun' ? 'bg-indigo-600 text-white' : 'text-slate-400 hover:text-slate-200'"
          >
            <Scan class="w-3.5 h-3.5" aria-hidden="true" />
            <span>全库变更预演</span>
          </button>
        </div>
        <span class="text-xs text-slate-400">
          {{ mode === 'sandbox' ? '默认按 # 右侧的物理播放路径识别。沙盒只查询本地库，预判处理方式，不调用 TMDB 或 LLM。' : '按已保存的规则预览全库变化。要应用变更，请到任务中心执行全量重解析。' }}
        </span>
      </div>

      <div v-if="mode === 'sandbox'" class="flex items-center gap-2">
        <button
          type="button"
          @click="fillSamples"
          class="cursor-pointer px-3 py-2 rounded-xl bg-slate-800 hover:bg-slate-700 text-slate-200 text-xs font-medium flex items-center gap-1.5 transition-colors"
        >
          <Wand2 class="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
          <span>载入示例</span>
        </button>
        <button
          type="button"
          :disabled="running"
          @click="runSandbox"
          class="cursor-pointer disabled:opacity-50 px-4 py-2 rounded-xl bg-emerald-600 hover:bg-emerald-500 text-white text-xs font-semibold flex items-center gap-1.5 transition-colors"
        >
          <Loader2 v-if="running" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
          <Play v-else class="w-3.5 h-3.5" aria-hidden="true" />
          <span>{{ running ? '解析中…' : '识别样本' }}</span>
        </button>
      </div>

      <button
        v-else
        type="button"
        :disabled="dryRunning"
        @click="runDryRun"
        class="cursor-pointer disabled:opacity-50 px-4 py-2 rounded-xl bg-indigo-600 hover:bg-indigo-500 text-white text-xs font-semibold flex items-center gap-1.5 transition-colors"
      >
        <Loader2 v-if="dryRunning" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
        <Sparkles v-else class="w-3.5 h-3.5" aria-hidden="true" />
        <span>{{ dryRunning ? '预演中…' : '运行全库预演' }}</span>
      </button>
    </div>

    <!-- 模式 1：样本识别 -->
    <div v-if="mode === 'sandbox'" class="grid grid-cols-1 lg:grid-cols-5 gap-4">
      <div class="lg:col-span-2 space-y-2.5">
        <div class="flex items-center justify-between">
          <label for="sandbox-lines" class="text-xs font-semibold text-slate-200">strm.txt 样本</label>
          <span class="text-[11px] font-mono text-slate-500 tabular-nums">{{ lines.length }} 行</span>
        </div>
        <textarea
          id="sandbox-lines"
          v-model="rawText"
          rows="10"
          spellcheck="false"
          aria-describedby="sandbox-help"
          placeholder="电影/信条.strm#http://xiaoya.host:5678/d/电影/Tenet.2020.mkv"
          class="w-full bg-slate-950 border border-slate-700 focus:border-emerald-500 rounded-xl px-3.5 py-2.5 text-xs font-mono leading-relaxed text-slate-100 resize-y"
        ></textarea>
        <p id="sandbox-help" class="text-xs text-slate-400 leading-relaxed">
          每行一条，最多 5000 行。请一起粘贴同一目录的文件，便于判断目录类型和集号。示例包含电影、综艺和动画，可对照 # 两侧的路径。
        </p>
        <div v-if="errorMessage" role="alert" class="rounded-lg bg-rose-950/50 border border-rose-500/40 px-3 py-2 text-[11px] text-rose-200 break-all">
          {{ errorMessage }}
        </div>
        <div v-if="results.length > 0" class="grid grid-cols-3 gap-2 text-[11px] font-mono tabular-nums">
          <div class="rounded-lg bg-slate-950/70 border border-slate-800 px-2.5 py-2">
            <div class="text-[10px] text-slate-500">已解析</div>
            <div class="text-emerald-300 font-bold mt-0.5">{{ stats.matched }}</div>
          </div>
          <div class="rounded-lg bg-slate-950/70 border border-slate-800 px-2.5 py-2">
            <div class="text-[10px] text-slate-500">已过滤</div>
            <div class="text-rose-300 font-bold mt-0.5">{{ stats.excluded }}</div>
          </div>
          <div class="rounded-lg bg-slate-950/70 border border-slate-800 px-2.5 py-2">
            <div class="text-[10px] text-slate-500">本地已有</div>
            <div class="text-indigo-300 font-bold mt-0.5">{{ stats.localHits }}</div>
          </div>
        </div>
      </div>

      <div class="lg:col-span-3 space-y-2.5 min-w-0">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div role="group" aria-label="测试结果筛选" class="flex flex-wrap gap-1 bg-slate-950/90 p-1 rounded-xl border border-slate-800">
            <button
              v-for="opt in [
                { key: 'all', label: '全部' },
                { key: 'matched', label: '已解析' },
                { key: 'excluded', label: '已过滤' },
                { key: 'local', label: '本地已有' }
              ]"
              :key="opt.key"
              type="button"
              :aria-pressed="filterMode === opt.key"
              @click="filterMode = opt.key"
              class="cursor-pointer px-2.5 py-1 rounded-lg text-[11px] font-medium transition-colors"
              :class="filterMode === opt.key ? 'bg-emerald-600 text-white' : 'text-slate-400 hover:text-slate-200'"
            >
              {{ opt.label }}
            </button>
          </div>
          <span role="status" class="text-[11px] text-slate-400 font-mono tabular-nums">{{ visibleResults.length }} 条</span>
        </div>

        <div class="max-h-[26rem] overflow-y-auto space-y-2 pr-1">
          <div
            v-if="visibleResults.length === 0 && !errorMessage"
            class="rounded-xl border border-slate-800 bg-slate-950/60 p-10 text-center text-xs text-slate-400"
          >
            <span v-if="running">正在识别样本…</span>
            <span v-else-if="results.length">没有符合筛选条件的样本，请切换到「全部」。</span>
            <span v-else>粘贴样本或选择「载入示例」，再点「识别样本」查看每行的解析结果和处理方式。</span>
          </div>

          <article
            v-for="item in visibleResults"
            :key="item.line_number"
            class="rounded-xl border p-3 space-y-2 [overflow-wrap:anywhere]"
            :class="item.record ? 'border-slate-800 bg-slate-950/70' : 'border-rose-800/50 bg-rose-950/20'"
          >
            <div class="flex items-center justify-between gap-2 flex-wrap">
              <div class="flex items-center gap-2 min-w-0">
                <span class="text-[10px] font-mono text-slate-500">#{{ item.line_number }}</span>
                <CheckCircle2 v-if="item.record" class="w-3.5 h-3.5 text-emerald-400 shrink-0" aria-hidden="true" />
                <XCircle v-else class="w-3.5 h-3.5 text-rose-400 shrink-0" aria-hidden="true" />
                <span v-if="item.record" class="font-semibold text-sm text-white truncate">
                  {{ item.record.clean_title }}
                </span>
                <span v-if="item.record?.en_title && item.record.en_title !== item.record.clean_title" class="text-[11px] text-slate-400 truncate">
                  · {{ item.record.en_title }}
                </span>
                <span v-else-if="!item.record" class="text-xs text-rose-200">
                  已过滤：<span class="font-mono">{{ item.excluded_reason || '规则排除' }}</span>
                </span>
              </div>
              <div class="flex flex-wrap items-center gap-1.5">
                <span
                  v-if="hasEpisodeNumber(item.record)"
                  class="px-1.5 py-0.5 rounded bg-emerald-950 text-emerald-300 border border-emerald-500/30 text-[10px] font-mono"
                >
                  {{ seasonEpisode(item.record) }}
                </span>
                <span
                  v-if="item.local_match"
                  class="px-1.5 py-0.5 rounded bg-indigo-950 text-indigo-300 border border-indigo-500/30 text-[10px] font-medium"
                  :title="`已命中本地作品 #${item.local_match.work_id}（来源：${item.local_match.metadata_source}）`"
                >
                  本地已有 #{{ item.local_match.work_id }}
                </span>
                <span
                  v-if="item.action"
                  class="px-1.5 py-0.5 rounded bg-slate-900 text-slate-300 border border-slate-800 text-[11px]"
                >
                  {{ actionLabels[item.action] }}
                </span>
              </div>
            </div>

            <div v-if="item.record" class="flex flex-wrap items-center gap-1.5 text-[10px] font-mono">
              <span
                class="px-1.5 py-0.5 rounded border"
                :class="item.parse_confidence === 1 ? 'border-amber-500/30 text-amber-300' : 'border-slate-700 text-slate-300'"
              >
                {{ confidenceLabels[item.parse_confidence] }}置信度
              </span>
              <span class="px-1.5 py-0.5 rounded bg-slate-900 border border-slate-800 text-slate-300">
                {{ item.record.year || '年份未知' }}
              </span>
              <span
                class="px-1.5 py-0.5 rounded"
                :class="item.record.inferred_media_type === 'movie'
                  ? 'bg-amber-950 text-amber-300 border border-amber-500/30'
                  : 'bg-sky-950 text-sky-300 border border-sky-500/30'"
              >
                {{ mediaTypeLabel(item) }} · {{ item.record.inferred_category }}
              </span>
              <span v-if="item.record.needs_dir_classify" class="px-1.5 py-0.5 rounded bg-indigo-950 text-indigo-200 border border-indigo-500/40">
                目录形态待定
              </span>
              <span v-if="item.record.episodes_unresolved" class="px-1.5 py-0.5 rounded bg-amber-950 text-amber-200 border border-amber-500/40">
                集号未定安全阀
              </span>
              <span v-if="item.record.is_non_film" class="px-1.5 py-0.5 rounded bg-teal-950 text-teal-300 border border-teal-500/40">
                非影视归档
              </span>
              <span v-if="item.record.tmdb_id" class="px-1.5 py-0.5 rounded bg-sky-950 text-sky-300 border border-sky-500/30">
                TMDB #{{ item.record.tmdb_id }}
              </span>
              <span v-if="item.record.air_date" class="px-1.5 py-0.5 rounded bg-slate-900 border border-slate-800 text-slate-300">
                播出 {{ item.record.air_date }}
              </span>
              <span v-if="item.record.is_special" class="px-1.5 py-0.5 rounded bg-purple-950 text-purple-300 border border-purple-500/30">
                特别篇
              </span>
              <span v-if="item.record.version_tag" class="px-1.5 py-0.5 rounded bg-slate-900 border border-slate-800 text-slate-400">
                {{ item.record.version_tag }}
              </span>
            </div>

            <p v-if="item.record?.episodes_unresolved" class="text-xs text-amber-200">
              同目录的多个文件无法区分集号，系统会避免把它们全部列为第 1 集。
            </p>
            <p v-else-if="item.action === 'classify'" class="text-xs text-indigo-200">
              需要判断该目录属于同一部剧、电影合集还是非影视内容。
            </p>
            <p v-else-if="item.parse_reason" class="text-[11px] text-amber-300 break-words">
              {{ item.parse_reason }}
            </p>

            <div v-if="item.matched_rules?.length" class="flex flex-wrap items-center gap-1">
              <span class="text-[10px] text-slate-500">命中识别词</span>
              <span
                v-for="rule in item.matched_rules"
                :key="rule"
                class="px-1.5 py-0.5 rounded bg-emerald-500/10 border border-emerald-500/25 text-[10px] font-mono text-emerald-300"
              >
                {{ rule }}
              </span>
            </div>

            <div v-if="item.record" class="text-[11px] font-mono text-slate-400 break-all">{{ item.record.alist_path }}</div>
          </article>
        </div>
      </div>
    </div>

    <!-- 模式 2：全库变更预演 -->
    <div v-else class="space-y-4">
      <div v-if="dryReport" class="space-y-4">
        <div class="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-5 gap-3">
          <div v-for="card in dryCards" :key="card.key" class="rounded-xl bg-slate-950/70 border border-slate-800 p-3">
            <div class="text-[11px] text-slate-400">{{ card.label }}</div>
            <div class="text-lg font-bold font-mono tabular-nums mt-0.5" :class="card.tone">
              {{ (card.value || 0).toLocaleString() }}
            </div>
          </div>
        </div>

        <div v-if="dryReport.samples?.length" class="space-y-2">
          <div class="text-xs font-semibold text-slate-300">抽样变更对比（{{ dryReport.samples.length }} 条）</div>
          <div class="max-h-80 overflow-y-auto space-y-1.5 pr-1">
            <div
              v-for="sample in dryReport.samples"
              :key="sample.path_hash"
              class="rounded-xl bg-slate-950/70 border border-slate-800 px-3 py-2.5 text-[11px] space-y-1"
            >
              <div class="font-mono text-slate-300 break-all">{{ sample.alist_path }}</div>
              <div class="flex flex-wrap items-center gap-2 font-mono tabular-nums">
                <span class="text-slate-500">{{ sample.previous_title || '（新增）' }}</span>
                <span class="text-slate-600" aria-hidden="true">→</span>
                <span class="text-emerald-300">{{ sample.clean_title }}</span>
                <span class="text-slate-500">
                  S{{ String(sample.previous_season_number ?? 0).padStart(2, '0') }}E{{ String(sample.previous_episode_number ?? 1).padStart(2, '0') }}
                </span>
                <span class="text-slate-600" aria-hidden="true">→</span>
                <span class="text-amber-300">
                  S{{ String(sample.season_number).padStart(2, '0') }}E{{ String(sample.episode_number).padStart(2, '0') }}
                </span>
                <span v-if="sample.work_id !== sample.previous_work_id" class="text-indigo-300">
                  作品 #{{ sample.previous_work_id ?? '无' }} → #{{ sample.work_id ?? '待刮削' }}
                </span>
              </div>
            </div>
          </div>
        </div>
        <p v-else class="text-xs text-slate-400">本次预演未发现需要变更的条目。</p>
      </div>

      <p v-else-if="dryRunning" role="status" class="text-center text-xs text-slate-400">正在读取索引并对比媒体库…</p>
      <div v-else class="rounded-xl border border-slate-800 bg-slate-950/60 p-10 text-center space-y-2">
        <p class="text-xs text-slate-300">
          选择「运行全库预演」，查看当前索引按已保存规则重新解析后与媒体库的差异。
        </p>
        <p class="text-[11px] text-slate-400 flex items-center justify-center gap-1.5">
          <AlertTriangle class="w-3.5 h-3.5 text-amber-400 shrink-0" aria-hidden="true" />
          <span>预演会读取索引，不会修改媒体库。</span>
        </p>
      </div>
    </div>
  </section>
</template>
