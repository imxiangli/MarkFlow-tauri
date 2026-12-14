// pnpm release [patch|minor|major|x.y.z] [--local-macos] [--dry-run] [--skip-checks] [-y]
// pnpm release --resume vX.Y.Z [--prepare-only | --dry-run] [-y]
import { execFileSync, spawnSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { createInterface } from 'node:readline/promises'
import { parseArgs } from 'node:util'

function parts(version) {
  const numbers = version.split('.').map(Number)
  if (numbers.length !== 3 || numbers.join('.') !== version ||
      !numbers.every(n => Number.isSafeInteger(n) && n >= 0)) {
    throw new Error(`无法识别版本号 ${version}，请使用 patch、minor、major 或 x.y.z`)
  }
  return numbers
}

export function nextVersion(current, target = 'patch') {
  const [major, minor, patch] = parts(current)
  const bumps = new Map([
    ['patch', `${major}.${minor}.${patch + 1}`],
    ['minor', `${major}.${minor + 1}.0`],
    ['major', `${major + 1}.0.0`]
  ])
  const version = bumps.get(target) ?? target.replace(/^v/, '')
  const [a, b, c] = parts(version)
  if (a < major || (a === major && (b < minor || (b === minor && c <= patch)))) {
    throw new Error(`新版本必须高于 ${current}`)
  }
  return version
}

const git = (...args) => execFileSync('git', args, { encoding: 'utf8' }).trim()
function run(command, ...args) {
  execFileSync(command, args, { stdio: 'inherit', shell: process.platform === 'win32' && command === 'npm' })
}

function check(label, command, ...args) {
  console.log(`正在运行${label}…`)
  const result = spawnSync(command, args, { encoding: 'utf8', maxBuffer: 10 * 1024 * 1024 })
  if (result.error) throw result.error
  if (result.status !== 0) {
    console.error(result.stdout, result.stderr)
    throw new Error(`${label}失败，已停止发版`)
  }
}

function checkClean() {
  if (git('branch', '--show-current') !== 'main') throw new Error('请在 main 分支发版')
  if (git('status', '--porcelain')) throw new Error('请先提交要发布的代码，工作区仍有改动')
}

async function confirm(question) {
  const rl = createInterface({ input: process.stdin, output: process.stdout })
  try {
    const answer = await rl.question(question + ' [y/N] ')
    return /^y(es)?$/i.test(answer.trim())
  } finally {
    rl.close()
  }
}

async function release() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      'dry-run': { type: 'boolean' },
      'skip-checks': { type: 'boolean' },
      'local-macos': { type: 'boolean' },
      'prepare-only': { type: 'boolean' },
      resume: { type: 'string' },
      yes: { type: 'boolean', short: 'y' }
    }
  })
  if (positionals.length > 1) throw new Error('只能指定一个版本')
  const dryRun = values['dry-run'] || process.env.npm_config_dry_run === 'true'
  const localMac = values['local-macos']
  if (values.resume !== undefined) {
    if (positionals.length || localMac) throw new Error('--resume 不能与新版本或 --local-macos 同时使用')
    const version = values.resume.replace(/^v/, '')
    parts(version)
    const tag = 'v' + version
    const { resumeRelease } = await import('./release-local.mjs')
    return resumeRelease(tag, {
      dryRun, prepareOnly: values['prepare-only'],
      confirm: () => values.yes || confirm(`确认上传文件并公开发布已有标签 ${tag} 吗？`)
    })
  }
  if (values['prepare-only']) throw new Error('--prepare-only 需要指定 --resume vX.Y.Z')
  if (!dryRun) {
    checkClean()
    if (localMac) {
      const { checkMac } = await import('./release-local.mjs')
      checkMac()
      check('GitHub 登录检查', 'gh', 'auth', 'status', '--hostname', 'github.com', '--active')
    }
    run('git', 'pull', '--ff-only', 'origin', 'main')
  }
  const current = JSON.parse(readFileSync('package.json', 'utf8')).version
  const tag = 'v' + nextVersion(current, positionals[0])
  console.log(`MarkFlow v${current} → ${tag} · ${localMac ? '本地 macOS，CI 构建 Windows、Linux' : 'macOS、Windows、Linux'}`)
  if (git('tag', '--list', tag) || git('ls-remote', '--tags', 'origin', 'refs/tags/' + tag)) {
    throw new Error(`标签 ${tag} 已存在。如需继续发布，请运行 pnpm release --resume ${tag}`)
  }
  if (!values['skip-checks']) {
    if (!existsSync('node_modules/typescript')) run('npm', 'ci')
    check('类型检查', process.execPath, 'node_modules/typescript/bin/tsc', '--noEmit', '-p', 'tsconfig.json')
    const tests = readdirSync('tests').filter(file => file.endsWith('.test.ts'))
    check('前端和发版测试', process.execPath, '--test', ...tests.map(file => 'tests/' + file))
    check('Rust 测试', 'cargo', 'test', '--locked', '--manifest-path', 'src-tauri/Cargo.toml')
    console.log('全部检查通过。')
  }
  if (dryRun) {
    if (git('status', '--porcelain')) console.log('正式发版前请先提交工作区中的改动。')
    console.log('演练完成，未修改版本号、提交、打标签或推送。')
    return
  }
  if (!values.yes && !(await confirm(`确认推送 main 和 ${tag}，在 GitHub 公开发布吗？`))) return console.log('已取消发版。')
  checkClean()
  // The npm version hook updates Tauri, Cargo and both lockfiles in one commit.
  const message = localMac ? ['--message=%s\n\nMarkFlow-macOS: local'] : []
  run('npm', 'version', tag.slice(1), '--git-tag-version', '--tag-version-prefix=v', ...message)
  if (git('rev-parse', 'HEAD') !== git('rev-parse', tag + '^{commit}')) {
    throw new Error(`标签 ${tag} 未指向版本提交，已停止推送`)
  }
  try {
    run('git', 'push', '--atomic', 'origin', 'main', tag)
  } catch {
    throw new Error(`本地已生成 ${tag}。解决推送问题后重试 git push --atomic origin main ${tag}`)
  }
  console.log(`${tag} 已推送。打包进度 https://github.com/imxiangli/MarkFlow-tauri/actions/workflows/release.yml`)
  if (localMac) {
    console.log(`如中断，可运行 pnpm release --resume ${tag} 继续发布。`)
    const { resumeRelease } = await import('./release-local.mjs')
    await resumeRelease(tag, { localMac, confirm: () => true })
  }
}

if (import.meta.main) {
  release().catch(error => {
    console.error(error.message)
    process.exitCode = 1
  })
}
