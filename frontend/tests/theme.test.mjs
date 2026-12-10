import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  DEFAULT_ACCENT,
  DEFAULT_THEME_MODE,
  QUICK_SWATCHES,
  normalizeThemeMode,
  normalizeHex,
  resolveEffectiveTheme,
  deriveThemeTokens,
  contrastRatio
} from '../src/composables/useTheme.js'

test('useTheme defaults to Emerald (#10b981) and normalizes modes and hex colors', () => {
  assert.equal(DEFAULT_THEME_MODE, 'system')
  assert.equal(DEFAULT_ACCENT, '#10b981')
  assert.equal(QUICK_SWATCHES[0].hex, '#10b981')

  assert.equal(normalizeThemeMode('dark'), 'dark')
  assert.equal(normalizeThemeMode('light'), 'light')
  assert.equal(normalizeThemeMode('system'), 'system')
  assert.equal(normalizeThemeMode('invalid'), 'system')
  assert.equal(normalizeThemeMode(null), 'system')

  assert.equal(normalizeHex('#10B981'), '#10b981')
  assert.equal(normalizeHex('3b82f6'), '#3b82f6')
  assert.equal(normalizeHex('#0f8'), '#00ff88')
  assert.equal(normalizeHex('not-a-color'), DEFAULT_ACCENT)
  assert.equal(normalizeHex(null), DEFAULT_ACCENT)
})

test('resolveEffectiveTheme handles system, dark, and light modes', () => {
  assert.equal(resolveEffectiveTheme('dark', false), 'dark')
  assert.equal(resolveEffectiveTheme('light', true), 'light')
  assert.equal(resolveEffectiveTheme('system', true), 'dark')
  assert.equal(resolveEffectiveTheme('system', false), 'light')
})

test('deriveThemeTokens guarantees >= 4.5:1 WCAG primary button contrast across arbitrary hues in dark and light modes', () => {
  const sampleHexes = [
    '#10b981', // Emerald (default)
    '#6366f1', // Indigo
    '#2563eb', // Cobalt
    '#ea580c', // Coral
    '#db2777', // Rose
    '#d97706', // Amber
    '#facc15', // Bright Yellow
    '#06b6d4'  // Cyan
  ]

  for (const hex of sampleHexes) {
    for (const theme of ['dark', 'light']) {
      const tokens = deriveThemeTokens(hex, theme)
      const fg = tokens['--rx-primary-fg']
      const cStart = contrastRatio(tokens.gradStart, fg)
      const cEnd = contrastRatio(tokens.gradEnd, fg)
      assert.ok(
        cStart >= 4.5 && cEnd >= 4.5,
        `Expected >= 4.5:1 for ${hex} (${theme}), got start=${cStart.toFixed(2)}, end=${cEnd.toFixed(2)}`
      )
      assert.ok(tokens['--rx-mesh'].includes('radial-gradient'))
    }
  }
})

test('index.html includes FOUC-prevention inline initializer defaulting to Emerald (#10b981)', () => {
  const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8')
  assert.match(html, /rx_emby_theme_mode/)
  assert.match(html, /rx_emby_accent_color/)
  assert.match(html, /#10b981/)
  assert.match(html, /data-theme="dark"/)
})
