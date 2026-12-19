const { readFileSync } = require('node:fs')
const { execFileSync } = require('node:child_process')
const assert = require('node:assert/strict')

const { version } = require('../package.json')
const lock = require('../package-lock.json')
assert.match(version, /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/)
if (process.env.GITHUB_REF_TYPE === 'tag') {
  assert.equal(process.env.GITHUB_REF_NAME, version, 'Tag must match the committed version')
}
assert.equal(lock.version, version)
assert.equal(lock.packages[''].version, version)
assert.equal(require('../src-tauri/tauri.conf.json').version, version)
const metadata = JSON.parse(execFileSync('cargo', [
  'metadata', '--locked', '--no-deps', '--format-version', '1'
], { encoding: 'utf8' }))
for (const pkg of metadata.packages) assert.equal(pkg.version, version, pkg.name)

const notes = execFileSync(process.execPath, [
  'scripts/make-update-manifest.cjs', '--print-notes', '--version', version,
  '--changelog', 'CHANGELOG.md'
], { encoding: 'utf8' }).trim()
assert.ok(notes, 'Missing release notes in CHANGELOG.md')
assert.equal(readFileSync('docs/releases/' + version + '.md', 'utf8').replaceAll('\r\n', '\n').trim(), notes)
console.log('Verified SoundHotkeys ' + version)
