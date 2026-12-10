// Checks the files that make up an in-app update before they are published:
// the installer's signature must verify against the public key baked into the
// app, and the manifest must describe exactly that installer. A mismatch here is
// what makes every installed copy report "update failed".
//
//   node scripts/verify-update-artifacts.mjs --dir <release folder> --manifest latest.json [--version 1.11.0]
//   node scripts/verify-update-artifacts.mjs --installer <setup.exe> --signature <setup.exe.sig> \
//     [--manifest latest.json] [--config src-tauri/tauri.conf.json] [--version 1.11.0]
import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { REQUIRED_PLATFORMS, missingManualInstallers } from './release-assets.mjs'

const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex')

/** Minisign files are a comment line followed by base64 data. */
function minisignBytes(text) {
  const line = text.split(/\r?\n/)[1]
  if (!line) throw new Error('The minisign data is missing.')
  return Buffer.from(line.trim(), 'base64')
}

export function parsePublicKey(pubkeyBase64) {
  const bytes = minisignBytes(Buffer.from(pubkeyBase64, 'base64').toString())
  if (bytes.length !== 42) throw new Error('The public key is not a minisign key.')
  return { id: bytes.subarray(2, 10), key: bytes.subarray(10, 42) }
}

export function parseSignature(signatureBase64) {
  const bytes = minisignBytes(Buffer.from(signatureBase64.trim(), 'base64').toString())
  if (bytes.length !== 74) throw new Error('The signature is not a minisign signature.')
  return { algorithm: bytes.subarray(0, 2).toString(), id: bytes.subarray(2, 10), signature: bytes.subarray(10, 74) }
}

/** True when `signatureBase64` signs `data` with the key in `pubkeyBase64`. */
export function verifySignature(data, signatureBase64, pubkeyBase64) {
  const pub = parsePublicKey(pubkeyBase64)
  const sig = parseSignature(signatureBase64)
  if (!pub.id.equals(sig.id)) return false
  const key = crypto.createPublicKey({ key: Buffer.concat([ED25519_SPKI_PREFIX, pub.key]), format: 'der', type: 'spki' })
  // "ED" signatures cover the BLAKE2b-512 hash of the file, "Ed" ones the file itself.
  const message = sig.algorithm === 'ED' ? crypto.createHash('blake2b512').update(data).digest() : data
  return crypto.verify(null, message, key, sig.signature)
}

/** Everything that must be true for installed apps to accept this update. */
export function checkUpdate({ installer, signatureText, manifest, pubkey, version }) {
  const problems = []
  if (!verifySignature(installer, signatureText, pubkey)) {
    problems.push('The installer does not match its signature for the app’s public key. Installed apps will reject it.')
  }
  if (manifest) {
    const platform = manifest.platforms?.['windows-x86_64']
    if (!platform) problems.push('The manifest has no windows-x86_64 entry.')
    else {
      if (platform.signature?.trim() !== signatureText.trim()) problems.push('The manifest signature differs from the .sig file.')
      if (!/^https:\/\//.test(platform.url ?? '')) problems.push('The manifest installer address is not an https link.')
    }
    if (version && manifest.version !== version) problems.push(`The manifest says version ${manifest.version}, expected ${version}.`)
    if (Number.isNaN(Date.parse(manifest.pub_date ?? ''))) problems.push('The manifest pub_date is not a valid date.')
  }
  return problems
}

/**
 * A whole multi-platform release: every required platform is in the manifest, and each one's file exists,
 * carries the signature the manifest quotes, and verifies against the app's public key.
 * `readAsset(name)` returns a file's bytes from the release folder, or undefined when it is missing.
 */
export function checkRelease({ manifest, readAsset, pubkey, version, requiredPlatforms = REQUIRED_PLATFORMS, assetNames = [] }) {
  const problems = []
  if (version && manifest.version !== version) problems.push(`The manifest says version ${manifest.version}, expected ${version}.`)
  if (Number.isNaN(Date.parse(manifest.pub_date ?? ''))) problems.push('The manifest pub_date is not a valid date.')

  for (const platform of requiredPlatforms) {
    if (!manifest.platforms?.[platform]) problems.push(`The manifest has no ${platform} entry.`)
  }
  for (const [platform, entry] of Object.entries(manifest.platforms ?? {})) {
    if (!/^https:\/\//.test(entry.url ?? '')) {
      problems.push(`${platform}: the manifest installer address is not an https link.`)
      continue
    }
    const name = decodeURIComponent(path.posix.basename(new URL(entry.url).pathname))
    const installer = readAsset(name)
    const signatureFile = readAsset(`${name}.sig`)
    if (!installer || !signatureFile) {
      problems.push(`${platform}: ${name} or its .sig file is missing from the release folder.`)
      continue
    }
    const signatureText = signatureFile.toString('utf8')
    if (entry.signature?.trim() !== signatureText.trim()) problems.push(`${platform}: the manifest signature differs from ${name}.sig.`)
    let valid = false
    try {
      valid = verifySignature(installer, signatureText, pubkey)
    } catch {
      /* a malformed key or signature is reported below as a failed check */
    }
    if (!valid) problems.push(`${platform}: ${name} does not match its signature for the app’s public key. Installed apps will reject it.`)
  }
  for (const label of missingManualInstallers(assetNames)) problems.push(`The ${label} is missing from the release folder.`)
  return problems
}

function args(argv) {
  const out = {}
  for (let i = 0; i < argv.length; i += 2) out[argv[i].replace(/^--/, '')] = argv[i + 1]
  return out
}

function report(problems, success) {
  if (problems.length) {
    for (const problem of problems) console.error(`✖ ${problem}`)
    process.exit(1)
  }
  console.log(success)
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const options = args(process.argv.slice(2))
  if (!options.dir && (!options.installer || !options.signature)) {
    console.error('Usage: node scripts/verify-update-artifacts.mjs --dir <release folder> --manifest latest.json [--config tauri.conf.json] [--version x.y.z]')
    console.error('   or: node scripts/verify-update-artifacts.mjs --installer <setup.exe> --signature <setup.exe.sig> [--manifest latest.json] [--config tauri.conf.json] [--version x.y.z]')
    process.exit(2)
  }
  const config = JSON.parse(fs.readFileSync(options.config ?? 'src-tauri/tauri.conf.json', 'utf8'))
  const pubkey = config.plugins.updater.pubkey
  if (options.dir) {
    const read = name => {
      const file = path.join(options.dir, name)
      return fs.existsSync(file) ? fs.readFileSync(file) : undefined
    }
    report(
      checkRelease({
        manifest: JSON.parse(fs.readFileSync(options.manifest ?? path.join(options.dir, 'latest.json'), 'utf8')),
        readAsset: read,
        pubkey,
        version: options.version,
        assetNames: fs.readdirSync(options.dir),
      }),
      '✔ Every platform’s installer, its signature and the manifest agree. Installed apps will accept this update.',
    )
  } else {
    report(
      checkUpdate({
        installer: fs.readFileSync(options.installer),
        signatureText: fs.readFileSync(options.signature, 'utf8'),
        manifest: options.manifest ? JSON.parse(fs.readFileSync(options.manifest, 'utf8')) : undefined,
        pubkey,
        version: options.version,
      }),
      '✔ The installer, its signature and the manifest agree. Installed apps will accept this update.',
    )
  }
}
