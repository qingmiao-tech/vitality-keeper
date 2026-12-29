import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import test from 'node:test'
import vm from 'node:vm'

const window = {}
let now = 0
const pending = new Set()
vm.runInNewContext(await fs.readFile(new URL('../src/dashboard-clock.js', import.meta.url),'utf8'), {
  window,performance:{now:() => now},setTimeout:fn => {pending.add(fn);return fn},clearTimeout:fn => pending.delete(fn)
})
const { project, create } = window.vitalityClock
const base = { remaining:2700, focusLeftMs:2700000, sampledMonoMs:20, quietActive:false, awaySeconds:0 }

test('focus uses elapsed time while away uses its absolute expiry and quiet hours do not redraw', () => {
  assert.equal(project(base, 60000, 999999).seconds, 2640)
  assert.equal(project(base, 61015, 0).delay, 985)
  assert.equal(project({ ...base, held:true }, 62000, 0).delay, null)
  assert.equal(project({ ...base, quietActive:true }, 0, 0).seconds, null)
  const away = {...base,awaySeconds:60,awayUntilMs:94001,held:true,quietActive:true}
  assert.equal(project(away, 0, 93000).seconds, 2)
  assert.equal(project(away, 0, 94001).expired, true)
})

test('old events and language changes do not reset focus; leaving the tab cancels the wakeup', async () => {
  let visible = true, reads = 0, display
  const clock = create({draw:seconds => {display=seconds},visible:() => visible,
    read:async () => {reads++;return {...base,sampledMonoMs:3000, focusLeftMs:2697000}},
    apply:status => clock.accept(status), onError:assert.fail})
  clock.accept(base)
  now = 2000
  assert.equal(clock.accept({...base,sampledMonoMs:19}),false)
  clock.accept(base)
  assert.equal(display,2698)
  assert.equal(pending.size,1)
  visible = false
  clock.refresh()
  assert.equal(pending.size,0)
  visible = true
  await Promise.all([clock.refresh(),clock.refresh()])
  assert.equal(reads,1)
  assert.equal(display,2697)
})
