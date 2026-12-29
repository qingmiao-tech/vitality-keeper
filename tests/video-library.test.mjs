import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import test from 'node:test'
import vm from 'node:vm'

async function loadLibrary() {
  const window = {}
  vm.runInNewContext(await fs.readFile(new URL('../src/video-library.js', import.meta.url), 'utf8'), { window })
  return window.vitalityLibrary
}

const rows = (n, prefix = 'file') => Array.from({ length: n }, (_, i) => ({
  path: prefix + i, size: i, modifiedMs: 1700000000000
}))

test('switching sources stops the old workload and shares three readers across generations', async () => {
  const { durationQueue } = await loadLibrary()
  let active = 0
  let peak = 0
  const reads = []
  const written = []
  const queue = durationQueue(async path => {
    reads.push(path)
    active++
    peak = Math.max(peak, active)
    await new Promise(resolve => setTimeout(resolve, 1))
    active--
    return 5
  })
  const old = queue.start(rows(1000), () => written.push('stale'))
  const fresh = queue.start(rows(9, 'new'), row => written.push(row.path))
  await Promise.all([old, fresh])
  assert.equal(peak, 3)
  assert.equal(reads.filter(name => name.startsWith('file')).length, 3)
  assert.deepEqual(written.sort(), rows(9, 'new').map(r => r.path))
})

test('metadata is reused only for the same file version and a failed read can be retried', async () => {
  const { durationQueue } = await loadLibrary()
  let attempts = 0
  const queue = durationQueue(async () => ++attempts === 1 ? null : attempts)
  const files = rows(1)
  const results = []
  const run = () => queue.start(files, (_, duration) => results.push(duration))
  await run()
  await run()
  await run()
  files[0].modifiedMs++
  await run()
  files[0].size++
  await run()
  assert.deepEqual(results, [null, 2, 2, 3, 4])
})

test('only the latest request for the current directory may replace the preview', async () => {
  const { snapshots } = await loadLibrary()
  const gate = snapshots()
  let source = 'first'
  let rev = 3
  const rendered = []
  const run = read => gate.load(read, () => ({ source, queueRevision: rev }), value => rendered.push(value.nextVideoPath))
  let release
  const old = run(() => new Promise(r => { release = r }))
  source = 'second'
  rev++
  await run(async () => ({ source, queueRevision: rev, nextVideoPath: 'B' }))
  release({ source: 'first', queueRevision: 3, nextVideoPath: 'A' })
  await old
  await run(async () => ({ source, queueRevision: 3, nextVideoPath: 'C' }))
  const stale = run(async () => ({ source, queueRevision: 4, nextVideoPath: 'D' }))
  gate.cancel()
  await stale
  assert.deepEqual(rendered, ['B'])
})

test('A to B to A shares active probes until they settle, even if A temporarily left the cache', async () => {
  const {durationQueue} = await loadLibrary()
  const reads=[]
  const outputs=[]
  let release
  const hold=new Promise(resolve => {release=resolve})
  const q=durationQueue(async file=>{reads.push(file);await hold;return 15})
  const first=q.start(rows(3,'A'),()=>outputs.push('obsolete'))
  const second=q.start(rows(3,'B'),()=>outputs.push('obsolete'))
  const third=q.start(rows(3,'A'),item=>outputs.push(item.path))
  release()
  await Promise.all([first,second,third])
  assert.deepEqual(reads.sort(),['A0','A1','A2'])
  assert.deepEqual(outputs.sort(),['A0','A1','A2'])
})
