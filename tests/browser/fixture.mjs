import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import { pathToFileURL } from 'node:url'

const require = createRequire(import.meta.url)
const { chromium } = require(process.env.VK_PLAYWRIGHT || 'playwright')

export async function launch() {
  return chromium.launch({
    channel: process.env.VK_BROWSER_CHANNEL || undefined,
    headless: true,
    args: ['--mute-audio', '--disable-background-networking', '--no-first-run', '--disable-component-update']
  })
}

export function appPage(file) {
  const root = process.env.VK_SOURCE || fileURLToPath(new URL('../../src', import.meta.url))
  return pathToFileURL(path.resolve(root, file)).href
}

export async function openDashboard(browser, { count = 7, language = 'zh-CN', width = 1024, height = 720 } = {}) {
  const page = await browser.newPage({ viewport: { width, height } })
  page.setDefaultTimeout(4500)
  await page.addInitScript(({ count, language }) => {
    const files = Array.from({length: count}, (_, i) => 'exercise-' + (i + 1) + '.mp4')
    const app = { language, autoCheckUpdatesEnabled: false, autostartEnabled: false, revision: 0, queueRevision: 0,
      videoSource: 'videos', nextVideoPath: files[0], disabledVideos: [], customVideoOrder: files }
    const api = window.fixture = { app, calls: {}, handlers: {}, failures: [], delay: 0 }
    addEventListener('error', event => api.failures.push(String(event.message)))
    addEventListener('unhandledrejection', event => api.failures.push(String(event.reason)))
    const emit = (name, payload) => api.handlers[name]?.({payload})
    const save = patch => {
      const queue = ['nextVideoPath', 'disabledVideos', 'customVideoOrder'].some(key => key in patch)
      Object.assign(app, patch)
      app.revision++
      if (queue) {
        app.queueRevision++
        const playable = app.customVideoOrder.filter(f => !app.disabledVideos.includes(f))
        if (!playable.includes(app.nextVideoPath)) app.nextVideoPath = playable[0] || ''
        emit('queue-changed', { revision: app.revision, queueRevision: app.queueRevision, nextVideoPath: app.nextVideoPath,
          libraryChanged: !('nextVideoPath' in patch) || 'customVideoOrder' in patch })
      }
      return structuredClone(app)
    }
    api.save = save
    window.__TAURI__ = {
      window: { getCurrentWindow: () => ({ label: 'main' }) },
      event: { listen: async (key, callback) => { api.handlers[key] = callback; return () => delete api.handlers[key] } },
      core: { convertFileSrc: () => 'data:video/mp4;base64,AA==', invoke: async (cmd, args) => {
        api.calls[cmd] = (api.calls[cmd] || 0) + 1
        if (api.reject === cmd) throw new Error('simulated failure')
        switch (cmd) {
          case 'get_app_config': return structuredClone(app)
          case 'get_timer_status': return { remaining: 2700, quietHours: {enabled:false,start:1320,end:480}, quietActive:false,awaySeconds:0 }
          case 'get_runtime_info': return {version:'0.2.6', dndSupported:true, idleSupported:true}
          case 'get_autostart_enabled': return false
          case 'get_video_count': return files.length
          case 'get_video_library_snapshot': {
            const playable = app.customVideoOrder.filter(p => !app.disabledVideos.includes(p))
            return { source:app.videoSource, queueRevision:app.queueRevision, videos:app.customVideoOrder.slice(),
              nextVideoPath:app.nextVideoPath, playableVideos:playable, files:files.map(() => ({size:100,modifiedMs:10})),
              issue:playable.length ? null : 'allDisabled' }
          }
          case 'set_next_video_path': return save({nextVideoPath:args.videoPath})
          case 'update_app_config': return save(args.config)
          case 'start_break_now_command': return new Promise(resolve => setTimeout(resolve, api.delay))
          case 'control_window': case 'reset_break_cycle': return null
          default: throw new Error('Unhandled command ' + cmd)
        }
      } }
    }
  }, {count,language})
  await page.goto(appPage('dashboard.html'))
  await page.waitForFunction(() => window.fixture.calls.get_video_count > 0)
  return page
}
