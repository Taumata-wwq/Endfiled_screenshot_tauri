import { defineStore } from 'pinia'
import { ref } from 'vue'
import { api } from '@/api'
import type { UpdateCheckResult } from '@/types'

export const useUpdateStore = defineStore('update', () => {
  const checking = ref(false)
  const downloading = ref(false)
  const result = ref<UpdateCheckResult | null>(null)
  const downloadedPath = ref('')
  const downloadedName = ref('')
  const downloadedVersion = ref('')
  const downloadSource = ref('')
  const error = ref('')
  const checked = ref(false)

  let pending: Promise<void> | null = null

  async function runCheck(silent: boolean): Promise<void> {
    checking.value = true
    error.value = ''
    try {
      const info = await api.checkUpdate()
      result.value = info
      checked.value = true
      if (!info.has_update) return
      if (!info.download_url || !info.asset_name) return
      if (downloadedVersion.value === info.latest_version && downloadedPath.value) return

      downloading.value = true
      try {
        const saved = await api.downloadUpdate(info.download_url, info.asset_name)
        downloadedPath.value = saved.path
        downloadedName.value = info.asset_name
        downloadedVersion.value = info.latest_version
        downloadSource.value = saved.source
      } catch (e) {
        error.value = e instanceof Error ? e.message : String(e)
      } finally {
        downloading.value = false
      }
    } catch (e) {
      checked.value = true
      if (!silent) error.value = e instanceof Error ? e.message : String(e)
    } finally {
      checking.value = false
    }
  }

  /** 检查更新；发现新版本时自动下载安装包。并发调用复用同一任务 */
  function checkAndDownload(silent = false): Promise<void> {
    if (pending) return pending
    const task = runCheck(silent).finally(() => {
      pending = null
    })
    pending = task
    return task
  }

  return {
    checking,
    downloading,
    result,
    downloadedPath,
    downloadedName,
    downloadedVersion,
    downloadSource,
    error,
    checked,
    checkAndDownload,
  }
})
