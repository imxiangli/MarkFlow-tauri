// npm version updates package.json and package-lock.json before this hook.
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'

const { version } = JSON.parse(readFileSync('package.json', 'utf8'))
const files = [
  ['src-tauri/tauri.conf.json', /("version": ")[^"]+"/],
  ['src-tauri/Cargo.toml', /^(version = ")[^"]+"/m],
  ['src-tauri/Cargo.lock', /(^name = "markflow-tauri"\r?\nversion = ")[^"]+"/m]
]
for (const [path, pattern] of files) {
  const text = readFileSync(path, 'utf8')
  if (!pattern.test(text)) throw new Error(`未找到版本号：${path}`)
  writeFileSync(path, text.replace(pattern, `$1${version}"`))
}
if (existsSync('.git') && !['', 'false'].includes(process.env.npm_config_git_tag_version)) {
  execFileSync('git', ['add', '--', ...files.map(([path]) => path)])
}
