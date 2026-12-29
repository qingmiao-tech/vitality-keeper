(async function () {
  const {core, window: windows} = window.__TAURI__
  const checkpoint = (step, value = 0) => core.invoke('audit_checkpoint', {step, value})
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms))
  const until = async check => {
    for (let i = 0; i < 300; i++) {
      if (await check()) return
      await wait(50)
    }
    throw Error('timeout')
  }
  const label = windows.getCurrentWindow().label
  if (label !== 'main') {
    const serial = Number(label.split('_').at(-1))
    await checkpoint('listening',serial)
    const video = document.querySelector('video')
    // The control test checks audio ownership without making any sound.
    video.volume = 0
    if (window.vkRefuseOnce) {
      // A session can exist before its windows do. Only this page knows that
      // its first play was refused and the actual recovery button is usable.
      const button = document.getElementById('audio-recover-overlay')
      const recoverOnce = () => {
        if (button.hidden || button.disabled || window.vkProbe.plays !== 1) return
        observer.disconnect()
        void checkpoint('retry-click',serial)
        button.click()
      }
      const observer = new MutationObserver(recoverOnce)
      observer.observe(button,{attributes:true,attributeFilter:['hidden','disabled']})
      recoverOnce()
    }
    window.vitalityQAProbe = (sequence,expected) => core.invoke('audit_sample', {sample:{
      correct:window.vkProbe.source === core.convertFileSrc(expected,'vkmedia'),
      plays:window.vkProbe.plays, sourceSets:window.vkProbe.sourceSets,
      sequence, paused:video.paused, muted:video.muted, silent:video.volume === 0,
      fullscreen:document.querySelector('.media-vessel').classList.contains('fullscreen'),
      position:video.currentTime, at:performance.timeOrigin + performance.now(),
      ready:video.readyState >= 2 && !video.seeking
    }})
    // Capture the player state at rare transitions without logging URLs or pixels.
    const measure = observation => {
      const ranges = video.buffered
      const quality = video.getVideoPlaybackQuality?.()
      let through = 0
      for (let i=0;i<ranges.length;i++) {
        if (ranges.start(i)<=video.currentTime+0.05 && ranges.end(i)>=video.currentTime) through=ranges.end(i)
      }
      const sample = { observation, hidden:document.hidden, paused:video.paused, seeking:video.seeking,
        ready:video.readyState, network:video.networkState, error:video.error?.code || 0,
        position:Math.round(video.currentTime*1000), through:Math.round(through*1000),
        frames:quality?.totalVideoFrames, dropped:quality?.droppedVideoFrames }
      void core.invoke('audit_sample',{sample})
    }
    document.addEventListener('visibilitychange',()=>measure('visibility'))
    video.addEventListener('loadedmetadata', () => checkpoint('metadata',serial), { once:true })
    for (const name of ['loadstart','error','stalled','waiting','seeked','playing','ended','pause']) {
      video.addEventListener(name,()=>{
        if (video.currentSrc) {
          void checkpoint('video-'+name,Math.round(video.currentTime*1000))
          measure(name)
        }
      })
    }
    video.addEventListener('playing', () => checkpoint('playing',serial), { once:true })
    if (video.requestVideoFrameCallback) video.requestVideoFrameCallback(() => checkpoint('frame',serial))
    {
      const panel = document.querySelector('.completion-panel')
      new MutationObserver(async () => {
        if (!panel.classList.contains('active')) return
        const position = video.currentTime
        await checkpoint('panel',serial)
        await wait(1000)
        if (!video.paused || !video.muted || video.currentTime !== position) await checkpoint('failed',12)
        else await checkpoint('stopped',serial)
      }).observe(panel,{attributes:true,attributeFilter:['class']})
    }
    const controls = new MutationObserver(events => {
      for (const {target} of events) {
        const name = target.dataset.icon
        if (name) void checkpoint('icon-' + name.replace(/[0-9]/g, ''),serial)
      }
    })
    for (const button of document.querySelectorAll('.island-btn')) {
      controls.observe(button,{attributes:true,attributeFilter:['data-icon']})
    }
    return
  }
  const scene = (action='status', sequence) => core.invoke('audit_scene',{action,sequence})
  const expect = (value) => { if (!value) throw Error('test assertion') }
  const status = async check => until(async () => check(await scene()))
  const close = async (action='close') => {
    await scene(action)
    await status(s => !s.media && !s.windows)
    await checkpoint('closed')
  }
  const start = async (expected) => {
    await checkpoint('intent')
    await core.invoke('start_break_now_command')
    await status(s => s.windows > 0 && s.media?.expectedScreens === s.media?.readyScreens)
    const {media,windows} = await scene()
    expect(windows === media.expectedScreens && media.muted && media.leader)
    if (expected) expect(expected === media.videoPath)
    await checkpoint('ready',windows)
    return media
  }
  let phase = 1
  try {
    await checkpoint('page-loaded')
    await until(() => document.getElementById('away-trigger').disabled === false)
    await checkpoint('dashboard-ready')
    phase = 2
    const snapshot = await core.invoke('get_video_library_snapshot')
    await checkpoint('video-count', snapshot.videos.length)
    if (!snapshot.videos.length) throw Error('Expected test file')
    const mode = (await scene()).mode
    if (mode === 'complete') {
      for (let i = 0; i < snapshot.playableVideos.length; i++) {
        const predicted = (await core.invoke('get_video_library_snapshot')).nextVideoPath
        const media = await start(predicted)
        phase = 11
        expect(media.breakStrategy === 'video' && media.videoDuration > 0)
        const duration = Math.round(media.videoDuration * 1000)
        await checkpoint('duration-ms',duration)
        const started = performance.now()
        let last = 0
        let lastSample = started
        let heartbeat = started
        while (true) {
          await wait(1000)
          const { media: current, windows } = await scene()
          phase = 21
          expect(current?.sessionId === media.sessionId)
          phase = 22
          expect(current.videoPath === predicted && current.breakStrategy === 'video')
          phase = 23
          expect(current.readyScreens === media.expectedScreens && windows === media.expectedScreens)
          phase = 24
          expect(current.muted && current.currentTime >= last)
          if (current.completed) {
            phase = 25
            expect(current.paused && Math.abs(current.currentTime - media.videoDuration) < 0.3)
            expect(performance.now()-started >= duration-2000)
            await checkpoint('completed-ms',Math.round(current.currentTime*1000))
            break
          }
          if (current.currentTime > last) lastSample = performance.now()
          last = current.currentTime
          phase = 26
          expect(performance.now()-lastSample < 20000 && performance.now()-started < duration+90000)
          if (performance.now()-heartbeat >= 30000) {
            await checkpoint('position-ms',Math.round(last*1000))
            heartbeat=performance.now()
          }
        }
        phase = 27
        await wait(1200)
        await close('finish')
        await checkpoint('cycle',i+1)
      }
      expect(snapshot.playableVideos.length > 0)
      await checkpoint('done')
      return
    }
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
    phase = 6
    if (['single','double','repeat','refused'].includes(mode)) {
      phase = 31
      const expected = mode === 'single' ? 1 : 2
      const readings=new Map()
      let sequence=0
      const stop=await window.__TAURI__.event.listen('audit-sample',({payload})=>{
        if(payload.sample.sequence===sequence) readings.set(payload.label,payload.sample)
      })
      const button=document.getElementById('btn-start-break-now')
      await checkpoint('intent')
      button.click()
      expect(button.disabled && button.getAttribute('aria-busy')==='true')
      await checkpoint('clicked')
      if(mode==='repeat') {
        phase = 32
        await wait(260)
        expect(button.disabled)
        button.click()
      }
      phase = 33
      await status(s=>s.windows===expected && s.media?.expectedScreens===expected &&
        s.media.readyScreens===expected && !button.disabled)
      phase = 34
      const {media,windows}=await scene()
      expect(windows===expected && media.videoPath===chosen && media.leader && !media.paused)
      await checkpoint('ready',windows)
      phase = 35
      const sample=async()=>{
        readings.clear()
        await scene('sample',++sequence)
        await until(()=>readings.size===expected)
      }
      await sample()
      const initial=new Map(readings)
      phase = 36
      await until(async()=>{
        await wait(50)
        await sample()
        return [...readings].every(([label,r])=>r.ready && !r.paused && r.position>initial.get(label)?.position)
      })
      const data=[...readings.values()]
      await checkpoint('source-sets',data.reduce((n,r)=>n+r.sourceSets,0))
      await checkpoint('play-calls',data.reduce((n,r)=>n+r.plays,0))
      phase = 37
      expect(data.every(r=>r.correct && r.silent) && data.filter(r=>!r.muted).length<=1)
      phase = 38
      expect(data.every(r=>r.sourceSets===1 && r.plays===(mode==='refused'?2:1)))
      phase = 39
      const fresh=await core.invoke('get_video_library_snapshot')
      expect(fresh.nextVideoPath===snapshot.playableVideos[0])
      await checkpoint('correct-screens',windows)
      stop()
      phase = 40
      await close()
      await checkpoint('done')
      return
    }
    if (mode === 'launch-failure' || mode === 'reset-during-open') {
      const opening = core.invoke('start_break_now_command').then(() => true, () => false)
      if (mode === 'reset-during-open') {
        await status(s => s.media)
        await core.invoke('reset_break_cycle')
      }
      const result = await opening
      if (mode === 'launch-failure') expect(!result)
      await status(s => !s.media && !s.windows)
      expect((await core.invoke('get_app_config')).nextVideoPath === chosen)
      await checkpoint('abort-clean')
    }
    const first = await start(chosen)
    if (mode === 'cursor-delay') {
      expect(snapshot.playableVideos.length > 1)
      const selected = snapshot.playableVideos.indexOf(chosen)
      const next = index => snapshot.playableVideos[(selected+index)%snapshot.playableVideos.length]
      await close()
      await start(next(1))
      await close()
      expect((await core.invoke('get_video_library_snapshot')).nextVideoPath === next(2))
      await checkpoint('advanced-in-order')
      await checkpoint('done')
      return
    }
    phase = 7
    await status(s => s.media.currentTime > 0.1)
    if (mode === 'controls') {
      const samples = new Map()
      let seq = 0
      const unlisten = await window.__TAURI__.event.listen('audit-sample',({payload}) => {
        if (payload.sample.sequence === seq) samples.set(payload.label,payload.sample)
      })
      const sample = async () => {
        samples.clear()
        const signal = ++seq
        await scene('sample',signal)
        const limit = performance.now()+3000
        while (samples.size < first.expectedScreens && performance.now()<limit) await wait(5)
        expect(samples.size === first.expectedScreens)
        const data = [...samples.values()]
        expect(data.every(v => v.silent))
        return data
      }
      let elapsed = 0
      for (let i=0;i<100;i++) {
        await wait(200)
        const data = await sample()
        expect(data.every(v => v.ready && !v.paused && v.muted))
        const offsets = data.map(v => v.at-v.position*1000)
        await checkpoint('drift-ms',Math.round(Math.max(...offsets)-Math.min(...offsets)))
      }
      for (let i=0;i<20;i++) {
        for (const [command,property,value] of [['pause','paused',true],['resume','paused',false],['mute','muted',false],
          ['mute','muted',true],['fullscreen','fullscreen',false],['fullscreen','fullscreen',true]]) {
          const started=performance.now()
          await scene(command)
          while (true) {
            const data=await sample()
            elapsed=performance.now()-started
            const unmuted=data.filter(v=>!v.muted).length
            expect(unmuted<=1)
            const applied=property==='muted' ? unmuted===Number(!value) : data.every(v=>v[property]===value)
            if (applied) break
            expect(elapsed<3000)
          }
          await checkpoint('control-ms',Math.round(elapsed))
          await wait(40)
        }
      }
      unlisten()
      await close()
      await checkpoint('done')
      return
    }
    await scene('pause')
    await status(s => s.media.paused)
    const anchor = (await scene()).media.anchorRevision
    await scene('fullscreen')
    await status(s => !s.media.fullscreen)
    expect((await scene()).media.anchorRevision === anchor)
    await scene('resume')
    await status(s => !s.media.paused)
    await checkpoint('controls')
    phase = 8
    if (mode === 'fixed') {
      expect(first.breakStrategy === 'fixed')
      for (let i = 0; i < 80 && !(await scene()).media.completed; i++) await wait(1000)
      const result = (await scene()).media
      expect(result.completed && result.paused && !result.fixedRemainingMs)
      await wait(1200)
      await close('finish')
      await checkpoint('done')
      return
    }
    if (first.expectedScreens > 1) {
      await scene('detach')
      await status(s => s.media.leader && s.media.leader !== first.leader && s.media.readyScreens === first.expectedScreens)
      await checkpoint('handover')
    }
    phase = 9
    await close('postpone')
    expect((await core.invoke('get_video_library_snapshot')).nextVideoPath === chosen)
    await checkpoint('replay-preview')
    await start(chosen)
    await close()
    await checkpoint('postponed-once')
    phase = 10
    if (snapshot.videos.length > 1) expect((await core.invoke('get_app_config')).nextVideoPath !== chosen)
    const cycles = mode === 'cycles' ? 100 : mode === 'files' ? snapshot.playableVideos.length : 0
    for (let i = 0; i < cycles; i++) {
      const predicted = (await core.invoke('get_video_library_snapshot')).nextVideoPath
      await start(predicted)
      await close()
      await checkpoint('cycle',i+1)
    }
    await checkpoint('done')
  } catch { await checkpoint('failed', phase) }
})()
