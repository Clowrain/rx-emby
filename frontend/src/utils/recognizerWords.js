// MoviePilot 风格自定义识别词语法说明（与后端 src/sync/recognizer/words.rs 一致）
// 每行格式：原文正则 => 替换词 <> EP 集数偏移（可省略）
export const RECOGNITION_WORD_EXAMPLE = `The\\.Movie\\s+ => The Movie
第(\\d+)集 => S01E$1
AAC[ .]?5[.]1 => <>
S02 => S02 <> EP-1`

export const SPECIAL_MODE_OPTIONS = [
  { value: 'season0', label: '特别篇归入 Season 0（保留）' },
  { value: 'filter', label: '特别篇直接过滤（不入库）' }
]

export const NO_MATCH_POLICY_OPTIONS = [
  { value: 'archive', label: '归档：保留在待处理中间表' },
  { value: 'auto_local', label: '自动转本地作品：直接混入对应分类海报墙' },
  { value: 'browse_folder', label: '网盘目录直播（Tier 4 方案 4B，不污染海报墙）' }
]

export const LLM_REASONING_EFFORT_OPTIONS = [
  { value: '', label: '默认（不传参数，兼容全部模型）' },
  { value: 'none', label: 'none（关闭思考，最快最省）' },
  { value: 'low', label: 'low（低强度思考，推荐）' },
  { value: 'medium', label: 'medium（中等强度思考）' }
]