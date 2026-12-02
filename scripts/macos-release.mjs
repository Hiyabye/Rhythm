// Parked Developer ID path. Its Tauri packaging flow needs a GPUI port.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const IDENTITY = /^Developer ID Application: .+ \(([A-Z0-9]{10})\)$/;

function run(command, args, { env, capture = false } = {}) {
  const result = spawnSync(command, args, { env: env ?? process.env, encoding: 'utf8', stdio: capture ? 'pipe' : 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${command} ${args[0]} failed (${result.status})${capture ? `:\n${result.stderr || result.stdout}` : ''}`);
  }
  // codesign and spctl report on stderr.
  return capture ? `${result.stdout}${result.stderr}` : '';
}

/** The expected signer; ad-hoc and development identities cannot be notarized. */
export function expectedSigner(env = process.env) {
  const identity = env.APPLE_SIGNING_IDENTITY?.trim();
  if (!identity) throw new Error('APPLE_SIGNING_IDENTITY is not set; refusing to produce or accept an unsigned or ad-hoc release.');
  const match = IDENTITY.exec(identity);
  if (!match) throw new Error('APPLE_SIGNING_IDENTITY must be a "Developer ID Application: Name (TEAMID)" identity; ad-hoc and development identities cannot be notarized.');
  return { identity, team: match[1] };
}

/** Validates credentials without printing them; returns what the release needs. */
export function preflight(env = process.env, { platform = process.platform, arch = process.arch, identities } = {}) {
  if (platform !== 'darwin' || arch !== 'arm64') throw new Error('Developer ID releases are built on Apple Silicon macOS only.');
  const { identity, team } = expectedSigner(env);
  const available = identities ?? run('security', ['find-identity', '-v', '-p', 'codesigning'], { capture: true });
  if (!available.includes(`"${identity}"`)) throw new Error('The Developer ID identity is not available in a keychain with its private key.');
  let notary;
  if (env.RHYTHM_NOTARY_PROFILE?.trim()) {
    notary = ['--keychain-profile', env.RHYTHM_NOTARY_PROFILE.trim()];
  } else if (env.APPLE_API_KEY && env.APPLE_API_ISSUER && env.APPLE_API_KEY_PATH) {
    notary = ['--key', env.APPLE_API_KEY_PATH, '--key-id', env.APPLE_API_KEY, '--issuer', env.APPLE_API_ISSUER];
  } else {
    throw new Error('Notarization credentials are missing: set RHYTHM_NOTARY_PROFILE (xcrun notarytool store-credentials) or APPLE_API_KEY, APPLE_API_ISSUER and APPLE_API_KEY_PATH.');
  }
  return { identity, team, notary };
}

/** Parses `codesign -dvv` output and rejects anything but a timestamped Developer ID hardened-runtime signature. */
export function checkSignature(details, { identity, team }, what, { runtime = true } = {}) {
  const authority = /^Authority=(.+)$/m.exec(details)?.[1];
  if (/^Signature=adhoc$/m.test(details) || authority !== identity) throw new Error(`${what} is not signed by ${identity}.`);
  if (/^TeamIdentifier=(.+)$/m.exec(details)?.[1] !== team) throw new Error(`${what} has the wrong team identifier.`);
  if (runtime && !/^CodeDirectory .*flags=0x[0-9a-f]+\([^)]*\bruntime\b[^)]*\)/m.test(details)) throw new Error(`${what} lacks the hardened runtime.`);
  if (!/^Timestamp=/m.test(details)) throw new Error(`${what} lacks a secure timestamp.`);
}

/** Gatekeeper must attribute the artifact to notarized Developer ID code. */
export function checkAssessment(output, what) {
  if (!/: accepted$/m.test(output) || !/^source=Notarized Developer ID$/m.test(output)) {
    throw new Error(`Gatekeeper did not accept ${what} as notarized Developer ID code:\n${output.trim()}`);
  }
}

function verifyApp(app, signer) {
  run('codesign', ['--verify', '--deep', '--strict', '--verbose=2', app], { capture: true });
  checkSignature(run('codesign', ['-dvv', app], { capture: true }), signer, 'Rhythm.app');
  checkSignature(run('codesign', ['-dvv', join(app, 'Contents/Resources/llama/metal/llama-server')], { capture: true }), signer, 'The bundled llama-server');
  const entitlements = run('codesign', ['-d', '--entitlements', '-', '--xml', app], { capture: true });
  if (entitlements.includes('com.apple.security.get-task-allow')) throw new Error('Rhythm.app carries the debugging entitlement get-task-allow.');
  run('xcrun', ['stapler', 'validate', app], { capture: true });
}

/** Verifies a DMG as a user receives it, including the app copied out of it. */
export function verifyDmg(dmg, signer) {
  run('hdiutil', ['verify', dmg], { capture: true });
  // A disk image carries no executable code, so the hardened runtime does not apply.
  checkSignature(run('codesign', ['-dvv', dmg], { capture: true }), signer, 'The DMG', { runtime: false });
  run('xcrun', ['stapler', 'validate', dmg], { capture: true });
  checkAssessment(run('spctl', ['-a', '-t', 'open', '--context', 'context:primary-signature', '-vv', dmg], { capture: true }), 'the DMG');
  const work = mkdtempSync(join(tmpdir(), 'rhythm-release-verify-'));
  const mount = join(work, 'mount');
  mkdirSync(mount);
  try {
    run('hdiutil', ['attach', '-readonly', '-nobrowse', '-noautoopen', '-mountpoint', mount, dmg], { capture: true });
    try {
      verifyApp(join(mount, 'Rhythm.app'), signer);
      const installed = join(work, 'Applications', 'Rhythm.app');
      run('ditto', [join(mount, 'Rhythm.app'), installed]);
      verifyApp(installed, signer);
      checkAssessment(run('spctl', ['-a', '-t', 'exec', '-vv', installed], { capture: true }), 'the copied Rhythm.app');
    } finally {
      run('hdiutil', ['detach', mount, '-quiet']);
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  console.error('The Developer ID release path targeted the Tauri bundler and has not been ported to the GPUI bundle.');
  process.exitCode = 1;
}
