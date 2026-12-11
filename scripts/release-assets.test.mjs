import assert from 'node:assert/strict'
import crypto from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'
import test from 'node:test'
import { buildUpdateManifest, platformsFromDirectory } from './create-update-manifest.mjs'
import { cargoVersion, versionProblems } from './check-release-version.mjs'
import { STABLE_INSTALLERS, collectBundleFiles, findUpdaterAssets, isPublishedAsset, missingManualInstallers, releaseName, stableAliases } from './release-assets.mjs'
import { checkRelease } from './verify-update-artifacts.mjs'

const files = [
  'EdgePane_0.3.0_x64-setup.exe',
  'EdgePane_0.3.0_x64-setup.exe.sig',
  'EdgePane_0.3.0_universal.app.tar.gz',
  'EdgePane_0.3.0_universal.app.tar.gz.sig',
  'EdgePane_0.3.0_universal.dmg',
  'EdgePane_0.3.0_amd64.AppImage',
  'EdgePane_0.3.0_amd64.AppImage.sig',
  'EdgePane_0.3.0_amd64.deb',
  'EdgePane-0.3.0-1.x86_64.rpm',
]

test('each updater platform maps to exactly one installer', () => {
  assert.deepEqual(findUpdaterAssets(files), {
    'windows-x86_64': 'EdgePane_0.3.0_x64-setup.exe',
    'darwin-aarch64': 'EdgePane_0.3.0_universal.app.tar.gz',
    'darwin-x86_64': 'EdgePane_0.3.0_universal.app.tar.gz',
    'linux-x86_64': 'EdgePane_0.3.0_amd64.AppImage',
  })
})

test('a release missing a platform, or carrying two files for one, is refused', () => {
  const withoutMac = files.filter(name => !name.includes('universal.app'))
  assert.throws(() => findUpdaterAssets(withoutMac), /macOS app archive: expected one file, found 0/)
  assert.throws(() => findUpdaterAssets([...files, 'EdgePane_0.2.0_amd64.AppImage']), /Linux AppImage: expected one file, found 2/)
  assert.deepEqual(missingManualInstallers(files), [])
  assert.deepEqual(missingManualInstallers(files.filter(name => !name.endsWith('.deb'))), ['Debian package'])
})

test('only installers and updater signatures are published', () => {
  assert.equal(isPublishedAsset('EdgePane_0.3.0_x64-setup.exe.sig'), true)
  assert.equal(isPublishedAsset('EdgePane_0.3.0_universal.dmg'), true)
  assert.equal(isPublishedAsset('EdgePane_0.3.0_universal.dmg.sig'), false)
  assert.equal(isPublishedAsset('EdgePane'), false)
  assert.equal(isPublishedAsset('edgepane.exe'), false)
})

test('the macOS archive gets the version and CPU in its name, other files keep theirs', () => {
  assert.equal(releaseName('EdgePane.app.tar.gz', '0.3.0'), 'EdgePane_0.3.0_universal.app.tar.gz')
  assert.equal(releaseName('EdgePane.app.tar.gz.sig', '0.3.0'), 'EdgePane_0.3.0_universal.app.tar.gz.sig')
  assert.equal(releaseName('EdgePane_0.3.0_universal.app.tar.gz', '0.3.0'), 'EdgePane_0.3.0_universal.app.tar.gz')
  assert.equal(releaseName('EdgePane_0.3.0_amd64.deb', '0.3.0'), 'EdgePane_0.3.0_amd64.deb')
})

test('bundle files are found for both plain and per-target builds', () => {
  const target = mkdtempSync(join(tmpdir(), 'edgepane-target-'))
  try {
    for (const [folder, name] of [
      ['release/bundle/nsis', 'EdgePane_0.3.0_x64-setup.exe'],
      ['release/bundle/nsis', 'EdgePane_0.3.0_x64-setup.exe.sig'],
      ['universal-apple-darwin/release/bundle/macos', 'EdgePane.app.tar.gz'],
      ['universal-apple-darwin/release/bundle/dmg', 'EdgePane_0.3.0_universal.dmg'],
      ['universal-apple-darwin/release/bundle/dmg', 'bundle_dmg.sh'],
    ]) {
      mkdirSync(join(target, folder), { recursive: true })
      writeFileSync(join(target, folder, name), 'x')
    }
    mkdirSync(join(target, 'release/bundle/macos/EdgePane.app'), { recursive: true })
    mkdirSync(join(target, 'debug'), { recursive: true })
    const found = collectBundleFiles(target).map(path => path.split(/[\\/]/).pop()).sort()
    assert.deepEqual(found, ['EdgePane.app.tar.gz', 'EdgePane_0.3.0_universal.dmg', 'EdgePane_0.3.0_x64-setup.exe', 'EdgePane_0.3.0_x64-setup.exe.sig'])
  } finally {
    rmSync(target, { recursive: true, force: true })
  }
})

// A throwaway key pair that produces signatures in the same format as `tauri signer`.
const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519')
const rawPublic = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32)
const keyId = Buffer.from('0a7737c4abe72542', 'hex')
const b64 = buffer => buffer.toString('base64')
const pubkey = b64(Buffer.from(`untrusted comment: minisign public key\n${b64(Buffer.concat([Buffer.from('Ed'), keyId, rawPublic]))}\n`))
const sign = data => {
  const signature = crypto.sign(null, crypto.createHash('blake2b512').update(data).digest(), privateKey)
  return b64(Buffer.from(`untrusted comment: signature\n${b64(Buffer.concat([Buffer.from('ED'), keyId, signature]))}\ntrusted comment: file:x\nglobal\n`))
}

function releaseFolder() {
  const directory = mkdtempSync(join(tmpdir(), 'edgepane-release-'))
  for (const name of files) {
    if (name.endsWith('.sig')) continue
    const bytes = Buffer.from(`bytes of ${name}`)
    writeFileSync(join(directory, name), bytes)
    if (findUpdaterNames.has(name)) writeFileSync(join(directory, `${name}.sig`), sign(bytes))
  }
  return directory
}
const findUpdaterNames = new Set(['EdgePane_0.3.0_x64-setup.exe', 'EdgePane_0.3.0_universal.app.tar.gz', 'EdgePane_0.3.0_amd64.AppImage'])

test('a manifest built from a release folder covers every platform and passes verification', () => {
  const directory = releaseFolder()
  try {
    const manifest = buildUpdateManifest({ platforms: platformsFromDirectory(directory), version: 'v0.3.0', date: '2026-12-10T10:00:00.000Z' })
    assert.deepEqual(Object.keys(manifest.platforms), ['windows-x86_64', 'darwin-aarch64', 'darwin-x86_64', 'linux-x86_64'])
    assert.equal(manifest.platforms['darwin-aarch64'].url, manifest.platforms['darwin-x86_64'].url)
    assert.match(manifest.platforms['linux-x86_64'].url, /\/releases\/download\/v0\.3\.0\/EdgePane_0\.3\.0_amd64\.AppImage$/)

    const readAsset = name => (readdirSync(directory).includes(name) ? readFileSync(join(directory, name)) : undefined)
    const check = overrides => checkRelease({ manifest, readAsset, pubkey, version: '0.3.0', assetNames: readdirSync(directory), ...overrides })
    assert.deepEqual(check({}), [])

    const tampered = name => (name === 'EdgePane_0.3.0_amd64.AppImage' ? Buffer.from('replaced after signing') : readAsset(name))
    assert.match(check({ readAsset: tampered }).join('\n'), /linux-x86_64: EdgePane_0\.3\.0_amd64\.AppImage does not match its signature/)

    const incomplete = { ...manifest, platforms: { 'windows-x86_64': manifest.platforms['windows-x86_64'] } }
    assert.match(check({ manifest: incomplete }).join('\n'), /no darwin-aarch64 entry[\s\S]*no linux-x86_64 entry/)
    assert.match(check({ version: '0.4.0' }).join('\n'), /expected 0\.4\.0/)
    assert.match(check({ assetNames: ['EdgePane_0.3.0_x64-setup.exe'] }).join('\n'), /Debian package is missing/)
  } finally {
    rmSync(directory, { recursive: true, force: true })
  }
})

test('version files must agree with each other, the tag and the changelog', () => {
  const files = { packageJson: '{"version":"0.3.0"}', tauriConf: '{"version":"0.3.0"}', cargoToml: '[package]\nname = "x"\nversion = "0.3.0"\n[dependencies]\nfoo = { version = "9.9.9" }', changelog: '## Unreleased\n\n## 0.3.0\nNotes' }
  assert.equal(cargoVersion(files.cargoToml), '0.3.0')
  assert.deepEqual(versionProblems(files, 'v0.3.0'), [])
  assert.match(versionProblems({ ...files, tauriConf: '{"version":"0.2.0"}' }, 'v0.3.0').join('\n'), /tauri\.conf\.json says 0\.2\.0/)
  assert.match(versionProblems(files, 'v0.4.0').join('\n'), /tag v0\.4\.0 does not match/)
  assert.match(versionProblems({ ...files, changelog: '## 0.2.0\nOld' }, undefined).join('\n'), /no "## 0\.3\.0" section/)
})

test('every installer gets a version-free copy, and the updater files and signatures do not', () => {
  assert.deepEqual(stableAliases(files), [
    { from: 'EdgePane_0.3.0_x64-setup.exe', to: 'EdgePane-windows-x64.exe' },
    { from: 'EdgePane_0.3.0_universal.dmg', to: 'EdgePane-macos-universal.dmg' },
    { from: 'EdgePane_0.3.0_amd64.AppImage', to: 'EdgePane-linux-x64.AppImage' },
    { from: 'EdgePane_0.3.0_amd64.deb', to: 'EdgePane-linux-x64.deb' },
    { from: 'EdgePane-0.3.0-1.x86_64.rpm', to: 'EdgePane-linux-x64.rpm' },
  ])
  for (const { name } of STABLE_INSTALLERS) assert.ok(!/\d+\.\d+\.\d+/.test(name), `${name} must not contain a version`)
})

test('a missing or doubled installer stops the release instead of publishing a link that 404s', () => {
  assert.throws(() => stableAliases(files.filter(name => !name.endsWith('.deb'))), /Debian package: expected one file, found 0/)
  assert.throws(() => stableAliases([...files, 'EdgePane_0.2.0_amd64.deb']), /Debian package: expected one file, found 2/)
})

test('the alias command copies the files into the release folder and leaves the originals', () => {
  const dir = mkdtempSync(join(tmpdir(), 'edgepane-alias-'))
  try {
    for (const name of files) writeFileSync(join(dir, name), name)
    const run = spawnSync(process.execPath, [join(import.meta.dirname, 'release-assets.mjs'), 'alias', '--dir', dir], { encoding: 'utf8' })
    assert.equal(run.status, 0, run.stderr)
    const after = readdirSync(dir)
    for (const name of files) assert.ok(after.includes(name), `${name} is kept`)
    for (const { name, pattern } of STABLE_INSTALLERS) {
      assert.ok(after.includes(name), `${name} is made`)
      const original = files.find(file => pattern.test(file))
      assert.equal(readFileSync(join(dir, name), 'utf8'), original)
    }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('the README and the website link to the latest release by the published names, never to a pinned version', () => {
  const published = new Set(STABLE_INSTALLERS.map(({ name }) => name))
  const root = join(import.meta.dirname, '..')
  for (const file of ['README.md', 'website/lib/site.ts']) {
    const text = readFileSync(join(root, file), 'utf8')
    assert.ok(!/releases\/download\/v/.test(text), `${file} links to a pinned version; use releases/latest/download`)
    const linked = [...text.matchAll(/EdgePane[-_][\w.-]*\.(?:exe|dmg|AppImage|deb|rpm)/g)].map(match => match[0])
    assert.deepEqual(new Set(linked), published, `${file} must link every installer, by its stable name`)
  }
})
