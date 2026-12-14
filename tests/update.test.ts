import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import { updatePercent, watchUpdateIdle } from '../src/shared/update.ts'
import { checkVersion, manifest, stage } from '../scripts/release-manifest.mjs'

test('download progress handles unknown length and clamps at 100%', () => {
  const u = { status: 'downloading' as const, currentVersion: '1.0.0', source: '', downloaded: 70 }
  assert.equal(updatePercent(u), null)
  assert.equal(updatePercent({ ...u, total: 200 }), 35)
  assert.equal(updatePercent({ ...u, total: 60 }), 100)
})

test('restart waits for stable idle, revokes idle on input and stops on cancellation', (t) => {
  t.mock.timers.enable({ apis: ['Date', 'setInterval'] })
  const events = new EventTarget()
  const reports: boolean[] = []
  let idle = false
  const stop = watchUpdateIdle(events, () => idle, (value) => reports.push(value))
  const tick = (ms: number) => t.mock.timers.tick(ms)
  tick(5000)
  idle = true
  tick(2750)
  events.dispatchEvent(new Event('keydown'))
  tick(2750)
  assert.deepEqual(reports, [])
  tick(250)
  assert.deepEqual(reports, [true])
  events.dispatchEvent(new Event('pointerdown'))
  assert.deepEqual(reports, [true, false])
  tick(3000)
  idle = false
  tick(250)
  assert.deepEqual(reports, [true, false, true, false])
  stop()
  idle = true
  tick(4000)
  assert.equal(reports.length, 4)
})

const { version } = JSON.parse(readFileSync('package.json', 'utf8'))
const config = JSON.parse(readFileSync('src-tauri/tauri.conf.json', 'utf8'))
test('only a matching tag can publish to the configured repository', () => {
  assert.equal(config.bundle.createUpdaterArtifacts, true)
  assert.equal(config.plugins.updater.requireSignedVersion, true)
  checkVersion(`v${version}`, 'imxiangli/MarkFlow-tauri')
  assert.throws(() => checkVersion('v0.0.0-invalid'))
  assert.throws(() => checkVersion(`v${version}`, 'other/repo'))
})

test('the npm version hook updates the app and both Cargo files without a Git checkout', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'markflow-version-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  mkdirSync(join(root, 'src-tauri'))
  const files = ['src-tauri/tauri.conf.json', 'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock']
  for (const file of files) copyFileSync(file, join(root, file))
  writeFileSync(join(root, 'package.json'), '{"version":"12.34.56"}')
  execFileSync(process.execPath, [fileURLToPath(new URL('../scripts/sync-version.mjs', import.meta.url))], { cwd: root })
  const read = (file: string) => readFileSync(join(root, file), 'utf8')
  assert.equal(JSON.parse(read(files[0])).version, '12.34.56')
  for (const file of files.slice(1)) {
    assert.match(read(file), /name = "markflow-tauri"\r?\nversion = "12\.34\.56"/)
    assert.equal(read(file).split('12.34.56').length, 2)
  }
})

function signedBundles(root: string) {
  const dir = join(root, 'release')
  const key = join(root, 'test.key')
  const signer = (...args: string[]) => execFileSync(process.execPath, [
    'node_modules/@tauri-apps/cli/tauri.js', 'signer', ...args
  ], { stdio: 'pipe' })
  signer('generate', '--ci', '-w', key)
  const pubkey = readFileSync(key + '.pub', 'utf8').trim()
  const targets = {
    'darwin-aarch64': 'macos/MarkFlow.app.tar.gz',
    'darwin-x86_64': 'macos/MarkFlow.app.tar.gz',
    'windows-x86_64': `nsis/MarkFlow_${version}_x64-setup.exe`,
    'linux-x86_64': `appimage/MarkFlow_${version}_amd64.AppImage`
  }
  const sign = (file: string, v: string) => signer('sign', '-f', key, '-p', '', '--app-version', v, file)
  for (const [platform, file] of Object.entries(targets)) {
    const path = join(root, file)
    mkdirSync(dirname(path), { recursive: true })
    writeFileSync(path, platform)
    sign(path, version)
    if (platform.startsWith('darwin')) {
      mkdirSync(join(root, 'dmg'), { recursive: true })
      copyFileSync(path, join(root, 'dmg', `MarkFlow_${version}_${platform === 'darwin-aarch64' ? 'aarch64' : 'x64'}.dmg`))
    }
    if (platform === 'linux-x86_64') assert.throws(() => manifest(dir, pubkey), /ENOENT/)
    stage(platform, root, dir)
  }
  return { dir, pubkey, sign, targets }
}

test('stage all four platforms, verify Tauri signatures and reject partial or altered releases', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'markflow-updater-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const { dir, pubkey, sign, targets } = signedBundles(root)
  const result = manifest(dir, pubkey)
  assert.equal(result.version, version)
  assert.deepEqual(Object.keys(result.platforms), Object.keys(targets))
  const expected = [
    'MarkFlow_aarch64.app.tar.gz', 'MarkFlow_x64.app.tar.gz',
    `MarkFlow_${version}_x64-setup.exe`, `MarkFlow_${version}_amd64.AppImage`
  ]
  for (const [i, platform] of Object.keys(targets).entries()) {
    const entry = result.platforms[platform]
    assert.equal(entry.url, `https://github.com/imxiangli/MarkFlow-tauri/releases/download/v${version}/${expected[i]}`)
    assert.equal(entry.signature, readFileSync(join(dir, expected[i] + '.sig'), 'utf8').trim())
  }
  assert.throws(() => manifest(dir), /公钥/)
  const first = join(dir, expected[0])
  writeFileSync(first, 'changed')
  assert.throws(() => manifest(dir, pubkey), /签名验证失败/)
  sign(first, '0.0.0')
  assert.throws(() => manifest(dir, pubkey), /版本不匹配/)
  rmSync(first + '.sig')
  assert.throws(() => manifest(dir, pubkey), /ENOENT/)
})

test('resume uses the tagged source and cached Mac files, and publishes only after confirmation',
  { skip: process.platform === 'win32' }, (t) => {
    const root = mkdtempSync(join(tmpdir(), 'markflow-resume-'))
    t.after(() => rmSync(root, { recursive: true, force: true }))
    const { dir, pubkey } = signedBundles(root)
    const cwd = join(root, 'repo')
    mkdirSync(join(cwd, 'src-tauri'), { recursive: true })
    const git = (...args: string[]) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim()
    git('init', '-q', '-b', 'main')
    git('config', 'user.name', 'MarkFlow Tests')
    git('config', 'user.email', 'test@example.invalid')
    const app = structuredClone(config)
    app.plugins.updater.pubkey = pubkey
    writeFileSync(join(cwd, 'src-tauri/tauri.conf.json'), JSON.stringify(app))
    copyFileSync('src-tauri/Cargo.toml', join(cwd, 'src-tauri/Cargo.toml'))
    writeFileSync(join(cwd, 'package.json'), JSON.stringify({ version }))
    git('add', '.')
    git('commit', '--no-gpg-sign', '-qm', 'release')
    const sha = git('rev-parse', 'HEAD')
    const tag = 'v' + version
    const output = join(cwd, 'release', tag, sha)
    mkdirSync(output, { recursive: true })
    for (const file of ['MarkFlow_aarch64.app.tar.gz', 'MarkFlow_aarch64.app.tar.gz.sig', `MarkFlow_${version}_aarch64.dmg`]) {
      copyFileSync(join(dir, file), join(output, file))
    }
    writeFileSync(join(output, 'unexpected.txt'), 'do not publish')
    writeFileSync(join(cwd, 'package.json'), '{"version":"0.0.1"}')
    const before = git('status', '--porcelain')
    // Every GitHub operation is local to this fixture, including draft and upload calls.
    writeFileSync(join(root, 'gh'), `#!/bin/sh
set -eu
echo "$*" >> ../calls
case "$1 $2" in
  "release list") echo '[]' ;;
  "api "*/commits/refs/tags/${tag}) echo '{"sha":"${sha}"}' ;;
  "api "*/workflows/release.yml/runs*) echo '{"workflow_runs":[{"id":42,"event":"push","head_branch":"${tag}","head_sha":"${sha}","path":".github/workflows/release.yml","status":"completed"}]}' ;;
  "api "*/runs/42/artifacts) echo '{"artifacts":[{"name":"bundle-windows-x86_64"},{"name":"bundle-linux-x86_64"},{"name":"bundle-darwin-x86_64"}]}' ;;
  "api "*/runs/42) echo '{"status":"completed"}' ;;
  "run download") test "$3" = 42; mkdir -p "$7"; cp ../release/* "$7/" ;;
  "release create"|"release upload"|"release edit") test "$3" = ${tag} ;;
  *) exit 1 ;;
esac
`, { mode: 0o755 })
    const script = fileURLToPath(new URL('../scripts/release.mjs', import.meta.url))
    const run = (input: string, ...args: string[]) => execFileSync(process.execPath, [script, '--resume', tag, ...args], {
      cwd, env: { ...process.env, PATH: root + ':' + process.env.PATH }, input, encoding: 'utf8'
    })
    const calls = () => readFileSync(join(root, 'calls'), 'utf8')
    run('', '--dry-run')
    assert.doesNotMatch(calls(), /run download/)
    run('', '--prepare-only', '-y')
    assert.equal(JSON.parse(readFileSync(join(output, 'latest.json'), 'utf8')).version, version)
    run('n\n')
    assert.doesNotMatch(calls(), /release (create|upload|edit)/)
    run('y\n')
    assert.match(calls(), /release create .*--verify-tag --draft/)
    assert.match(calls(), /release upload .*latest.json/)
    assert.match(calls(), /release edit .*--draft=false --latest/)
    assert.doesNotMatch(calls(), /unexpected.txt|--name bundle-darwin-aarch64/)
    assert.equal(git('rev-parse', 'HEAD'), sha)
    assert.equal(git('tag'), '')
    assert.equal(git('status', '--porcelain'), before)
  })
