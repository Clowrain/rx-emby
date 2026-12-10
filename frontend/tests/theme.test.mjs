import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  PALETTES,
  PALETTE_LIST,
  DEFAULT_PALETTE,
  DEFAULT_THEME_MODE,
  normalizeThemeMode,
  normalizePalette,
  resolveEffectiveTheme
} from '../src/composables/useTheme.js'

test('useTheme normalizes theme modes and palettes with safe defaults', () => {
  assert.equal(DEFAULT_THEME_MODE, 'system')
  assert.equal(DEFAULT_PALETTE, 'indigo')

  assert.equal(normalizeThemeMode('dark'), 'dark')
  assert.equal(normalizeThemeMode('light'), 'light')
  assert.equal(normalizeThemeMode('system'), 'system')
  assert.equal(normalizeThemeMode('invalid'), 'system')
  assert.equal(normalizeThemeMode(null), 'system')

  for (const key of ['indigo', 'cobalt', 'coral', 'rose', 'amber']) {
    assert.equal(normalizePalette(key), key)
    assert.ok(PALETTES[key].name)
    assert.ok(PALETTES[key].orb)
    assert.ok(PALETTES[key].themeColorDark)
    assert.ok(PALETTES[key].themeColorLight)
  }
  assert.equal(PALETTE_LIST.length, 5)
  assert.equal(normalizePalette('emerald'), 'indigo')
  assert.equal(normalizePalette(undefined), 'indigo')
})

test('resolveEffectiveTheme handles system, dark, and light modes', () => {
  assert.equal(resolveEffectiveTheme('dark', false), 'dark')
  assert.equal(resolveEffectiveTheme('light', true), 'light')
  assert.equal(resolveEffectiveTheme('system', true), 'dark')
  assert.equal(resolveEffectiveTheme('system', false), 'light')
})

test('style.css defines all 5 palettes in dark and light modes with accessible amber contrast', () => {
  const css = readFileSync(new URL('../src/style.css', import.meta.url), 'utf8')
  for (const key of ['indigo', 'cobalt', 'coral', 'rose', 'amber']) {
    assert.match(css, new RegExp(`html\\[data-palette="${key}"\\]\\[data-theme="dark"\\]`))
    assert.match(css, new RegExp(`html\\[data-palette="${key}"\\]\\[data-theme="light"\\]`))
  }
  assert.match(css, /--rx-primary-fg:\s*#1a1207/)
})

test('index.html includes FOUC-prevention inline theme initializer', () => {
  const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8')
  assert.match(html, /rx_emby_theme_mode/)
  assert.match(html, /rx_emby_palette/)
  assert.match(html, /data-theme="dark"/)
  assert.match(html, /data-palette="indigo"/)
})
