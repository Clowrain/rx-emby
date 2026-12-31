<script setup>
const props = defineProps({
  tabs: {
    type: Array,
    required: true
  },
  modelValue: {
    type: String,
    required: true
  },
  ariaLabel: {
    type: String,
    default: '工作台子页面切换'
  }
})

const emit = defineEmits(['update:modelValue'])

function selectTab(key) {
  if (key !== props.modelValue) {
    emit('update:modelValue', key)
  }
}

function handleKeydown(e, index) {
  if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return
  e.preventDefault()
  const dir = e.key === 'ArrowRight' ? 1 : -1
  const nextIndex = (index + dir + props.tabs.length) % props.tabs.length
  const nextTab = props.tabs[nextIndex]
  if (nextTab) {
    selectTab(nextTab.key)
    const buttons = e.currentTarget?.parentElement?.querySelectorAll('[role="tab"]')
    buttons?.[nextIndex]?.focus()
  }
}
</script>

<template>
  <div class="workspace-tab-strip overflow-x-auto pb-0.5 -mx-1 px-1">
    <div
      role="tablist"
      :aria-label="ariaLabel"
      class="inline-flex items-center gap-1 p-1 rounded-[14px] bg-[var(--rx-surface-well)] border border-[var(--rx-border)] min-w-max"
    >
      <button
        v-for="(tab, idx) in tabs"
        :key="tab.key"
        type="button"
        role="tab"
        :aria-selected="modelValue === tab.key"
        :tabindex="modelValue === tab.key ? 0 : -1"
        @click="selectTab(tab.key)"
        @keydown="handleKeydown($event, idx)"
        class="inline-flex items-center gap-2 px-3.5 py-2 min-h-[36px] rounded-[10px] text-xs font-semibold transition-all duration-150 cursor-pointer whitespace-nowrap border focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--rx-primary)] focus-visible:ring-offset-1 focus-visible:ring-offset-transparent"
        :class="
          modelValue === tab.key
            ? 'bg-[var(--rx-surface-solid)] text-[var(--rx-primary)] border-[var(--rx-primary-border)] shadow-[0_2px_10px_-4px_rgba(0,0,0,0.22)]'
            : 'border-transparent text-[var(--rx-ink-2)] hover:text-[var(--rx-ink)] hover:bg-[var(--rx-hover-wash)]'
        "
      >
        <component
          v-if="tab.icon"
          :is="tab.icon"
          class="w-3.5 h-3.5 shrink-0"
          :class="modelValue === tab.key ? 'rx-primary-text' : 'rx-ink-3'"
          :stroke-width="2"
          aria-hidden="true"
        />
        <span>{{ tab.label }}</span>
        <span
          v-if="tab.badge !== undefined && tab.badge !== null"
          class="px-1.5 py-0.5 text-[10px] rounded-full font-mono tabular-nums leading-none"
          :class="
            tab.badgeActive
              ? 'rx-badge-primary'
              : 'bg-[var(--rx-surface-well)] text-[var(--rx-ink-3)] border border-[var(--rx-border)]'
          "
        >
          {{ tab.badge }}
        </span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.workspace-tab-strip {
  scrollbar-width: none;
}
.workspace-tab-strip::-webkit-scrollbar {
  display: none;
}
</style>
