import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { nextVersion } from '../scripts/release.mjs'

test('release accepts the RepoNook version arguments and defaults to patch', () => {
  assert.equal(nextVersion('1.2.9'), '1.2.10')
  assert.equal(nextVersion('1.2.9', 'patch'), '1.2.10')
  assert.equal(nextVersion('1.2.9', 'minor'), '1.3.0')
  assert.equal(nextVersion('1.2.9', 'major'), '2.0.0')
  assert.equal(nextVersion('1.2.9', '2.1.3'), '2.1.3')
  assert.equal(nextVersion('1.2.9', 'v1.2.10'), '1.2.10')
  for (const target of ['1.2.9', '1.2.8', '1.1.11', '0.3.11', '1.3', '1.02.10', '2.0.0-beta', 'latest']) {
    assert.throws(() => nextVersion('1.2.9', target))
  }
})

test('release only pushes the version commit and matching tag after confirmation', (t) => {
  const cwd = mkdtempSync(join(tmpdir(), 'markflow-release-'))
  t.after(() => rmSync(cwd, { recursive: true, force: true }))
  const git = (...args: string[]) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim()
  const run = (input: string, ...args: string[]) => spawnSync(process.execPath,
    ['scripts/release.mjs', '--skip-checks', ...args], { cwd, input, encoding: 'utf8' })
  mkdirSync(join(cwd, 'scripts'))
  mkdirSync(join(cwd, 'src-tauri'))
  const files = ['package.json', 'package-lock.json', 'src-tauri/tauri.conf.json', 'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock']
  for (const file of [...files, 'scripts/release.mjs', 'scripts/sync-version.mjs']) copyFileSync(file, join(cwd, file))
  git('init', '-q', '-b', 'main')
  git('config', 'user.name', 'MarkFlow Tests')
  git('config', 'user.email', 'test@example.invalid')
  git('config', 'commit.gpgSign', 'false')
  git('config', 'tag.gpgSign', 'false')
  git('add', '.')
  git('commit', '-qm', 'fixture')
  // All writes stay in this disposable directory, including the remote.
  git('init', '-q', '--bare', '.git/remote.git')
  git('remote', 'add', 'origin', join(cwd, '.git/remote.git'))
  git('push', '-q', 'origin', 'main')
  const before = git('rev-parse', 'HEAD')
  const tag = 'v' + nextVersion(JSON.parse(readFileSync(join(cwd, 'package.json'), 'utf8')).version)
  const preview = run('', '--dry-run', '-y')
  assert.equal(preview.status, 0, preview.stderr)
  assert.ok(preview.stdout.includes(tag))
  const cancel = run('n\n')
  assert.equal(cancel.status, 0, cancel.stderr)
  assert.match(cancel.stdout, /取消/)
  assert.equal(git('rev-parse', 'HEAD'), before)
  assert.equal(git('tag'), '')
  assert.equal(git('status', '--porcelain'), '')
  const dirty = join(cwd, 'scratch.md')
  writeFileSync(dirty, 'unsaved')
  assert.match(run('', '-y').stderr, /工作区/)
  rmSync(dirty)
  const result = run('y\n')
  assert.equal(result.status, 0, result.stderr)
  assert.equal(git('rev-parse', 'HEAD^'), before)
  assert.equal(git('status', '--porcelain'), '')
  assert.equal(git('tag'), tag)
  for (const ref of ['main', tag + '^{commit}']) {
    assert.equal(git('--git-dir=.git/remote.git', 'rev-parse', ref), git('rev-parse', 'HEAD'))
  }
  assert.deepEqual(git('diff', '--name-only', before, 'HEAD').split('\n').sort(), files.sort())
})
