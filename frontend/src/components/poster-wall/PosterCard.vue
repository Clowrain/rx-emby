<script setup>
import { Film, Layers, Star, Link2, Sparkles, Eye, EyeOff } from 'lucide-vue-next'
import { embyImageUrl } from '../../api/admin'

defineProps({
  item: { type: Object, required: true },
  scraping: { type: Boolean, default: false }
})

const emit = defineEmits(['open-detail', 'open-bind', 'scrape', 'toggle-ignore'])

function displayTitle(item) {
  return item.title || `作品 #${item.id}`
}

function statusBadgeText(item) {
  return item.is_locked ? '已锁定' : '已入库'
}
</script>

<template>
  <article class="rx-card rx-card-interactive overflow-hidden flex flex-col justify-between group">
    <!-- 海报主体与标题信息区 -->
    <button
      type="button"
      @click="emit('open-detail', item.id)"
      class="cursor-pointer text-left w-full block focus-visible:outline-offset-[-2px]"
    >
      <div class="aspect-[2/3] bg-slate-950 relative overflow-hidden flex items-center justify-center rx-on-dark">
        <img
          v-if="item.poster_path"
          :src="embyImageUrl(`/emby/Items/work_${item.id}/Images/Primary`)"
          :alt="`${displayTitle(item)} 海报`"
          width="300"
          height="450"
          loading="lazy"
          decoding="async"
          class="w-full h-full object-cover group-hover:scale-105 transition-transform duration-500"
        />
        <div v-else class="px-4 text-center space-y-2">
          <Film class="w-8 h-8 text-slate-400 mx-auto" :stroke-width="1.5" aria-hidden="true" />
          <div class="text-xs text-slate-300 line-clamp-2 break-all">{{ displayTitle(item) }}</div>
        </div>

        <!-- 顶部磨砂标签 -->
        <div class="absolute inset-x-2 top-2 flex items-center justify-between gap-1.5 pointer-events-none">
          <div class="flex items-center gap-1 min-w-0">
            <span
              class="px-2 py-0.5 text-[10px] font-bold rounded-md backdrop-blur-md shadow whitespace-nowrap shrink-0 border"
              :class="
                item.is_locked
                  ? 'bg-amber-950/85 text-amber-300 border-amber-500/45'
                  : 'bg-slate-900/80 text-slate-100 border-white/25'
              "
            >
              {{ statusBadgeText(item) }}
            </span>
            <span
              v-if="item.folder_count > 1"
              class="px-1.5 py-0.5 text-[10px] font-semibold font-mono rounded-md bg-slate-900/80 text-slate-100 border border-white/25 backdrop-blur-md whitespace-nowrap tabular-nums shrink-0"
            >
              ×{{ item.folder_count }} 目录
            </span>
          </div>

          <span class="px-2 py-0.5 text-[10px] font-semibold rounded-md bg-slate-950/80 text-slate-100 backdrop-blur-md border border-white/20 whitespace-nowrap shrink-0">
            {{ item.category }}
          </span>
        </div>

        <!-- Hover 遮罩 -->
        <div class="absolute inset-0 bg-slate-950/45 opacity-0 group-hover:opacity-100 transition-opacity duration-200 flex items-center justify-center pointer-events-none">
          <span class="px-3 py-1.5 rounded-full bg-slate-950/90 border border-white/25 text-[11px] font-semibold text-white shadow-lg flex items-center gap-1.5">
            <Layers class="w-3.5 h-3.5" aria-hidden="true" />
            <span>查看源明细</span>
          </span>
        </div>

        <!-- 底部评分与源计数 -->
        <div class="absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/90 via-black/60 to-transparent pt-8 pb-2 px-2.5 flex items-center justify-between tabular-nums">
          <span
            v-if="item.rating && item.rating > 0"
            class="text-[11px] font-bold text-amber-400 drop-shadow flex items-center gap-1 whitespace-nowrap"
          >
            <Star class="w-3 h-3 fill-amber-400 text-amber-400 shrink-0" aria-hidden="true" />
            <span>{{ item.rating.toFixed(1) }}</span>
          </span>
          <span v-else class="text-[10px] text-slate-300 whitespace-nowrap">
            {{ item.year || '年份未知' }}
          </span>
          <span class="px-1.5 py-0.5 text-[10px] font-mono font-semibold rounded-md bg-slate-950/80 text-slate-100 border border-white/20 whitespace-nowrap">
            {{ item.episode_count }} 源
          </span>
        </div>
      </div>

      <div class="px-3 pt-2.5 pb-2 space-y-1">
        <div class="flex items-baseline justify-between gap-1.5 min-w-0">
          <span class="font-bold text-xs rx-ink truncate group-hover:text-[var(--rx-primary)] transition-colors">
            {{ displayTitle(item) }}
          </span>
          <span v-if="item.year" class="text-[11px] rx-ink-3 font-mono tabular-nums shrink-0">
            {{ item.year }}
          </span>
        </div>
        <div class="single-line-reveal text-[11px] rx-ink-3 font-mono">
          <span>{{ item.media_type === 'movie' ? '电影' : '剧集' }} · {{ item.folder_count || 1 }} 个物理目录</span>
        </div>
      </div>
    </button>

    <!-- 卡片底部工具栏 -->
    <div class="px-2 sm:px-2.5 py-2 border-t border-[var(--rx-border)] bg-[var(--rx-surface-well)] flex flex-wrap sm:flex-nowrap items-center justify-between gap-1.5">
      <button
        type="button"
        @click="emit('open-bind', item)"
        :aria-label="item.tmdb_id ? `修改 ${displayTitle(item)} 的 TMDB ID (当前 #${item.tmdb_id})` : `为 ${displayTitle(item)} 手动绑定 TMDB ID`"
        class="rx-btn min-w-0 flex-1 min-h-[36px] lg:min-h-0 lg:h-7 px-2 py-0 text-[11px] font-mono justify-start tabular-nums overflow-hidden"
      >
        <Link2 class="w-3 h-3 rx-primary-text shrink-0" aria-hidden="true" />
        <span class="truncate">
          {{
            item.tmdb_id
              ? `TMDB #${item.tmdb_id}`
              : item.metadata_source === 'douban'
                ? '豆瓣'
                : item.metadata_source === 'bangumi'
                  ? 'Bangumi'
                  : item.metadata_source === 'local'
                    ? '本地作品'
                    : item.is_locked
                      ? '手动维护'
                      : '绑定元数据'
          }}
        </span>
      </button>

      <div class="flex items-center gap-1.5 sm:gap-1 shrink-0">
        <button
          type="button"
          @click="emit('scrape', item)"
          :disabled="scraping"
          :aria-label="`重新刮削 ${displayTitle(item)}`"
          class="rx-btn rx-btn-soft min-h-[36px] lg:min-h-0 lg:h-7 px-2.5 py-0 text-[11px] shrink-0"
        >
          <Sparkles class="w-3 h-3 shrink-0" :class="{ 'animate-spin': scraping }" aria-hidden="true" />
          <span>{{ scraping ? '刮削中' : '刮削' }}</span>
        </button>

        <button
          type="button"
          @click="emit('toggle-ignore', item)"
          :aria-label="`${item.is_ignored ? '恢复' : '屏蔽'} ${displayTitle(item)}`"
          class="rx-btn min-h-[36px] min-w-[36px] lg:min-h-0 lg:min-w-0 lg:h-7 lg:w-7 p-0 shrink-0"
          :class="item.is_ignored ? 'rx-btn-soft' : 'rx-btn-danger'"
        >
          <Eye v-if="item.is_ignored" class="w-3.5 h-3.5" aria-hidden="true" />
          <EyeOff v-else class="w-3.5 h-3.5" aria-hidden="true" />
        </button>
      </div>
    </div>
  </article>
</template>
