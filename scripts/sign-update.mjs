import { createHash, createPrivateKey, scryptSync, sign, timingSafeEqual } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { basename } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { verifyArtifact } from './verify-update.mjs';

// RFC 7693 BLAKE2b compression constants. Node's OpenSSL binding exposes
// BLAKE2b-512 only. The minisign checksum uses BLAKE2b-256 (a different
// initialization), and its fixed 74-byte input needs just one final block.
const iv = [
  0x6a09e667f3bcc908n, 0xbb67ae8584caa73bn, 0x3c6ef372fe94f82bn, 0xa54ff53a5f1d36f1n,
  0x510e527fade682d1n, 0x9b05688c2b3e6c1fn, 0x1f83d9abfb41bd6bn, 0x5be0cd19137e2179n,
];
const permutations = [
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
  [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
  [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
  [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
  [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
  [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
  [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
  [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
  [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
  [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
const wordMask = (1n << 64n) - 1n;
const rotateRight = (word, bits) => (word >> bits) | ((word << (64n - bits)) & wordMask);

function keyChecksum(algorithm, keyAndId) {
  const block = Buffer.alloc(128);
  algorithm.copy(block);
  keyAndId.copy(block, algorithm.length);
  const words = Array.from({ length: 16 }, (_, i) => block.readBigUInt64LE(i * 8));
  block.fill(0);
  const state = [...iv, ...iv];
  const parameters = 0x01010020n; // fanout=1, depth=1, key length=0, digest length=32
  state[0] ^= parameters;
  state[12] ^= BigInt(algorithm.length + keyAndId.length);
  state[14] ^= wordMask; // final block

  function mix(a, b, c, d, first, second) {
    state[a] = (state[a] + state[b] + first) & wordMask;
    state[d] = rotateRight(state[d] ^ state[a], 32n);
    state[c] = (state[c] + state[d]) & wordMask;
    state[b] = rotateRight(state[b] ^ state[c], 24n);
    state[a] = (state[a] + state[b] + second) & wordMask;
    state[d] = rotateRight(state[d] ^ state[a], 16n);
    state[c] = (state[c] + state[d]) & wordMask;
    state[b] = rotateRight(state[b] ^ state[c], 63n);
  }
  for (let round = 0; round < 12; round++) {
    const s = permutations[round % permutations.length];
    mix(0, 4, 8, 12, words[s[0]], words[s[1]]);
    mix(1, 5, 9, 13, words[s[2]], words[s[3]]);
    mix(2, 6, 10, 14, words[s[4]], words[s[5]]);
    mix(3, 7, 11, 15, words[s[6]], words[s[7]]);
    mix(0, 5, 10, 15, words[s[8]], words[s[9]]);
    mix(1, 6, 11, 12, words[s[10]], words[s[11]]);
    mix(2, 7, 8, 13, words[s[12]], words[s[13]]);
    mix(3, 4, 9, 14, words[s[14]], words[s[15]]);
  }
  const digest = Buffer.alloc(32);
  for (let i = 0; i < 4; i++) {
    const initial = i === 0 ? iv[i] ^ parameters : iv[i];
    digest.writeBigUInt64LE(initial ^ state[i] ^ state[i + 8], i * 8);
  }
  return digest;
}

// libsodium scryptsalsa208sha256 pickparams. Keep u64 arithmetic exact
// until passing OpenSSL its scrypt options.
function scryptOptions(opslimit, memlimit) {
  const ops = opslimit < 32768n ? 32768n : opslimit;
  const r = 8n;
  const cpuLimited = ops < memlimit / 32n;
  const maxN = cpuLimited ? ops / (4n * r) : memlimit / (128n * r);
  let N = 2n;
  while (N * 2n <= maxN) N *= 2n;
  const maxRp = ops / (4n * N);
  const p = cpuLimited ? 1n : (maxRp > 0x3fffffffn ? 0x3fffffffn : maxRp) / r;
  const maxmem = 128n * r * (N + p + 2n);
  if (N > 0xffffffffn || maxmem > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw new Error('Unsupported updater private key scrypt limits.');
  }
  return { N: Number(N), r: Number(r), p: Number(p), maxmem: Number(maxmem) };
}

function decodeBase64(text) {
  const bytes = Buffer.from(text ?? '', 'base64');
  if (!bytes.length || bytes.toString('base64') !== text) {
    throw new Error('Malformed updater private key.');
  }
  return bytes;
}

function readPrivateKey(privateKey, password) {
  const text = decodeBase64(String(privateKey ?? '').trim()).toString('utf8').trimEnd();
  const lines = text.split(/\r?\n/);
  if (lines.length !== 2 || !lines[0].startsWith('untrusted comment: ')) {
    throw new Error('Malformed updater private key.');
  }
  const bytes = decodeBase64(lines[1]);
  try {
    if (bytes.length !== 158) throw new Error('Malformed updater private key length.');
    const algorithm = bytes.subarray(0, 2);
    const kdf = bytes.toString('latin1', 2, 4);
    if (algorithm.toString('latin1') !== 'Ed' || bytes.toString('latin1', 4, 6) !== 'B2' ||
        (kdf !== 'Sc' && kdf !== '\0\0')) {
      throw new Error('Unsupported updater private key algorithm.');
    }
    const secret = bytes.subarray(54);
    if (kdf === 'Sc') {
      const options = scryptOptions(bytes.readBigUInt64LE(38), bytes.readBigUInt64LE(46));
      let mask;
      try {
        mask = scryptSync(password, bytes.subarray(6, 38), secret.length, options);
      } catch {
        throw new Error('Could not derive updater private key with scrypt.');
      }
      for (let i = 0; i < secret.length; i++) secret[i] ^= mask[i];
      mask.fill(0);
    }
    if (!timingSafeEqual(keyChecksum(algorithm, secret.subarray(0, 72)), secret.subarray(72))) {
      throw new Error('Updater private key checksum failed. Check the password and key.');
    }
    // RFC 8410 PKCS#8 encoding for an Ed25519 seed. The minisign secret
    // key holds the 32-byte seed followed by the 32-byte public key.
    const der = Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), secret.subarray(8, 40)]);
    try {
      return { key: createPrivateKey({ key: der, format: 'der', type: 'pkcs8' }), id: Buffer.from(secret.subarray(0, 8)) };
    } finally {
      der.fill(0);
    }
  } finally {
    bytes.fill(0);
  }
}

/** Sign bytes in Tauri's base64-wrapped, prehashed minisign format. */
export function signArtifact({ bytes, fileName, version, privateKey, password = '', timestamp = Math.floor(Date.now() / 1000) }) {
  if (!fileName || /[/\\\t\r\n]/.test(fileName) || !version || /[\t\r\n]/.test(version) ||
      !Number.isSafeInteger(timestamp) || timestamp < 0) {
    throw new Error('Invalid updater signature file name, version or timestamp.');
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
  const privateKey = env.TAURI_SIGNING_PRIVATE_KEY;
  const publicKey = env.RHYTHM_UPDATER_PUBKEY;
  if (!privateKey || !publicKey) {
    throw new Error('Set both TAURI_SIGNING_PRIVATE_KEY and RHYTHM_UPDATER_PUBKEY to sign an updater package.');
  }
  const fileName = basename(file);
  const bytes = readFileSync(file);
  const signature = signArtifact({
    bytes, fileName, version, privateKey, password: env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD, timestamp,
  });
  verifyArtifact({ bytes, fileName, signature, publicKey, version });
  writeFileSync(file + '.sig', signature);
}

function main() {
  let values;
  try {
    ({ values } = parseArgs({ options: { file: { type: 'string' }, version: { type: 'string' } } }));
  } catch {
    // Do not echo argv, which could contain an accidentally pasted secret.
  }
  if (!values?.file || !values?.version) {
    throw new Error('Usage: node scripts/sign-update.mjs --file <path> --version <v>');
  }
  signUpdateFile(values.file, values.version);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    main();
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
