// For disposable test and validation keys only. The maintainer owns the
// production updater key (see AGENTS.md).
import { generateKeyPairSync, randomBytes, scryptSync } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { scryptOptions } from './sign-update.mjs';

const iv = [
  0x6a09e667f3bcc908n, 0xbb67ae8584caa73bn, 0x3c6ef372fe94f82bn, 0xa54ff53a5f1d36f1n,
  0x510e527fade682d1n, 0x9b05688c2b3e6c1fn, 0x1f83d9abfb41bd6bn, 0x5be0cd19137e2179n,
];
const sigma = [
  '0123456789abcdef', 'ea489fd61c02b753', 'b8c052fdae367194', '7931dcbe265a40f8',
  '905724afe1bc683d', '2c6a0b834d75fe19', 'c51fed4a0763928b', 'db7ec13950f4862a',
  '6fe9b308c2d714a5', 'a2847615fb9e3cd0',
].map((round) => Array.from(round, (digit) => Number.parseInt(digit, 16)));
const word = (n) => BigInt.asUintN(64, n);
const rotateRight = (n, bits) => word((n >> bits) | (n << (64n - bits)));

// RFC 7693 BLAKE2b with a 32-byte digest. Node exposes BLAKE2b-512,
// whose different parameters make truncation incompatible with minisign.
// The only input here is one final block: "Ed", key ID, seed and public key.
export function minisignSecretChecksum(secret) {
  if (secret.length !== 72) throw new RangeError('Expected 72 bytes of minisign key material.');
  const block = Buffer.alloc(128);
  block.write('Ed');
  secret.copy(block, 2);
  const words = Array.from({ length: 16 }, (_, i) => block.readBigUInt64LE(8 * i));
  const state = [...iv];
  state[0] ^= 0x01010020n; // Fanout 1, depth 1, no key, 32 output bytes.
  const v = [...state, ...iv];
  v[12] ^= 74n; // Number of input bytes before padding.
  v[14] ^= 0xffffffffffffffffn; // Final block.

  function mix(a, b, c, d, x, y) {
    v[a] = word(v[a] + v[b] + x);
    v[d] = rotateRight(v[d] ^ v[a], 32n);
    v[c] = word(v[c] + v[d]);
    v[b] = rotateRight(v[b] ^ v[c], 24n);
    v[a] = word(v[a] + v[b] + y);
    v[d] = rotateRight(v[d] ^ v[a], 16n);
    v[c] = word(v[c] + v[d]);
    v[b] = rotateRight(v[b] ^ v[c], 63n);
  }

  for (let round = 0; round < 12; round++) {
    const m = sigma[round % 10].map((index) => words[index]);
    mix(0, 4, 8, 12, m[0], m[1]);
    mix(1, 5, 9, 13, m[2], m[3]);
    mix(2, 6, 10, 14, m[4], m[5]);
    mix(3, 7, 11, 15, m[6], m[7]);
    mix(0, 5, 10, 15, m[8], m[9]);
    mix(1, 6, 11, 12, m[10], m[11]);
    mix(2, 7, 8, 13, m[12], m[13]);
    mix(3, 4, 9, 14, m[14], m[15]);
  }

  const checksum = Buffer.alloc(32);
  for (let i = 0; i < 4; i++) checksum.writeBigUInt64LE(state[i] ^ v[i] ^ v[i + 8], 8 * i);
  return checksum;
}

const wrap = (comment, bytes) =>
  Buffer.from(`untrusted comment: ${comment}\n${bytes.toString('base64')}\n`).toString('base64');

export function writeDisposableUpdaterKey(path, password = '') {
  const { privateKey } = generateKeyPairSync('ed25519');
  const { d, x } = privateKey.export({ format: 'jwk' });
  const id = randomBytes(8);
  const publicBytes = Buffer.from(x, 'base64url');
  const secret = Buffer.concat([id, Buffer.from(d, 'base64url'), publicBytes]);

  const header = Buffer.alloc(54);
  header.write('EdScB2');
  const salt = randomBytes(32);
  salt.copy(header, 6);
  // Use the same scrypt limits as the committed Tauri test key.
  const opslimit = 1048576n;
  const memlimit = 33554432n;
  header.writeBigUInt64LE(opslimit, 38);
  header.writeBigUInt64LE(memlimit, 46);

  const encrypted = Buffer.concat([secret, minisignSecretChecksum(secret)]);
  const mask = scryptSync(password, salt, encrypted.length, scryptOptions(opslimit, memlimit));
  for (let i = 0; i < encrypted.length; i++) encrypted[i] ^= mask[i];

  const secretFile = wrap('rsign encrypted secret key', Buffer.concat([header, encrypted]));
  const idHex = id.readBigUInt64LE().toString(16).toUpperCase();
  const publicFile = wrap(`minisign public key: ${idHex}`, Buffer.concat([Buffer.from('Ed'), id, publicBytes]));
  writeFileSync(path, secretFile, { flag: 'wx', mode: 0o600 });
  writeFileSync(path + '.pub', publicFile, { flag: 'wx' });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const { positionals, values } = parseArgs({
      allowPositionals: true,
      options: { password: { type: 'string' } },
    });
    if (positionals.length !== 1) throw new Error('Expected output path.');
    writeDisposableUpdaterKey(positionals[0], values.password);
  } catch {
    console.error('Could not write disposable updater keys. Usage: node scripts/disposable-updater-key.mjs <out-path> [--password <pw>]');
    process.exitCode = 1;
  }
}
