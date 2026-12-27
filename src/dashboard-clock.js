(() => {
  // Project a single Rust sample; never use repeated DOM ticks as a clock.
  function project(status, elapsedMs, unixMs) {
    const away = status.awaySeconds > 0
    if (!away && status.quietActive) return { seconds: null, delay: null, expired: false }
    const elapsed = Math.max(0, elapsedMs)
    const held = !away && status.held
    const raw = away
      ? status.awayUntilMs ? status.awayUntilMs - unixMs : status.awaySeconds * 1000 - elapsed
      : (status.focusLeftMs ?? status.remaining * 1000) - (held ? 0 : elapsed)
    const ms = Math.max(0, Math.ceil(raw))
    return { seconds: Math.ceil(ms / 1000), delay: held || !ms ? null : (ms - 1) % 1000 + 1, expired: !held && !ms }
  }

  function create({ read, apply, draw, visible, onError }) {
    let sample, received, alarm, inFlight
    function repaint() {
      clearTimeout(alarm)
      if (!sample || !visible()) return
      const now = performance.now()
      const wall = Date.now()
      const frame = project(sample, now - received, wall)
      draw(frame.seconds)
      if (frame.delay != null) alarm = setTimeout(repaint, frame.delay)
      else if (frame.expired && (sample.awaySeconds > 0 || sample.remaining > 0)) void refresh()
    }
    function accept(status) {
      if (status.sampledMonoMs < sample?.sampledMonoMs) return false
      if (status !== sample) {
        sample = status
        received = performance.now()
      }
      repaint()
      return true
    }
    function refresh() {
      clearTimeout(alarm)
      if (!visible()) return
      if (!inFlight) inFlight = read().then(apply).catch(error => {
        onError(error)
        if (visible()) alarm = setTimeout(refresh, 5000)
      }).finally(() => { inFlight = null })
      return inFlight
    }
    return { refresh, accept, repaint }
  }

  window.vitalityClock = { project, create }
})()
