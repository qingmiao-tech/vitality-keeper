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

test('saving an unrelated setting cannot undo a choice or a background advance', async () => {
  let settings = { theme: 'dao', nextVideoPath: 'a.mp4' }
  const api = await loadConfigApi(async (cmd, payload) => {
    if (cmd === 'get_app_config') return { ...settings }
    settings = { ...settings, ...payload.config }
    return { ...settings }
  })
  await api.loadConfig()
  settings.nextVideoPath = 'b.mp4'
  const afterTheme = await api.saveConfig({ theme: 'light' })
  assert.equal(afterTheme.nextVideoPath, 'b.mp4')
  settings.nextVideoPath = 'c.mp4'
  await api.saveConfig({ strictMode: true })
  assert.equal(settings.nextVideoPath, 'c.mp4')
})

test('concurrent setting changes are saved in order without losing earlier changes', async () => {
  let settings = { strictMode: false, theme: 'dao' }
  const api = await loadConfigApi(async (command, payload) => {
    if (command === 'get_app_config') {
      return { ...settings }
    }

    assert.equal(command, 'update_app_config')
    if (payload.config.theme === 'light') {
      await new Promise((resolve) => setTimeout(resolve, 30))
    }
    settings = { ...settings, ...payload.config }
    return { ...settings }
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

test('a stale response cannot replace a newer queue event', async () => {
  const api = await loadConfigApi(async () => ({ revision: 1, nextVideoPath: 'old.mp4' }))
  const pending = api.loadConfig(true)
  api.acceptConfig({ revision: 2, nextVideoPath: 'new.mp4' })
  assert.equal((await pending).nextVideoPath, 'new.mp4')
  assert.equal(api.getCachedConfig().revision, 2)
})
