<script setup>
import { ref, computed } from 'vue'
import {
  Download,
  Upload,
  FileJson,
  Loader2,
  CheckCircle2,
  AlertTriangle,
  ShieldCheck
} from 'lucide-vue-next'
import { adminApi } from '../../api/admin'
import { useToast, useConfirm } from '../../composables/useToast'

const toast = useToast()
const confirmModal = useConfirm()

const exporting = ref(false)
const reading = ref(false)
const previewing = ref(false)
const applying = ref(false)

const rawText = ref('')
const fileName = ref('')
const preview = ref(null)
const report = ref(null)
const resetSyncTables = ref(false)
const parseError = ref('')

const fileSizeLabel = computed(() => {
  if (!rawText.value) return ''
  const kb = rawText.value.length / 1024
  return kb >= 1024 ? `${(kb / 1024).toFixed(2)} MB` : `${kb.toFixed(1)} KB`
})

const incomingRows = computed(() => {
  const incoming = preview.value?.incoming
  if (!incoming) return []
  return Object.entries(incoming).map(([table, count]) => ({ table, count }))
})

const reportRows = computed(() => {
  const imported = report.value?.imported
  if (!imported) return []
  return Object.entries(imported).map(([table, count]) => ({ table, count }))
})

async function handleExport() {
  exporting.value = true
  try {
    const { blob, filename } = await adminApi.exportAssets()
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = filename || 'rx-emby-assets.json'
    document.body.appendChild(a)
    a.click()
    a.remove()
    URL.revokeObjectURL(url)
    toast.success('资产包已导出下载')
  } catch (err) {
    toast.error('导出失败：' + err.message)
  } finally {
    exporting.value = false
  }
}

async function handleFileChange(event) {
  const file = event.target.files?.[0]
  if (!file) return
  reading.value = true
  preview.value = null
  report.value = null
  parseError.value = ''
  fileName.value = file.name
  try {
    // 保留原始文本，禁止 JSON.parse 后重新序列化，避免 64 位 path_hash 精度丢失
    rawText.value = await file.text()
  } catch (err) {
    parseError.value = '读取文件失败：' + err.message
  } finally {
    reading.value = false
  }
}

async function handlePreview() {
  if (!rawText.value) {
    toast.warn('请先选择资产包 JSON 文件')
    return
  }
  previewing.value = true
  report.value = null
  parseError.value = ''
  try {
    const data = await adminApi.previewImportAssets(rawText.value)
    preview.value = data.preview || null
    toast.info('预览完成，尚未写入数据库')
  } catch (err) {
    parseError.value = err.message
    toast.error('预览失败：' + err.message)
  } finally {
    previewing.value = false
  }
}

async function handleApply() {
  if (!preview.value) {
    toast.warn('请先预览资产包内容')
    return
  }
  const ok = await confirmModal({
    title: '确认导入资产包',
    message: resetSyncTables.value
      ? '将导入资产并清空重建同步表（sync_folders / sync_files 等），随后需要重新同步媒体库。此操作不可撤销，确定继续？'
      : '将按资产包内容合并写入作品、用户与虚拟库数据（不清空同步表）。确定继续？',
    confirmText: '确认导入',
    danger: resetSyncTables.value
  })
  if (!ok) return

  applying.value = true
  try {
    const data = await adminApi.applyImportAssets(rawText.value, resetSyncTables.value)
    report.value = data.report || null
    toast.success('资产包导入完成')
  } catch (err) {
    toast.error('导入失败：' + err.message)
  } finally {
    applying.value = false
  }
}

function resetSelection() {
  rawText.value = ''
  fileName.value = ''
  preview.value = null
  report.value = null
  parseError.value = ''
}
</script>

<template>
  <section class="card p-6 rounded-2xl space-y-5">
    <div class="flex flex-wrap items-start justify-between gap-3 border-b border-slate-800 pb-4">
      <div class="space-y-1">
        <h2 class="text-base font-bold text-white flex items-center gap-2">
          <FileJson class="w-4 h-4 text-cyan-400" aria-hidden="true" />
          <span>资产导出与迁移</span>
        </h2>
        <p class="text-xs text-slate-400 leading-relaxed max-w-2xl">
          一键导出作品、季集、用户、虚拟库、播放记录与识别缓存等全量资产；导入时按原始文本直传后端，避免 64 位
          <code class="font-mono text-slate-300">path_hash</code> 在前端重编码后丢失精度。
        </p>
      </div>
      <button
        type="button"
        :disabled="exporting"
        @click="handleExport"
        class="cursor-pointer disabled:opacity-50 px-4 py-2 rounded-xl bg-cyan-600 hover:bg-cyan-500 text-white text-xs font-semibold flex items-center gap-1.5 transition-colors"
      >
        <Loader2 v-if="exporting" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
        <Download v-else class="w-3.5 h-3.5" aria-hidden="true" />
        <span>{{ exporting ? '导出中…' : '一键导出 JSON' }}</span>
      </button>
    </div>

    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <!-- 导入区 -->
      <div class="space-y-3 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
        <div class="text-xs font-semibold text-slate-200 flex items-center gap-1.5">
          <Upload class="w-3.5 h-3.5 text-cyan-400" aria-hidden="true" />
          <span>导入资产包</span>
        </div>

        <label
          for="asset-file-input"
          class="cursor-pointer block rounded-xl border border-dashed border-slate-700 hover:border-cyan-500/60 focus-within:border-cyan-500 bg-slate-950/70 px-4 py-6 text-center transition-colors"
        >
          <FileJson class="w-6 h-6 text-slate-500 mx-auto mb-1.5" :stroke-width="1.6" aria-hidden="true" />
          <span class="block text-xs text-slate-300">
            {{ reading ? '读取中…' : fileName || '点击选择 rx-emby-assets.json 文件' }}
          </span>
          <span v-if="rawText" class="block text-[11px] font-mono text-slate-500 mt-1 tabular-nums">
            原始文本 {{ fileSizeLabel }}（保持原样直传）
          </span>
          <input
            id="asset-file-input"
            type="file"
            accept="application/json,.json"
            class="visually-hidden"
            @change="handleFileChange"
          />
        </label>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            :disabled="previewing || !rawText"
            @click="handlePreview"
            class="cursor-pointer disabled:opacity-50 px-3.5 py-2 rounded-xl bg-slate-800 hover:bg-slate-700 text-slate-200 text-xs font-medium flex items-center gap-1.5 transition-colors"
          >
            <Loader2 v-if="previewing" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
            <ShieldCheck v-else class="w-3.5 h-3.5 text-cyan-300" aria-hidden="true" />
            <span>{{ previewing ? '预览中…' : '预览导入内容' }}</span>
          </button>
          <button
            v-if="rawText"
            type="button"
            @click="resetSelection"
            class="cursor-pointer px-3 py-2 rounded-xl text-slate-400 hover:text-slate-200 text-xs transition-colors"
          >
            清空
          </button>
        </div>

        <p v-if="parseError" role="alert" class="rounded-lg bg-rose-950/50 border border-rose-500/40 px-3 py-2 text-[11px] text-rose-200 break-all">
          {{ parseError }}
        </p>

        <label class="flex items-start gap-2 text-xs text-slate-300 cursor-pointer rounded-lg bg-slate-900/70 border border-slate-800 px-3 py-2.5">
          <input
            v-model="resetSyncTables"
            type="checkbox"
            class="mt-0.5 rounded border-slate-600 bg-slate-900 text-amber-500"
          />
          <span class="leading-relaxed">
            清空重建同步表（<code class="font-mono text-slate-400">sync_folders / sync_files</code>）
            <span class="block text-[11px] text-amber-300/90">导入后需重新执行增量同步，适合整库迁移到全新实例。</span>
          </span>
        </label>

        <button
          type="button"
          :disabled="applying || !preview"
          @click="handleApply"
          class="cursor-pointer w-full disabled:opacity-50 px-4 py-2 rounded-xl bg-emerald-600 hover:bg-emerald-500 text-white text-xs font-semibold flex items-center justify-center gap-1.5 transition-colors"
        >
          <Loader2 v-if="applying" class="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
          <CheckCircle2 v-else class="w-3.5 h-3.5" aria-hidden="true" />
          <span>{{ applying ? '导入中…' : preview ? '确认导入资产包' : '请先预览再导入' }}</span>
        </button>
      </div>

      <!-- 预览 / 结果区 -->
      <div class="rounded-2xl border border-slate-800 bg-slate-950/60 p-4 space-y-3 min-w-0">
        <div class="text-xs font-semibold text-slate-200">导入预览与结果</div>

        <template v-if="preview">
          <div class="grid grid-cols-2 gap-2">
            <div class="rounded-xl bg-slate-900/80 border border-slate-800 p-2.5">
              <div class="text-[10px] text-slate-500">将新建作品</div>
              <div class="text-lg font-bold font-mono tabular-nums text-emerald-300">{{ preview.works_to_create }}</div>
            </div>
            <div class="rounded-xl bg-slate-900/80 border border-slate-800 p-2.5">
              <div class="text-[10px] text-slate-500">将更新作品</div>
              <div class="text-lg font-bold font-mono tabular-nums text-sky-300">{{ preview.works_to_update }}</div>
            </div>
          </div>
          <ul class="space-y-1 max-h-56 overflow-y-auto pr-1">
            <li
              v-for="row in incomingRows"
              :key="row.table"
              class="flex items-center justify-between rounded-lg bg-slate-900/60 border border-slate-800/80 px-2.5 py-1.5 text-[11px]"
            >
              <span class="font-mono text-slate-300">{{ row.table }}</span>
              <span class="font-mono tabular-nums text-slate-200">{{ Number(row.count).toLocaleString() }}</span>
            </li>
          </ul>
        </template>

        <div v-else-if="report" class="space-y-2">
          <p class="text-[11px] text-emerald-300 flex items-center gap-1.5">
            <CheckCircle2 class="w-3.5 h-3.5" aria-hidden="true" />
            <span>
              导入完成{{ report.sync_tables_reset ? '（同步表已重建）' : '' }}
              <span v-if="report.skipped_stale_collection_items > 0">
                · 跳过 {{ report.skipped_stale_collection_items }} 条失效合集项
              </span>
            </span>
          </p>
          <ul class="space-y-1 max-h-56 overflow-y-auto pr-1">
            <li
              v-for="row in reportRows"
              :key="row.table"
              class="flex items-center justify-between rounded-lg bg-slate-900/60 border border-slate-800/80 px-2.5 py-1.5 text-[11px]"
            >
              <span class="font-mono text-slate-300">{{ row.table }}</span>
              <span class="font-mono tabular-nums text-emerald-300">+{{ Number(row.count).toLocaleString() }}</span>
            </li>
          </ul>
        </div>

        <div
          v-else
          class="rounded-xl border border-slate-800 bg-slate-950/50 p-8 text-center text-xs text-slate-400 space-y-2"
        >
          <AlertTriangle class="w-5 h-5 text-slate-500 mx-auto" :stroke-width="1.6" aria-hidden="true" />
          <p>选择文件后先「预览导入内容」，确认统计无误再执行导入。</p>
        </div>
      </div>
    </div>
  </section>
</template>