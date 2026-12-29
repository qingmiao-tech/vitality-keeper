import { after, before, test } from 'node:test'
import assert from 'node:assert/strict'
import { launch } from './fixture.mjs'
import { openBreak } from './break-fixture.mjs'

let browser
before(async () => { browser = await launch() })
after(() => browser.close())

async function open(t, options) {
  const page = await openBreak(browser, options)
  t.after(async () => {
    const failures = await page.evaluate(() => fixture.failures)
    await page.close()
    assert.deepEqual(failures, [])
  })
  return page
}

const playing = page => page.waitForFunction(() => fixture.state.readyScreens && document.querySelector('video').currentTime > 0.3)

test('M1: mute and fullscreen commands never seek either strategy, only the leader may output audio', async t => {
  for (const strategy of ['fixed','video']) {
    const page = await open(t, { strategy,leader:'right' })
    await playing(page)
    await page.waitForSelector('.opaque-video')
    const before = await page.evaluate(() => ({seeks:fixture.seeks,time:document.querySelector('video').currentTime}))
    await page.click('#btn-toggle-fullscreen')
    assert.equal(await page.locator('.opaque-video').count(), 0)
    await page.click('#btn-toggle-mute')
    await page.click('#btn-toggle-mute')
    await page.waitForTimeout(200)
    assert.deepEqual(await page.evaluate(time => ({ muted:document.querySelector('video').muted,
      paused:document.querySelector('video').paused, forward:document.querySelector('video').currentTime > time,
      seeks:fixture.seeks, global:fixture.state.muted }), before.time),
    {muted:true,paused:false,forward:true,seeks:before.seeks,global:false})
    await page.evaluate(() => fixture.change({ leader:'left' },true))
    assert.equal(await page.locator('video').evaluate(v => v.muted),false)
    await page.click('#btn-toggle-play')
    const time = await page.locator('video').evaluate(v => v.currentTime)
    await page.waitForTimeout(350)
    assert.equal(await page.locator('video').evaluate(v => v.currentTime),time)
    await page.click('#btn-toggle-play')
    await page.waitForFunction(time => document.querySelector('video').currentTime > time,time)
  }
})

test('M2: a follower waits for completion, ignores stale sessions and stops for every end gap', async t => {
  for (const gap of [0,0.19,0.21,0.5,0.74,0.76,2]) {
    const page = await open(t, {leader:'right'})
    await playing(page)
    await page.locator('video').evaluate((v, gap) => new Promise(resolve => {
      v.addEventListener('seeked', () => resolve(), {once:true})
      v.currentTime = v.duration - gap
    }), gap)
    await page.evaluate(() => {
      fixture.emit({sessionId:12,revision:99,completed:true})
      fixture.emit({revision:1,completed:true})
    })
    assert.equal(await page.locator('.completion-panel.active').count(),0)
    assert.equal(await page.evaluate(() => fixture.actions.some(a => a.kind === 'ended')),false)
    await page.evaluate(() => {
      fixture.change({completed:true,paused:true},true)
      fixture.emit({completed:false,revision:200,paused:false})
    })
    assert.equal(await page.locator('#countdown-value').innerText(),'00:00')
    assert.equal(await page.locator('.completion-panel.active').count(),1)
    assert.equal(await page.locator('video').evaluate(v => v.muted && v.paused),true)
  }
})

test('M3: fixed deadline terminates sound and video and waits for explicit return', async t => {
  const page = await open(t, {strategy:'fixed',fixed:850})
  await playing(page)
  await page.waitForSelector('.completion-panel.active')
  const time = await page.locator('video').evaluate(v => v.currentTime)
  await page.waitForTimeout(1050)
  assert.deepEqual(await page.locator('video').evaluate(v => [v.currentTime,v.paused,v.muted,v.loop,fixture.closed]),[time,true,true,false,0])
  await page.click('#finish-btn')
  assert.equal(await page.evaluate(() => fixture.closed),1)
})

test('M4: a refused play is recoverable by a single user gesture, without changing clips', async t => {
  const page = await open(t,{reject:1})
  await page.waitForSelector('#audio-recover-overlay')
  await page.click('#audio-recover-overlay')
  await playing(page)
  assert.equal(await page.evaluate(() => fixture.plays),2)
  assert.equal(await page.evaluate(() => fixture.actions.filter(a => a.kind === 'ready').length),1)
  assert.equal(await page.evaluate(() => fixture.state.fullscreen),true)
})

test('Q3: all disabled and failed videos have distinct, playable-free fixed fallback', async t => {
  const messages = []
  for (const opts of [{strategy:'fixed',source:false,strict:true},{url:'data:video/mp4;base64,AA=='}]) {
    const page = await open(t,opts)
    await page.waitForSelector('#video-placeholder p')
    await page.waitForFunction(() => fixture.state.readyScreens && !fixture.state.videoPath)
    messages.push(await page.locator('#video-placeholder p').innerText())
    assert.equal(await page.locator('video').evaluate(v => v.paused && !v.hasAttribute('src')),true)
    assert.equal(await page.locator('.dynamic-island').isVisible(),!opts.strict)
    assert.equal(await page.locator('#btn-toggle-play').isDisabled(),true)
  }
  assert.notEqual(messages[0],messages[1])
})

test('fullscreen covers every corner and the visible status, controls and time never overlap', async t => {
  for (const [width,height,language] of [[800,600,'zh-CN'],[1024,720,'en-US'],[1920,1080,'zh-CN'],[720,1080,'ar'],[540,900,'en-US']]) {
    const page=await open(t,{width,height,language,muted:true})
    await page.waitForSelector('.opaque-video')
    const geometry=await page.evaluate(() => {
      const box=s=>document.querySelector(s).getBoundingClientRect()
      const video=box('video')
      const island=box('.dynamic-island')
      const overlaps=(a,b) => a.top<b.bottom && a.bottom>b.top && a.left<b.right && a.right>b.left
      const progress=document.querySelector('.progress-fill')
      const origin=parseFloat(getComputedStyle(progress).transformOrigin)
      const footer=box('.ritual-footer')
      return {fit:video.left===0 && video.top===0 && video.right===innerWidth && video.bottom===innerHeight,
        collision:['.status-text','.countdown-label','.countdown-value','.progress-track'].some(s=>overlaps(island,box(s))),
        rtl:origin>0, icons:document.querySelectorAll('.dynamic-island svg').length,
        contained:footer.left>=0 && footer.right<=innerWidth && footer.bottom<=innerHeight}
    })
    assert.deepEqual(geometry,{fit:true,collision:false,rtl:language==='ar',icons:5,contained:true})
    await page.click('#btn-toggle-fullscreen')
    const blur=await page.locator('.ritual-overlay').evaluate(el=>getComputedStyle(el).backdropFilter)
    assert.notEqual(blur,'none')
  }
})

test('presentation, not an advancing clock, acknowledges a selected clip exactly once', async t => {
  const page=await open(t,{holdFrame:true,language:'ar',muted:true})
  await page.waitForFunction(()=>document.querySelector('video').currentTime > 0.35)
  const early=await page.evaluate(()=>({calls:fixture.calls,ready:fixture.state.readyScreens,lang:document.documentElement.lang}))
  assert.deepEqual(early,{calls:['get_break_media_state'],ready:0,lang:'ar'})
  await page.evaluate(()=>{
    fixture.present()
    fixture.present()
    for(let i=0;i<100;i++) fixture.emit({revision:1})
  })
  await playing(page)
  assert.deepEqual(await page.evaluate(()=>[fixture.actions.filter(a=>a.kind==='ready').length,fixture.sources,fixture.plays]),[1,1,1])
})

test('a paused screen ignores duplicate updates and does not repaint its clock for volume or layout',async t=>{
  const page=await open(t,{muted:true})
  await playing(page)
  await page.click('#btn-toggle-play')
  await page.waitForFunction(()=>document.querySelector('video').paused)
  const mutations=await page.evaluate(async()=>{
    const track=document.querySelector('.progress-fill')
    const clock=document.getElementById('countdown-value')
    const observer=new MutationObserver(()=>{})
    observer.observe(track,{attributes:true})
    observer.observe(clock,{childList:true,subtree:true,characterData:true})
    for(let n=0;n<100;n++) {
      fixture.change({muted:!fixture.state.muted},true)
      fixture.emit({revision:1})
    }
    document.getElementById('btn-toggle-fullscreen').click()
    const result=observer.takeRecords().length
    observer.disconnect()
    return result
  })
  assert.equal(mutations,0)
  assert.equal(await page.evaluate(()=>fixture.sources),1)
})

test('an in-flight retry absorbs 100 clicks without blocking a real retry after failure', async t=>{
  const page=await open(t,{reject:1,holdRecovery:true,muted:true})
  await page.waitForSelector('#audio-recover-overlay')
  const during=await page.evaluate(()=>{
    const recovery=document.getElementById('audio-recover-overlay')
    for(let i=0;i<100;i++) recovery.click()
    return [fixture.plays, fixture.sources, recovery.getAttribute('aria-busy')]
  })
  assert.deepEqual(during,[2,1,'true'])
  await page.evaluate(()=>fixture.denyPlayback())
  await page.waitForFunction(()=>!document.getElementById('audio-recover-overlay').disabled)
  await page.click('#audio-recover-overlay')
  await playing(page)
  assert.deepEqual(await page.evaluate(()=>[fixture.plays,fixture.sources,fixture.actions.filter(a=>a.kind==='ready').length]),[3,1,1])
})

test('delayed timeupdate delivery is not a stall when the media clock advances',async t=>{
  const page=await open(t,{muted:true,virtualClock:true})
  await playing(page)
  const result=await page.evaluate(()=>{
    fixture.now+=12500
    fixture.watchdog()
    return {reloaded:fixture.sources>1,failed:fixture.actions.some(a=>a.kind==='failed'),
      moving:!document.querySelector('video').paused && fixture.actions.some(a=>a.kind==='progress')}
  })
  assert.deepEqual(result,{reloaded:false,failed:false,moving:true})
})

test('a pending progress request is coalesced, and a rejected sample reanchors only the delivery clock',async t=>{
  const page=await open(t,{muted:true,virtualClock:true})
  await playing(page)
  const data=await page.evaluate(async()=>{
    const video=document.querySelector('video')
    const tick=()=>{ fixture.now+=1000;video.dispatchEvent(new Event('timeupdate')) }
    const progress=()=>fixture.actions.filter(a=>a.kind==='progress')
    fixture.deferProgress=true
    for(let i=0;i<100;i++) tick()
    const pending=progress().length
    fixture.acknowledge(2000)
    await new Promise(resolve=>setTimeout(resolve,0))
    fixture.deferProgress=false
    tick()
    return [pending,progress().length,progress().at(-1).sampledAtMs,fixture.sources,fixture.seeks]
  })
  assert.deepEqual(data,[1,2,3000,1,0])
})

test('only a real stall can retry in place and cannot postpone the original timeout',async t=>{
  const page=await open(t,{muted:true,virtualClock:true})
  await playing(page)
  const result=await page.evaluate(async()=>{
    const v=document.querySelector('video')
    const held=v.currentTime
    const positions=[]
    Object.defineProperty(v,'currentTime',{get:()=>held,set:x=>positions.push(x)})
    v.dispatchEvent(new Event('waiting'))
    fixture.now+=3000
    fixture.watchdog()
    const inPlace=positions.length===1 && positions[0]===held
    v.dispatchEvent(new Event('waiting'))
    fixture.now+=9000
    fixture.watchdog()
    await Promise.resolve()
    return {inPlace,attempts:positions.length,load:fixture.sources,
      failures:fixture.actions.filter(a=>a.kind==='failed').map(a=>a.reason)}
  })
  assert.deepEqual(result,{inPlace:true,attempts:1,load:1,failures:['stall']})
})

test('a stalled demuxer reloads the existing element once without publishing zero or re-consuming the choice',async t=>{
  const page=await open(t,{muted:true,virtualClock:true})
  await playing(page)
  const data=await page.evaluate(async()=>{
    const video=document.querySelector('video')
    let position=video.currentTime
    const target=position
    let loads=0
    const writes=[]
    Object.defineProperty(video,'currentTime',{get:()=>position,set:value=>{position=value;writes.push(value)}})
    video.load=()=>{
      loads++
      position=0
      video.dispatchEvent(new Event('timeupdate'))
    }
    video.dispatchEvent(new Event('waiting'))
    const tick=()=>{fixture.now+=3000;fixture.watchdog()}
    tick()
    tick()
    tick()
    const saved=position
    position+=0.1
    video.dispatchEvent(new Event('timeupdate'))
    await new Promise(resolve=>setTimeout(resolve,0))
    return {loads,restored:saved===target && writes.every(v=>v===target),sources:fixture.sources,
      advances:fixture.actions.filter(a=>a.kind==='ready').length,
      zero:fixture.actions.some(a=>a.kind==='progress' && a.position===0),
      failed:fixture.actions.some(a=>a.kind==='failed')}
  })
  assert.deepEqual(data,{loads:1,restored:true,sources:1,advances:1,zero:false,failed:false})
})

test('a buffering follower defers all corrections until a fresh playable frame, then follows only the newest anchor',async t=>{
  const page=await open(t,{muted:true,leader:'right',virtualClock:true})
  await playing(page)
  const result=await page.evaluate(()=>{
    const video=document.querySelector('video')
    let position=video.currentTime
    const writes=[]
    Object.defineProperty(video,'currentTime',{get:()=>position,set:value=>{writes.push(value);position=value}})
    video.dispatchEvent(new Event('waiting'))
    for (let n=1; n<=100; n++) {
      fixture.change({currentTime:2+n/100,anchorRevision:fixture.state.anchorRevision+1})
    }
    const during=writes.length
    fixture.change({fullscreen:false},true)
    video.dispatchEvent(new Event('playing'))
    video.dispatchEvent(new Event('playing'))
    return {during,writes,loads:fixture.sources}
  })
  assert.deepEqual(result,{during:0,writes:[3],loads:1})
})
