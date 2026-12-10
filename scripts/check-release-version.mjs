// Fails when the version files disagree with each other, with the release tag, or with the changelog.
// A mismatch ships installers named for one version that report another, and updates then loop forever.
//
//   node scripts/check-release-version.mjs [--tag v0.3.0]

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

export function cargoVersion(toml) {
  return /^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"/m.exec(toml)?.[1]
}

export function hasChangelogEntry(changelog, version) {
  return changelog.split(/^##[ \t]+/m).slice(1).some(section => section.split(/\s+/, 1)[0] === version)
}

/** `files` holds the text of package.json, tauri.conf.json, Cargo.toml and CHANGELOG.md. */
export function versionProblems({ packageJson, tauriConf, cargoToml, changelog }, tag) {
  const versions = {
    'package.json': JSON.parse(packageJson).version,
    'src-tauri/tauri.conf.json': JSON.parse(tauriConf).version,
    'src-tauri/Cargo.toml': cargoVersion(cargoToml),
  }
  const problems = []
  const [first] = Object.values(versions)
  for (const [file, version] of Object.entries(versions)) {
    if (!version) problems.push(`${file} has no version.`)
    else if (version !== first) problems.push(`${file} says ${version} but package.json says ${first}.`)
  }
  if (tag && tag.replace(/^v/, '') !== first) problems.push(`The tag ${tag} does not match version ${first}.`)
  if (first && !hasChangelogEntry(changelog, first)) problems.push(`CHANGELOG.md has no "## ${first}" section; the update card would show generic notes.`)
  return problems
}

function main() {
  const tagIndex = process.argv.indexOf('--tag')
  const tag = tagIndex > -1 ? process.argv[tagIndex + 1] : undefined
  const read = file => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8')
  const problems = versionProblems(
    { packageJson: read('package.json'), tauriConf: read('src-tauri/tauri.conf.json'), cargoToml: read('src-tauri/Cargo.toml'), changelog: read('CHANGELOG.md') },
    tag,
  )
  if (problems.length) {
    for (const problem of problems) console.error(`✖ ${problem}`)
    process.exit(1)
  }
  console.log('✔ The version files, the changelog and the tag agree.')
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) main()
