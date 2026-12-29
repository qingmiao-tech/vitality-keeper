import { execFileSync } from 'node:child_process'
import { appPage } from './fixture.mjs'

let generated
function sample() {
  generated ??= 'data:video/mp4;base64,' + execFileSync('ffmpeg', [
    '-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', 'testsrc2=size=128x72:rate=12:duration=8',
    '-an', '-c:v', 'libx264', '-preset', 'ultrafast', '-movflags', 'frag_keyframe+empty_moov', '-f', 'mp4', 'pipe:1'
  ]).toString('base64')
  return generated
}

export async function openBreak(browser, options = {}) {
  const { width = 1024, height = 720, url = sample(), ...settings } = options
  const page = await browser.newPage({ viewport: { width, height } })
  page.setDefaultTimeout(5500)
  await page.addInitScript(({ url, language = 'zh-CN', label = 'left', strategy = 'video', paused = false,
    muted = false, leader = null, reject = 0, source = true, fixed = 300000, strict = false, holdFrame = false, holdRecovery = false, virtualClock = false }) => {
    const config = { language, autoCheckUpdatesEnabled:false, autostartEnabled:false }
    const state = { sessionId:13, revision:1, leader, readyScreens:0, expectedScreens:2, paused, muted,
      fullscreen:true, fullscreenFitMode:'contain', strict, canPostpone:!strict, completed:false,
      breakStrategy:strategy, breakDurationSeconds:fixed/1000, fixedRemainingMs:fixed, videoDuration:0,
      videoPath:source ? 'video.mp4' : '', reason:source ? null : 'media.allDisabled',
      currentTime:0, anchorRevision:0, anchorMs:0, sampledAtMs:0, controlRevision:0, loopIndex:0 }
    const test = window.fixture = { state, handlers:{}, failures:[], actions:[], seeks:0, plays:0, closed:0, calls:[], sources:0 }
    if (virtualClock) {
      test.now=100
      Object.defineProperty(performance,'now',{value:()=>test.now})
      const schedule=window.setTimeout.bind(window)
      window.setTimeout=(callback,ms,...args)=>{
        if ([3000,6000,9000,12000].includes(ms)) {test.watchdog=callback;return 0}
        return schedule(callback,ms,...args)
      }
      document.addEventListener('timeupdate',event=>{
        if(event.isTrusted) event.stopImmediatePropagation()
      },true)
    }
    if (holdFrame) HTMLVideoElement.prototype.requestVideoFrameCallback = function (callback) {
      test.present = () => callback(performance.now(), {mediaTime:this.currentTime})
      return 1
    }
    addEventListener('error', e => test.failures.push(String(e.message)))
    addEventListener('unhandledrejection', e => test.failures.push(String(e.reason)))
    document.addEventListener('seeking', () => test.seeks++, true)
    const play = HTMLMediaElement.prototype.play
    HTMLMediaElement.prototype.play = function () {
      if (++test.plays <= reject) return Promise.reject(new DOMException('Blocked', 'NotAllowedError'))
      if (holdRecovery && test.plays === 2) {
        return new Promise((resolve,reject) => {
          test.allowPlayback = () => play.call(this).then(resolve,reject)
          test.denyPlayback = () => reject(new DOMException('Blocked','NotAllowedError'))
        })
      }
      return play.call(this)
    }
    test.emit = patch => test.handlers['break-media-state-changed']({payload: { ...state, ...patch }})
    test.change = (patch = {}, controls = false) => {
      Object.assign(state, patch)
      state.revision++
      if (controls) state.controlRevision++
      test.emit({})
      return { ...state }
    }
    window.__TAURI__ = {
      window:{getCurrentWindow:() => ({ label })},
      event:{listen:async (name, callback) => {test.handlers[name] = callback; return () => delete test.handlers[name]}},
      core:{convertFileSrc:() => {test.sources++;return url}, invoke:async (cmd, args) => {
        test.calls.push(cmd)
        if (cmd === 'get_app_config') return config
        if (cmd === 'get_break_media_state') return { ...state, language, copyStyle:'balanced' }
        if (cmd === 'close_breaks' || cmd === 'postpone_break') {test.closed++;return}
        if (cmd !== 'apply_break_media_intent_command') throw Error('Unknown command ' + cmd)
        const { sessionId, action } = args.request
        if (sessionId !== state.sessionId) throw Error('Unknown session')
        test.actions.push(action)
        switch (action.kind) {
          case 'ready': return test.change({ leader:state.leader || label, readyScreens:2,
            videoDuration:action.duration, anchorRevision:state.anchorRevision+1 })
          case 'setMuted': return test.change({muted:action.muted}, true)
          case 'setFullscreen': return test.change({fullscreen:action.fullscreen}, true)
          case 'setPaused': return test.change({paused:action.paused, currentTime:action.position,
            anchorRevision:state.anchorRevision+1}, true)
          case 'ended': case 'checkDeadline': return test.change({completed:true,paused:true,fixedRemainingMs:0},true)
          case 'progress':
            if(test.deferProgress) return new Promise(resolve=>{
              test.acknowledge=sampledAtMs=>resolve({...state,sampledAtMs})
            })
            return test.change({currentTime:action.position,anchorRevision:state.anchorRevision+1})
          case 'failed': return test.change({ videoPath:'', reason:'break.decodeFailed', breakStrategy:'fixed',
            readyScreens:0, leader:null },true)
          default: throw Error('Unknown intent')
        }
      }}
    }
  }, { url,...settings })
  await page.goto(appPage('break.html'))
  await page.waitForFunction(() => window.fixture.handlers['break-media-state-changed'] !== undefined)
  return page
}
