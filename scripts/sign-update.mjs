import { createHash, createPrivateKey, createPublicKey, scryptSync, sign, timingSafeEqual } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { basename } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { verifyArtifact } from './verify-update.mjs';

// Only these fixed messages are safe to display in the CLI.
class SigningError extends Error {}

// libsodium scryptsalsa208sha256 pickparams. Keep u64 arithmetic exact
// until passing OpenSSL its scrypt options.
export function scryptOptions(opslimit, memlimit) {
  // Bound both the work and the memory requested by the key header.
  if (opslimit > (1n << 25n) || memlimit > (1n << 30n)) {
    throw new SigningError('Unsupported updater private key scrypt limits.');
  }
  const ops = opslimit < 32768n ? 32768n : opslimit;
  const r = 8n;
  const cpuLimited = ops < memlimit / 32n;
  const maxN = cpuLimited ? ops / (4n * r) : memlimit / (128n * r);
  let N = 2n;
  while (N * 2n <= maxN) N *= 2n;
  const maxRp = ops / (4n * N);
  const p = cpuLimited ? 1n : (maxRp > 0x3fffffffn ? 0x3fffffffn : maxRp) / r;
  const maxmem = 128n * r * (N + p + 2n);
  return { N: Number(N), r: Number(r), p: Number(p), maxmem: Number(maxmem) };
}

function requireVersion(version) {
  const match = typeof version === 'string' &&
    /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/.exec(version);
  if (!match || match[0] !== version || /(?:^|\.)0\d+(?:\.|$)/.test(match[1] ?? '')) {
    throw new SigningError('Invalid updater version. Use a semantic version such as 1.2.3.');
  }
}

function decodeBase64(text) {
  const bytes = Buffer.from(text ?? '', 'base64');
  if (!bytes.length || bytes.toString('base64') !== text) {
    throw new SigningError('Malformed updater private key.');
  }
  return bytes;
}

function readPrivateKey(privateKey, password) {
  const text = decodeBase64(String(privateKey ?? '').trim()).toString('utf8').trimEnd();
  const lines = text.split(/\r?\n/);
  if (lines.length !== 2 || !lines[0].startsWith('untrusted comment: ')) {
    throw new SigningError('Malformed updater private key.');
  }
  const bytes = decodeBase64(lines[1]);
  try {
    if (bytes.length !== 158) throw new SigningError('Malformed updater private key length.');
    const kdf = bytes.toString('latin1', 2, 4);
    if (bytes.toString('latin1', 0, 2) !== 'Ed' || bytes.toString('latin1', 4, 6) !== 'B2' ||
        (kdf !== 'Sc' && kdf !== '\0\0')) {
      throw new SigningError('Unsupported updater private key algorithm.');
    }
    const secret = bytes.subarray(54);
    if (kdf === 'Sc') {
      const options = scryptOptions(bytes.readBigUInt64LE(38), bytes.readBigUInt64LE(46));
      let mask;
      try {
        mask = scryptSync(password, bytes.subarray(6, 38), secret.length, options);
      } catch {
        throw new SigningError('Could not derive updater private key with scrypt.');
      }
      for (let i = 0; i < secret.length; i++) secret[i] ^= mask[i];
      mask.fill(0);
    }
    // RFC 8410 PKCS#8 encoding for an Ed25519 seed. The minisign secret
    // key holds the 32-byte seed followed by the 32-byte public key.
    const der = Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), secret.subarray(8, 40)]);
    try {
      const key = createPrivateKey({ key: der, format: 'der', type: 'pkcs8' });
      const { x } = createPublicKey(key).export({ format: 'jwk' });
      if (!timingSafeEqual(Buffer.from(x, 'base64url'), secret.subarray(40, 72))) {
        throw new SigningError('Updater private key validation failed. Check the password and key.');
      }
      return { key, id: Buffer.from(secret.subarray(0, 8)) };
    } finally {
      der.fill(0);
    }
  } finally {
    bytes.fill(0);
  }
}

/** Sign bytes in Tauri's base64-wrapped, prehashed minisign format. */
export function signArtifact({ bytes, fileName, version, privateKey, password = '', timestamp = Math.floor(Date.now() / 1000) }) {
  requireVersion(version);
  if (!fileName || /[/\\\t\r\n]/.test(fileName) || !Number.isSafeInteger(timestamp) || timestamp < 0) {
    throw new SigningError('Invalid updater signature file name or timestamp.');
  }
  const { key, id } = readPrivateKey(privateKey, password);
  const comment = `timestamp:${timestamp}\tfile:${fileName}\tversion:${version}`;
  const digest = createHash('blake2b512').update(bytes).digest();
  const signature = sign(null, digest, key);
  const global = sign(null, Buffer.concat([signature, Buffer.from(comment)]), key);
  const text = [
    'untrusted comment: signature from tauri secret key',
    Buffer.concat([Buffer.from('ED'), id, signature]).toString('base64'),
    'trusted comment: ' + comment,
    global.toString('base64'),
    '',
  ].join('\n');
  return Buffer.from(text).toString('base64');
}

export function signUpdateFile(file, version, env = process.env, timestamp) {
  requireVersion(version);
  const privateKey = env.RHYTHM_UPDATER_PRIVATE_KEY;
  const publicKey = env.RHYTHM_UPDATER_PUBKEY;
  if (!privateKey || !publicKey) {
    throw new SigningError('Set both RHYTHM_UPDATER_PRIVATE_KEY and RHYTHM_UPDATER_PUBKEY to sign an updater package.');
  }
  const fileName = basename(file);
  let bytes;
  try {
    bytes = readFileSync(file);
  } catch {
    throw new SigningError('Could not read updater package.');
  }
  const signature = signArtifact({
    bytes, fileName, version, privateKey, password: env.RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD, timestamp,
  });
  verifyArtifact({ bytes, fileName, signature, publicKey, version });
  try {
    writeFileSync(file + '.sig', signature);
  } catch {
    throw new SigningError('Could not write updater signature.');
  }
}

function main() {
  let values;
  try {
    ({ values } = parseArgs({ options: { file: { type: 'string' }, version: { type: 'string' } } }));
  } catch {
    // Do not echo argv, which could contain an accidentally pasted secret.
  }
  if (!values?.file || !values?.version) {
    throw new SigningError('Usage: node scripts/sign-update.mjs --file <path> --version <v>');
  }
  signUpdateFile(values.file, values.version);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    main();
  } catch (error) {
    console.error(error instanceof SigningError ? error.message : 'Could not sign updater package.');
    process.exitCode = 1;
  }
}
