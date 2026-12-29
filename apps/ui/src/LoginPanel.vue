<script setup lang="ts">
const alias = defineModel<string>('alias', { required: true })
const password = defineModel<string>('password', { required: true })
defineProps<{ origin: string; busy: boolean; error: string }>()
defineEmits<{ submit: [] }>()
</script>

<template>
  <section class="card login-card">
    <div class="login-brand">
      <div class="brand"><img src="../../../assets/netgo.svg" width="40" height="40" alt="">NetGo</div>
      <svg viewBox="0 0 320 218" aria-hidden="true">
        <g stroke="#4ccfbb" stroke-width="1.4">
          <path d="M40 54h56q12 0 12 12v30q0 12 12 12h146M160 108v52q0 12-12 12H66" />
          <path stroke-dasharray="5 6" d="M160 108h42q12 0 12-12V52h48M160 108v26q0 38 38 38h61" />
        </g>
        <g fill="#123d4e" stroke="#9cf3de">
          <circle cx="40" cy="54" r="10"/><circle cx="66" cy="172" r="8"/>
          <circle cx="262" cy="52" r="6"/><circle cx="266" cy="108" r="10"/><circle cx="259" cy="172" r="6"/>
          <rect x="130" y="78" width="60" height="60" rx="16" />
        </g>
        <path stroke="#f2fffa" d="M147 96h26v9h-26z M147 111h26v9h-26z M152 100h2 M152 115h2" />
      </svg>
      <p>站点管理控制台</p>
    </div>
    <form @submit.prevent="$emit('submit')" :aria-busy="busy">
      <h1>登录站点管理</h1>
      <p class="origin">{{ origin }}</p>
      <div v-if="error" role="alert" class="alert error">{{ error }}</div>
      <label>管理员账号<input v-model="alias" required autocomplete="username" autocapitalize="none" spellcheck="false" :disabled="busy"></label>
      <label>密码<input v-model="password" type="password" required autocomplete="current-password" :disabled="busy"></label>
      <button class="primary" :disabled="busy">{{ busy ? '正在登录…' : '登录' }}</button>
      <p class="muted">登录凭据仅保留在当前页面内存中。退出或关闭页面后自动清除。</p>
    </form>
  </section>
</template>

<style scoped>
.login-card { display: grid; grid-template-columns: 4fr 5fr; padding: 0; margin: 0; overflow: hidden; box-shadow: 0 16px 48px #101a2410; }
.login-brand, form { padding: clamp(24px, 4vw, 48px); min-width: 0; }
.login-brand { display: flex; flex-direction: column; justify-content: space-between; color: #fff; background: #10384b; }
.login-brand p { color: #cef4ed; margin: 0; }
.login-brand img { outline: 1px solid #62dec380; border-radius: 10px; }
.origin { margin: 4px 0 24px; }
.muted { margin: 16px 0 0; }
@media (max-width: 700px) {
  .login-card { grid-template-columns: 1fr; max-width: 448px; margin-inline: auto; }
  .login-brand { padding: 16px 24px; }
  .login-brand :is(svg, p) { display: none; }
}
</style>
