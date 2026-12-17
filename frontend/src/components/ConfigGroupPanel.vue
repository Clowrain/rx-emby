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
              转入网盘目录（旧配置）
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
  { value: 'browse_folder', label: '转入网盘目录' },
  { value: 'archive', label: '保留在待处理目录' }
]

const labelMap = {
  'alist.base_url': '小雅 / AList 服务地址',
  'alist.username': 'AList 登录用户名',
  'alist.password': 'AList 登录密码',
  'alist.otp_secret': '两步验证 OTP 密钥（可选）',
  'alist.path_prefix': '挂载子目录前缀映射',
  'alist.direct_url_ttl_sec': '302 网盘直链缓存有效期（秒）',
  'tmdb.api_key': 'TMDB API 密钥',
  'tmdb.proxy_url': 'HTTP / SOCKS5 代理地址',
  'tmdb.api_base_url': 'TMDB API 基础地址',
  'tmdb.image_base_url': 'TMDB 图片源基础地址',
  'tmdb.rate_limit_per_sec': 'TMDB 每秒请求限流阈值（req/s）',
  'scraper.auto_background': '后台全库自动刮削总开关',
  'sync.strm_txt_source': 'strm.txt / strm.zip 索引路径或 URL',
  'sync.sync_interval_sec': '增量同步定时间隔（秒）',
  'sync.parse_concurrency': '索引解析并发线程数',
  'sync.db_batch_size': '数据库单批写入行数',
  'sync.path_include_prefixes': '同步包含目录前缀（白名单，每行一个）',
  'sync.path_exclude_prefixes': '同步排除目录前缀（黑名单，每行一个）',
  'sync.filename_exclude_patterns': '末级文件名排除规则（每行一个）',
  'sync.ignore_left_path': '仅按右侧物理播放路径识别',
  'sync.custom_recognition_words': '自定义识别词（MoviePilot 规则，每行一条）',
  'sync.special_mode': '特别篇处理方式',
  'sync.max_lines_limit': '单次最大解析行数限制（0 为不限）',
  'scraper.enable_bangumi_fallback': '启用 Bangumi 后备识别',
  'scraper.enable_douban_fallback': '启用豆瓣后备识别',
  'scraper.douban_cookie': '豆瓣 Cookie（人工绑定与搜索用）',
  'scraper.douban_min_interval_ms': '豆瓣最小请求间隔（毫秒）',
  'scraper.no_match_policy': '未命中处理方式',
  'scraper.auto_local_categories': '旧版自动转本地分类（已停用）',
  'scraper.enable_catalog_reverse_match': '启用离线片名词典匹配',
  'scraper.catalog_auto_sync': '自动下载并更新预构建词典包',
  'scraper.catalog_download_url': '预构建离线词典包下载地址',
  'scraper.llm_enabled': '启用 LLM 目录定性与路径清洗',
  'scraper.llm_api_base_url': 'LLM API 基础地址（OpenAI / CPAMC /v1）',
  'scraper.llm_api_key': 'LLM API 密钥',
  'scraper.llm_model': 'LLM 模型名称',
  'scraper.llm_reasoning_effort': 'LLM 思考强度（reasoning_effort）',
  'scraper.llm_batch_size': 'LLM 每批目录数（10 至 100）',
  'scraper.llm_min_interval_sec': 'LLM 批量调用冷却间隔（秒）',
  'scraper.llm_daily_limit': 'LLM 每日处理目录上限（0 为不限）',
  'image_cache.disk_cache_enabled': '海报与剧照本地磁盘缓存',
  'image_cache.cache_dir': '本地图片缓存目录',
  'image_cache.max_size_mb': '图片缓存最大磁盘配额（MB）',
  'image_cache.evict_high_watermark': '缓存清理触发高水位比例',
  'image_cache.evict_low_watermark': '缓存清理目标低水位比例'
}

const descMap = {
  'alist.base_url': '填写小雅或 AList 服务的访问地址，例如 http://192.168.1.10:5678',
  'alist.username': '用于自动获取 AList 访问令牌的登录账号（若开启匿名访问可留空）',
  'alist.password': '对应 AList 账号的登录密码（已加密掩码展示）',
  'alist.otp_secret': '若 AList 账号启用了两步验证，填写 Base32 TOTP 密钥',
  'alist.path_prefix': '若小雅挂载在 AList 子目录下（如 /xiaoya），请填写该前缀；根目录留空即可',
  'alist.direct_url_ttl_sec': '网盘 302 直链在内存中的复用时间，建议设为 900~1800 秒以减少网盘请求',
  'tmdb.api_key': '用于抓取影视海报、简介、评分与分集信息的 TMDB v3 API Key',
  'tmdb.proxy_url': '访问 TMDB 时的网络代理（例如 http://127.0.0.1:7890），直连可留空',
  'tmdb.api_base_url': '默认 https://api.themoviedb.org/3，可替换为自建反代地址',
  'tmdb.image_base_url': '默认 https://image.tmdb.org/t/p，用于回源下载海报与剧照',
  'tmdb.rate_limit_per_sec': '限制每秒向 TMDB 发起的请求次数，建议保持在 8~20 之间以防触发限流',
  'scraper.auto_background': '开启后，系统会在后台处理待刮削目录。待定性目录需先判断目录类型。',
  'sync.strm_txt_source': '支持本地 .txt/.zip 路径或远程 HTTP(S) 压缩包地址（如 GitHub strm.zip）',
  'sync.sync_interval_sec': '后台自动检查并同步 strm.txt 变更的时间间隔（例如 3600 表示每小时一次）',
  'sync.parse_concurrency': '解析路径与计算哈希的并发工作线程数，建议与 CPU 核心数相当',
  'sync.db_batch_size': '每次批量写入数据库的记录条数，默认 2000~5000 即可兼顾速度与内存占用',
  'sync.path_include_prefixes': '只同步右侧播放路径以指定前缀开头的目录。留空表示不限目录。',
  'sync.path_exclude_prefixes': '跳过右侧播放路径以指定前缀开头的目录及其子目录。也可在「资源透视」中排除目录。',
  'sync.filename_exclude_patterns': '针对视频文件名（末级）的排除规则，命中即跳过，每行一条子串或文件名',
  'sync.ignore_left_path': '默认开启。只用 strm.txt 中 # 右侧的物理播放路径识别片名和季集，忽略左侧路径提示。',
  'sync.custom_recognition_words': '按 MoviePilot 语法逐行自定义识别词，用于修正片名、合并版本或做集数偏移；保存后沙盒与正式同步同时生效',
  'sync.special_mode': '识别到特别篇（SP / S00 / 特典）时，归入 Season 0 保留，或直接过滤不入库',
  'sync.max_lines_limit': '设为 0 表示全量读取；调试时可设为较小数值（如 5000）以加快测试速度',
  'scraper.enable_bangumi_fallback': 'TMDB 未命中时回退 Bangumi 检索，适合番剧与国漫',
  'scraper.enable_douban_fallback': 'TMDB 未命中时回退豆瓣检索，建议配合下方豆瓣 Cookie 提升成功率',
  'scraper.douban_cookie': '搜索或绑定豆瓣条目所需的登录 Cookie，未填写时豆瓣检索可能被风控拦截',
  'scraper.douban_min_interval_ms': '两次豆瓣请求之间的最小间隔，避免触发频率限制，建议 800~2000',
  'scraper.no_match_policy': '未命中时，默认转入网盘目录，按原文件名顺序逐文件展示。也可保留在待处理目录，手动绑定作品。系统不会自动创建海报墙作品。',
  'scraper.auto_local_categories': '此配置已停用。未命中的目录统一按「未命中处理方式」处理。',
  'scraper.enable_catalog_reverse_match': '从目录名中提取片名，与本地 IMDb 和 TMDB 词典比对，减少无效检索。',
  'scraper.catalog_auto_sync': '开启后，首次启动空库或距上次更新满 30 天时自动静默下载 GitHub Releases 预构建精简词典包（支持 ETag 304 跳过）',
  'scraper.catalog_download_url': '预构建精简词典包 URL（支持 .tsv.gz / .zip / .tsv）；网络受限时可加 gh-proxy 加速前缀或配合上方 TMDB 代理地址使用',
  'scraper.llm_enabled': 'LLM 将待定目录分为单部剧集、电影合集或非影视内容。清洗路径时只提取已有信息，不猜外文片名。清洗结果须经 TMDB 核验后才能绑定作品。',
  'scraper.llm_api_base_url': 'OpenAI 兼容接口根地址（例如 http://192.168.1.10:8317/v1），保存后可在「漏斗与网盘目录」拉取可用模型并 10 条试跑',
  'scraper.llm_api_key': '对应网关（如 CPAMC）的 Bearer API Key',
  'scraper.llm_model': '填写模型 ID，也可在「漏斗与网盘目录」中选择模型。',
  'scraper.llm_reasoning_effort': '仅在模型支持 reasoning_effort 时下发，留空则不传该字段，兼容各类代理与非思考模型',
  'scraper.llm_batch_size': '一次请求最多处理的目录数，默认 60 个。',
  'scraper.llm_min_interval_sec': '两次批量请求之间至少等待的秒数，默认 30 秒。',
  'scraper.llm_daily_limit': '每天最多交给 LLM 处理的目录数，默认 800 个。达到上限后暂停，次日 UTC 00:00 恢复。',
  'image_cache.disk_cache_enabled': '开启后将拉取的 TMDB 海报与剧照落盘保存，配合 24 MB 轻量内存热缓存实现秒开与低内存常驻；关闭后不写磁盘，内存淘汰后需实时回源 TMDB',
  'image_cache.cache_dir': '海报与剧照在本地磁盘上的存储目录路径',
  'image_cache.max_size_mb': '本地图片缓存允许占用的最大磁盘空间（MB）',
  'image_cache.evict_high_watermark': '当缓存占用超过该比例（如 0.90 即 90%）时，自动触发过期清理',
  'image_cache.evict_low_watermark': '触发清理后将缓存空间回落至该安全比例（如 0.75 即 75%）'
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
