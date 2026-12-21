import { defineStore } from 'pinia'
import { ref } from 'vue'
import { api } from '@/api'
import type { GameWindowStatus } from '@/types'

/** 当前检测到的游戏窗口连接状态（本地客户端或浏览器云游戏） */
export const useGameWindowStore = defineStore('gameWindow', () => {
  const status = ref<GameWindowStatus | null>(null)
  let timer: number | undefined

  async function refresh() {
    try {
      status.value = await api.getGameWindowStatus()
    } catch (e) {
      console.warn('[GameWindow] 获取游戏窗口状态失败:', e)
    }
  }

  function start() {
    if (timer !== undefined) return
    void refresh()
    timer = window.setInterval(() => {
      void refresh()
    }, 2000)
  }

  function stop() {
    if (timer !== undefined) {
      window.clearInterval(timer)
      timer = undefined
    }
  }

  return { status, refresh, start, stop }
})
