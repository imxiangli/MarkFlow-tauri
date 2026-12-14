// Run "stage <platform>" on each runner. Only a complete release gets latest.json.
import { createHash, createPublicKey, verify } from 'node:crypto'
import { copyFileSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { basename, join } from 'node:path'

const read = (path) => readFileSync(path, 'utf8').trim()
export const repository = 'imxiangli/MarkFlow-tauri'
const releases = `https://github.com/${repository}/releases`

export const targets = [
  { platform: 'darwin-aarch64', os: 'macos-latest', bundles: 'app,dmg' },
  { platform: 'darwin-x86_64', os: 'macos-15-intel', bundles: 'app,dmg' },
  { platform: 'windows-x86_64', os: 'windows-latest', bundles: 'nsis' },
  { platform: 'linux-x86_64', os: 'ubuntu-24.04', bundles: 'appimage' }
]

export function ciTargets(localMac) {
  return targets.filter(({ platform }) => !localMac || !platform.startsWith('darwin-'))
}

// A recovery can be run from a newer checkout. Always use the tagged app's
// version, public key and filenames, even when the local branch has moved on.
export function releaseConfig(root = '.') {
  const { version } = JSON.parse(read(join(root, 'package.json')))
  const { version: appVersion, plugins: { updater } } = JSON.parse(read(join(root, 'src-tauri/tauri.conf.json')))
  const cargo = read(join(root, 'src-tauri/Cargo.toml')).match(/^version = "(.*)"/m)?.[1]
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
  return { version, appVersion, cargo, updater, platforms }
}

const current = releaseConfig()

export function checkVersion(tag, repo = repository, config = current) {
  const { version, appVersion, cargo, updater } = config
  if (!/^\d+\.\d+\.\d+$/.test(version) || tag !== `v${version}` || appVersion !== version || cargo !== version) {
    throw new Error(`版本不一致：标签 ${tag}，npm ${version}，Tauri ${appVersion}，Cargo ${cargo}`)
  }
  if (repo !== repository || updater.endpoints[0] !== `${releases}/latest/download/latest.json`) {
    throw new Error('发布仓库与客户端更新地址不匹配')
  }
}

// A DMG is for first install. Only the signed app archive is used by the updater.
export function assets(platform, config = current) {
  if (!Object.hasOwn(config.platforms, platform)) throw new Error(`未知平台 ${platform}`)
  const { source, asset = basename(source), installer } = config.platforms[platform]
  return [asset, asset + '.sig', ...(installer ? [basename(installer)] : [])]
}

export function stage(platform, bundle, dir, config = current) {
  const [asset, sig, dmg] = assets(platform, config)
  const { source, installer } = config.platforms[platform]
  mkdirSync(dir, { recursive: true })
  copyFileSync(join(bundle, source), join(dir, asset))
  copyFileSync(join(bundle, source + '.sig'), join(dir, sig))
  if (installer) copyFileSync(join(bundle, installer), join(dir, dmg))
}

// The Tauri CLI emits base64-encoded Minisign files. Verify the prehashed Ed25519
// signature and the trusted comment (including the version) before publishing.
function verifyPackage(path, signature, pubkey, version) {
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

export function verifyPlatform(dir, platform, config, pubkey = config.updater.pubkey) {
  const [asset, sig, installer] = assets(platform, config)
  if (installer && !statSync(join(dir, installer)).size) throw new Error(`安装包为空：${installer}`)
  const signature = read(join(dir, sig))
  verifyPackage(join(dir, asset), signature, pubkey, config.version)
  return { signature, url: `${releases}/download/v${config.version}/${asset}` }
}

export function manifest(dir, pubkey, config = current) {
  const { version, platforms } = config
  const entries = {}
  for (const platform of Object.keys(platforms)) {
    entries[platform] = verifyPlatform(dir, platform, config, pubkey)
  }
  return { version, notes: `MarkFlow v${version}`, pub_date: new Date().toISOString(), platforms: entries }
}

if (import.meta.main) {
  const [, , command, platform] = process.argv
  const tag = process.env.GITHUB_REF_TYPE === 'tag' ? process.env.GITHUB_REF_NAME : `v${current.version}`
  checkVersion(tag, process.env.GITHUB_REPOSITORY)
  if (command === 'stage') stage(platform, 'src-tauri/target/release/bundle', 'release')
  else if (command === 'manifest') writeFileSync('release/latest.json', JSON.stringify(manifest('release'), null, 2) + '\n')
  else if (command === 'matrix') console.log(JSON.stringify(ciTargets(platform === 'local')))
  else if (command !== 'check') throw new Error('用法：release-manifest.mjs check | matrix [local] | stage <platform> | manifest')
}
