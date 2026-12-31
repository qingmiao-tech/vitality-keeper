import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const json = file => JSON.parse(fs.readFileSync(path.join(root,file),'utf8'))
const repo = 'qingmiao-tech/vitality-keeper'
const source = 'https://github.com/' + repo
export const version = json('package.json').version
const arches = ['aarch64','x64']
export const tag = 'v' + version
export const windows = ['x64-setup.exe','x64_en-US.msi'].map(suffix => 'vitality-keeper_' + version + '_' + suffix)
export const mac = arch => ['vitality-keeper_' + version + '_' + arch + '.dmg','vitality-keeper_' + arch + '.app.tar.gz']
export const signed = [...windows, ...arches.map(arch => mac(arch)[1])]
export const assets = [...signed,...signed.map(file => file + '.sig'),...arches.map(arch => mac(arch)[0])]
const platforms = {
  'windows-x86_64': windows[0],
  'darwin-aarch64': mac('aarch64')[1], 'darwin-aarch64-app': mac('aarch64')[1],
  'darwin-x86_64': mac('x64')[1], 'darwin-x86_64-app': mac('x64')[1]
}
const checksum = file => createHash('sha256').update(fs.readFileSync(file)).digest('hex')
const assert = (condition,message) => { if (!condition) throw Error(message) }

export function checkVersion(expected = tag) {
  const lock = json('package-lock.json')
  const tauri = json('src-tauri/tauri.conf.json')
  const cargo = fs.readFileSync(path.join(root,'src-tauri/Cargo.toml'),'utf8')
  const cargoLock = fs.readFileSync(path.join(root,'src-tauri/Cargo.lock'),'utf8')
  const pkgVersion = cargo.match(/^version\s*=\s*"([^"]+)"/m)?.[1]
  const lockedVersion = cargoLock.match(/name = "vitality-keeper"\r?\nversion = "([^"]+)"/)?.[1]
  assert(/^\d+\.\d+\.\d+$/.test(version) && expected === tag,'Tag and product versions must match: ' + tag)
  assert([lock.version,lock.packages[''].version,tauri.version,pkgVersion,lockedVersion].every(v => v === version),'Version mismatch in release metadata')
  const dashboard = fs.readFileSync(path.join(root,'src/dashboard.html'),'utf8')
  const displayed = [...dashboard.matchAll(/(?:id="(?:app-version-pill|app-version-display|update-status-meta)">[^<]*?v|\b(?:version|currentVersion):\s*')([\d.]+)/g)]
  assert(displayed.length > 0 && displayed.every(([,v]) => v === version),'Dashboard version mismatch')
  assert(tauri.bundle.windows.wix.version === version + '.0', 'MSI version mismatch')
  assert(tauri.plugins.updater.endpoints.includes(source + '/releases/latest/download/latest.json'),'Unexpected GitHub update endpoint')
  return tag
}

export function notes() {
  const file = path.join(root,'docs','release-notes-' + tag + '.md')
  if (fs.existsSync(file)) return fs.readFileSync(file,'utf8').trim()
  const log = fs.readFileSync(path.join(root,'CHANGELOG.md'),'utf8')
  const section = log.split(/^##\s+/m).find(s => [tag,version].includes(s.trim().split(/\s/)[0]))
  return section ? section.split(/\r?\n/).slice(1).join('\n').trim() : 'Vitality Keeper ' + tag
}

function requireFile(dir,name) {
  const file = path.join(dir,name)
  const stat = fs.lstatSync(file)
  assert(stat.isFile() && !stat.isSymbolicLink() && stat.size > 0, 'Missing or empty artifact: ' + name)
  return file
}

export function collect(target, bundle, out) {
  checkVersion()
  const windowsTarget = target === 'x86_64-pc-windows-msvc'
  assert(windowsTarget || ['aarch64-apple-darwin','x86_64-apple-darwin'].includes(target),'Unexpected target')
  const arch = target.startsWith('aarch64') ? 'aarch64' : 'x64'
  const names = windowsTarget ? windows : mac(arch)
  const locations = windowsTarget ? ['nsis','msi'] : ['dmg','macos']
  fs.mkdirSync(out,{recursive:true})
  const copy = (dir,from,to) => fs.copyFileSync(requireFile(dir,from),path.join(out,to),fs.constants.COPYFILE_EXCL)
  names.forEach((name,index) => {
    const dir = path.join(bundle,locations[index])
    const original = name.endsWith('.app.tar.gz') ? 'vitality-keeper.app.tar.gz' : name
    copy(dir,original,name)
    if (signed.includes(name)) copy(dir,original + '.sig',name + '.sig')
  })
}

export function manifest(dir, date = new Date().toISOString()) {
  for (const file of assets) requireFile(dir,file)
  const updates = {}
  for (const [platform,name] of Object.entries(platforms)) {
    const signature = fs.readFileSync(path.join(dir,name + '.sig'),'utf8').trim()
    assert(signature && !/\s/.test(signature),'Invalid signature format: ' + name)
    updates[platform] = {signature,url:source + '/releases/download/' + tag + '/' + name}
  }
  return { version:tag, notes:notes(), pub_date:date, platforms:updates }
}

export function verifyMacArchives(dir) {
  for (const arch of arches) {
    const archive = requireFile(dir,mac(arch)[1])
    const read = file => execFileSync('tar',['-xOf',archive,'vitality-keeper.app/Contents/'+file],{maxBuffer:128*1024*1024})
    const plist = read('Info.plist').toString('utf8')
    const id = plist.match(/<key>CFBundleIdentifier<\/key>\s*<string>([^<]+)<\/string>/)?.[1]
    const appVersion = plist.match(/<key>CFBundleShortVersionString<\/key>\s*<string>([^<]+)<\/string>/)?.[1]
    assert(id === json('src-tauri/tauri.conf.json').identifier && appVersion === version, 'Mac bundle metadata mismatch: '+arch)
    const binary = read('MacOS/vitality-keeper')
    const cpuType = arch === 'x64' ? 0x01000007 : 0x0100000c
    assert(binary.readUInt32LE(0) === 0xfeedfacf && binary.readUInt32LE(4) === cpuType, 'Mac binary architecture mismatch: '+arch)
  }
}

export function prepare(dir, verifier) {
  checkVersion(process.env.VITALITY_KEEPER_RELEASE_TAG || tag)
  assert(fs.readdirSync(dir).length === assets.length,'Staging must contain only the release bundles and signatures')
  const release = manifest(dir)
  execFileSync(verifier,signed.map(name => path.resolve(dir,name)),{stdio:'inherit'})
  verifyMacArchives(dir)
  if (process.platform === 'win32') {
    execFileSync('pwsh',['-NoProfile','-NonInteractive','-File',path.join(root,'scripts/verify-windows.ps1'),path.resolve(dir)],{stdio:'inherit'})
  }
  const index = path.join(dir,'latest.json')
  fs.writeFileSync(index,JSON.stringify(release,null,2)+'\n',{flag:'wx'})
  const sums = [...assets,'latest.json'].sort().map(file => checksum(path.join(dir,file))+'  '+file).join('\n')
  fs.writeFileSync(path.join(dir,'SHA256SUMS'),sums+'\n',{flag:'wx'})
}

export function verifyRemote(dir,release,{draft=true}={}) {
  assert(release.tagName === tag && release.isDraft === draft,'Unexpected release tag or publication state')
  // GitHub assigns the draft and every attachment one temporary URL segment.
  // Trust it only on the matching repository's draft, never in latest.json.
  const segment = release.url?.split('/').at(-1)
  assert(release.url === source + '/releases/tag/' + segment &&
    (segment === tag || (draft && /^untagged-[0-9a-f]+$/.test(segment))), 'Unexpected release URL')
  const files = [...assets,'latest.json','SHA256SUMS']
  assert(release.assets.length === files.length,'Unexpected release asset count')
  for (const name of files) {
    const remote = release.assets.find(asset => asset.name === name)
    const local = requireFile(dir,name)
    assert(remote && remote.state === 'uploaded' && remote.size === fs.statSync(local).size, 'Missing or incomplete upload: '+name)
    assert(remote.digest === 'sha256:' + checksum(local),'Remote checksum mismatch: '+name)
    assert(remote.url === source + '/releases/download/' + segment + '/' + name,'Unexpected download URL: '+name)
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [command, ...args] = process.argv.slice(2)
  switch (command) {
    case 'version': console.log(checkVersion(args[0] || tag));break
    case 'collect': collect(...args);break
    case 'prepare': prepare(...args);break
    case 'verify-remote':
    case 'verify-published': {
      const release = JSON.parse(execFileSync('gh',['release','view',tag,'--repo',repo,'--json','tagName,isDraft,url,assets'],{encoding:'utf8'}))
      verifyRemote(args[0],release,{draft:command==='verify-remote'})
      break
    }
    default: throw Error('Expected version, collect, prepare, verify-remote or verify-published')
  }
}
