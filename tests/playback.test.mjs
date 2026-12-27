import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import test from 'node:test'
import vm from 'node:vm'

const window = {}
vm.runInNewContext(await fs.readFile(new URL('../src/playback.js', import.meta.url),'utf8'), { window })
const { timeline, correction, accepts } = window.vitalityPlayback
const base = {sessionId:5, revision:1, anchorRevision:1, currentTime:3, anchorMs:0, sampledAtMs:0,
  leader:'A', videoPath:'a.mp4', paused:false, breakStrategy:'video', breakDurationSeconds:60, videoDuration:60}

test('lagging or early followers only finish when the current session completes', () => {
  for (const lag of [0,0.19,0.21,0.5,0.74,0.76,2]) {
    const local = {duration:60,currentTime:60-lag,ended:!lag}
    const pending = timeline(base, local, 1000)
    assert.equal(pending.complete, false)
    assert.ok(pending.seconds >= 1)
    const final = timeline({...base, completed:true},local,1001)
    assert.equal(final.complete,true)
    assert.equal(final.seconds,0)
    assert.equal(final.fraction,1)
  }
})

test('layout and volume never seek, and moving across a loop boundary takes the short path', () => {
  const changed = {...base, revision:2, sampledAtMs:1500, fullscreen:false, muted:true}
  assert.equal(correction(base,changed,'B',{currentTime:4.8,duration:60}),null)
  assert.equal(correction(base,{...changed,anchorRevision:2},'A',{currentTime:0,duration:60}),null)
  const wrap={...base,revision:3,anchorRevision:2,breakStrategy:'fixed',currentTime:0.025}
  assert.ok(Math.abs(correction(base,wrap,'B',{currentTime:59.99,duration:60}).delta)<0.04)
  assert.equal(accepts(base,{...base,sessionId:4,revision:9}),false)
  assert.equal(accepts(base,{...base}),false)
  assert.equal(accepts(base,changed),true)
})

test('a fixed break follows elapsed time while muted or paused, never a looping video position', () => {
  const paused = {...base,paused:true,breakStrategy:'fixed',fixedRemainingMs:10000}
  const data=timeline(paused,{duration:2,currentTime:0.5},5000)
  assert.equal(data.seconds,5)
  assert.ok(Math.abs(data.fraction-55/60)<0.0001)
  assert.equal(timeline(paused,{},10000).seconds,0)
})

test('50, 200 and 800 ms of delivery latency do not cause a follower to seek behind a good clock', () => {
  const localSample=window.vitalityPlayback.sampleClock()
  assert.equal(localSample(3000,10),10)
  for (const lag of [50,200,800]) {
    const received=1010+lag
    const sample=localSample(4000,received)
    const next={...base,anchorRevision:2,anchorMs:4000,sampledAtMs:4000,currentTime:4}
    const pos=4+lag/1000
    const adjustment=correction(base,next,'B',{currentTime:pos,duration:60},received-sample)
    assert.ok(Math.abs(adjustment.delta)<0.001)
  }
  assert.equal(localSample(5000,30000),30000)
})

test('a fixed break does not start counting before the first usable screen', () => {
  const loading={...base,breakStrategy:'fixed',fixedRemainingMs:null,breakDurationSeconds:300}
  assert.equal(timeline(loading,{},12000).seconds,300)
})
