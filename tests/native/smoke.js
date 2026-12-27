(async function () {
  const {core, window: windows} = window.__TAURI__
  const checkpoint = (step, value = 0) => core.invoke('audit_checkpoint', {step, value})
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms))
  const until = async check => {
    for (let i = 0; i < 300; i++) {
      if (check()) return
      await wait(50)
    }
    throw Error('timeout')
  }
  if (windows.getCurrentWindow().label !== 'main') return
  let phase = 1
  try {
    await checkpoint('page-loaded')
    await until(() => document.getElementById('away-trigger').disabled === false)
    await checkpoint('dashboard-ready')
    phase = 2
    const snapshot = await core.invoke('get_video_library_snapshot')
    await checkpoint('video-count', snapshot.videos.length)
    if (!snapshot.videos.length) throw Error('Expected test file')
    phase = 3
    const video = document.createElement('video')
    video.muted = true
    video.preload = 'auto'
    video.src = core.convertFileSrc(snapshot.videos[0], 'vkmedia')
    document.body.appendChild(video)
    video.play().catch(() => {})
    await until(() => video.readyState >= 1 || video.error)
    if (video.error) throw Error('source')
    await checkpoint('metadata')
    phase = 4
    await until(() => video.currentTime > 0.1)
    await checkpoint('playing')
    video.currentTime = Math.min(video.duration / 2, 30)
    await until(() => video.readyState >= 2 && !video.seeking)
    video.pause()
    video.removeAttribute('src')
    video.load()
    phase = 5
    const chosen = snapshot.videos.at(-1)
    const manual = await core.invoke('set_next_video_path', {videoPath:chosen,queueRevision:snapshot.queueRevision})
    await core.invoke('update_app_config',{config:{theme: manual.theme === 'dao' ? 'light' : 'dao'}})
    if ((await core.invoke('get_app_config')).nextVideoPath !== chosen) throw Error('queue rollback')
    await checkpoint('queue-stable')
    await checkpoint('done')
  } catch { await checkpoint('failed', phase) }
})()
