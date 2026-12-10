import { ref, computed } from 'vue'

export const THEME_STORAGE_KEY = 'rx_emby_theme_mode'
export const PALETTE_STORAGE_KEY = 'rx_emby_palette'

export const THEME_MODES = [
  { key: 'system', label: '跟随系统' },
  { key: 'dark', label: '深色' },
  { key: 'light', label: '浅色' }
]

export const PALETTES = {
  indigo: {
    key: 'indigo',
    name: '星云靛紫',
    en: 'Nebula Indigo',
    note: 'MP-V3 经典紫蓝',
    orb: 'linear-gradient(135deg, #6366f1, #8b5cf6)',
    themeColorDark: '#080a13',
    themeColorLight: '#f0f2fa'
  },
  cobalt: {
    key: 'cobalt',
    name: '冰川钴蓝',
    en: 'Glacier Cobalt',
    note: '极净科技蓝',
    orb: 'linear-gradient(135deg, #2563eb, #0ea5e9)',
    themeColorDark: '#070b14',
    themeColorLight: '#eef4fb'
  },
  coral: {
    key: 'coral',
    name: '落日珊瑚',
    en: 'Sunset Coral',
    note: '胶片影院橙红',
    orb: 'linear-gradient(135deg, #ea580c, #e11d48)',
    themeColorDark: '#0e0a0c',
    themeColorLight: '#faf3f0'
  },
  rose: {
    key: 'rose',
    name: '樱绯玫瑰',
    en: 'Sakura Rose',
    note: '霞光洋红紫',
    orb: 'linear-gradient(135deg, #db2777, #9333ea)',
    themeColorDark: '#0d0912',
    themeColorLight: '#f9f2f7'
  },
  amber: {
    key: 'amber',
    name: '影院黑金',
    en: 'Cinema Amber',
    note: '私人影院琥珀金',
    orb: 'linear-gradient(135deg, #fbbf24, #d97706)',
    themeColorDark: '#0c0b0e',
    themeColorLight: '#f7f4ee'
  }
}

export const PALETTE_LIST = Object.values(PALETTES)
export const DEFAULT_THEME_MODE = 'system'
export const DEFAULT_PALETTE = 'indigo'

export function normalizeThemeMode(value) {
  return value === 'dark' || value === 'light' || value === 'system'
    ? value
    : DEFAULT_THEME_MODE
}

export function normalizePalette(value) {
  return Object.prototype.hasOwnProperty.call(PALETTES, value)
    ? value
    : DEFAULT_PALETTE
}

export function resolveEffectiveTheme(mode, systemPrefersDark = true) {
  const normalized = normalizeThemeMode(mode)
  if (normalized === 'dark' || normalized === 'light') return normalized
  return systemPrefersDark ? 'dark' : 'light'
}

function readStorage(key) {
  try {
    if (typeof localStorage !== 'undefined') {
      return localStorage.getItem(key)
    }
  } catch {
    // 忽略隐私模式下 localStorage 异常
  }
  return null
}

function writeStorage(key, value) {
  try {
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(key, value)
    }
  } catch {
    // 忽略隐私模式下 localStorage 异常
  }
}

function getSystemPrefersDark() {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return true
  }
  return window.matchMedia('(prefers-color-scheme: dark)').matches
}

const themeMode = ref(normalizeThemeMode(readStorage(THEME_STORAGE_KEY)))
const palette = ref(normalizePalette(readStorage(PALETTE_STORAGE_KEY)))
const systemDark = ref(getSystemPrefersDark())

const resolvedTheme = computed(() => resolveEffectiveTheme(themeMode.value, systemDark.value))
const activePalette = computed(() => PALETTES[palette.value] || PALETTES[DEFAULT_PALETTE])

let mediaQueryBound = false

export function applyThemeToDocument(theme = resolvedTheme.value, palKey = palette.value) {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  const safeTheme = theme === 'light' ? 'light' : 'dark'
  const safePalette = normalizePalette(palKey)
  const pal = PALETTES[safePalette]

  root.dataset.theme = safeTheme
  root.dataset.palette = safePalette
  root.classList.toggle('dark', safeTheme === 'dark')
  root.style.colorScheme = safeTheme

  const colorSchemeMeta = document.querySelector('meta[name="color-scheme"]')
  if (colorSchemeMeta) {
    colorSchemeMeta.setAttribute('content', safeTheme)
  }
  const themeColorMeta = document.querySelector('meta[name="theme-color"]')
  if (themeColorMeta) {
    themeColorMeta.setAttribute(
      'content',
      safeTheme === 'dark' ? pal.themeColorDark : pal.themeColorLight
    )
  }
}

function ensureSystemListener() {
  if (mediaQueryBound || typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return
  }
  mediaQueryBound = true
  const mql = window.matchMedia('(prefers-color-scheme: dark)')
  const handleChange = (e) => {
    systemDark.value = e.matches
    applyThemeToDocument(resolvedTheme.value, palette.value)
  }
  if (typeof mql.addEventListener === 'function') {
    mql.addEventListener('change', handleChange)
  } else if (typeof mql.addListener === 'function') {
    mql.addListener(handleChange)
  }
}

export function setThemeMode(nextMode) {
  const normalized = normalizeThemeMode(nextMode)
  themeMode.value = normalized
  writeStorage(THEME_STORAGE_KEY, normalized)
  applyThemeToDocument(resolvedTheme.value, palette.value)
}

export function toggleLightDark() {
  setThemeMode(resolvedTheme.value === 'dark' ? 'light' : 'dark')
}

export function setPalette(nextPalette) {
  const normalized = normalizePalette(nextPalette)
  palette.value = normalized
  writeStorage(PALETTE_STORAGE_KEY, normalized)
  applyThemeToDocument(resolvedTheme.value, normalized)
}

export function initTheme() {
  ensureSystemListener()
  applyThemeToDocument(resolvedTheme.value, palette.value)
}

export function useTheme() {
  ensureSystemListener()
  return {
    themeMode,
    palette,
    resolvedTheme,
    activePalette,
    palettes: PALETTE_LIST,
    themeModes: THEME_MODES,
    setThemeMode,
    toggleLightDark,
    setPalette,
    initTheme
  }
}
