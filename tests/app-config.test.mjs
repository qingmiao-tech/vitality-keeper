import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import test from 'node:test'
import vm from 'node:vm'

async function loadConfigApi(invoke) {
  const source = await fs.readFile(new URL('../src/app-config.js', import.meta.url), 'utf8')
  const window = {
    __TAURI__: {
      core: { invoke }
    }
  }

  vm.runInNewContext(source, { window, JSON, Number, Object, Array })
  return window.vitalityConfig
}

test('loading config preserves the manually selected next video', async () => {
  const api = await loadConfigApi(async (command) => {
    assert.equal(command, 'get_app_config')
    return {
      nextVideoPath: 'D:\\videos\\next.mp4'
    }
  })

  const config = await api.loadConfig()

  assert.equal(config.nextVideoPath, 'D:\\videos\\next.mp4')
})

test('concurrent setting changes are saved in order without losing earlier changes', async () => {
  const api = await loadConfigApi(async (command, payload) => {
    if (command === 'get_app_config') {
      return { strictMode: false, theme: 'dao' }
    }

    assert.equal(command, 'update_app_config')
    if (payload.config.theme === 'light') {
      await new Promise((resolve) => setTimeout(resolve, 30))
    }
    return payload.config
  })

  await api.loadConfig()
  await Promise.all([
    api.saveConfig({ theme: 'light' }),
    api.saveConfig({ strictMode: true })
  ])

  const config = api.getCachedConfig()
  assert.equal(config.theme, 'light')
  assert.equal(config.strictMode, true)
})
