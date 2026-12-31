import assert from 'node:assert/strict'
import test from 'node:test'
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { assets, checkVersion, collect, mac, manifest, tag, verifyRemote, windows } from '../scripts/release-assets.mjs'

const useDir = t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(),'vk-test-release-'))
  t.after(() => fs.rmSync(dir, { recursive:true, force:true }))
  return dir
}

test('release metadata agrees with all locks, signed installers and the release tag', () => {
  assert.equal(checkVersion(),tag)
  assert.throws(() => checkVersion('v0.0.0-mismatch'))
})

test('a Windows-only or incomplete macOS release cannot generate latest', t => {
  const dir = useDir(t)
  for (const file of assets) {
    assert.throws(() => manifest(dir))
    fs.writeFileSync(path.join(dir,file),file)
  }
  const {platforms} = manifest(dir)
  for (const [target,file] of [['windows-x86_64',windows[0]],['darwin-x86_64',mac('x64')[1]],['darwin-aarch64',mac('aarch64')[1]]]) {
    const info = platforms[target]
    assert.equal(info.signature,file+'.sig')
    assert.equal(info.url,'https://github.com/qingmiao-tech/vitality-keeper/releases/download/'+tag+'/'+file)
    if (target.startsWith('darwin')) assert.deepEqual(platforms[target+'-app'],info)
  }
  fs.writeFileSync(path.join(dir,mac('x64')[1]+'.sig'),' ')
  assert.throws(() => manifest(dir))
})

test('a draft requires exact artifact names, upload status, sizes, digests and URLs', t => {
  const dir = useDir(t)
  const root = 'https://github.com/qingmiao-tech/vitality-keeper/releases/'
  const release = {tagName:tag,isDraft:true,url:root+'tag/'+tag,assets:[...assets,'latest.json','SHA256SUMS'].map(name => {
    fs.writeFileSync(path.join(dir,name),name)
    return {name,state:'uploaded',size:name.length,digest:'sha256:'+createHash('sha256').update(name).digest('hex'),
      url:root+'download/'+tag+'/'+name}
  })}
  verifyRemote(dir,release)
  for (const change of [{name:'wrong'},{state:'new'},{size:0},{url:'https://example.org/'},{digest:null}]) {
    const bad = structuredClone(release)
    Object.assign(bad.assets[0],change)
    assert.throws(() => verifyRemote(dir,bad))
  }
  assert.throws(() => verifyRemote(dir,{...release,isDraft:false}))
  assert.throws(() => verifyRemote(dir,{...release,assets:release.assets.slice(1)}))

  const slug = 'untagged-0123456789abcdefabcd'
  const draft = {...release,url:root+'tag/'+slug,assets:release.assets.map(asset=>({
    ...asset,url:root+'download/'+slug+'/'+asset.name
  }))}
  verifyRemote(dir,draft)
  assert.throws(() => verifyRemote(dir,{...draft,tagName:'v0.0.0'}))
  assert.throws(() => verifyRemote(dir,{...draft,url:'https://example.org/releases/tag/'+slug}))
  assert.throws(() => verifyRemote(dir,{...draft,url:root+'tag/untagged-feedface'}))
  for (const suffix of ['untagged-other','untagged-abc/..','v0.0.1',slug+'?redirect']) {
    const invalid={...draft,url:root+'tag/'+suffix,assets:draft.assets.map(a=>({...a,url:root+'download/'+suffix+'/'+a.name}))}
    assert.throws(() => verifyRemote(dir,invalid))
  }
  const mixed=structuredClone(draft)
  mixed.assets[0].url=release.assets[0].url
  assert.throws(() => verifyRemote(dir,mixed))
  verifyRemote(dir,{...release,isDraft:false},{draft:false})
  assert.throws(() => verifyRemote(dir,draft,{draft:false}))
  assert.throws(() => verifyRemote(dir,{...draft,isDraft:false},{draft:false}))
})

test('collection keeps both Mac targets separate and refuses to overwrite files', t => {
  const dir = useDir(t)
  const out = path.join(dir,'staged')
  for (const sub of ['dmg','macos']) fs.mkdirSync(path.join(dir,sub))
  for (const [target,arch] of [['x86_64','x64'],['aarch64','aarch64']]) {
    const [dmg,tar] = mac(arch)
    fs.writeFileSync(path.join(dir,'dmg',dmg),arch)
    for (const suffix of ['', '.sig']) fs.writeFileSync(path.join(dir,'macos','vitality-keeper.app.tar.gz'+suffix),arch)
    collect(target+'-apple-darwin',dir,out)
    assert.equal(fs.readFileSync(path.join(out,tar),'utf8'),arch)
    assert.throws(() => collect(target+'-apple-darwin',dir,out))
  }
  assert.throws(() => collect('unknown',dir,out))
})
