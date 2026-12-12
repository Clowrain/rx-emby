<script setup>
import { ref, computed } from 'vue'
import { FolderTree, SlidersHorizontal, Sparkles, FlaskConical, Layers } from 'lucide-vue-next'
import ConfigGroupPanel from './ConfigGroupPanel.vue'
import DirectoryPerspectivePanel from './recognizer/DirectoryPerspectivePanel.vue'
import FunnelAndBrowsePanel from './recognizer/FunnelAndBrowsePanel.vue'
import RecognizerSandboxPanel from './recognizer/RecognizerSandboxPanel.vue'

defineEmits(['saved'])

const RULE_KEYS = [
  'sync.custom_recognition_words',
  'sync.path_exclude_prefixes',
  'sync.path_include_prefixes',
  'sync.filename_exclude_patterns',
  'sync.ignore_left_path',
  'sync.special_mode'
]

const SOURCE_AND_FALLBACK_KEYS = [
  'sync.strm_txt_source',
  'sync.sync_interval_sec',
  'sync.max_lines_limit',
  'sync.parse_concurrency',
  'sync.db_batch_size',
  'scraper.auto_background',
  'scraper.enable_bangumi_fallback',
  'scraper.enable_douban_fallback',
  'scraper.douban_cookie',
  'scraper.douban_min_interval_ms',
  'scraper.no_match_policy',
  'scraper.auto_local_categories',
  'scraper.enable_catalog_reverse_match',
  'scraper.catalog_auto_sync',
  'scraper.catalog_download_url',
  'scraper.llm_enabled',
  'scraper.llm_api_base_url',
  'scraper.llm_api_key',
  'scraper.llm_model',
  'scraper.llm_reasoning_effort',
  'scraper.llm_batch_size',
  'scraper.llm_min_interval_sec',
  'scraper.llm_daily_limit'
]

const sections = [
  { key: 'directories', label: '资源透视', icon: FolderTree },
  { key: 'funnel', label: '漏斗与网盘目录', icon: Layers },
  { key: 'rules', label: '识别词与过滤', icon: SlidersHorizontal },
  { key: 'fallback', label: '同步源与兜底', icon: Sparkles },
  { key: 'sandbox', label: '沙盒与预演', icon: FlaskConical }
]

const activeSection = ref('directories')
const currentMeta = computed(
  () => sections.find(s => s.key === activeSection.value) || sections[0]
)
</script>

<template>
  <section class="space-y-4">
    <!-- 单行紧凑分段胶囊栏（释放首屏空间，消除重复标题说明） -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div
        role="tablist"
        aria-label="识别与过滤功能分区"
        class="inline-flex flex-wrap items-center gap-1 p-1 rounded-2xl bg-slate-950/90 border border-slate-800/90"
      >
        <button
          v-for="sec in sections"
          :key="sec.key"
          type="button"
          role="tab"
          :aria-selected="activeSection === sec.key"
          @click="activeSection = sec.key"
          class="cursor-pointer px-3.5 py-2 rounded-xl text-xs font-semibold transition-colors flex items-center gap-1.5"
          :class="
            activeSection === sec.key
              ? 'bg-emerald-600 text-white shadow-sm'
              : 'text-slate-400 hover:text-slate-200 hover:bg-slate-900/70'
          "
        >
          <component :is="sec.icon" class="w-3.5 h-3.5 shrink-0" :stroke-width="1.85" aria-hidden="true" />
          <span>{{ sec.label }}</span>
        </button>
      </div>
    </div>

    <DirectoryPerspectivePanel v-if="activeSection === 'directories'" />

    <FunnelAndBrowsePanel v-else-if="activeSection === 'funnel'" />

    <ConfigGroupPanel
      v-else-if="activeSection === 'rules'"
      key="rules"
      :keys="RULE_KEYS"
      title="识别词与路径过滤"
      description="配置 MoviePilot 语法识别词、右侧路径黑白名单、末级文件名杂项过滤与特别篇处理策略，保存后立即生效。"
      :icon="currentMeta.icon"
      @saved="$emit('saved')"
    />

    <ConfigGroupPanel
      v-else-if="activeSection === 'fallback'"
      key="fallback"
      :keys="SOURCE_AND_FALLBACK_KEYS"
      title="索引源与多源兜底策略"
      description="配置 strm.txt 索引源、同步周期、Bangumi / 豆瓣兜底开关，以及 TMDB 无收录时的归档或自动本地入库策略。"
      :icon="currentMeta.icon"
      @saved="$emit('saved')"
    />

    <RecognizerSandboxPanel v-else />
  </section>
</template>
