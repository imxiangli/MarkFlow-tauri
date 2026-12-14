// Run "stage <platform>" on each runner. Only the final job writes latest.json.
import { createHash, createPublicKey, verify } from 'node:crypto'
import { copyFileSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { basename, join } from 'node:path'

const read = (path) => readFileSync(path, 'utf8').trim()
const { version } = JSON.parse(read('package.json'))
const { version: appVersion, plugins: { updater } } = JSON.parse(read('src-tauri/tauri.conf.json'))
const repository = 'imxiangli/MarkFlow-tauri'
const releases = `https://github.com/${repository}/releases`

export function checkVersion(tag, repo = repository) {
  const cargo = read('src-tauri/Cargo.toml').match(/^version = "(.*)"/m)?.[1]
  if (!/^\d+\.\d+\.\d+$/.test(version) || tag !== `v${version}` || appVersion !== version || cargo !== version) {
    throw new Error(`版本不一致：标签 ${tag}，npm ${version}，Tauri ${appVersion}，Cargo ${cargo}`)
  }
  if (repo !== repository || updater.endpoints[0] !== `${releases}/latest/download/latest.json`) {
    throw new Error('发布仓库与客户端更新地址不匹配')
  }
}

// A DMG is for first install. Only the signed app archive is used by the updater.
const mac = (arch) => ({
  source: 'macos/MarkFlow.app.tar.gz',
  asset: `MarkFlow_${arch}.app.tar.gz`,
  installer: `dmg/MarkFlow_${version}_${arch}.dmg`
})
const platforms = {
  'darwin-aarch64': mac('aarch64'),
  'darwin-x86_64': mac('x64'),
  'windows-x86_64': { source: `nsis/MarkFlow_${version}_x64-setup.exe` },
  'linux-x86_64': { source: `appimage/MarkFlow_${version}_amd64.AppImage` }
}

export function stage(platform, bundle, dir) {
  if (!Object.hasOwn(platforms, platform)) throw new Error(`未知平台 ${platform}`)
  const { source, asset = basename(source), installer } = platforms[platform]
  mkdirSync(dir, { recursive: true })
  for (const suffix of ['', '.sig']) copyFileSync(join(bundle, source + suffix), join(dir, asset + suffix))
  if (installer) copyFileSync(join(bundle, installer), join(dir, basename(installer)))
}

// The Tauri CLI emits base64-encoded Minisign files. Verify the prehashed Ed25519
// signature and the trusted comment (including the version) before publishing.
function verifyPackage(path, signature, pubkey) {
  const lines = (value) => Buffer.from(value, 'base64').toString().split(/\r?\n/)
  const key = Buffer.from(lines(pubkey)[1] ?? '', 'base64')
  const [, data, comment, global] = lines(signature)
  const signed = Buffer.from(data ?? '', 'base64')
  const trusted = comment?.slice('trusted comment: '.length)
  if (key.length !== 42 || signed.length !== 74 || signed.toString('ascii', 0, 2) !== 'ED' ||
      !key.subarray(2, 10).equals(signed.subarray(2, 10)) || !comment?.startsWith('trusted comment: ') ||
      !trusted.split('\t').includes(`version:${version}`)) {
    throw new Error(`签名格式、公钥或版本不匹配：${path}`)
  }
  const publicKey = createPublicKey({
    format: 'jwk', key: { kty: 'OKP', crv: 'Ed25519', x: key.subarray(10).toString('base64url') }
  })
  const digest = createHash('blake2b512').update(readFileSync(path)).digest()
  const sig = signed.subarray(10)
  if (!verify(null, digest, publicKey, sig) ||
      !verify(null, Buffer.concat([sig, Buffer.from(trusted)]), publicKey, Buffer.from(global ?? '', 'base64'))) {
    throw new Error(`签名验证失败：${path}`)
  }
}

export function manifest(dir, pubkey = updater.pubkey) {
  const entries = {}
  for (const [platform, { source, asset = basename(source), installer }] of Object.entries(platforms)) {
    if (installer && !statSync(join(dir, basename(installer))).size) throw new Error(`安装包为空：${installer}`)
    const path = join(dir, asset)
    const signature = read(path + '.sig')
    verifyPackage(path, signature, pubkey)
    entries[platform] = { signature, url: `${releases}/download/v${version}/${asset}` }
  }
  return { version, notes: `MarkFlow v${version}`, pub_date: new Date().toISOString(), platforms: entries }
}

if (import.meta.main) {
  const [, , command, platform] = process.argv
  const tag = process.env.GITHUB_REF_TYPE === 'tag' ? process.env.GITHUB_REF_NAME : `v${version}`
  checkVersion(tag, process.env.GITHUB_REPOSITORY)
  if (command === 'stage') stage(platform, 'src-tauri/target/release/bundle', 'release')
  else if (command === 'manifest') writeFileSync('release/latest.json', JSON.stringify(manifest('release'), null, 2) + '\n')
  else if (command !== 'check') throw new Error('用法：release-manifest.mjs check | stage <platform> | manifest')
}
