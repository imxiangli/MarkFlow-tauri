// Finish an existing tag without changing HEAD, creating a tag or starting a run.
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { assets, checkVersion, ciTargets, manifest, releaseConfig, repository, stage, targets, verifyPlatform } from './release-manifest.mjs'

const api = path => JSON.parse(execFileSync('gh', ['api', `repos/${repository}/${path}`], { encoding: 'utf8' }))
const gh = (...args) => execFileSync('gh', [...args, '--repo', repository], { stdio: 'inherit' })
const tagSha = tag => api(`commits/refs/tags/${tag}`).sha
const macs = targets.filter(t => t.platform.startsWith('darwin-')).map(t => t.platform)
const triple = platform => platform.slice('darwin-'.length) + '-apple-darwin'

export function findRun(runs, tag, sha) {
  const run = runs.find(r => r.head_branch === tag && r.head_sha === sha &&
    r.path === '.github/workflows/release.yml' && ['push', 'workflow_dispatch'].includes(r.event))
  if (!run) throw new Error(`未找到 ${tag} (${sha}) 对应的 Release 运行，请稍后重试`)
  return run
}

export function planBundles(artifacts) {
  const available = new Set(artifacts.filter(a => !a.expired).map(a => a.name))
  const download = targets.map(t => t.platform).filter(p => available.has('bundle-' + p))
  for (const { platform } of ciTargets(true)) {
    if (!download.includes(platform)) {
      throw new Error(`缺少 bundle-${platform}，请等待该任务完成或在原标签上重跑该任务`)
    }
  }
  return { download, build: macs.filter(p => !download.includes(p)) }
}

export function checkReleases(releases, tag) {
  const release = releases.find(r => r.tagName === tag)
  if (release && !release.isDraft) throw new Error(`${tag} 已公开发布，拒绝覆盖`)
  const latest = releases.find(r => r.isLatest)?.tagName
  if (latest && /^v\d+\.\d+\.\d+$/.test(latest) && latest.localeCompare(tag, 'en', { numeric: true }) > 0) {
    throw new Error(`最新版本 ${latest} 高于 ${tag}，拒绝回退`)
  }
  return release
}

function draftFor(tag) {
  const releases = execFileSync('gh', ['release', 'list', '--repo', repository, '--limit', '100',
    '--json', 'tagName,isLatest,isDraft'], { encoding: 'utf8' })
  return checkReleases(JSON.parse(releases), tag)
}

function signingKey() {
  const key = process.env.TAURI_SIGNING_PRIVATE_KEY || join(homedir(), '.tauri', 'markflow-updater.key')
  if (existsSync(key)) return resolve(key)
  if (process.env.TAURI_SIGNING_PRIVATE_KEY) return key
  throw new Error('请设置 TAURI_SIGNING_PRIVATE_KEY，使用与客户端公钥配对的更新私钥')
}

export function checkMac(platforms = macs) {
  if (process.platform !== 'darwin') throw new Error('请在 Mac 上构建 macOS 安装包')
  signingKey()
  const installed = execFileSync('rustup', ['target', 'list', '--installed'], { encoding: 'utf8' }).split(/\s+/)
  const missing = platforms.map(triple).filter(t => !installed.includes(t))
  if (missing.length) throw new Error(`请先运行 rustup target add ${missing.join(' ')}`)
}

function extractSource(tag, sha, temp) {
  // Do not check out the tag over the maintainer's work or run npm ci there.
  if (spawnSync('git', ['cat-file', '-e', sha + '^{commit}']).status !== 0) {
    execFileSync('git', ['fetch', '--no-tags', '--no-write-fetch-head', 'origin', 'refs/tags/' + tag], { stdio: 'inherit' })
  }
  const src = join(temp, 'src')
  mkdirSync(src)
  const archive = join(temp, 'source.tar')
  execFileSync('git', ['archive', '--format=tar', '--output', archive, sha])
  execFileSync('tar', ['-xf', archive, '-C', src])
  return src
}

function cachedMac(dir, platform, config) {
  if (!assets(platform, config).every(file => existsSync(join(dir, file)))) return false
  try {
    verifyPlatform(dir, platform, config)
    return true
  } catch (error) {
    console.warn(`本地 ${platform} 需要重新构建：${error.message}`)
    return false
  }
}

function buildMac(platforms, src, dir, config) {
  if (!platforms.length) return
  checkMac(platforms)
  const targetDir = resolve('src-tauri/target')
  const env = { ...process.env, CARGO_TARGET_DIR: targetDir }
  for (const key of ['TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD', 'MARKFLOW_UPDATE_URL', 'MARKFLOW_UPDATE_PUBKEY']) {
    delete env[key]
  }
  const npm = (args, extra) => execFileSync('npm', args, { cwd: src, stdio: 'inherit', env: { ...env, ...extra } })
  npm(['ci'])
  for (const platform of platforms) {
    const target = triple(platform)
    console.log(`正在本地构建 ${target}…`)
    npm(['run', 'tauri', '--', 'build', '--ci', '--target', target, '--no-bundle', '--', '--locked'])
    npm(['run', 'tauri', '--', 'bundle', '--ci', '--target', target, '--bundles', 'app,dmg'], {
      // The DMG bundler checks CI separately from --ci to skip Finder automation.
      CI: 'true',
      TAURI_SIGNING_PRIVATE_KEY: signingKey(),
      TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? ''
    })
    stage(platform, join(targetDir, target, 'release/bundle'), dir, config)
    verifyPlatform(dir, platform, config)
  }
}

function publish(tag, sha, runId, dir, files) {
  if (tagSha(tag) !== sha) throw new Error(`${tag} 已指向其他提交，停止发布`)
  if (api(`actions/runs/${runId}`).status !== 'completed') {
    throw new Error('原工作流仍在运行，请在它结束后再恢复发布，避免同时上传')
  }
  if (!draftFor(tag)) {
    gh('release', 'create', tag, '--verify-tag', '--draft', '--title', `MarkFlow ${tag}`, '--generate-notes')
  }
  gh('release', 'upload', tag, ...files.map(file => join(dir, file)), '--clobber')
  gh('release', 'edit', tag, '--draft=false', '--latest')
}

export async function resumeRelease(tag, { localMac, dryRun, prepareOnly, confirm }) {
  const sha = tagSha(tag)
  draftFor(tag)
  const dir = resolve('release', tag, sha)
  const temp = mkdtempSync(join(tmpdir(), 'markflow-release-'))
  try {
    const src = extractSource(tag, sha, temp)
    const config = releaseConfig(src)
    checkVersion(tag, repository, config)
    // Build both architectures while the new tag's Windows and Linux jobs run.
    if (localMac) buildMac(macs, src, dir, config)
    const { workflow_runs } = api(`actions/workflows/release.yml/runs?head_sha=${sha}`)
    const run = findRun(workflow_runs, tag, sha)
    console.log(`恢复 ${tag} · ${sha.slice(0, 8)} · ${run.html_url}`)
    if (localMac && run.status !== 'completed') {
      gh('run', 'watch', String(run.id), '--interval', '20', '--exit-status')
    }
    const { artifacts } = api(`actions/runs/${run.id}/artifacts`)
    const { download, build } = planBundles(artifacts)
    const missing = build.filter(p => !cachedMac(dir, p, config))
    console.log(`复用 CI：${download.join('、')}。本地待构建：${missing.join('、') || '无'}。`)
    if (dryRun) return console.log('演练完成，未构建、上传或发布。')
    buildMac(missing, src, dir, config)
    mkdirSync(dir, { recursive: true })
    for (const platform of download) {
      const dest = join(temp, platform)
      gh('run', 'download', String(run.id), '--name', 'bundle-' + platform, '--dir', dest)
      for (const file of assets(platform, config)) copyFileSync(join(dest, file), join(dir, file))
    }
    const update = manifest(dir, config.updater.pubkey, config)
    writeFileSync(join(dir, 'latest.json'), JSON.stringify(update, null, 2) + '\n')
    console.log(`四个平台的更新签名和版本已验证：${dir}`)
    if (prepareOnly || !(await confirm())) return console.log('文件已保存在本机，未上传或发布。')
    const files = [...targets.flatMap(t => assets(t.platform, config)), 'latest.json']
    publish(tag, sha, run.id, dir, files)
    console.log(`已发布 https://github.com/${repository}/releases/tag/${tag}`)
  } finally {
    rmSync(temp, { recursive: true, force: true })
  }
}
