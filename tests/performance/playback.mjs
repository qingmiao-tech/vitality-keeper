// Pair the real break page with v0.2.6 in the same headless browser and codec path.
// The native bridge is simulated. This does not measure the physical display or power.
import assert from 'node:assert/strict'
import { setTimeout as wait } from 'node:timers/promises'
import path from 'node:path'
import { pathToFileURL, fileURLToPath } from 'node:url'
import { launch } from '../browser/fixture.mjs'

const { VK_BASELINE:baseline, VK_H264:h264, VK_HEVC:hevc } = process.env
const current = fileURLToPath(new URL('../../src/',import.meta.url))
const pairs=Number(process.env.VK_PAIRS || 30)
const duration=Number(process.env.VK_WINDOW_MS || 5500)
assert(baseline && h264 && hevc,'Set VK_BASELINE to v0.2.6/src and VK_H264, VK_HEVC to two local MP4 files')
const browser = await launch()
const control = await browser.newBrowserCDPSession()
const processes = async () => (await control.send('SystemInfo.getProcessInfo')).processInfo
const metrics = async client => Object.fromEntries((await client.send('Performance.getMetrics')).metrics.map(({name,value}) => [name,value]))

async function open(src,url,index) {
  const page=await browser.newPage({viewport:{width:1920,height:1080}})
  page.setDefaultTimeout(14000)
  await page.addInitScript(({url,index}) => {
    const label='break_window_' + index
    const state={sessionId:1,sessionStartedAtMs:Date.now(),updatedAtMs:Date.now(),revision:1,
      leader:'break_window_0',readyScreens:2,expectedScreens:2,paused:false,muted:true,fullscreen:true,
      fullscreenFitMode:'contain',strict:false,canPostpone:true,completed:false,breakStrategy:'video',
      breakDurationSeconds:0,videoDuration:0,videoPath:'clip.mp4',currentTime:0,anchorRevision:0,
      anchorMs:0,sampledAtMs:0,controlRevision:0,loopIndex:0}
    const events={}
    window.failure=false
    addEventListener('error',() => {window.failure=true})
    addEventListener('unhandledrejection',() => {window.failure=true})
    window.__TAURI__={
      window:{getCurrentWindow:()=>({label})},
      event:{listen:async (key,fn) => {events[key]=fn;return () => delete events[key]}},
      core:{convertFileSrc:()=>url,invoke:async (cmd,args) => {
        if (cmd==='get_app_config') return {language:'zh-CN',strictMode:false,fullscreen:true,breakStrategy:'video'}
        if (cmd==='get_break_media_state') return {...state}
        if (cmd!=='apply_break_media_intent_command') throw Error('Unexpected command')
        const a=args.request.action
        if (a.kind==='failed') throw Error('Decode failed')
        if (a.kind==='reportDuration'||a.kind==='ready') state.videoDuration=state.breakDurationSeconds=a.duration
        if (a.kind==='progress'||a.kind==='reportProgress') {
          state.currentTime=a.position??a.currentTime
          state.updatedAtMs=Date.now()
          state.anchorRevision++
        }
        state.revision++
        if (index===0) events['break-media-state-changed']?.({payload:{...state}})
        return {...state}
      }}
    }
  },{url,index})
  await page.goto(pathToFileURL(path.join(src,'break.html')).href)
  await page.waitForFunction(() => document.querySelector('video')?.currentTime > 0.1)
  const cdp=await page.context().newCDPSession(page)
  await cdp.send('Performance.enable')
  return {page,cdp}
}

async function sample(views) {
  await Promise.all(views.map(({page}) => page.evaluate(async () => {
    const v=document.querySelector('video')
    if (!(v.duration>25) || !document.querySelector('.media-vessel.fullscreen')) throw Error('Not a fullscreen long clip')
    v.currentTime=10
    await v.play()
  })))
  await wait(900)
  const state=async ({page,cdp}) => {
    const m=await metrics(cdp)
    const v=await page.evaluate(() => {
      const video=document.querySelector('video')
      const quality=video.getVideoPlaybackQuality()
      const rect=video.getBoundingClientRect()
      if (video.paused || video.error || window.failure || document.hidden || rect.width !== innerWidth || rect.height !== innerHeight
        || !document.querySelector('.dynamic-island').offsetHeight) throw Error('Playback or output mismatch')
      return {pos:video.currentTime,dropped:quality.droppedVideoFrames,frames:quality.totalVideoFrames}
    })
    return { ...v, ...m }
  }
  const start=await Promise.all(views.map(state))
  const before=await processes()
  const t=performance.now()
  await wait(duration)
  const after=await processes()
  const ms=performance.now()-t
  const end=await Promise.all(views.map(state))
  const delta=key=>end.reduce((sum,view,i)=>sum+view[key]-start[i][key],0)
  for (let i=0;i<2;i++) assert.ok(end[i].pos-start[i].pos>0.9*ms/1000,'Playback stalled')
  const cpu=pattern => after.filter(p=>pattern.test(p.type)).reduce((n,p)=>{
    const old=before.find(x=>x.id===p.id)
    return n+(old ? p.cpuTime-old.cpuTime : 0)
  },0)*100000/ms
  return [ms.toFixed(1),cpu(/./).toFixed(3),cpu(/gpu/i).toFixed(3),(delta('TaskDuration')*1000).toFixed(2),
    delta('LayoutCount'),delta('frames'),delta('dropped')]
}
try {
  console.log('codec,pair,arm,elapsedMs,cpuOneCorePct,gpuProcessCpuPct,taskMs,layouts,frames,dropped')
  for (const [codec,video] of [['h264',h264],['hevc',hevc]]) {
    for (let i=-2;i<pairs;i++) {
      // Negative pairs estimate A/A noise before starting the AB/BA series.
      for (const arm of i%2 ? ['B','A'] : ['A','B']) {
        const views=[]
        try {
          const root=arm==='A'||i<0 ? baseline : current
          for (const index of [0,1]) views.push(await open(root,pathToFileURL(video).href,index))
          const result=await sample(views)
          console.log([codec,i,arm,...result].join(','))
        } catch (error) {
          console.error('Failed playback sample:',codec,i,arm,error.message.split('\n')[0].replace(/file:.*$/,'[local]'))
          process.exitCode=1
          if (i<0) throw Error('Baseline failed')
        } finally {
          for (const {page} of views) await page.close()
        }
      }
    }
  }
} finally { await browser.close() }
