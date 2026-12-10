// Builds the static `latest.json` the Tauri updater reads from GitHub Releases.
// Kept separate from the build so the manifest can be regenerated for an
// already-built installer without rebuilding the app.

import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { findUpdaterAssets } from './release-assets.mjs'

export function parseArgs(argv) {
  const args = {}
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index]
    if (!token.startsWith('--')) continue
    const key = token.slice(2)
    const value = argv[index + 1]
    if (value === undefined || value.startsWith('--')) {
      args[key] = 'true'
    } else {
      args[key] = value
      index += 1
    }
  }
  return args
}

/**
 * `platforms` maps an updater platform ("linux-x86_64") to `{ assetName, signature }`. Without it, the
 * single `installerName` and `signature` describe the Windows installer.
 */
export function buildUpdateManifest({
  installerName,
  signature,
  version,
  tag,
  notes,
  date,
  repository = 'ritechoice23/edgepane',
  platforms,
}) {
  const entries = platforms ?? (installerName && signature ? { 'windows-x86_64': { assetName: installerName, signature } } : null)
  if (!entries || !version) {
    throw new Error('installerName, signature and version are required')
  }
  const cleanVersion = String(version).replace(/^v/, '')
  if (!/^\d+\.\d+\.\d+/.test(cleanVersion)) {
    throw new Error(`Invalid version: ${version}`)
  }

  const base = `https://github.com/${repository}/releases/download/${tag || `v${cleanVersion}`}`
  const manifestPlatforms = {}
  for (const [platform, { assetName, signature: text }] of Object.entries(entries)) {
    const cleanSignature = text?.trim()
    if (!assetName || !cleanSignature) throw new Error(`The updater signature for ${platform} is empty`)
    manifestPlatforms[platform] = { signature: cleanSignature, url: `${base}/${assetName}` }
  }

  return {
    version: cleanVersion,
    notes: notes || `EdgePane ${cleanVersion} is ready. See the release page for details.`,
    pub_date: date || new Date().toISOString(),
    platforms: manifestPlatforms,
  }
}

/** Reads each platform's installer and `.sig` from `directory` (the release workflow's collected files). */
export function platformsFromDirectory(directory) {
  const assets = findUpdaterAssets(readdirSync(directory))
  return Object.fromEntries(
    Object.entries(assets).map(([platform, assetName]) => [platform, { assetName, signature: readFileSync(join(directory, `${assetName}.sig`), 'utf8') }]),
  )
}

function changelogNotes(version) {
  let changelog
  try {
    changelog = readFileSync(new URL('../CHANGELOG.md', import.meta.url), 'utf8')
  } catch (error) {
    if (error.code === 'ENOENT') return undefined
    throw error
  }
  const heading = version.replace(/^v/, '')
  for (const section of changelog.split(/^##[ \t]+/m).slice(1)) {
    const endOfHeading = section.indexOf('\n')
    if (endOfHeading < 0) continue
    if (section.slice(0, endOfHeading).trim().split(/\s+/, 1)[0] === heading) {
      return section.slice(endOfHeading + 1).trim()
    }
  }
}

function main() {
  const args = parseArgs(process.argv.slice(2))
  // `--dir <folder>` covers every platform in the folder; `--installer` / `--signature` cover Windows alone.
  const required = args.dir ? ['version'] : ['installer', 'signature', 'version']
  for (const name of required) {
    if (!args[name]) throw new Error(`Missing required argument: --${name}`)
  }

  const manifest = buildUpdateManifest({
    ...(args.dir
      ? { platforms: platformsFromDirectory(args.dir) }
      : { installerName: basename(args.installer), signature: readFileSync(args.signature, 'utf8') }),
    version: args.version,
    tag: args.tag,
    notes: args.notes || changelogNotes(args.version),
    date: args.date,
    repository: args.repository || process.env.GITHUB_REPOSITORY,
  })

  const output = args.out || (args.dir ? join(args.dir, 'latest.json') : resolve(dirname(args.installer), 'latest.json'))
  writeFileSync(output, `${JSON.stringify(manifest, null, 2)}\n`)
  console.log(`Wrote ${output}`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) main()
