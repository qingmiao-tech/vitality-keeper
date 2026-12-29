// Synthetic pages only. This measures the first verified compositor sample,
// not physical photons or native startup. No screen grabs are persisted.
import assert from 'node:assert/strict'
import path from 'node:path'
import fs from 'node:fs'
import os from 'node:os'
import {fileURLToPath, pathToFileURL} from 'node:url'
import {launch, openDashboard} from '../browser/fixture.mjs'

const { VK_BASELINE:base, VK_SYNTHETIC:media } = process.env
assert(base && media, 'Set VK_BASELINE to v0.2.6/src and VK_SYNTHETIC to the synthetic.ps1 output')
const sources = {A:base, B:fileURLToPath(new URL('../../src',import.meta.url))}
const files=['A','B','C'].map(key => pathToFileURL(path.join(media,key+'.mp4')))
for (const url of files) assert(fs.existsSync(url))
const pairs=Number(process.env.VK_PAIRS || 30)
assert(Number.isInteger(pairs) && pairs>0, 'VK_PAIRS must be a positive integer')
const cases=(process.env.VK_CASES || 'single,double,theme,repeat,refused').split(',')
const browser=await launch()
const cdp=await browser.newBrowserCDPSession()
const cpu=async()=>new Map((await cdp.send('SystemInfo.getProcessInfo')).processInfo.map(p=>[p.id,p.cpuTime]))
const viewport={width:960,height:540}
const maxWait=10000

async function prepareView(index) {
  const page=await browser.newPage({viewport})
  page.setDefaultTimeout(maxWait)
  await page.addInitScript(({urls,index})=>{
    if(location.protocol!=='file:') return
    const params=new URL(location.href).searchParams
    const url=urls[Number(params.get('selected'))]
    const count=Number(params.get('count'))
    const refused=params.get('refuse')==='true'
    const label='break_window_'+index
    const config={language:'zh-CN',copyStyle:'balanced',strictMode:false,fullscreen:true,breakStrategy:'video'}
    const state={...config,sessionId:1,sessionStartedAtMs:Date.now(),updatedAtMs:Date.now(),revision:1,
      leader:'break_window_0',readyScreens:count,expectedScreens:count,paused:false,muted:true,fullscreen:true,
      fullscreenFitMode:'contain',strict:false,canPostpone:true,completed:false,videoPath:'clip.mp4',
      currentTime:0,anchorRevision:0,anchorMs:0,sampledAtMs:0,controlRevision:0,loopIndex:0}
    const listeners={}
    const stats=window.receipt={plays:0,loads:0,reads:0,frames:0,failed:false}
    const play=HTMLMediaElement.prototype.play
    HTMLMediaElement.prototype.play=function(){
      if(++stats.plays===1 && refused) return Promise.reject(new DOMException('Blocked','NotAllowedError'))
      return play.call(this)
    }
    const descriptor=Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype,'src')
    Object.defineProperty(HTMLMediaElement.prototype,'src',{...descriptor,set(value){
      stats.loads++
      descriptor.set.call(this,value)
      this.requestVideoFrameCallback(()=>stats.frames++)
    }})
    window.__TAURI__={window:{getCurrentWindow:()=>({label})},event:{listen:async (k,fn)=>{listeners[k]=fn;return ()=>delete listeners[k]}},
      core:{convertFileSrc:()=>url,invoke:async(cmd,args)=>{
        if(cmd==='get_app_config') {stats.reads++;return config}
        if(cmd==='get_break_media_state') {stats.reads++;return {...state}}
        if(cmd!=='apply_break_media_intent_command') throw Error('Unexpected player command')
        const a=args.request.action
        if(a.kind==='failed'||a.kind==='reportLoadFailure') stats.failed=true
        if(a.kind==='reportDuration'||a.kind==='ready') state.videoDuration=state.breakDurationSeconds=a.duration
        if(a.kind==='setMuted') state.muted=a.muted
        state.revision++
        if(args.request.sessionStartedAtMs) listeners['break-media-state-changed']?.({payload:{...state}})
        return {...state}
      }}
    }
  },{urls:files.map(f=>f.href),index})
  return page
}

async function inspect(page,refused) {
  if(refused) {
    await page.locator('#audio-recover-overlay').waitFor({state:'visible',timeout:3000})
    // The gesture targets the video rather than assuming an overlay is a button.
    await page.locator('.media-vessel').click({position:{x:120,y:244},timeout:3000})
  }
  await page.waitForFunction(()=>{
    const video=document.querySelector('video')
    return receipt.frames>0 && !video.paused && video.currentTime>0 && !video.error && !document.hidden
  },null,{timeout:refused ? 2500 : maxWait})
  const deadline=performance.now()+1500
  do {
    const pixel=await page.screenshot({clip:{x:120,y:244,width:12,height:12},type:'png'})
    const color=await page.evaluate(async bytes=>{
      const bitmap=await createImageBitmap(new Blob([new Uint8Array(bytes)],{type:'image/png'}))
      const canvas=document.createElement('canvas')
      canvas.width=canvas.height=12
      const ctx=canvas.getContext('2d')
      ctx.drawImage(bitmap,0,0)
      bitmap.close()
      const [r,g,b]=ctx.getImageData(6,6,1,1).data
      if(receipt.failed) return 'failed'
      if(g>135 && g-r>65 && g-b>40) return 'B'
      if(r>135 && r-g>60 && r-b>60) return 'A'
      if(b>155 && b-r>65 && b-g>50) return 'C'
      return 'blank'
    },[...pixel])
    if(color!=='blank') return color
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>resolve())))
  } while(performance.now()<deadline)
  return 'blank'
}

// Each pair uses the same warm browser with fixed dashboard and output slots.
// New documents reset the application state without retaining prior players.
const slots=[]
let dashboard,begin
async function trial(src,scenario) {
  const count=scenario==='single'?1:2
  const views=[]
  const result={ok:0,ms:'',cpuMs:'',wrong:0,commands:0,loads:0,plays:0,reads:0,observed:0,reason:'none'}
  let app, before, work, t0
  try {
    if(!dashboard) {
      dashboard=await openDashboard(browser,{src,count:3,metadata:true,width:viewport.width,height:viewport.height})
      await dashboard.exposeFunction('beginTrial',chosen=>begin(chosen))
      slots.push(await prepareView(0),await prepareView(1))
    } else {
      await dashboard.goto(pathToFileURL(path.join(src,'dashboard.html')).href)
      await dashboard.waitForFunction(()=>fixture.calls.get_video_count>0)
    }
    app=dashboard
    await app.click('#nav-media')
    await app.locator('.playlist-next-button').nth(1).click()
    await app.waitForFunction(()=>fixture.app.nextVideoPath==='exercise-2.mp4')
    if(scenario==='theme') {
      await app.click('#nav-theme')
      await app.click('[data-theme-val="light"]')
      await app.waitForFunction(()=>fixture.app.theme==='light')
    }
    await app.click('#nav-home')
    begin=async chosen=>{
      result.commands++
      if(!work) work=(async()=>{
        if(scenario==='repeat') await new Promise(resolve=>setTimeout(resolve,1200))
        const selected=['exercise-1.mp4','exercise-2.mp4','exercise-3.mp4'].indexOf(chosen)
        if(selected!==1) result.wrong=1
        if(selected<0) throw Error('unknown selection')
        for(let screen=0;screen<count;screen++) {
          const view=slots[screen]
          views.push(view)
          const uri=pathToFileURL(path.join(src,'break.html'))
          uri.search=new URLSearchParams({selected,count,refuse:scenario==='refused'}).toString()
          await view.goto(uri.href,{waitUntil:'domcontentloaded'})
        }
        const reports=await Promise.allSettled(views.map(p=>inspect(p,scenario==='refused')))
        for (const report of reports) {
          if(report.status==='rejected') console.error('Screen observation:',scenario,report.reason.message.split('\n')[0].replace(/file:.*$/,'[local]'))
        }
        const displayed=reports.filter(r=>r.status==='fulfilled' && ['A','B','C'].includes(r.value))
        if(displayed.some(r=>r.value!=='B')) result.wrong=1
        result.observed=displayed.length
        if(result.wrong) result.reason='wrong-frame'
        else if(displayed.length!==count) result.reason=reports.some(r=>r.value==='blank')?'blank':'no-frame'
        else {result.ok=1;result.ms=Math.round(performance.now()-t0)}
      })().catch(()=>{result.reason='launch-error'})
      await work
    }
    before=await cpu()
    t0=performance.now()
    await app.evaluate(async repeat=>{
      const start=document.querySelector('#btn-start-break-now')
      start.click()
      if(repeat){await new Promise(resolve=>setTimeout(resolve,260));start.click()}
    },scenario==='repeat')
    await app.waitForFunction(()=>fixture.calls.start_break_now_command>0)
    for(let i=0; !work && i<100; i++) await new Promise(resolve=>setTimeout(resolve,10))
    if(!work) throw Error('No bridge dispatch')
    await work
    const after=await cpu()
    result.cpuMs=Math.round([...after].reduce((acc,[id,t])=>acc+t-(before.get(id)||0),0)*1000)
    result.commands=await app.evaluate(()=>fixture.calls.start_break_now_command)
    for(const p of views){
      const stats=await p.evaluate(()=>window.receipt)
      for(const field of ['loads','plays','reads']) result[field]+=stats[field]
    }
  } catch (error) {
    result.ok=0
    result.ms=''
    result.reason=before?'bridge-error':'setup-error'
    console.error('Probe failed:',scenario,error.name,error.message.split('\n')[0].replace(/file:.*$/,'[local]'))
  } finally {
    // A navigation or setup timeout can leave that target unusable. Keep the
    // failed row, then rebuild exactly the same number of slots for the next trial.
    if (result.reason==='setup-error' || result.reason==='bridge-error') {
      for (const p of slots.splice(0)) await p.close()
      await dashboard?.close()
      dashboard = null
    } else {
      for (const p of views) await p.goto('about:blank')
    }
  }
  return result
}

try {
  console.log('case,pair,arm,ok,ms,cpuMs,wrong,commands,loads,plays,reads,observed,reason')
  for(let i=0;i<pairs;i++) {
    for(const scenario of cases) {
      if(os.freemem()<1536*1024*1024) throw Error('Resource guard: insufficient available memory')
      assert(['single','double','theme','repeat','refused'].includes(scenario))
      for(const arm of i%2?['B','A']:['A','B']) {
        const data=await trial(sources[arm],scenario)
        console.log([scenario,i+1,arm,...Object.values(data)].join(','))
        const knownMismatch=arm==='A' && scenario==='theme' && data.reason==='wrong-frame' && data.observed===2
        if(!data.ok && !knownMismatch) process.exitCode=1
        if(arm==='B' && data.ok && (data.commands!==1 || data.loads!==data.observed || data.plays!==data.observed*(scenario==='refused'?2:1))) {
          console.error('Unexpected duplicate',scenario,i+1)
          process.exitCode=1
        }
      }
    }
  }
} finally {
  for(const page of slots) await page.close()
  await dashboard?.close()
  await browser.close()
}
