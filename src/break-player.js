(() => {
  const { invoke, convertFileSrc } = window.__TAURI__.core
  const { listen } = window.__TAURI__.event
  const { accepts, timeline, correction, sampleClock } = window.vitalityPlayback
  const localSample = sampleClock()
  const label = window.__TAURI__.window.getCurrentWindow().label
  const byId = id => document.getElementById(id)
  const video = byId('meditation-video')
  const vessel = document.querySelector('.media-vessel')
  const overlay = document.querySelector('.ritual-overlay')
  const island = document.querySelector('.dynamic-island')
  const completion = document.querySelector('.completion-panel')
  const fill = document.querySelector('.progress-fill')
  const time = byId('countdown-value')
  const status = document.querySelector('.status-text')
  const placeholder = byId('video-placeholder')
  const recover = byId('audio-recover-overlay')
  const muteButton = byId('btn-toggle-mute')
  const playButton = byId('btn-toggle-play')
  const fullButton = byId('btn-toggle-fullscreen')
  const postpone = byId('btn-postpone')
  const finish = byId('finish-btn')
  const i18n = window.vitalityI18n
  let config = { language: 'zh-CN', copyStyle:'balanced' }
  const t = key => i18n.t(key, config.language, {}, config.copyStyle)
  let state
  let sampled = 0
  let reported = 0
  let ready = false
  let presented = false
  let loading = false
  let lastPosition = 0
  let lastProgress = 0
  let progressPending = false
  let alignmentPending = false
  let resumeTried = false
  let restoreAt = null
  let recovering = false
  let blockedAudio = false
  let unavailable = false
  let buffered = false
  let interval
  let watch
  let frameCallback
  let blurTimer
  let retryEnd
  let deadlineReached = false
  let lastTransform
  let localLoop = 0
  let sequence = 0
  let activePlay = null
  let closing = false
  let unlisten
  const isLeader = () => state?.leader === label
  const finiteDuration = () => Number.isFinite(video.duration) ? video.duration : 0
  const elapsed = () => Math.max(0, performance.now() - sampled)

  function text(node, value) {
    if (node.textContent !== value) node.textContent = value
  }

  function clock(seconds) {
    if (seconds == null) return '--:--'
    const parts = [Math.floor(seconds / 60) % 60, seconds % 60]
    if (seconds >= 3600) parts.unshift(Math.floor(seconds / 3600))
    return parts.map(n => String(n).padStart(2, '0')).join(':')
  }

  function icon(button, name, key, pressed) {
    if (button.dataset.icon === name) return
    button.dataset.icon = name
    button.title = t(key)
    button.setAttribute('aria-label', button.title)
    button.setAttribute('aria-pressed', String(pressed))
    const el = document.createElement('i')
    el.dataset.lucide = name
    button.replaceChildren(el)
    window.vitalityIcons.createIcons({root:button})
  }

  function describe() {
    if (!state) return
    let key = 'break.status'
    if (state.completed) key = 'break.completion'
    else if (unavailable) key = 'break.waitScreen'
    else if (buffered) key = 'break.buffering'
    else if (state.paused) key = state.breakStrategy === 'fixed' ? 'break.fixedPaused' : 'break.paused'
    else if (state.videoPath && !ready) key = 'break.loading'
    else if (video.ended && state.breakStrategy === 'video') key = 'break.pendingEnd'
    else if (state.readyScreens < state.expectedScreens) key = 'break.degraded'
    text(status, t(key))
    recover.hidden = state.completed || !state.videoPath || !(recovering || blockedAudio || unavailable)
    text(recover.querySelector('span'), t(unavailable ? 'break.retryPlayback' : recovering ? 'break.recover' : 'break.audio'))
  }

  function renderTime() {
    if (!state) return
    if (restoreAt != null && !state.completed && state.breakStrategy === 'video') return
    const frame = timeline(state, video, elapsed())
    text(time, clock(frame.seconds))
    const transform = 'scaleX(' + frame.fraction.toFixed(5) + ')'
    if (lastTransform !== transform) {
      lastTransform = transform
      fill.style.transform = transform
    }
    if (!frame.complete && state.breakStrategy === 'fixed' && frame.seconds === 0) {
      deadlineReached = true
      video.muted = true
      video.pause()
      if (!retryEnd) {
        retryEnd = setTimeout(() => { retryEnd = null; renderTime() }, 500)
        void send({kind:'checkDeadline'})
      }
    }
  }

  function stopTimers() {
    clearTimeout(watch)
    clearTimeout(retryEnd)
    retryEnd = null
    clearInterval(interval)
    interval = null
    if (frameCallback != null) video.cancelVideoFrameCallback?.(frameCallback)
    frameCallback = null
  }

  function release() {
    alignmentPending = false
    restoreAt = null
    sequence++
    stopTimers()
    video.muted = true
    video.pause()
    video.removeAttribute('src')
    video.load()
    loading = false
  }

  async function send(action) {
    if (!state || closing || state.completed) return
    const heartbeat = action.kind === 'progress'
    if (heartbeat && (progressPending || action.loopIndex < state.loopIndex)) return
    if (heartbeat) progressPending = true
    try {
      const result = await invoke('apply_break_media_intent_command', {
        request: { sessionId: state.sessionId, action }
      })
      // A delayed sample can be rejected without a revision bump. Rebase the
      // clock from that command reply only, never from a replayed UI event.
      if (heartbeat && !closing && !state.completed && result?.sessionId === state.sessionId &&
          result.revision === state.revision && result.sampledAtMs > state.sampledAtMs) {
        sampled = localSample(result.sampledAtMs, performance.now())
        state = {...state, sampledAtMs:result.sampledAtMs, fixedRemainingMs:result.fixedRemainingMs}
      } else apply(result)
      return result
    } catch (error) {
      if (!closing && String(error) !== 'break.expired') text(status, t('system.taskFailed'))
    } finally {
      if (heartbeat) progressPending = false
    }
  }

  function watchLoad(reason, ms = 8000) {
    clearTimeout(watch)
    watch = setTimeout(() => {
      if (state?.paused || state?.completed || !state?.videoPath || closing) return
      if (reason === 'stall') {
        if (deadlineReached) return
        if (video.ended && state.breakStrategy === 'video') { reportEnded(); return }
        // WebView2 can throttle timeupdate while the media clock still advances.
        if (video.currentTime !== lastPosition) progress()
        const idle = performance.now() - lastProgress
        const remaining = 12000 - idle
        if (remaining > 1) {
          if (!resumeTried && !recovering && (buffered || video.paused)) {
            if (idle < 3000) { watchLoad('stall', 3000 - idle); return }
            resumeTried = true
            // Recover a waiting pipeline at precisely its last position. Never
            // change the source, advance the queue, or extend the stall deadline.
            if (!video.seeking && !video.ended && video.readyState >= 1) {
              try { video.currentTime = video.currentTime } catch { /* Keep the original timeout. */ }
            }
            if (video.paused) void play()
            watchLoad('stall', Math.min(3000,remaining))
            return
          }
          if (resumeTried && restoreAt == null && !recovering && idle >= 6000 && !video.ended) {
            // A seek alone may leave the demuxer blocked. Re-open the same
            // element once, muted, at its last good position. Ignore reset-to-0
            // events and retain the original 12 s deadline and session identity.
            restoreAt = lastPosition
            sequence++
            video.muted = true
            video.load()
            try { video.currentTime = restoreAt } catch { /* Retry on metadata. */ }
            void play()
          }
          watchLoad('stall', remaining)
          return
        }
      }
      fail(reason)
    }, ms)
  }

  function fail(reason) {
    if (unavailable || !state?.videoPath || state.completed || closing) return
    unavailable = true
    ready = false
    buffered = false
    release()
    describe()
    void send({kind:'failed', reason})
  }

  async function play(userGesture = false) {
    if (!state?.videoPath || state.paused || state.completed || unavailable || closing || deadlineReached) return
    if (activePlay === sequence) return
    const token = ++sequence
    activePlay = token
    recovering = false
    if (userGesture) blockedAudio = false
    video.muted = restoreAt != null || !isLeader() || state.muted || blockedAudio
    try {
      await video.play()
    } catch (err) {
      if (token !== sequence || state.paused || state.completed || closing) return
      if (err.name === 'NotAllowedError' && !video.muted) {
        blockedAudio = true
        video.muted = true
        try { await video.play() } catch { if (token === sequence) recovering = true }
      } else if (err.name === 'NotSupportedError') {
        fail('decode')
        return
      } else {
        recovering = true
      }
    } finally {
      if (activePlay === token) activePlay = null
    }
    if (token === sequence) describe()
  }

  function firstFrame() {
    if (ready || closing || unavailable || !loading || state.completed || !state.videoPath) return
    // An autoplay refusal can leave a decoded poster but no playing video.
    presented = true
    if (video.paused && !state.paused && !video.ended) return
    ready = true
    buffered = false
    lastProgress = performance.now()
    lastPosition = video.currentTime
    localLoop = state.loopIndex
    align(null, state)
    watchLoad('stall', 12000)
    describe()
    void send({kind:'ready',position:video.currentTime,duration:finiteDuration()})
  }

  function load() {
    unavailable = false
    resumeTried = false
    recovering = false
    blockedAudio = false
    ready = false
    presented = false
    loading = true
    video.muted = true
    video.hidden = false
    video.loop = state.breakStrategy === 'fixed'
    video.src = convertFileSrc(state.videoPath, 'vkmedia')
    watchLoad('metadata')
    if (video.requestVideoFrameCallback) frameCallback = video.requestVideoFrameCallback(firstFrame)
    void play()
  }

  function align(previous, next) {
    if (!loading || !ready || !next.videoPath || next.completed || !next.leader || next.leader === label) {
      alignmentPending = false
      return
    }
    const sync = correction(previous, next, label, video, elapsed())
    if (!sync) return
    // Don't issue another seek while this decoder is still waiting. The latest
    // state already contains the right anchor, so a single bit is sufficient.
    alignmentPending = restoreAt != null || video.seeking || (buffered && !next.paused)
    if (alignmentPending) return
    const error = Math.abs(sync.delta)
    if (error > 0.14 || (next.paused && error > 0.045)) {
      try { video.currentTime = sync.target } catch { buffered = true }
      video.playbackRate = 1
    } else {
      video.playbackRate = error > 0.045 && !next.paused ? 1 + Math.sign(sync.delta) * 0.035 : 1
    }
  }

  function updateBackdrop() {
    if (!state?.fullscreen || !state.videoPath || closing) return
    const bounds = vessel.getBoundingClientRect()
    if (bounds.left <= 0 && bounds.top <= 0 && bounds.right >= innerWidth && bounds.bottom >= innerHeight) {
      overlay.classList.add('opaque-video')
    }
  }

  function apply(next) {
    if (closing || !accepts(state, next)) return
    const prev = state
    state = next
    sampled = localSample(next.sampledAtMs, performance.now())
    if (next.completed) {
      overlay.classList.remove('preparing')
      stopTimers()
      sequence++
      video.muted = true
      video.pause()
      video.loop = false
      island.hidden = true
      placeholder.hidden = true
      completion.classList.add('active')
      renderTime()
      describe()
      finish.focus({preventScroll:true})
      return
    }
    const sourceChanged = !prev || next.videoPath !== prev.videoPath
    const controlsChanged = !prev || prev.controlRevision !== next.controlRevision || prev.leader !== next.leader || sourceChanged
    if (controlsChanged) {
      const hasVideo = Boolean(next.videoPath)
      if (!prev || prev.fullscreen !== next.fullscreen || sourceChanged) {
        clearTimeout(blurTimer)
        overlay.classList.remove('opaque-video')
        vessel.classList.toggle('fullscreen', next.fullscreen)
        overlay.classList.toggle('media-fullscreen', next.fullscreen)
        video.style.objectFit = next.fullscreen ? next.fullscreenFitMode : 'cover'
        if (!prev) {
          requestAnimationFrame(() => {
            if (state.fullscreen === next.fullscreen) updateBackdrop()
            overlay.classList.remove('preparing')
          })
        } else if (next.fullscreen && hasVideo) {
          // Preserve the backdrop until the rounded corners have expanded.
          blurTimer = setTimeout(updateBackdrop, 450)
        }
      }
      island.hidden = next.strict
      playButton.disabled = muteButton.disabled = !hasVideo
      postpone.disabled = !next.canPostpone
      icon(muteButton, next.muted ? 'volume-x' : 'volume-2', next.muted ? 'break.unmute' : 'break.mute', next.muted)
      icon(playButton, next.paused ? 'play' : 'pause', next.paused ? 'break.resume' : 'break.playPause', next.paused)
      icon(fullButton, next.fullscreen ? 'minimize' : 'maximize', next.fullscreen ? 'break.leaveFullscreen' : 'break.toggleFullscreen', next.fullscreen)
      if (!isLeader() || next.muted) blockedAudio = false
      if (isLeader() && (prev?.leader !== label || next.paused !== prev?.paused)) localLoop = next.loopIndex
      video.muted = restoreAt != null || !isLeader() || next.muted || blockedAudio
      if (isLeader()) video.playbackRate = 1
    }
    if (sourceChanged) {
      if (prev) release()
      placeholder.hidden = Boolean(next.videoPath)
      video.hidden = !next.videoPath
      if (next.videoPath) load()
      else {
        unavailable = false
        text(placeholder.querySelector('p'), t(next.reason || 'break.noVideoFallback'))
        void send({kind:'ready',position:0,duration:0})
      }
    }
    if (next.paused && !prev?.paused) {
      sequence++
      clearTimeout(watch)
      video.pause()
      buffered = false
    }
    if (next.breakStrategy === 'fixed' && next.fixedRemainingMs > 0) deadlineReached = false
    align(prev, next)
    if (next.videoPath && !sourceChanged && !next.paused && (prev.paused || (prev.leader !== label && isLeader() && video.paused && !recovering && !video.ended))) {
      lastProgress = performance.now()
      resumeTried = false
      watchLoad('stall', 12000)
      void play()
    }
    if (next.breakStrategy === 'fixed' && next.fixedRemainingMs != null && !interval) {
      interval = setInterval(renderTime, 250)
    }
    if (controlsChanged || prev?.readyScreens !== next.readyScreens || prev?.expectedScreens !== next.expectedScreens) describe()
    if (sourceChanged || prev?.paused !== next.paused ||
        (prev?.fixedRemainingMs == null && next.fixedRemainingMs != null)) renderTime()
    if (isLeader() && video.ended && next.breakStrategy === 'video') reportEnded()
  }

  function reportEnded() {
    if (state.completed || closing || !isLeader() || state.breakStrategy !== 'video' || retryEnd) return
    retryEnd = setTimeout(() => { retryEnd = null; if (video.ended) reportEnded() }, 800)
    void send({kind:'ended',position:video.currentTime})
  }

  function progress() {
    if (!state || !loading || state.completed || unavailable || closing) return
    if (!video.requestVideoFrameCallback && video.readyState >= 2 && video.currentTime > 0 && !ready) firstFrame()
    // While seeking, currentTime is the requested target, not decoded progress.
    if (!ready || video.seeking) return
    const now = performance.now()
    const position = video.currentTime
    if (restoreAt != null) {
      if (video.readyState < 2 || position + 0.005 < restoreAt || (!video.ended && position <= restoreAt + 0.005)) return
      restoreAt = null
      video.muted = !isLeader() || state.muted || blockedAudio
      buffered = false
      describe()
    }
    const wrapped = video.loop && finiteDuration() > 0 && lastPosition > video.duration * 0.7 && position < video.duration * 0.3
    if (Math.abs(lastPosition - position) > 0.005) {
      lastProgress = now
      resumeTried = false
      lastPosition = position
    }
    if (state.breakStrategy === 'video') renderTime()
    if (buffered && video.readyState >= 3 && !video.paused) { buffered = false; describe() }
    if (alignmentPending && !buffered) align(null, state)
    if (!isLeader() || state.paused || video.ended) return
    if (wrapped) localLoop++
    if (video.paused || video.seeking) return
    if (!wrapped && now - reported < 800) return
    reported = now
    void send({kind:'progress',position,loopIndex:localLoop,anchorRevision:state.anchorRevision,
      sampledAtMs:Math.max(0,Math.round(state.sampledAtMs + elapsed()))})
  }

  async function leave(command) {
    if (!state || closing) return
    closing = true
    video.muted = true
    try {
      await invoke(command, {sessionId:state.sessionId})
      if (loading) release()
    } catch (error) {
      closing = false
      video.muted = restoreAt != null || !isLeader() || state.muted || blockedAudio || state.completed
      text(status, t(String(error)) === String(error) ? t('system.taskFailed') : t(String(error)))
    }
  }

  async function recoverPlayback() {
    if (!state || state.completed || closing || activePlay === sequence || recover.disabled) return
    if (unavailable) { load(); return }
    recover.disabled = true
    recover.setAttribute('aria-busy', 'true')
    try {
      if (state.muted && !state.strict) void send({kind:'setMuted',muted:false,controlRevision:state.controlRevision})
      // Recovery must attempt play synchronously inside the user gesture.
      await play(true)
    } finally {
      recover.disabled = false
      recover.removeAttribute('aria-busy')
    }
  }

  function control(kind, value) {
    if (state && !state.strict) void send({kind, ...value, controlRevision:state.controlRevision})
  }

  function toggleFullscreen() {
    if (!state || state.completed) return
    if (!recover.hidden) { void recoverPlayback(); return }
    control('setFullscreen',{fullscreen:!state.fullscreen})
  }

  async function bootstrap() {
    byId('skip-btn').addEventListener('click', () => void leave('close_breaks'))
    finish.addEventListener('click', () => void leave('close_breaks'))
    postpone.addEventListener('click', () => void leave('postpone_break'))
    muteButton.addEventListener('click', () => {
      if (blockedAudio && isLeader()) { void recoverPlayback(); return }
      control('setMuted', {muted:!state.muted})
    })
    playButton.addEventListener('click', () => control('setPaused', {
      paused: !state.paused, position: restoreAt ?? video.currentTime,
      loopIndex: isLeader() ? localLoop : state.loopIndex, anchorRevision: state.anchorRevision
    }))
    fullButton.addEventListener('click', () => control('setFullscreen',{fullscreen:!state.fullscreen}))
    recover.addEventListener('click', event => {
      event.stopPropagation()
      void recoverPlayback()
    })
    vessel.addEventListener('click', toggleFullscreen)
    video.addEventListener('loadedmetadata', () => {
      if (restoreAt != null && loading && !state.completed) {
        if (Math.abs(video.currentTime - restoreAt) > 0.005 && !video.seeking) {
          try { video.currentTime = restoreAt } catch { fail('stall') }
        }
        return
      }
      if (loading && !ready && state.anchorRevision && !state.leader && state.currentTime > 0) {
        try { video.currentTime = state.currentTime } catch { buffered = true }
      }
      if (!ready && loading) watchLoad('firstFrame')
      renderTime()
    })
    video.addEventListener('loadeddata', () => { if (!video.requestVideoFrameCallback) firstFrame() })
    video.addEventListener('timeupdate', progress)
    video.addEventListener('ended', () => {
      if (state && !state.completed) { describe(); reportEnded() }
    })
    video.addEventListener('error', () => { if (loading) fail('decode') })
    for (const event of ['waiting', 'stalled']) video.addEventListener(event, () => {
      if (!loading || state.paused || state.completed || closing) return
      if (ready && !resumeTried && !buffered) {
        if (Math.abs(video.currentTime - lastPosition) > 0.005) progress()
        watchLoad('stall', Math.max(1, 3000 - (performance.now() - lastProgress)))
      }
      buffered = true
      describe()
    })
    video.addEventListener('seeked', () => {
      if (alignmentPending && state?.paused && !closing) align(null, state)
    })
    video.addEventListener('playing', () => {
      buffered = recovering = false
      if (presented && !ready) firstFrame()
      if (alignmentPending && !closing) align(null, state)
      describe()
    })
    video.addEventListener('pause', () => {
      if (!loading || state.paused || state.completed || video.ended || closing || deadlineReached) return
      if (isLeader() && !video.muted) { blockedAudio = true; void play() }
    })
    // Install both listeners before the readback. Keep only the freshest early event.
    let early
    const subscriptions = await Promise.all([
      listen('break-closing', ({payload}) => {
        if (!state || state.sessionId === payload) {
          closing = true
          release()
        }
      }),
      listen('break-media-state-changed', ({payload}) => {
        if (state) apply(payload)
        else if (!early || payload.revision > early.revision) early = payload
      }, {target:label})
    ])
    unlisten = () => subscriptions.forEach(stop => stop())
    const first = await invoke('get_break_media_state')
    if (closing) return
    config = { language:first.language, copyStyle:first.copyStyle }
    i18n.applyI18n(config.language, document, config.copyStyle)
    document.title = t('break.documentTitle')
    apply(accepts(first, early) ? early : first)
    early = null
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden && !closing && !state.completed) {
        invoke('get_break_media_state').then(apply).catch(() => {})
      }
    })
  }

  window.addEventListener('beforeunload', () => {
    closing = true
    release()
    unlisten?.()
    clearTimeout(blurTimer)
  }, {once:true})
  bootstrap().catch(() => {
    text(status, t('home.launchFailed'))
    island.hidden = true
    placeholder.hidden = false
    text(placeholder.querySelector('p'), t('home.failedDisplay'))
  })
})()
