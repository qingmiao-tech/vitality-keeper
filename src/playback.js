(() => {
  function accepts(previous, next) {
    return Boolean(next?.sessionId && (!previous || (
      previous.sessionId === next.sessionId && next.revision > previous.revision && !previous.completed
    )))
  }

  // Clock origins differ per WebView. The fastest arrival gives a conservative
  // estimate of transit time, based on monotonic clocks rather than wall time.
  function sampleClock() {
    let offset = Infinity
    return (serverMs, receivedMs) => {
      const difference = receivedMs - serverMs
      if (difference - offset > 3000) offset = difference
      offset = Math.min(offset, difference)
      return serverMs + offset
    }
  }

  function timeline(state, video, elapsedMs) {
    if (state.completed) return { complete: true, seconds: 0, fraction: 1 }
    if (state.breakStrategy === 'fixed') {
      if (state.fixedRemainingMs == null) return {complete:false, seconds:Math.ceil(state.breakDurationSeconds), fraction:0}
      const left = Math.max(0, state.fixedRemainingMs - elapsedMs)
      return {
        complete: false,
        seconds: Math.ceil(left / 1000),
        fraction: Math.max(0, 1 - left / (1000 * state.breakDurationSeconds))
      }
    }
    const duration = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : state.videoDuration
    if (!duration) return { complete: false, seconds: null, fraction: 0 }
    const position = video.currentTime || 0
    return { complete: false, seconds: Math.max(1, Math.ceil(duration - position)), fraction: Math.min(1, position / duration) }
  }

  function correction(previous, next, label, video, elapsedMs = 0) {
    if (next.completed || !next.leader || next.leader === label || !next.videoPath) return null
    if (previous && previous.anchorRevision === next.anchorRevision && previous.leader === next.leader) return null
    const duration = Number.isFinite(video.duration) ? video.duration : 0
    const looping = next.breakStrategy === 'fixed' && duration > 0
    const elapsed = next.paused ? 0 : Math.max(0, next.sampledAtMs - next.anchorMs + elapsedMs) / 1000
    const projected = next.currentTime + elapsed
    const target = looping ? projected % duration : Math.min(projected, duration || Infinity)
    let delta = target - video.currentTime
    if (looping) delta -= Math.round(delta / duration) * duration
    return { target, delta }
  }

  window.vitalityPlayback = { accepts, timeline, correction, sampleClock }
})()
