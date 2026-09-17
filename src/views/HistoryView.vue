<template>
  <div class="history-view">
    <header class="toolbar">
      <h2 class="title">{{ t('history.title') }}</h2>
      <div class="toolbar-actions">
        <span v-if="historyStore.loading" class="loading-hint">{{ t('history.loading') }}</span>
        <span v-else-if="historyStore.error" class="error-hint" :title="historyStore.error">{{ t('history.loadFailed') }}</span>
      </div>
    </header>

    <!-- 主体：左侧会话列表 + 右侧详情面板（左侧宽度 250px，可拖动调节） -->
    <div class="history-body">
      <aside
        class="session-pane"
        :style="{ width: leftWidth + 'px', flexBasis: leftWidth + 'px' }"
      >
        <div class="filter-bar">
          <select v-model="filterRegion" class="filter-select region" :title="t('history.filterRegion')">
            <option value="">{{ t('history.filterAllRegion') }}</option>
            <option v-for="r in regionOptions" :key="r" :value="r">{{ r }}</option>
          </select>
          <select v-model="filterTime" class="filter-select time" :title="t('history.filterTime')">
            <option value="all">{{ t('history.filterAllTime') }}</option>
            <option value="today">{{ t('history.filterToday') }}</option>
            <option value="7d">{{ t('history.filter7d') }}</option>
            <option value="30d">{{ t('history.filter30d') }}</option>
          </select>
        </div>
        <div v-if="historyStore.loading && historyStore.sessions.length === 0" class="empty-state">
          {{ t('history.loading') }}
        </div>
        <div v-else-if="historyStore.sessions.length === 0" class="empty-state">
          {{ t('history.empty') }}
        </div>
        <div v-else-if="filteredSessions.length === 0" class="empty-state">
          {{ t('history.noMatch') }}
        </div>
        <ul v-else class="session-list">
          <li
            v-for="s in filteredSessions"
            :key="s.id ?? s.started_at"
            class="session-item"
            :class="{ active: selectedId === (s.id ?? s.started_at) }"
            @click="onSelect(s)"
          >
            <div class="session-row session-row-time">
              <span class="session-time">{{ formatDateTime(s.started_at) }}</span>
              <span class="status-badge" :class="statusClass(s.status)">{{ statusText(s.status) }}</span>
            </div>
            <div class="session-row session-row-meta">
              <span class="meta-region" :title="s.region ?? ''">{{ s.region || t('history.unknownRegion') }}</span>
              <span class="meta-sep">·</span>
              <span class="meta-scroll">{{ s.scroll_mode || t('history.defaultMode') }}</span>
            </div>
          </li>
        </ul>
      </aside>

      <div class="splitter" @mousedown="onSplitterMouseDown">
        <div class="splitter-handle" />
      </div>

      <section class="detail-pane">
        <div v-if="!selected" class="empty-state">{{ t('history.selectSession') }}</div>
        <div v-else class="detail-content selectable">
          <dl class="kv-grid">
            <dt>{{ t('history.startTime') }}</dt>
            <dd>{{ formatDateTime(selected.started_at) || '—' }}</dd>

            <dt>{{ t('history.endTime') }}</dt>
            <dd>{{ selected.finished_at ? formatDateTime(selected.finished_at) : '—' }}</dd>

            <dt>{{ t('history.region') }}</dt>
            <dd>{{ selected.region || '—' }}</dd>

            <dt>{{ t('history.scrollMode') }}</dt>
            <dd>{{ selected.scroll_mode || '—' }}</dd>

            <dt>{{ t('history.status') }}</dt>
            <dd>
              <span class="status-badge" :class="statusClass(selected.status)">
                {{ statusText(selected.status) }}
              </span>
            </dd>
          </dl>

          <div class="detail-actions">
            <button
              type="button"
              class="btn btn-primary"
              :disabled="!selected.original_path"
              @click="onReedit"
            >
              {{ t('history.reedit') }}
            </button>
            <button
              type="button"
              class="btn btn-danger"
              @click="showDeleteDialog"
            >
              {{ t('history.deleteRecord') }}
            </button>
            <button
              type="button"
              class="btn"
              :disabled="!hasExportedPath"
              @click="openFolder(exportedPathList[0])"
            >
              {{ t('history.openLocation') }}
            </button>
            <button
              type="button"
              class="btn"
              :disabled="!selected.original_path"
              @click="openFolder(selected.original_path)"
            >
              {{ t('history.openOriginalLocation') }}
            </button>
          </div>

          <div v-if="thumbItems.length" class="thumb-grid">
            <div
              v-for="(item, i) in thumbItems"
              :key="i"
              class="thumb-cell"
              :title="item.path"
              @dblclick="openImage(item.path)"
              @contextmenu.prevent="onThumbContextMenu($event, item)"
            >
              <img :src="item.url" :alt="item.name" class="thumb-img" />
              <span class="thumb-name">{{ item.name }}</span>
            </div>
          </div>
        </div>
      </section>
    </div>

    <!-- 缩略图右键菜单 -->
    <div
      v-if="ctxMenu"
      class="ctx-menu"
      :style="{ left: ctxMenu.x + 'px', top: ctxMenu.y + 'px' }"
      @mousedown.stop
      @contextmenu.prevent
    >
      <button
        v-if="ctxMenu.item.kind === 'original'"
        type="button"
        class="ctx-item"
        @click="onCtxReedit"
      >{{ t('history.reedit') }}</button>
      <button
        v-if="ctxMenu.item.kind === 'screenshot'"
        type="button"
        class="ctx-item ctx-danger"
        @click="onCtxDeleteScreenshot"
      >{{ t('history.deleteScreenshot') }}</button>
      <button type="button" class="ctx-item" @click="onCtxOpenLocal">{{ t('history.openLocal') }}</button>
      <button type="button" class="ctx-item" @click="onCtxOpenLocation">{{ t('history.openInFolder') }}</button>
      <button type="button" class="ctx-item" @click="onCtxCopyPath">{{ t('history.copyPath') }}</button>
      <button type="button" class="ctx-item" @click="onCtxCopyImage">{{ t('history.copyImage') }}</button>
      <div class="ctx-sep" />
      <div class="ctx-info">{{ sizeText }}</div>
      <div class="ctx-info">{{ dimensionText }}</div>
    </div>

    <div v-if="isOpen" class="modal-overlay" @click.self="closeDeleteDialog">
      <div class="modal-dialog">
        <h3 class="modal-title">{{ t('history.deleteConfirmTitle') }}</h3>
        <p class="modal-message">{{ t('history.deleteConfirmMessage') }}</p>
        <div v-if="hasOriginalPath || hasExportedPath" class="modal-checkboxes">
          <label v-if="hasOriginalPath" class="checkbox-label">
            <input type="checkbox" v-model="deleteOriginal" />
            <span>{{ t('history.deleteCurrentOriginal') }}</span>
          </label>
          <label v-if="hasExportedPath" class="checkbox-label">
            <input type="checkbox" v-model="deleteScreenshot" />
            <span>{{ t('history.deleteCurrentScreenshot') }}</span>
          </label>
        </div>
        <div class="modal-actions">
          <button type="button" class="btn" @click="closeDeleteDialog">{{ t('common.cancel') }}</button>
          <button type="button" class="btn btn-danger" :disabled="isConfirming" @click="confirmDelete">
            {{ isConfirming ? '...' : t('common.confirm') }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onActivated, onBeforeUnmount, ref, watch } from 'vue'
import { convertFileSrc } from '@tauri-apps/api/core'
import { api } from '@/api'
import { useHistoryStore } from '@/stores/history.store'
import { useCaptureStore } from '@/stores/capture.store'
import { useUiStore } from '@/stores/ui.store'
import { useI18n } from '@/composables/useI18n'
import { useSplitter } from '@/composables/useSplitter'
import { useConfirmDialog } from '@/composables/useConfirmDialog'
import { openPath, revealItemInDir } from '@/utils/opener'
import { formatTimestamp } from '@/utils/datetime'
import type { CaptureSession, FileInfo } from '@/types'

const historyStore = useHistoryStore()
const captureStore = useCaptureStore()
const uiStore = useUiStore()
const { t } = useI18n()

const selectedId = ref<number | string | null>(null)

/** 过滤条件：地区 + 时间段 */
const filterRegion = ref('')
const filterTime = ref<'all' | 'today' | '7d' | '30d'>('all')

/** 地区下拉选项（取自现有会话，去重排序） */
const regionOptions = computed<string[]>(() => {
  const set = new Set<string>()
  for (const s of historyStore.sessions) {
    if (s.region) set.add(s.region)
  }
  return Array.from(set).sort((a, b) => a.localeCompare(b, 'zh'))
})

function matchTime(s: CaptureSession): boolean {
  if (filterTime.value === 'all') return true
  const t = new Date(s.started_at).getTime()
  if (Number.isNaN(t)) return true
  if (filterTime.value === 'today') {
    const d = new Date()
    d.setHours(0, 0, 0, 0)
    return t >= d.getTime()
  }
  const days = filterTime.value === '7d' ? 7 : 30
  return t >= Date.now() - days * 86_400_000
}

/** 应用过滤后的会话列表 */
const filteredSessions = computed<CaptureSession[]>(() =>
  historyStore.sessions.filter(
    (s) => (!filterRegion.value || s.region === filterRegion.value) && matchTime(s),
  ),
)

// 过滤结果变化时保持选中项有效：选中项被过滤掉则回退到过滤后首条
watch(filteredSessions, (list) => {
  if (list.length === 0) {
    selectedId.value = null
    return
  }
  if (selectedId.value === null || !list.some((s) => (s.id ?? s.started_at) === selectedId.value)) {
    selectedId.value = list[0].id ?? list[0].started_at
  }
})

const selected = computed<CaptureSession | null>(() => {
  if (selectedId.value === null) return null
  return filteredSessions.value.find((s) => (s.id ?? s.started_at) === selectedId.value) ?? null
})

function onSelect(s: CaptureSession) {
  selectedId.value = s.id ?? s.started_at
}

const { isOpen, isConfirming, open, close } = useConfirmDialog()
const deleteOriginal = ref(false)
const deleteScreenshot = ref(false)

/** 当前选中会话的截图路径列表（exported_path 换行分隔） */
const exportedPathList = computed<string[]>(() => {
  const raw = selected.value?.exported_path ?? ''
  if (!raw) return []
  return raw.split('\n').map((s) => s.trim()).filter((s) => s.length > 0)
})

const hasExportedPath = computed(() => exportedPathList.value.length > 0)
const hasOriginalPath = computed(() => !!selected.value?.original_path)

function showDeleteDialog() {
  deleteOriginal.value = false
  deleteScreenshot.value = false
  open()
}

function closeDeleteDialog() {
  close()
}

async function confirmDelete() {
  const s = selected.value
  if (!s?.id) return
  isConfirming.value = true
  try {
    await historyStore.deleteSession(s.id, deleteOriginal.value, deleteScreenshot.value)
    // 删除后自动选中首条记录
    const list = historyStore.sessions
    selectedId.value = list.length > 0 ? (list[0].id ?? list[0].started_at) : null
  } catch (e) {
    console.error('[HistoryView] 删除记录失败:', e)
  } finally {
    isConfirming.value = false
    close()
  }
}

async function openImage(path: string) {
  if (!path) return
  try {
    await openPath(path)
  } catch (e) {
    console.error('[HistoryView] 打开图片失败:', e)
  }
}

/** 打开文件所在文件夹（并选中文件） */
async function openFolder(path?: string | null) {
  if (!path) return
  try {
    await revealItemInDir(path)
  } catch (e) {
    console.error('[HistoryView] 打开文件夹失败:', e)
  }
}

// ---- 缩略图右键菜单 ----
interface CtxMenuState {
  item: ThumbItem
  x: number
  y: number
  info: FileInfo | null
}
const ctxMenu = ref<CtxMenuState | null>(null)

const sizeText = computed<string>(() => {
  const size = ctxMenu.value?.info?.size
  if (size == null) return '…'
  const mb = size / 1024 / 1024
  const text = mb >= 1 ? `${mb.toFixed(2)} MB` : `${(size / 1024).toFixed(1)} KB`
  return `${text} (${size} 字节)`
})

const dimensionText = computed<string>(() => {
  const info = ctxMenu.value?.info
  if (!info) return '…'
  return `${info.width} × ${info.height} px`
})

function onThumbContextMenu(e: MouseEvent, item: ThumbItem) {
  e.preventDefault()
  ctxMenu.value = { item, x: e.clientX, y: e.clientY, info: null }
  window.addEventListener('mousedown', closeContextMenu)
  api
    .getFileInfo(item.path)
    .then((info) => {
      // 按路径比对而非对象引用：ref 深度响应式会代理 item，导致引用不再相等
      if (ctxMenu.value && ctxMenu.value.item.path === item.path) {
        ctxMenu.value.info = info
      }
    })
    .catch((err) => {
      console.error('[HistoryView] 获取文件信息失败:', err)
    })
}

function closeContextMenu() {
  ctxMenu.value = null
  window.removeEventListener('mousedown', closeContextMenu)
}

async function onCtxOpenLocal() {
  const path = ctxMenu.value?.item.path
  closeContextMenu()
  if (path) await openImage(path)
}

async function onCtxOpenLocation() {
  const path = ctxMenu.value?.item.path
  closeContextMenu()
  if (path) await openFolder(path)
}

async function onCtxCopyPath() {
  const path = ctxMenu.value?.item.path
  closeContextMenu()
  if (!path) return
  try {
    await api.copyTextToClipboard(path)
  } catch (e) {
    console.error('[HistoryView] 复制文件地址失败:', e)
  }
}

async function onCtxCopyImage() {
  const path = ctxMenu.value?.item.path
  closeContextMenu()
  if (!path) return
  try {
    await api.copyImageToClipboard(path)
  } catch (e) {
    console.error('[HistoryView] 复制到剪贴板失败:', e)
  }
}

function onCtxReedit() {
  closeContextMenu()
  void onReedit()
}

async function onCtxDeleteScreenshot() {
  const menu = ctxMenu.value
  const s = selected.value
  closeContextMenu()
  if (!menu || menu.item.kind !== 'screenshot' || !s?.id) return
  try {
    await api.deleteScreenshot(s.id, menu.item.path)
    await historyStore.refresh()
  } catch (e) {
    console.error('[HistoryView] 删除截图失败:', e)
  }
}

onBeforeUnmount(() => {
  closeContextMenu()
})

interface ThumbItem {
  /** 实际图片路径（双击用本地默认查看器打开） */
  path: string
  /** 缩略图 URL */
  url: string
  /** 文件名 */
  name: string
  /** 图片类型：原图或截图 */
  kind: 'original' | 'screenshot'
  /** 截图在 exportedPathList 中的索引（原图为 -1） */
  index: number
}

/** 从完整路径提取文件名 */
function fileName(path: string): string {
  const parts = path.replace(/\\/g, '/').split('/')
  return parts[parts.length - 1] || path
}

/** 当前会话全部图片：原图 + 各截图（历史预览三列网格展示） */
const thumbItems = computed<ThumbItem[]>(() => {
  const s = selected.value
  if (!s) return []
  const toUrl = (p: string) => convertFileSrc(p.replace(/\\/g, '/'))
  const items: ThumbItem[] = []

  if (s.original_path) {
    const thumb = s.thumbnail_path || s.original_path
    items.push({ path: s.original_path, url: toUrl(thumb), name: fileName(s.original_path), kind: 'original', index: -1 })
  }

  const thumbPaths = (s.screenshot_thumbnail_path ?? '')
    .split('\n')
    .map((t) => t.trim())
    .filter((t) => t.length > 0)
  exportedPathList.value.forEach((p, i) => {
    const thumb = thumbPaths[i] || p
    items.push({ path: p, url: toUrl(thumb), name: fileName(p), kind: 'screenshot', index: i })
  })

  return items
})

onMounted(() => {
  void historyStore.refresh()
})

// keep-alive 激活时自动刷新一次
onActivated(() => {
  void historyStore.refresh()
})

const { width: leftWidth, onMouseDown: onSplitterMouseDown } = useSplitter({
  storageKey: 'history_left_width',
  defaultWidth: 250,
  minWidth: 200,
  maxWidth: 500,
  containerSelector: '.history-body',
})

function formatDateTime(iso?: string | null): string {
  if (!iso) return ''
  const d = new Date(iso)
  if (isNaN(d.getTime())) return iso
  return formatTimestamp(d, 'YYYY-MM-DD HH:mm:ss')
}

function statusClass(status: string): string {
  switch (status) {
    case 'completed': return 'status-completed'
    case 'interrupted': return 'status-interrupted'
    case 'error': return 'status-error'
    case 'capturing': return 'status-capturing'
    default: return 'status-unknown'
  }
}

function statusText(status: string): string {
  switch (status) {
    case 'completed': return t('history.status.completed')
    case 'interrupted': return t('history.status.interrupted')
    case 'error': return t('history.status.error')
    case 'capturing': return t('history.status.capturing')
    default: return t('history.status.unknown')
  }
}

async function onReedit() {
  if (!selected.value) return
  try {
    await captureStore.loadFromSession(selected.value)
    uiStore.setView('capture')
  } catch (e) {
    console.error('[HistoryView] 重新编辑失败:', e)
  }
}
</script>

<style scoped>
.history-view {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  background: var(--bg-primary);
  overflow: hidden;
}

.toolbar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
  background: var(--bg-secondary);
}

.title { font-size: 14px; font-weight: 600; color: var(--text-primary); margin: 0; }
.toolbar-actions { display: flex; align-items: center; gap: 8px; }

.btn {
  height: 28px;
  padding: 0 10px;
  border: 1px solid var(--border);
  border-radius: 3px;
  background: var(--bg-tertiary);
  color: var(--text-primary);
  font-size: 12px;
  font-family: inherit;
  cursor: pointer;
  transition: background 0.15s ease, border-color 0.15s ease;
  white-space: nowrap;
}

.btn:hover:not(:disabled) { background: var(--btn-hover-bg); border-color: var(--accent); }
.btn:disabled { opacity: 0.4; cursor: not-allowed; }

.btn-primary {
  background: var(--accent);
  color: #ffffff;
  border-color: var(--accent);
}

.btn-primary:hover:not(:disabled) { background: var(--accent-hover); border-color: var(--accent-hover); }

.loading-hint { font-size: 12px; color: var(--text-secondary); }
.error-hint { font-size: 12px; color: #ff6b6b; cursor: help; }

.history-body { flex: 1; display: flex; min-height: 0; }

.session-pane {
  flex-shrink: 0;
  border-right: 1px solid var(--border);
  background: var(--bg-secondary);
  overflow-y: auto;
  overflow-x: hidden;
  display: flex;
  flex-direction: column;
}

/* 过滤条：地区 + 时间段 */
.filter-bar {
  display: flex;
  gap: 6px;
  padding: 8px 8px 4px;
  flex-shrink: 0;
}

.filter-select {
  min-width: 0;
  height: 26px;
  padding: 0 6px;
  background: var(--input-bg);
  color: var(--text-primary);
  border: 1px solid var(--input-border);
  border-radius: 4px;
  font-size: 11px;
  font-family: inherit;
  transition: border-color 0.15s ease;
}

/* 地区名较长，比时间下拉更宽 */
.filter-select.region {
  flex: 1.6;
}

.filter-select.time {
  flex: 1;
}

.filter-select:focus {
  border-color: var(--accent);
  outline: none;
}

.session-list { list-style: none; margin: 0; padding: 4px; }

.session-item {
  padding: 8px 10px;
  border-radius: 3px;
  cursor: pointer;
  transition: background 0.12s ease;
  border: 1px solid transparent;
}

.session-item:hover { background: var(--bg-tertiary); }
.session-item.active { background: var(--accent-light); border-color: var(--accent); }

.session-row { display: flex; align-items: center; gap: 6px; }
.session-row-time { justify-content: space-between; }
.session-row-meta { margin-top: 4px; color: var(--text-secondary); font-size: 12px; }

.session-time { font-size: 12px; color: var(--text-primary); font-variant-numeric: tabular-nums; }

.meta-region {
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 160px;
}

.meta-sep { color: var(--text-muted); }

.status-badge {
  display: inline-block;
  padding: 1px 6px;
  border-radius: 2px;
  font-size: 10px;
  font-weight: 600;
  line-height: 1.4;
  text-transform: uppercase;
  letter-spacing: 0.3px;
  flex-shrink: 0;
}

.status-completed { background: rgba(76, 175, 80, 0.18); color: #5ecb6e; border: 1px solid rgba(76, 175, 80, 0.4); }
.status-interrupted { background: rgba(255, 152, 0, 0.18); color: #ffb74d; border: 1px solid rgba(255, 152, 0, 0.4); }
.status-error { background: rgba(244, 67, 54, 0.18); color: #ff6b6b; border: 1px solid rgba(244, 67, 54, 0.4); }
.status-capturing { background: rgba(0, 181, 229, 0.18); color: var(--accent); border: 1px solid rgba(0, 181, 229, 0.4); }
.status-unknown { background: rgba(150, 150, 150, 0.18); color: var(--text-secondary); border: 1px solid rgba(150, 150, 150, 0.4); }

.splitter {
  width: 6px;
  flex-shrink: 0;
  cursor: col-resize;
  background: var(--border);
  position: relative;
  transition: background 0.15s ease;
}

.splitter:hover,
.splitter:active { background: var(--accent); }

.splitter-handle {
  position: absolute;
  top: 50%;
  left: 50%;
  transform: translate(-50%, -50%);
  width: 2px;
  height: 32px;
  background: var(--text-muted);
  border-radius: 1px;
  opacity: 0.5;
  pointer-events: none;
}

.splitter:hover .splitter-handle,
.splitter:active .splitter-handle { background: #ffffff; opacity: 0.8; }

.detail-pane {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  background: var(--bg-primary);
  overflow: hidden;
}

.empty-state {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--text-muted);
  font-size: 13px;
  padding: 24px;
  text-align: center;
  max-width: 650px;
  width: 100%;
}

.detail-content {
  flex: 1;
  overflow-y: auto;
  padding: 16px;
  max-width: 650px;
  width: 100%;
  box-sizing: border-box;
}

.kv-grid { display: grid; grid-template-columns: 100px 1fr; gap: 8px 12px; font-size: 13px; }
.kv-grid dt { color: var(--text-secondary); font-weight: normal; }
.kv-grid dd { color: var(--text-primary); word-break: break-all; }

.detail-actions { margin-top: 16px; display: flex; gap: 8px; flex-wrap: wrap; }

.thumb-grid {
  margin-top: 16px;
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 8px;
}

.thumb-cell {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 4px;
  background: var(--bg-tertiary);
  border: 1px solid var(--border);
  border-radius: 3px;
  padding: 6px;
  cursor: pointer;
  overflow: hidden;
}

.thumb-cell:hover { border-color: var(--accent); }

.thumb-img {
  width: 100%;
  height: 80px;
  object-fit: contain;
  display: block;
}

.thumb-name {
  font-size: 10px;
  color: var(--text-secondary);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 缩略图右键菜单 */
.ctx-menu {
  position: fixed;
  z-index: 2000;
  min-width: 180px;
  background: var(--bg-secondary);
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 4px;
  box-shadow: 0 6px 20px rgba(0, 0, 0, 0.4);
  display: flex;
  flex-direction: column;
}

.ctx-item {
  display: block;
  width: 100%;
  text-align: left;
  padding: 6px 10px;
  background: transparent;
  border: none;
  border-radius: 3px;
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}

.ctx-item:hover { background: var(--btn-hover-bg); }
.ctx-item.ctx-danger { color: #ff6b6b; }
.ctx-item.ctx-danger:hover { background: var(--danger); color: #ffffff; }

.ctx-sep {
  height: 1px;
  margin: 4px 6px;
  background: var(--border);
}

.ctx-info {
  padding: 4px 10px;
  font-size: 11px;
  color: var(--text-muted);
  user-select: text;
  white-space: nowrap;
}

.detail-actions .btn:disabled { opacity: 0.5; cursor: not-allowed; }

.btn-danger { background: var(--danger); color: #ffffff; border-color: var(--danger); }
.btn-danger:hover:not(:disabled) { background: var(--danger-hover); border-color: var(--danger-hover); color: #ffffff; }

.modal-overlay {
  position: fixed;
  top: 0;
  left: 0;
  right: 0;
  bottom: 0;
  background: rgba(0, 0, 0, 0.5);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1000;
}

.modal-dialog {
  background: var(--bg-secondary);
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 20px;
  min-width: 360px;
  max-width: 460px;
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3);
}

.modal-title { margin: 0 0 12px 0; font-size: 14px; font-weight: 600; color: var(--text-primary); }
.modal-message { margin: 0 0 16px 0; font-size: 13px; color: var(--text-secondary); line-height: 1.5; }
.modal-checkboxes { display: flex; flex-direction: column; gap: 10px; margin-bottom: 18px; }

.checkbox-label {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  color: var(--text-primary);
  cursor: pointer;
}

.checkbox-label input[type="checkbox"] { margin: 0; cursor: pointer; }
.modal-actions { display: flex; justify-content: flex-end; gap: 8px; }
</style>
