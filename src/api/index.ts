/** Tauri Command 调用封装 */
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type {
  RegionConfig,
  ScrollMode,
  CaptureSession,
  CaptureProgress,
  CaptureLog,
  CaptureStatusEvent,
  PreviewReadyEvent,
  CaptureLiveEvent,
  CropBox,
  AllCountsResult,
  FileInfo,
  UpdateCheckResult,
  UpdateDownloadResult,
  GameWindowStatus,
} from '@/types'

export async function listRegions(): Promise<RegionConfig[]> {
  return invoke<RegionConfig[]>('list_regions')
}

export async function upsertRegion(config: RegionConfig): Promise<void> {
  return invoke<void>('upsert_region', { config })
}

export async function deleteRegion(
  name: string,
  aspectRatio: string,
  scrollMode: string,
): Promise<void> {
  return invoke<void>('delete_region', { name, aspectRatio, scrollMode })
}

export async function listScrollModes(): Promise<ScrollMode[]> {
  return invoke<ScrollMode[]>('list_scroll_modes')
}

export async function deriveAllCounts(
  clientW: number,
  clientH: number,
  targetW: number,
  targetH: number,
  overlapMin?: number,
  captureRegionX?: number,
  captureRegionY?: number,
): Promise<AllCountsResult | null> {
  return invoke<AllCountsResult | null>('derive_all_counts', {
    clientW,
    clientH,
    targetW,
    targetH,
    overlapMin: overlapMin ?? 0.0,
    captureRegionX,
    captureRegionY,
  })
}

/** 按当前游戏窗口有效 16:9 视口推导 0-8 次参数（用于界面显示与实际执行一致） */
export async function deriveEffectiveCounts(
  targetW: number,
  targetH: number,
  overlapMin?: number,
  captureRegionX?: number,
  captureRegionY?: number,
): Promise<AllCountsResult | null> {
  return invoke<AllCountsResult | null>('derive_effective_counts', {
    targetW,
    targetH,
    overlapMin: overlapMin ?? 0.0,
    captureRegionX,
    captureRegionY,
  })
}

export async function deriveRegionFromTarget(
  regionName: string,
  aspectRatio: string,
  scrollMode: string,
): Promise<RegionConfig | null> {
  return invoke<RegionConfig | null>('derive_region_from_target', {
    regionName,
    aspectRatio,
    scrollMode,
  })
}

export async function setSetting(key: string, value: string): Promise<void> {
  return invoke<void>('set_setting', { key, value })
}

export async function getAllSettings(): Promise<Record<string, string>> {
  return invoke<Record<string, string>>('get_all_settings')
}

export async function resetData(includeHistory: boolean): Promise<void> {
  return invoke<void>('reset_data', { includeHistory })
}

export async function listSessions(): Promise<CaptureSession[]> {
  return invoke<CaptureSession[]>('list_sessions')
}

export async function deleteSession(
  sessionId: number,
  deleteOriginal: boolean,
  deleteScreenshot: boolean,
): Promise<void> {
  return invoke<void>('delete_session', {
    sessionId,
    deleteOriginal,
    deleteScreenshot,
  })
}

/** 删除历史记录中的单张截图（同时删除其缩略图） */
export async function deleteScreenshot(
  sessionId: number,
  screenshotPath: string,
): Promise<void> {
  return invoke<void>('delete_screenshot', {
    sessionId,
    screenshotPath,
  })
}

/** 获取图片文件的字节大小与像素尺寸 */
export async function getFileInfo(path: string): Promise<FileInfo> {
  return invoke<FileInfo>('get_file_info', { path })
}

/** 将文本写入系统剪贴板 */
export async function copyTextToClipboard(text: string): Promise<void> {
  return invoke<void>('copy_text_to_clipboard', { text })
}

/** 将图片文件内容写入系统剪贴板（位图） */
export async function copyImageToClipboard(path: string): Promise<void> {
  return invoke<void>('copy_image_to_clipboard', { path })
}

export async function startCapture(
  region: string,
  scrollMode: string,
  rows?: number,
  cols?: number,
): Promise<number> {
  // Rust 返回 session_id（i64），前端用于 export_image 回写
  return invoke<number>('start_capture', {
    regionName: region,
    scrollMode,
    rows,
    cols,
  })
}

export async function stopCapture(): Promise<void> {
  return invoke<void>('stop_capture')
}

/** 拉取预览图 PNG 字节流。返回 byteLength === 0 表示暂无预览 */
export async function getPreviewImage(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>('get_preview_image')
}

/** 拉取预览图磁盘路径（拼接后已保存到磁盘，导出时直接传路径避免大数据传输） */
export async function getPreviewPath(): Promise<string> {
  return invoke<string>('get_preview_path')
}

/** 设置预览图磁盘路径（用于从历史记录加载原图重新编辑） */
export async function setPreviewPath(path: string): Promise<void> {
  return invoke<void>('set_preview_path', { path })
}

/** 导出图像（传 sourcePath 路径而非 data 字节流） */
export async function exportImage(
  sourcePath: string,
  crop: CropBox | null,
  format: string,
  quality: number,
  outputPath: string,
  sessionId?: number | null,
  cropBoxJson?: string | null,
): Promise<string> {
  return invoke<string>('export_image', {
    sourcePath,
    crop,
    format,
    quality,
    outputPath,
    sessionId,
    cropBoxJson,
  })
}

export async function onCaptureProgress(cb: (e: CaptureProgress) => void): Promise<UnlistenFn> {
  return listen<CaptureProgress>('capture:progress', (event) => cb(event.payload))
}

export async function onCaptureLog(cb: (e: CaptureLog) => void): Promise<UnlistenFn> {
  return listen<CaptureLog>('capture:log', (event) => cb(event.payload))
}

export async function onCaptureStatus(cb: (e: CaptureStatusEvent) => void): Promise<UnlistenFn> {
  return listen<CaptureStatusEvent>('capture:status', (event) => cb(event.payload))
}

/** 预览就绪事件（携带完整原图磁盘路径；null 表示保存失败需回退字节流） */
export async function onCapturePreviewReady(cb: (payload: PreviewReadyEvent) => void): Promise<UnlistenFn> {
  return listen<PreviewReadyEvent>('capture:preview-ready', (event) => cb(event.payload))
}

/** 图像处理事件（截图完成后开始拼接/编码时通知前端显示加载指示器） */
export async function onCaptureProcessing(cb: (count: number) => void): Promise<UnlistenFn> {
  return listen<number>('capture:processing', (event) => cb(event.payload))
}

/** 实时拼接预览事件（合并线程节流推送，约 600ms 一帧） */
export async function onCaptureLive(cb: (payload: CaptureLiveEvent) => void): Promise<UnlistenFn> {
  return listen<CaptureLiveEvent>('capture:live', (event) => cb(event.payload))
}

/** 检查 GitHub 最新版本 */
export async function checkUpdate(): Promise<UpdateCheckResult> {
  return invoke<UpdateCheckResult>('check_update')
}

/** 下载新版本安装包（后端依次尝试 GitHub 与镜像源） */
export async function downloadUpdate(
  url: string,
  fileName: string,
): Promise<UpdateDownloadResult> {
  return invoke<UpdateDownloadResult>('download_update', { url, fileName })
}

/** 获取当前检测到的游戏窗口信息（含本地客户端与浏览器云游戏） */
export async function getGameWindowStatus(): Promise<GameWindowStatus> {
  return invoke<GameWindowStatus>('get_game_window_status')
}

export const api = {
  listRegions,
  upsertRegion,
  deleteRegion,
  listScrollModes,
  deriveAllCounts,
  deriveEffectiveCounts,
  deriveRegionFromTarget,
  setSetting,
  getAllSettings,
  resetData,
  listSessions,
  deleteSession,
  deleteScreenshot,
  getFileInfo,
  copyTextToClipboard,
  copyImageToClipboard,
  startCapture,
  stopCapture,
  getPreviewImage,
  getPreviewPath,
  setPreviewPath,
  exportImage,
  checkUpdate,
  downloadUpdate,
  getGameWindowStatus,
}
