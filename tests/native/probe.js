// This file is injected before the document and only in a hidden diagnostic profile.
(() => {
  const probe=window.vkProbe={sourceSets:0,plays:0,frames:0}
  const proto=HTMLMediaElement.prototype
  const source=Object.getOwnPropertyDescriptor(proto,'src')
  Object.defineProperty(proto,'src',{ ...source, set(value) {
    if(this.id==='meditation-video') probe.sourceSets++
    source.set.call(this,value)
  }})
  const play=proto.play
  proto.play=function() {
    if(this.id==='meditation-video' && ++probe.plays===1 && window.vkRefuseOnce) {
      return Promise.reject(new DOMException('QA autoplay policy','NotAllowedError'))
    }
    return play.call(this)
  }
  const request=HTMLVideoElement.prototype.requestVideoFrameCallback
  if(request) HTMLVideoElement.prototype.requestVideoFrameCallback=function(callback) {
    return request.call(this,(time,frame)=>{
      if (this.id==='meditation-video' && !probe.frames++) probe.source=this.currentSrc
      callback(time,frame)
    })
  }
})()
