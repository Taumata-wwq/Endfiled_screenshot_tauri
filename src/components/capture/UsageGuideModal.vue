<template>
  <div class="guide-overlay" @click.self="$emit('close')">
    <div class="guide-dialog" role="dialog" aria-modal="true" :aria-label="t('guide.title')">
      <button
        type="button"
        class="guide-arrow guide-arrow-left"
        :disabled="page === 0"
        :aria-label="t('guide.prev')"
        :title="t('guide.prev')"
        @click="prev"
      >
        <span aria-hidden="true">‹</span>
      </button>
      <button
        type="button"
        class="guide-arrow guide-arrow-right"
        :disabled="page === total - 1"
        :aria-label="t('guide.next')"
        :title="t('guide.next')"
        @click="next"
      >
        <span aria-hidden="true">›</span>
      </button>

      <header class="guide-header">
        <div class="guide-kicker">{{ t('guide.title') }}</div>
        <div class="guide-step">{{ page + 1 }} / {{ total }}</div>
      </header>

      <div class="guide-content">
        <div class="guide-page-head">
          <span class="guide-index">{{ page + 1 }}</span>
          <h3 class="guide-page-title">{{ t(`guide.p${page + 1}.title`) }}</h3>
        </div>
        <div class="guide-body">
          <p v-for="(para, idx) in paragraphs" :key="idx">{{ para }}</p>
          <p v-if="note" class="guide-note">{{ note }}</p>
        </div>
      </div>

      <footer class="guide-footer">
        <div class="guide-dots">
          <button
            v-for="n in total"
            :key="n"
            type="button"
            class="guide-dot"
            :class="{ active: page === n - 1 }"
            :aria-label="`${n} / ${total}`"
            @click="page = n - 1"
          />
        </div>
        <div class="guide-actions">
          <button type="button" class="guide-btn guide-btn-ghost" @click="prev" :disabled="page === 0">
            {{ t('guide.prev') }}
          </button>
          <button
            type="button"
            class="guide-btn guide-btn-ghost"
            @click="next"
            :disabled="page === total - 1"
          >
            {{ t('guide.next') }}
          </button>
          <button type="button" class="guide-btn guide-btn-primary" @click="$emit('close')">
            {{ page === total - 1 ? t('guide.done') : t('guide.close') }}
          </button>
        </div>
      </footer>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from '@/composables/useI18n'

const emit = defineEmits<{ (e: 'close'): void }>()

const { t } = useI18n()
const total = 7
const page = ref(0)

const paragraphs = computed(() =>
  t(`guide.p${page.value + 1}.body`)
    .split('\n')
    .map((s) => s.trim())
    .filter(Boolean),
)
const note = computed(() => {
  const key = `guide.p${page.value + 1}.note`
  const value = t(key)
  return value === key ? '' : value
})

function prev() {
  if (page.value > 0) page.value--
}
function next() {
  if (page.value < total - 1) page.value++
}
function onKeydown(e: KeyboardEvent) {
  if (e.key === 'ArrowLeft') prev()
  else if (e.key === 'ArrowRight') next()
  else if (e.key === 'Escape') emit('close')
}

onMounted(() => window.addEventListener('keydown', onKeydown))
onUnmounted(() => window.removeEventListener('keydown', onKeydown))
</script>

<style scoped>
.guide-overlay {
  position: fixed;
  inset: 0;
  z-index: 1000;
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgba(0, 0, 0, 0.58);
  padding: 24px;
}

.guide-dialog {
  position: relative;
  display: flex;
  flex-direction: column;
  width: min(760px, calc(100vw - 96px));
  height: min(540px, calc(100vh - 64px));
  background: var(--bg-secondary);
  border: 1px solid var(--border);
  border-radius: 8px;
  box-shadow: 0 18px 48px rgba(0, 0, 0, 0.45);
  overflow: hidden;
}

.guide-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 16px 64px 12px;
  border-bottom: 1px solid var(--border);
}

.guide-kicker {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
  letter-spacing: 0.02em;
}

.guide-step {
  font-size: 12px;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
}

.guide-content {
  flex: 1;
  overflow-y: auto;
  padding: 22px 64px 18px;
}

.guide-page-head {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 14px;
}

.guide-index {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  border-radius: 50%;
  background: rgba(0, 181, 229, 0.16);
  color: var(--accent);
  font-size: 13px;
  font-weight: 700;
  flex-shrink: 0;
}

.guide-page-title {
  margin: 0;
  font-size: 17px;
  font-weight: 600;
  color: var(--text-primary);
}

.guide-body {
  font-size: 13px;
  line-height: 1.8;
  color: var(--text-secondary);
  white-space: pre-wrap;
  word-break: break-word;
  user-select: text;
}

.guide-body p {
  margin: 0 0 10px;
}

.guide-body p:last-child {
  margin-bottom: 0;
}

.guide-note {
  margin-top: 12px !important;
  padding: 10px 12px;
  border-left: 2px solid var(--accent);
  border-radius: 3px;
  background: rgba(0, 181, 229, 0.08);
  color: var(--text-muted);
  font-size: 12px;
  line-height: 1.7;
}

.guide-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 20px;
  border-top: 1px solid var(--border);
}

.guide-dots {
  display: flex;
  align-items: center;
  gap: 6px;
}

.guide-dot {
  width: 7px;
  height: 7px;
  padding: 0;
  border: none;
  border-radius: 50%;
  background: var(--border);
  cursor: pointer;
  transition: background 0.15s ease, transform 0.15s ease;
}

.guide-dot.active {
  background: var(--accent);
  transform: scale(1.25);
}

.guide-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.guide-btn {
  height: 28px;
  padding: 0 14px;
  border-radius: 4px;
  border: 1px solid var(--border);
  font-size: 12px;
  cursor: pointer;
  transition: background 0.15s ease, border-color 0.15s ease, opacity 0.15s ease;
}

.guide-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.guide-btn-ghost {
  background: transparent;
  color: var(--text-secondary);
}

.guide-btn-ghost:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--text-muted);
}

.guide-btn-primary {
  background: var(--accent);
  border-color: var(--accent);
  color: #06151c;
  font-weight: 600;
}

.guide-btn-primary:hover {
  filter: brightness(1.08);
}

.guide-arrow {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
  z-index: 2;
  width: 34px;
  height: 60px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: rgba(0, 0, 0, 0.18);
  color: var(--text-secondary);
  font-size: 28px;
  line-height: 1;
  cursor: pointer;
  transition: background 0.15s ease, color 0.15s ease, opacity 0.15s ease;
}

.guide-arrow:hover:not(:disabled) {
  background: rgba(0, 181, 229, 0.16);
  color: var(--accent);
}

.guide-arrow:disabled {
  opacity: 0.25;
  cursor: default;
}

.guide-arrow-left {
  left: 12px;
}

.guide-arrow-right {
  right: 12px;
}
</style>
