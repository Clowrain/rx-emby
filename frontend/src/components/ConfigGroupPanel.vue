<template>
  <div class="card p-6 rounded-2xl space-y-5">
    <div class="flex flex-wrap items-center justify-between gap-3 border-b border-slate-800 pb-4">
      <div>
        <h2 class="text-base font-bold text-white flex items-center gap-2">
          <component :is="icon" v-if="icon" class="w-4 h-4 text-emerald-400" aria-hidden="true" />
          <span>{{ title }}</span>
        </h2>
        <p v-if="description" class="text-xs text-slate-400 mt-1">{{ description }}</p>
      </div>
      <button
        type="button"
        @click="handleSave"
        :disabled="saving || loading"
        class="rx-btn rx-btn-primary px-5 py-2 text-xs"
      >
        <Check class="w-3.5 h-3.5" aria-hidden="true" />
        <span>{{ saving ? '正在保存…' : '保存并立即生效' }}</span>
      </button>
    </div>

    <div v-if="loading" class="text-center py-8 text-slate-400 text-xs">正在加载配置…</div>

    <div v-else class="grid grid-cols-1 md:grid-cols-2 gap-4">
      <div
        v-for="c in filteredConfigs"
        :key="c.config_key"
        class="min-w-0 [overflow-wrap:anywhere] bg-slate-950/70 p-4 rounded-xl border border-slate-800/90 flex flex-col justify-between space-y-3"
        :class="{ 'md:col-span-2': isMultilineConfig(c) }"
      >
        <div class="space-y-1">
          <div class="flex items-center justify-between gap-2">
            <label
              :for="`cfg-${c.config_key}`"
              :title="c.config_key"
              class="font-semibold text-sm text-slate-100"
            >
              {{ friendlyLabel(c.config_key) }}
            </label>
          </div>
          <p :id="`desc-${c.config_key}`" class="text-xs text-slate-400 leading-relaxed">
            {{ friendlyDesc(c) }}
          </p>
        </div>

        <div v-if="isBooleanConfig(c)" class="space-y-2 pt-1">
          <div class="flex items-center justify-between">
            <span class="text-xs font-mono" :class="c.config_value === 'true' ? 'text-emerald-400' : 'text-slate-500'">
              {{ c.config_value === 'true' ? '已启用' : '已关闭' }}
            </span>
            <button
              :id="`cfg-${c.config_key}`"
              type="button"
              role="switch"
              :aria-label="friendlyLabel(c.config_key)"
              :aria-checked="c.config_value === 'true'"
              :aria-describedby="`desc-${c.config_key}`"
              @click="c.config_value = c.config_value === 'true' ? 'false' : 'true'"
              class="cursor-pointer w-12 h-6 rounded-full p-0.5 transition-colors duration-200 flex items-center"
              :class="c.config_value === 'true' ? 'bg-emerald-600 justify-end' : 'bg-slate-800 justify-start'"
            >
              <span class="w-5 h-5 rounded-full bg-white shadow"></span>
            </button>
          </div>
          <p
            v-if="c.config_key === 'image_cache.disk_cache_enabled' && c.config_value !== 'true'"
            role="alert"
            class="rounded-lg bg-amber-500/10 border border-amber-500/30 px-2.5 py-2 text-[11px] text-amber-200 leading-relaxed flex items-start gap-1.5"
          >
            <AlertTriangle class="w-3.5 h-3.5 text-amber-400 shrink-0 mt-0.5" aria-hidden="true" />
            <span>关闭后内存热缓存仅保留 24 MB（空闲 3 分钟自动释放），未命中时需实时回源 TMDB，海报加载速度将受网络与代理延迟影响。</span>
          </p>
        </div>

        <div v-else-if="c.value_type === 'secret'" class="relative">
          <input
            :id="`cfg-${c.config_key}`"
            v-model="c.config_value"
            :type="revealedKeys[c.config_key] ? 'text' : 'password'"
            :aria-describedby="`desc-${c.config_key}`"
            autocomplete="off"
            class="w-full bg-slate-900 border border-slate-700 focus:border-emerald-500 rounded-xl pl-3.5 pr-16 py-2 text-xs font-mono text-slate-100"
          />
          <button
            type="button"
            :disabled="revealingKeys[c.config_key]"
            :aria-label="`${revealLabel(c.config_key)} ${friendlyLabel(c.config_key)}`"
            @click="toggleReveal(c)"
            class="cursor-pointer disabled:opacity-50 absolute right-2.5 top-1/2 -translate-y-1/2 text-[11px] text-slate-400 hover:text-slate-200 px-1.5 py-0.5 rounded flex items-center gap-1"
          >
            <EyeOff v-if="revealedKeys[c.config_key]" class="w-3.5 h-3.5" aria-hidden="true" />
            <Eye v-else class="w-3.5 h-3.5" aria-hidden="true" />
            <span>{{ revealLabel(c.config_key) }}</span>
          </button>
        </div>

        <div v-else-if="selectOptions(c)" class="space-y-2">
          <select
            :id="`cfg-${c.config_key}`"
            v-model="c.config_value"
            :aria-describedby="`desc-${c.config_key}`"
            class="w-full bg-slate-900 border border-slate-700 focus:border-emerald-500 rounded-xl px-3.5 py-2 text-xs text-slate-100 cursor-pointer"
          >
            <option v-if="c.config_key === 'scraper.no_match_policy' && c.config_value === 'auto_local'" value="auto_local" disabled>
              转入未归类目录（旧配置）
            </option>
            <option
              v-for="opt in selectOptions(c)"
              :key="opt.value"
              :value="opt.value"
            >
              {{ opt.label }}
            </option>
          </select>
        </div>

        <div v-else-if="isMultilineConfig(c)" class="space-y-1.5">
          <textarea
            :id="`cfg-${c.config_key}`"
            v-model="c.config_value"
            rows="5"
            :placeholder="multilinePlaceholder(c)"
            :aria-describedby="`desc-${c.config_key}`"
            spellcheck="false"
            class="w-full bg-slate-900 border border-slate-700 focus:border-emerald-500 rounded-xl px-3.5 py-2.5 text-xs font-mono leading-relaxed text-slate-100 resize-y"
          ></textarea>
          <p class="text-[11px] text-slate-500 font-mono tabular-nums text-right">
            {{ effectiveLineCount(c.config_value) }} 条 / 每行一条
          </p>
        </div>

        <input
          v-else
          :id="`cfg-${c.config_key}`"
          v-model="c.config_value"
          type="text"
          :aria-describedby="`desc-${c.config_key}`"
          class="w-full bg-slate-900 border border-slate-700 focus:border-emerald-500 rounded-xl px-3.5 py-2 text-xs font-mono text-slate-100"
        />
      </div>
    </div>
  </div>
</template>

<script setup>
import { ref, reactive, computed, onMounted } from 'vue'
import { Check, Eye, EyeOff, AlertTriangle } from 'lucide-vue-next'
import { adminApi } from '../api/admin'
import { useToast } from '../composables/useToast'
import {
  SPECIAL_MODE_OPTIONS,
  LLM_REASONING_EFFORT_OPTIONS,
  RECOGNITION_WORD_EXAMPLE
} from '../utils/recognizerWords'

const props = defineProps({
  prefix: { type: String, default: '' },
  keys: { type: Array, default: () => [] },
  title: { type: String, required: true },
  description: { type: String, default: '' },
  icon: { type: [Object, Function], default: null }
})

const emit = defineEmits(['saved'])
const toast = useToast()
const loading = ref(false)
const saving = ref(false)
const configs = ref([])
const revealedKeys = reactive({})
const revealingKeys = reactive({})

function revealLabel(key) {
  if (revealingKeys[key]) return '读取中'
  return revealedKeys[key] ? '隐藏' : '显示'
}

async function toggleReveal(c) {
  const key = c.config_key
  if (revealedKeys[key]) {
    revealedKeys[key] = false
    return
  }
  if (c.config_value === '********') {
    revealingKeys[key] = true
    try {
      const data = await adminApi.revealConfig(key)
      c.config_value = data.config_value ?? ''
      revealedKeys[key] = true
    } catch (err) {
      toast.error('读取配置原文失败：' + err.message)
    } finally {
      revealingKeys[key] = false
    }
  } else {
    revealedKeys[key] = true
  }
}

const NO_MATCH_POLICY_OPTIONS = [
  { value: 'browse_folder', label: '转入未归类目录' },
  { value: 'archive', label: '留在待匹配目录' }
]

const labelMap = {
  'alist.base_url': '小雅 / AList 地址',
  'alist.username': 'AList 用户名',
  'alist.password': 'AList 密码',
  'alist.otp_secret': '两步验证密钥（可选）',
  'alist.path_prefix': '挂载子目录前缀',
  'alist.direct_url_ttl_sec': '网盘直链缓存时长（秒）',
  'tmdb.api_key': 'TMDB API 密钥',
  'tmdb.proxy_url': '网络代理地址',
  'tmdb.api_base_url': 'TMDB 接口地址',
  'tmdb.image_base_url': 'TMDB 图片地址',
  'tmdb.rate_limit_per_sec': 'TMDB 请求频率上限（次/秒）',
  'scraper.auto_background': '后台自动匹配海报',
  'sync.strm_txt_source': '小雅索引地址（strm.txt / strm.zip）',
  'sync.sync_interval_sec': '自动同步间隔（秒）',
  'sync.parse_concurrency': '解析并发线程数',
  'sync.db_batch_size': '单批写入行数',
  'sync.path_include_prefixes': '仅同步以下目录（每行一个）',
  'sync.path_exclude_prefixes': '排除以下目录（每行一个）',
  'sync.filename_exclude_patterns': '排除以下文件名（每行一个）',
  'sync.ignore_left_path': '仅按物理播放路径识别',
  'sync.custom_recognition_words': '自定义识别词（每行一条）',
  'sync.special_mode': '特别篇处理方式',
  'sync.max_lines_limit': '单次最大读取行数（0 为不限）',
  'scraper.enable_bangumi_fallback': '启用 Bangumi 补充匹配',
  'scraper.enable_douban_fallback': '启用豆瓣补充匹配',
  'scraper.douban_cookie': '豆瓣 Cookie',
  'scraper.douban_min_interval_ms': '豆瓣请求间隔（毫秒）',
  'scraper.no_match_policy': '未匹配目录处理方式',
  'scraper.auto_local_categories': '旧版自动分类（已停用）',
  'scraper.enable_catalog_reverse_match': '启用离线片名库匹配',
  'scraper.catalog_auto_sync': '自动更新离线片名库',
  'scraper.catalog_download_url': '离线片名库下载地址',
  'scraper.llm_enabled': '启用 AI 辅助纠偏（可选）',
  'scraper.llm_api_base_url': 'AI 接口地址（OpenAI 兼容 /v1）',
  'scraper.llm_api_key': 'AI 接口密钥',
  'scraper.llm_model': 'AI 模型名称',
  'scraper.llm_reasoning_effort': 'AI 思考强度',
  'scraper.llm_batch_size': 'AI 单批处理目录数（10~100）',
  'scraper.llm_min_interval_sec': 'AI 请求冷却间隔（秒）',
  'scraper.llm_daily_limit': 'AI 每日处理上限（0 为不限）',
  'image_cache.disk_cache_enabled': '本地磁盘图片缓存',
  'image_cache.cache_dir': '图片缓存目录',
  'image_cache.max_size_mb': '缓存空间上限（MB）',
  'image_cache.evict_high_watermark': '自动清理触发比例',
  'image_cache.evict_low_watermark': '清理后保留比例'
}

const descMap = {
  'alist.base_url': '小雅或 AList 服务地址，例如 http://192.168.1.10:5678',
  'alist.username': '用于获取访问令牌的 AList 账号，匿名访问可留空',
  'alist.password': '对应 AList 账号密码，已掩码隐藏',
  'alist.otp_secret': 'AList 开启两步验证时填写 Base32 TOTP 密钥',
  'alist.path_prefix': '小雅挂载在 AList 子目录时填写（如 /xiaoya），根目录留空',
  'alist.direct_url_ttl_sec': '网盘 302 直链在内存中的复用时间，建议 900~1800 秒',
  'tmdb.api_key': '用于拉取海报、简介、评分与分集信息的 TMDB v3 API Key',
  'tmdb.proxy_url': '访问 TMDB 使用的 HTTP 或 SOCKS5 代理（如 http://127.0.0.1:7890），直连留空',
  'tmdb.api_base_url': '默认 https://api.themoviedb.org/3，可填自建反代地址',
  'tmdb.image_base_url': '默认 https://image.tmdb.org/t/p，用于下载海报与剧照',
  'tmdb.rate_limit_per_sec': '每秒向 TMDB 发起的最大请求数，建议 8~20 防止限流',
  'scraper.auto_background': '开启后，后台自动处理待匹配目录。',
  'sync.strm_txt_source': '小雅索引的本地 .txt/.zip 路径或远程 HTTP(S) 下载地址',
  'sync.sync_interval_sec': '后台自动检查小雅索引更新的间隔秒数（如 3600 为每小时）',
  'sync.parse_concurrency': '文件名自动识别与路径哈希的并发线程数，建议与 CPU 核心数接近',
  'sync.db_batch_size': '每次批量写入内嵌 SQLite 的行数，默认 2000~5000',
  'sync.path_include_prefixes': '只同步以这些前缀开头的目录，留空表示不限。',
  'sync.path_exclude_prefixes': '跳过这些目录及其子目录，也可在「识别与未归类目录」中直接排除。',
  'sync.filename_exclude_patterns': '文件名包含任一规则时跳过，每行一条。',
  'sync.ignore_left_path': '默认开启。仅按索引中 # 右侧的物理播放路径做文件名自动识别。',
  'sync.custom_recognition_words': '按 MoviePilot 语法修正片名、合并版本或调整集数，保存后立即生效',
  'sync.special_mode': '遇到特别篇（SP / S00 / 特典）时，归入第 0 季保留或直接跳过',
  'sync.max_lines_limit': '设为 0 表示不限制；调试时可设为较小数值（如 5000）加快测试',
  'scraper.enable_bangumi_fallback': 'TMDB 未命中时改用 Bangumi 搜索，适合番剧与国漫',
  'scraper.enable_douban_fallback': 'TMDB 未命中时改用豆瓣搜索，建议配合豆瓣 Cookie 使用',
  'scraper.douban_cookie': '豆瓣搜索与手动绑定所需的登录 Cookie，未填可能触发风控',
  'scraper.douban_min_interval_ms': '两次豆瓣请求之间的最小间隔，建议 800~2000 毫秒',
  'scraper.no_match_policy': '未能匹配作品时，默认转入未归类目录按文件名浏览，也可留在待匹配目录等待手动绑定。',
  'scraper.auto_local_categories': '此项已停用，未匹配目录统一按上方「未匹配目录处理方式」处理。',
  'scraper.enable_catalog_reverse_match': '从目录名提取片名，与本地 IMDb / TMDB 离线片名库比对，减少重复查询。',
  'scraper.catalog_auto_sync': '首次启动或距上次更新满 30 天时自动下载预构建离线片名库',
  'scraper.catalog_download_url': '离线片名库包地址（支持 .tsv.gz / .zip / .tsv），网络受限时可配合代理或镜像加速',
  'scraper.llm_enabled': '用于辅助判断待归类目录类型与清洗杂乱路径，结果均需经 TMDB 核实后才绑定作品。',
  'scraper.llm_api_base_url': 'OpenAI 兼容接口地址（如 http://192.168.1.10:8317/v1），保存后可在「识别与未归类目录」拉取模型并试跑',
  'scraper.llm_api_key': '对应 AI 接口的 Bearer API Key',
  'scraper.llm_model': '模型 ID，也可在「识别与未归类目录」中直接选择',
  'scraper.llm_reasoning_effort': '仅在模型支持思考强度参数时下发，留空则不传',
  'scraper.llm_batch_size': '单次请求最多处理的目录数，默认 60 个',
  'scraper.llm_min_interval_sec': '两次批量请求之间的最小冷却秒数，默认 30 秒',
  'scraper.llm_daily_limit': '每天最多交由 AI 处理的目录数，默认 800 个，次日 UTC 00:00 重置',
  'image_cache.disk_cache_enabled': '开启后将海报与剧照缓存在本地磁盘，配合 24 MB 内存热缓存加快加载；关闭后仅走内存并在淘汰后实时请求 TMDB',
  'image_cache.cache_dir': '海报与剧照的本地磁盘保存路径',
  'image_cache.max_size_mb': '本地图片缓存允许占用的最大磁盘空间（MB）',
  'image_cache.evict_high_watermark': '占用超过此比例（如 0.90 即 90%）时触发自动清理',
  'image_cache.evict_low_watermark': '自动清理后保留到此比例（如 0.75 即 75%）'
}

const filteredConfigs = computed(() => {
  if (props.keys && props.keys.length > 0) {
    const order = new Map(props.keys.map((k, idx) => [k, idx]))
    return configs.value
      .filter(c => order.has(c.config_key))
      .sort((a, b) => order.get(a.config_key) - order.get(b.config_key))
  }
  const prefixes = (props.prefix || '').split('|').filter(Boolean)
  return configs.value.filter(c => prefixes.some(p => c.config_key.startsWith(p)))
})

function friendlyLabel(key) {
  return labelMap[key] || key
}

function friendlyDesc(c) {
  return descMap[c.config_key] || c.description || '系统运行参数'
}

function isBooleanConfig(c) {
  return (
    c.value_type === 'bool' ||
    c.value_type === 'boolean' ||
    c.config_key === 'scraper.auto_background' ||
    c.config_value === 'true' ||
    c.config_value === 'false'
  )
}

const MULTILINE_KEYS = new Set([
  'sync.path_include_prefixes',
  'sync.path_exclude_prefixes',
  'sync.filename_exclude_patterns',
  'sync.custom_recognition_words',
  'scraper.auto_local_categories'
])

function isMultilineConfig(c) {
  return MULTILINE_KEYS.has(c.config_key)
}

function multilinePlaceholder(c) {
  if (c.config_key === 'sync.custom_recognition_words') {
    return RECOGNITION_WORD_EXAMPLE
  }
  if (c.config_key === 'sync.path_include_prefixes') {
    return '/电影\n/电视剧\n/动漫'
  }
  if (c.config_key === 'sync.path_exclude_prefixes') {
    return '/成人\n/预告片\n/花絮'
  }
  if (c.config_key === 'sync.filename_exclude_patterns') {
    return 'sample\n-trailer.\n未删减特典'
  }
  return '电影,电视剧,动漫'
}

function selectOptions(c) {
  if (c.config_key === 'sync.special_mode') return SPECIAL_MODE_OPTIONS
  if (c.config_key === 'scraper.no_match_policy') return NO_MATCH_POLICY_OPTIONS
  if (c.config_key === 'scraper.llm_reasoning_effort') return LLM_REASONING_EFFORT_OPTIONS
  return null
}

function effectiveLineCount(value) {
  return String(value || '')
    .split(/\r?\n/)
    .filter(line => line.trim() !== '')
    .length
}

async function loadConfigs() {
  if (configs.value.length === 0) {
    loading.value = true
  }
  try {
    const data = await adminApi.listConfigs()
    configs.value = data.configs || []
  } catch (err) {
    toast.error('加载配置失败：' + err.message)
  } finally {
    loading.value = false
  }
}

async function handleSave() {
  saving.value = true
  try {
    const updates = {}
    for (const c of filteredConfigs.value) {
      updates[c.config_key] = c.config_value
    }
    const res = await adminApi.updateConfigs(updates)
    toast.success(res.message || '设置已保存并立即生效')
    emit('saved')
    await loadConfigs()
  } catch (err) {
    toast.error('保存失败：' + err.message)
  } finally {
    saving.value = false
  }
}

onMounted(loadConfigs)
</script>
