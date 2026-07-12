import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import test from 'node:test'

const dashboardSource = await fs.readFile(
  new URL('../src/dashboard.html', import.meta.url),
  'utf8'
)

test('reset cycle and start break remain separate user actions', () => {
  assert.match(dashboardSource, /id="btn-start-break-now"/)
  assert.match(
    dashboardSource,
    /bindReliableAction\(resetCycleButton,[\s\S]*?invoke\('reset_break_cycle'\)/
  )
  assert.match(
    dashboardSource,
    /bindReliableAction\(startBreakButton, startBreakNow\)/
  )
})

test('the video page uses one Rust library snapshot instead of separate queue scans', () => {
  assert.match(dashboardSource, /invoke\('get_video_library_snapshot'\)/)
  assert.doesNotMatch(dashboardSource, /invoke\('get_video_queue_preview'\)/)
  assert.doesNotMatch(dashboardSource, /invoke\('get_video_list'/)
})
