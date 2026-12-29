// Local Windows preview only. A partial manifest must never replace the public latest.json.
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { checkVersion, notes, tag, windows } from './release-assets.mjs'

checkVersion(process.env.VITALITY_KEEPER_RELEASE_TAG || tag)
const target = process.env.CARGO_TARGET_DIR || fileURLToPath(new URL('../src-tauri/target', import.meta.url))
const bundle = path.resolve(target, 'release/bundle')
const files = windows.map((name, i) => path.join(bundle, ['nsis', 'msi'][i], name))
const file = files.find(f => fs.existsSync(f) && fs.existsSync(f + '.sig'))
if (!file) throw Error('A signed local Windows installer is required.')
const signature = fs.readFileSync(file + '.sig','utf8').trim()
if (!signature) throw Error('The release signature is empty.')
const manifest = {
  version: tag,
  notes: notes(),
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': {
      signature,
      url: 'https://github.com/qingmiao-tech/vitality-keeper/releases/download/' + tag + '/' + path.basename(file)
    }
  }
}
const output = path.join(bundle,'updater','latest.windows.json')
fs.mkdirSync(path.dirname(output), { recursive:true })
fs.writeFileSync(output, JSON.stringify(manifest,null,2) + '\n')
console.log('Windows preview only (not for publication): ' + output)
