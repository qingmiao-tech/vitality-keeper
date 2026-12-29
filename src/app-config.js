(() => {
  const SUPPORTED_LANGUAGES = ['zh-CN', 'en-US', 'ar']
  const DEFAULT_CONFIG = Object.freeze({
    revision: 0,
    queueRevision: 0,
    strictMode: false,
    fullscreen: true,
    fullscreenFitMode: 'cover',
    autostartEnabled: true,
    dndEnabled: false,
    naturalBreaksEnabled: true,
    workMinutes: 45,
    breakMinutes: 5,
    videoSource: '',
    breakStrategy: 'video',
    disabledVideos: [],
    customVideoOrder: [],
    nextVideoPath: '',
    theme: 'dao',
    language: 'zh-CN',
    copyStyle: 'balanced',
    resetCycleShortcut: 'control+alt+KeyQ',
    autoCheckUpdatesEnabled: true
  })

  let cachedConfig = null
  let saveQueue = Promise.resolve()

  function cloneConfig(value) {
    return JSON.parse(JSON.stringify(value))
  }

  function normalizeConfig(value = {}) {
    return {
      revision: Number(value.revision) || 0,
      queueRevision: Number(value.queueRevision) || 0,
      strictMode: value.strictMode === true,
      fullscreen: value.fullscreen !== false,
      fullscreenFitMode: value.fullscreenFitMode === 'contain' ? 'contain' : DEFAULT_CONFIG.fullscreenFitMode,
      autostartEnabled: value.autostartEnabled !== false,
      dndEnabled: value.dndEnabled === true,
      naturalBreaksEnabled: value.naturalBreaksEnabled !== false,
      workMinutes: Number.isFinite(Number(value.workMinutes)) ? Number(value.workMinutes) : DEFAULT_CONFIG.workMinutes,
      breakMinutes: Number.isFinite(Number(value.breakMinutes)) ? Number(value.breakMinutes) : DEFAULT_CONFIG.breakMinutes,
      videoSource: typeof value.videoSource === 'string' ? value.videoSource : DEFAULT_CONFIG.videoSource,
      breakStrategy: value.breakStrategy === 'fixed' ? 'fixed' : 'video',
      disabledVideos: Array.isArray(value.disabledVideos) ? [...value.disabledVideos] : [],
      customVideoOrder: Array.isArray(value.customVideoOrder) ? [...value.customVideoOrder] : [],
      nextVideoPath: typeof value.nextVideoPath === 'string' ? value.nextVideoPath : DEFAULT_CONFIG.nextVideoPath,
      theme: value.theme === 'light' ? 'light' : 'dao',
      language: SUPPORTED_LANGUAGES.includes(value.language) ? value.language : DEFAULT_CONFIG.language,
      copyStyle: value.copyStyle === 'tao' ? 'tao' : DEFAULT_CONFIG.copyStyle,
      resetCycleShortcut: typeof value.resetCycleShortcut === 'string' && value.resetCycleShortcut.trim()
        ? value.resetCycleShortcut.trim()
        : DEFAULT_CONFIG.resetCycleShortcut,
      autoCheckUpdatesEnabled: value.autoCheckUpdatesEnabled !== false
    }
  }

  async function loadConfig(forceReload = false) {
    if (!forceReload && cachedConfig) {
      return cloneConfig(cachedConfig)
    }

    const loaded = await window.__TAURI__.core.invoke('get_app_config')
    return acceptConfig(loaded)
  }

  function acceptConfig(config) {
    if (!cachedConfig || (config.revision ?? 0) >= cachedConfig.revision) {
      cachedConfig = normalizeConfig(config)
    }
    return cloneConfig(cachedConfig)
  }

  function write(command, payload) {
    const operation = saveQueue.then(async () => {
      const saved = await window.__TAURI__.core.invoke(command, payload)
      return saved === null ? null : acceptConfig(saved)
    })
    saveQueue = operation.catch(() => undefined)
    return operation
  }

  function saveConfig(patch = {}, queueRevision) {
    return write('update_app_config', { config: cloneConfig(patch), queueRevision })
  }

  function chooseNext(videoPath, queueRevision) {
    return write('set_next_video_path', { videoPath, queueRevision })
  }

  function getCachedConfig() {
    return cachedConfig ? cloneConfig(cachedConfig) : cloneConfig(DEFAULT_CONFIG)
  }

  window.vitalityConfig = {
    defaults: cloneConfig(DEFAULT_CONFIG),
    loadConfig,
    saveConfig,
    chooseNext,
    selectSource: directory => write('select_video_source', { directory }),
    acceptConfig,
    getCachedConfig
  }
})()
