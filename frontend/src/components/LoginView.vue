<template>
  <div class="min-h-dvh flex flex-col items-center justify-center px-4 py-10 relative overflow-hidden">
    <!-- 顶部快捷明暗与色板切换胶囊 -->
    <div class="fixed top-4 right-4 z-20 flex items-center gap-2">
      <div class="rx-topbar flex items-center gap-1.5 px-2.5 py-1.5 rounded-full" role="group" aria-label="切换主题色板">
        <button
          v-for="p in palettes"
          :key="p.key"
          type="button"
          @click="setPalette(p.key)"
          :aria-pressed="palette === p.key"
          :title="p.name"
          class="w-4 h-4 rounded-full border-2 transition-transform cursor-pointer hover:scale-115"
          :class="palette === p.key ? 'border-[var(--rx-ink)] scale-110' : 'border-transparent'"
          :style="{ background: p.orb }"
        ></button>
      </div>
      <button
        type="button"
        @click="toggleLightDark"
        class="rx-topbar rx-icon-btn w-9 h-9"
        :aria-label="resolvedTheme === 'dark' ? '切换至浅色模式' : '切换至深色模式'"
        :title="resolvedTheme === 'dark' ? '切换至浅色模式' : '切换至深色模式'"
      >
        <Sun v-if="resolvedTheme === 'dark'" class="w-4 h-4" aria-hidden="true" />
        <Moon v-else class="w-4 h-4" aria-hidden="true" />
      </button>
    </div>

    <main class="w-full max-w-md relative z-10">
      <section
        aria-labelledby="login-heading"
        class="rx-card p-7 sm:p-8 space-y-6"
      >
        <!-- 品牌标题区 -->
        <div class="flex items-center gap-3.5">
          <div class="rx-brand-icon w-11 h-11 rounded-[14px] flex items-center justify-center shrink-0">
            <Play class="w-5 h-5 fill-current ml-0.5" aria-hidden="true" />
          </div>
          <div>
            <div class="flex items-center gap-2">
              <h1 id="login-heading" class="font-extrabold text-xl tracking-tight rx-ink">
                RX-Emby 管理后台
              </h1>
              <span class="rx-badge-primary px-1.5 py-0.5 text-[10px] font-bold font-mono rounded-md leading-none">
                PRO
              </span>
            </div>
            <p class="text-xs rx-ink-3 mt-0.5">
              仅限系统管理员权限角色登录访问
            </p>
          </div>
        </div>

        <!-- 权限提示 / 错误反馈 -->
        <div
          v-if="displayError"
          role="alert"
          aria-live="polite"
          class="flex items-start gap-2.5 px-3.5 py-3 rounded-xl bg-[var(--rx-danger-soft)] border border-[var(--rx-danger-border)] text-[var(--rx-danger)] text-xs leading-relaxed"
        >
          <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
          <span>{{ displayError }}</span>
        </div>

        <!-- 登录表单 -->
        <form method="post" class="space-y-4" @submit.prevent="handleSubmit">
          <div class="space-y-1.5">
            <label for="admin-username" class="block text-xs font-semibold rx-ink-2">
              管理员用户名 <span class="rx-danger-text" aria-hidden="true">*</span>
            </label>
            <input
              ref="usernameInputRef"
              id="admin-username"
              v-model="username"
              name="username"
              type="text"
              autocomplete="username"
              autocorrect="off"
              autocapitalize="none"
              spellcheck="false"
              enterkeyhint="next"
              required
              :disabled="submitting"
              placeholder="请输入管理员账号（默认 admin）"
              :aria-invalid="Boolean(errorMsg)"
              class="rx-input w-full min-h-12 px-3.5 py-2.5 text-base sm:text-sm"
              @input="clearError"
            />
          </div>

          <div class="space-y-1.5">
            <label for="admin-password" class="block text-xs font-semibold rx-ink-2">
              登录密码
            </label>
            <div class="relative">
              <input
                id="admin-password"
                v-model="password"
                name="password"
                :type="showPassword ? 'text' : 'password'"
                autocomplete="current-password"
                enterkeyhint="done"
                :disabled="submitting"
                placeholder="若未设置初始密码可留空"
                :aria-invalid="Boolean(errorMsg)"
                class="rx-input w-full min-h-12 pl-3.5 pr-11 py-2.5 text-base sm:text-sm"
                @input="clearError"
              />
              <button
                type="button"
                :disabled="submitting"
                :aria-pressed="showPassword"
                :aria-label="showPassword ? '隐藏密码' : '显示密码'"
                @click="showPassword = !showPassword"
                class="cursor-pointer absolute right-2 top-1/2 -translate-y-1/2 p-2 rounded-lg rx-ink-3 hover:text-[var(--rx-ink)] hover:bg-[var(--rx-surface-hover)] disabled:opacity-50 transition-colors"
              >
                <EyeOff v-if="showPassword" class="w-4 h-4" aria-hidden="true" />
                <Eye v-else class="w-4 h-4" aria-hidden="true" />
              </button>
            </div>
          </div>

          <button
            type="submit"
            :disabled="submitting"
            class="rx-btn rx-btn-primary w-full min-h-12 mt-2 px-4 py-2.5 text-sm font-semibold"
          >
            <Loader2 v-if="submitting" class="w-4 h-4 animate-spin" aria-hidden="true" />
            <ShieldCheck v-else class="w-4 h-4" aria-hidden="true" />
            <span>{{ submitting ? '正在验证权限…' : '登录管理后台' }}</span>
          </button>
        </form>

        <div class="pt-3 border-t border-[var(--rx-border)] flex items-center justify-between text-[11px] rx-ink-3">
          <span class="flex items-center gap-1.5">
            <Lock class="w-3.5 h-3.5 rx-primary-text" aria-hidden="true" />
            <span>系统管理员身份校验已启用</span>
          </span>
          <span>普通用户仅限客户端播放</span>
        </div>
      </section>

      <BuildVersionBadge variant="login" />
    </main>
  </div>
</template>

<script setup>
import { ref, computed } from 'vue'
import { Play, ShieldCheck, Eye, EyeOff, AlertCircle, Lock, Sun, Moon, Loader2 } from 'lucide-vue-next'
import { adminApi, setAdminToken } from '../api/admin'
import { useTheme } from '../composables/useTheme'
import BuildVersionBadge from './layout/BuildVersionBadge.vue'

const props = defineProps({
  notice: {
    type: String,
    default: ''
  }
})

const emit = defineEmits(['logged-in'])

const { palette, palettes, resolvedTheme, setPalette, toggleLightDark } = useTheme()

const username = ref('')
const password = ref('')
const showPassword = ref(false)
const submitting = ref(false)
const errorMsg = ref('')
const usernameInputRef = ref(null)

const displayError = computed(() => errorMsg.value || props.notice)

function clearError() {
  if (errorMsg.value) {
    errorMsg.value = ''
  }
}

async function handleSubmit() {
  const trimmedUser = username.value.trim()
  if (!trimmedUser) {
    errorMsg.value = '请输入管理员用户名'
    usernameInputRef.value?.focus()
    return
  }

  submitting.value = true
  errorMsg.value = ''
  try {
    const res = await adminApi.login(trimmedUser, password.value)
    setAdminToken(res.token)
    emit('logged-in', res.user)
  } catch (err) {
    errorMsg.value = err?.message || '登录失败，请检查账号密码或管理员权限'
  } finally {
    submitting.value = false
  }
}
</script>
