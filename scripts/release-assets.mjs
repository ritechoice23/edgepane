// Which files from a build are published, and which one the in-app updater downloads on each platform.
// Shared by the release workflow's collect step, the manifest builder and the verifier so they cannot disagree.
//
//   node scripts/release-assets.mjs collect --version 0.3.0 [--target src-tauri/target] [--out release-assets]
//   node scripts/release-assets.mjs alias [--dir release-assets]

import { copyFileSync, existsSync, mkdirSync, readdirSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

/** The file each updater platform downloads. The macOS app is universal, so one archive serves both CPUs. */
export const UPDATER_ASSETS = [
  { platforms: ['windows-x86_64'], pattern: /_x64-setup\.exe$/, label: 'Windows installer' },
  { platforms: ['darwin-aarch64', 'darwin-x86_64'], pattern: /_universal\.app\.tar\.gz$/, label: 'macOS app archive' },
  { platforms: ['linux-x86_64'], pattern: /_amd64\.AppImage$/, label: 'Linux AppImage' },
]

/** Installers people download by hand. The updater never reads these. */
export const MANUAL_INSTALLERS = [
  { pattern: /_universal\.dmg$/, label: 'macOS disk image' },
  { pattern: /_amd64\.deb$/, label: 'Debian package' },
  { pattern: /\.x86_64\.rpm$/, label: 'RPM package' },
]

/**
 * The same installers under names that never change, so a link to
 * `releases/latest/download/<name>` always serves the newest release and nothing needs bumping.
 * The README and the website link to exactly these names (release-assets.test.mjs checks they do).
 * The updater keeps using the versioned files; these copies are for people.
 */
export const STABLE_INSTALLERS = [
  { pattern: /_x64-setup\.exe$/, name: 'EdgePane-windows-x64.exe', label: 'Windows installer' },
  { pattern: /_universal\.dmg$/, name: 'EdgePane-macos-universal.dmg', label: 'macOS disk image' },
  { pattern: /_amd64\.AppImage$/, name: 'EdgePane-linux-x64.AppImage', label: 'Linux AppImage' },
  { pattern: /_amd64\.deb$/, name: 'EdgePane-linux-x64.deb', label: 'Debian package' },
  { pattern: /\.x86_64\.rpm$/, name: 'EdgePane-linux-x64.rpm', label: 'RPM package' },
]

/** Which versioned file each stable name is a copy of. Throws when an installer is missing or ambiguous, so a link can never 404. */
export function stableAliases(names) {
  const problems = []
  const aliases = []
  for (const installer of STABLE_INSTALLERS) {
    const matches = names.filter(name => installer.pattern.test(name))
    if (matches.length !== 1) {
      problems.push(`${installer.label}: expected one file, found ${matches.length}${matches.length ? ` (${matches.join(', ')})` : ''}`)
      continue
    }
    aliases.push({ from: matches[0], to: installer.name })
  }
  if (problems.length) throw new Error(`The stable download names cannot be made.\n${problems.join('\n')}`)
  return aliases
}

export const REQUIRED_PLATFORMS = UPDATER_ASSETS.flatMap(asset => asset.platforms)

const isSignature = name => name.endsWith('.sig')

/** True for a file the release should carry. */
export function isPublishedAsset(name) {
  const base = releaseName(isSignature(name) ? name.slice(0, -4) : name, '0.0.0')
  if (UPDATER_ASSETS.some(asset => asset.pattern.test(base))) return true
  return !isSignature(name) && MANUAL_INSTALLERS.some(asset => asset.pattern.test(name))
}

/** Tauri names the macOS archive `EdgePane.app.tar.gz`; give it the version and CPU like the other files. */
export function releaseName(name, version) {
  const match = /^(.+)\.app\.tar\.gz(\.sig)?$/.exec(name)
  if (!match || match[1].endsWith('_universal')) return name
  return `${match[1]}_${version}_universal.app.tar.gz${match[2] ?? ''}`
}

/** Updater platform -> installer file name. Throws when a platform has no file, or more than one. */
export function findUpdaterAssets(names) {
  const found = {}
  const problems = []
  for (const asset of UPDATER_ASSETS) {
    const matches = names.filter(name => asset.pattern.test(name))
    if (matches.length !== 1) {
      problems.push(`${asset.label}: expected one file, found ${matches.length}${matches.length ? ` (${matches.join(', ')})` : ''}`)
      continue
    }
    for (const platform of asset.platforms) found[platform] = matches[0]
  }
  if (problems.length) throw new Error(`The release files are not complete.\n${problems.join('\n')}`)
  return found
}

/** Manual installers that are missing from `names`. */
export function missingManualInstallers(names) {
  return MANUAL_INSTALLERS.filter(asset => !names.some(name => asset.pattern.test(name))).map(asset => asset.label)
}

/** Every `bundle` folder a build left behind: `target/release/bundle` and `target/<triple>/release/bundle`. */
function bundleRoots(target) {
  const roots = [join(target, 'release', 'bundle')]
  for (const entry of readdirSync(target, { withFileTypes: true })) {
    if (entry.isDirectory() && entry.name !== 'release') roots.push(join(target, entry.name, 'release', 'bundle'))
  }
  return roots.filter(existsSync)
}

/** Published files found under the build output, as absolute paths. */
export function collectBundleFiles(target) {
  const files = []
  for (const root of bundleRoots(target)) {
    for (const kind of readdirSync(root)) {
      const folder = join(root, kind)
      if (!statSync(folder).isDirectory()) continue
      for (const name of readdirSync(folder)) {
        const path = join(folder, name)
        if (statSync(path).isFile() && isPublishedAsset(name)) files.push(path)
      }
    }
  }
  return files
}

/** Copy each installer in `dir` to its stable name. Run after the update manifest is written and verified: the manifest lists the versioned files only. */
function alias(dir) {
  const names = readdirSync(dir)
  for (const { from, to } of stableAliases(names)) {
    copyFileSync(join(dir, from), join(dir, to))
    console.log(`${to} is a copy of ${from}`)
  }
}

function main() {
  const [command, ...rest] = process.argv.slice(2)
  const args = {}
  for (let i = 0; i < rest.length; i += 2) args[rest[i].replace(/^--/, '')] = rest[i + 1]
  if (command === 'alias') return alias(resolve(args.dir ?? 'release-assets'))
  if (command !== 'collect' || !args.version) {
    console.error('Usage: node scripts/release-assets.mjs collect --version X.Y.Z [--target src-tauri/target] [--out release-assets]\n       node scripts/release-assets.mjs alias [--dir release-assets]')
    process.exit(2)
  }
  const version = args.version.replace(/^v/, '')
  const out = resolve(args.out ?? 'release-assets')
  // Leftovers from older builds sit in the same folders on a developer machine; only this version ships.
  const files = collectBundleFiles(resolve(args.target ?? 'src-tauri/target'))
    .map(file => ({ file, name: releaseName(file.split(/[\\/]/).pop(), version) }))
    .filter(({ name }) => name.includes(version))
  if (!files.length) {
    console.error(`No installers for ${version} were found. The build did not produce any files that belong in a release.`)
    process.exit(1)
  }
  mkdirSync(out, { recursive: true })
  for (const { file, name } of files) {
    copyFileSync(file, join(out, name))
    console.log(`Collected ${name}`)
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) main()
