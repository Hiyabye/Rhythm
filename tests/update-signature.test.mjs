import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { scryptSync } from 'node:crypto';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { checkEmbeddedKey, parseCommand, verifyArtifact, verifyManifest } from '../scripts/verify-update.mjs';
import { buildManifest, parseArguments } from '../scripts/update-manifest.mjs';
import { minisignSecretChecksum, writeDisposableUpdaterKey } from '../scripts/disposable-updater-key.mjs';
import { scryptOptions, signUpdateFile } from '../scripts/sign-update.mjs';
import { readFixture, signatureLayout, signatureTimestamp, signingEnv } from './fixtures/updater-signing/fixture.mjs';

const repo = 'Hiyabye/Rhythm';
const version = '9.9.9';
const tag = `v${version}`;
const asset = 'Rhythm.app.tar.gz';
const installer = `Rhythm_${version}_x64-setup.exe`;
const appImage = `Rhythm_${version}_x86_64.AppImage`;
let root;
let publicKey;
let otherPublicKey;

function generate(name) {
  writeDisposableUpdaterKey(join(root, name), 'disposable');
  return readFileSync(join(root, `${name}.pub`), 'utf8').trim();
}

function generatedSigningEnv() {
  return {
    RHYTHM_UPDATER_PRIVATE_KEY: readFileSync(join(root, 'release.key'), 'utf8'),
    RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: 'disposable',
    RHYTHM_UPDATER_PUBKEY: publicKey,
  };
}

function sign(file, appVersion = version, timestamp) {
  signUpdateFile(file, appVersion, generatedSigningEnv(), timestamp);
  return readFileSync(`${file}.sig`, 'utf8').trim();
}

function stage(name, bytes) {
  const dir = join(root, name);
  mkdirSync(dir);
  writeFileSync(join(dir, asset), bytes);
  return dir;
}

// Every platform's signed package, staged as the release workflow does.
function release(name) {
  const dir = stage(name, 'genuine update bytes');
  writeFileSync(join(dir, installer), 'genuine installer bytes');
  writeFileSync(join(dir, appImage), 'genuine AppImage bytes');
  sign(join(dir, asset));
  sign(join(dir, installer));
  sign(join(dir, appImage));
  return dir;
}

before(() => {
  root = mkdtempSync(join(tmpdir(), 'rhythm-update-signature-'));
  publicKey = generate('release.key');
  otherPublicKey = generate('other.key');
});
after(() => rmSync(root, { recursive: true, force: true }));

const check = (dir, signature, overrides = {}) => verifyArtifact({
  bytes: readFileSync(join(dir, asset)), fileName: asset, signature, publicKey, version, ...overrides,
});

test('a matching artifact, signature and key verify', () => {
  const dir = stage('valid', 'genuine update bytes');
  const signature = sign(join(dir, asset));
  assert.equal(check(dir, signature).version, version);
});

function checkSecretKeyChecksum(privateKey, password) {
  const [, inner] = Buffer.from(privateKey, 'base64').toString('utf8').split('\n');
  const key = Buffer.from(inner, 'base64');
  assert.equal(key.length, 158);
  assert.equal(key.toString('ascii', 0, 6), 'EdScB2');
  const secret = key.subarray(54);
  const mask = scryptSync(
    password, key.subarray(6, 38), secret.length,
    scryptOptions(key.readBigUInt64LE(38), key.readBigUInt64LE(46)),
  );
  for (let i = 0; i < secret.length; i++) secret[i] ^= mask[i];
  assert.deepEqual(minisignSecretChecksum(secret.subarray(0, 72)), secret.subarray(72));
}

test('the minisign checksum matches the decrypted Tauri fixture key', () => {
  checkSecretKeyChecksum(signingEnv.RHYTHM_UPDATER_PRIVATE_KEY, signingEnv.RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD);
});

test('the minisign checksum matches a generated password-protected key', () => {
  const env = generatedSigningEnv();
  checkSecretKeyChecksum(env.RHYTHM_UPDATER_PRIVATE_KEY, env.RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD);
});

test('the signer decrypts a generated key only with the correct password', () => {
  const dir = stage('node-sign', 'genuine update bytes');
  const file = join(dir, asset);
  const timestamp = 1770000000;
  const env = generatedSigningEnv();
  const signature = sign(file, version, timestamp);
  const wrongPassword = 'incorrect-disposable-password';
  assert.throws(() => signUpdateFile(file, version, { ...env, RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: wrongPassword }, timestamp),
    ({ message }) => /password/.test(message) && !message.includes(wrongPassword) &&
      !message.includes(env.RHYTHM_UPDATER_PRIVATE_KEY.trim()));
  assert.throws(() => signUpdateFile(file, version, { ...env, RHYTHM_UPDATER_PUBKEY: otherPublicKey }, timestamp),
    /different key/);
  assert.equal(readFileSync(file + '.sig', 'utf8'), signature);
  assert.deepEqual(check(dir, signature), { timestamp: String(timestamp), file: asset, version });
  assert.throws(() => check(dir, signature, { publicKey: otherPublicKey }), /different key/);
  assert.throws(() => check(dir, signature, { bytes: Buffer.from('tampered update bytes') }), /does not match/);
});

test('a fresh key produces the committed Tauri signature layout', () => {
  const fileName = 'payload.txt';
  const fixtureSignature = readFixture(fileName + '.sig').trim();
  const timestamp = signatureTimestamp(fixtureSignature);
  const file = join(root, fileName);
  writeFileSync(file, readFixture(fileName));
  const signature = sign(file, version, timestamp);
  function layoutWithoutKeyId(value) {
    const lines = Buffer.from(signatureLayout(value), 'base64').toString('utf8').split('\n');
    const artifact = Buffer.from(lines[1], 'base64');
    artifact.fill(0, 2, 10); // The fresh key has its own minisign key ID.
    lines[1] = artifact.toString('base64');
    return lines.join('\n');
  }
  assert.equal(layoutWithoutKeyId(signature), layoutWithoutKeyId(fixtureSignature));
});

test('the Node CLI signs with a key generated with an empty password', () => {
  const dir = stage('empty-password', 'genuine update bytes');
  const file = join(dir, asset);
  const keyPath = join(root, 'empty.key');
  const keygen = spawnSync(process.execPath, [
    fileURLToPath(new URL('../scripts/disposable-updater-key.mjs', import.meta.url)), keyPath, '--password', '',
  ], { encoding: 'utf8', windowsHide: true });
  assert.equal(keygen.status, 0, keygen.stderr);
  const privateKey = readFileSync(keyPath, 'utf8');
  checkSecretKeyChecksum(privateKey, '');
  const publicKey = readFileSync(keyPath + '.pub', 'utf8');
  const result = spawnSync(process.execPath, [
    fileURLToPath(new URL('../scripts/sign-update.mjs', import.meta.url)), '--file', file, '--version', version,
  ], {
    env: {
      ...process.env, RHYTHM_UPDATER_PRIVATE_KEY: privateKey,
      RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: '', RHYTHM_UPDATER_PUBKEY: publicKey,
    },
    encoding: 'utf8', windowsHide: true,
  });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(check(dir, readFileSync(file + '.sig', 'utf8'), { publicKey }).version, version);
});

test('the generated manifest covers every platform and verifies', () => {
  const dir = release('generated');
  const manifest = buildManifest({ assetsDir: dir, version, repo, tag, now: new Date('2026-11-04T00:00:00Z') });
  const base = `https://github.com/${repo}/releases/download/${tag}/`;
  assert.deepEqual(Object.keys(manifest.platforms).sort(), ['darwin-aarch64-app', 'linux-x86_64-appimage', 'windows-x86_64-nsis']);
  assert.equal(manifest.platforms['darwin-aarch64-app'].url, base + asset);
  assert.equal(manifest.platforms['windows-x86_64-nsis'].url, base + installer);
  assert.equal(manifest.platforms['windows-x86_64-nsis'].signature, readFileSync(join(dir, `${installer}.sig`), 'utf8').trim());
  assert.equal(manifest.platforms['linux-x86_64-appimage'].url, base + appImage);
  assert.equal(manifest.platforms['linux-x86_64-appimage'].signature, readFileSync(join(dir, `${appImage}.sig`), 'utf8').trim());
  assert.equal(manifest.pub_date, '2026-11-04T00:00:00.000Z');
  verifyManifest({ manifest, assetsDir: dir, publicKey, version, repo, tag });
});

test('modified or corrupt artifacts are rejected', () => {
  const dir = stage('modified', 'genuine update bytes');
  const signature = sign(join(dir, asset));
  writeFileSync(join(dir, asset), 'genuine update bytez');
  assert.throws(() => check(dir, signature), /does not match/);
  writeFileSync(join(dir, asset), Buffer.alloc(0));
  assert.throws(() => check(dir, signature), /does not match/);
});

test('a signature from a different artifact is rejected', () => {
  const dir = stage('swapped', 'artifact A');
  const other = stage('other-artifact', 'artifact B');
  const signatureForB = sign(join(other, asset));
  assert.throws(() => check(dir, signatureForB), /does not match/);
});

test('a different or invalid public key is rejected', () => {
  const dir = stage('wrong-key', 'genuine update bytes');
  const signature = sign(join(dir, asset));
  assert.throws(() => check(dir, signature, { publicKey: otherPublicKey }), /different key|does not match/);
  assert.throws(() => check(dir, signature, { publicKey: '' }), /not Tauri base64/);
  assert.throws(() => check(dir, signature, { publicKey: Buffer.from('untrusted comment: x\nAAAA').toString('base64') }), /Public key/);
});

test('invalid, empty and non-empty garbage signatures are rejected', () => {
  const dir = stage('bad-signature', 'genuine update bytes');
  const signature = sign(join(dir, asset));
  // A non-empty .sig is not evidence of a signature: the old workflow accepted exactly this.
  assert.throws(() => check(dir, 'not a signature'), /not Tauri base64/);
  assert.throws(() => check(dir, Buffer.from('untrusted comment: x\nnonsense').toString('base64')), /Signature has 6 bytes/);
  assert.throws(() => check(dir, ''), /not Tauri base64/);
  const lines = Buffer.from(signature, 'base64').toString('utf8').split('\n');
  lines[2] = lines[2].replace(`version:${version}`, 'version:10.0.0');
  assert.throws(() => check(dir, Buffer.from(lines.join('\n')).toString('base64'), { version: '10.0.0' }), /not authenticated/);
});

test('a signature bound to another version or file name is rejected', () => {
  const dir = stage('version', 'genuine update bytes');
  const older = sign(join(dir, asset), '9.9.8');
  assert.throws(() => check(dir, older), /binds version 9.9.8/);
  const signature = sign(join(dir, asset));
  assert.throws(() => check(dir, signature, { fileName: 'Other.app.tar.gz' }), /made for Rhythm.app.tar.gz/);
});

test('incorrect manifest metadata is rejected', () => {
  const dir = release('manifest');
  const manifestFor = () => buildManifest({ assetsDir: dir, version, repo, tag });
  const verifyWith = (manifest) => verifyManifest({ manifest, assetsDir: dir, publicKey, version, repo, tag });
  const mutate = (change) => { const manifest = manifestFor(); change(manifest); return manifest; };
  assert.throws(() => verifyWith(mutate((m) => { m.version = '9.9.10'; })), /Manifest version/);
  assert.throws(() => verifyWith(mutate((m) => { m.pub_date = 'yesterday'; })), /pub_date/);
  assert.throws(() => verifyWith(mutate((m) => { delete m.platforms['darwin-aarch64-app']; })), /exactly/);
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['darwin-x86_64'] = m.platforms['darwin-aarch64-app']; })), /exactly/);
  // The plain keys older releases also published are not accepted any more (#632).
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['darwin-aarch64'] = m.platforms['darwin-aarch64-app']; })), /exactly/);
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['windows-x86_64'] = m.platforms['windows-x86_64-nsis']; })), /exactly/);
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['darwin-aarch64-app'].url = `https://example.com/${asset}`; })), /outside/);
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['darwin-aarch64-app'].signature = 'bm9uLWVtcHR5'; })), /differs/);
  assert.throws(() => verifyWith(mutate((m) => { delete m.platforms['windows-x86_64-nsis']; })), /exactly/);
  assert.throws(() => verifyWith(mutate((m) => { delete m.platforms['linux-x86_64-appimage']; })), /exactly/);
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['linux-x86_64'] = m.platforms['linux-x86_64-appimage']; })), /exactly/);
  // Each platform must point at its own package, never the other platform's.
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['windows-x86_64-nsis'] = m.platforms['darwin-aarch64-app']; })), /its updater package/);
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['darwin-aarch64-app'] = m.platforms['windows-x86_64-nsis']; })), /its updater package/);
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['linux-x86_64-appimage'] = m.platforms['windows-x86_64-nsis']; })), /its updater package/);
  // A Windows signature swapped in from the macOS archive does not verify.
  assert.throws(() => verifyWith(mutate((m) => { m.platforms['windows-x86_64-nsis'].signature = m.platforms['darwin-aarch64-app'].signature; })), /differs/);
  const manifest = manifestFor();
  writeFileSync(join(dir, appImage), 'tampered AppImage bytes');
  assert.throws(() => verifyWith(manifest), /does not match Rhythm_9\.9\.9_x86_64\.AppImage/);
  writeFileSync(join(dir, appImage), 'genuine AppImage bytes');
  writeFileSync(join(dir, installer), 'tampered installer bytes');
  assert.throws(() => verifyWith(manifest), /does not match Rhythm_9\.9\.9_x64-setup\.exe/);
  rmSync(join(dir, `${installer}.sig`));
  assert.throws(() => manifestFor(), /ENOENT/);
});

test('the shipped binary must embed the configured public key', () => {
  const binary = join(root, 'rhythm.exe');
  writeFileSync(binary, Buffer.concat([Buffer.from([0, 1, 2]), Buffer.from(publicKey), Buffer.from([3])]));
  checkEmbeddedKey(binary, publicKey);
  assert.throws(() => checkEmbeddedKey(binary, otherPublicKey), /does not embed/);
});

test('the release workflow verifies signatures cryptographically, not by presence', () => {
  const workflow = readFileSync(new URL('../.github/workflows/release.yml', import.meta.url), 'utf8');
  assert.match(workflow, /verify-update\.mjs artifact --artifact target\/release\/distribution\/Rhythm\.app\.tar\.gz/);
  assert.match(workflow, /verify-update\.mjs bundle --archive target\/release\/distribution\/Rhythm\.app\.tar\.gz/);
  assert.match(workflow, /verify-update\.mjs artifact --artifact "target\/release\/distribution\/Rhythm_\$\(\$env:RELEASE_VERSION\)_x64-setup\.exe"/);
  assert.match(workflow, /verify-update\.mjs binary --file target\/release\/rhythm\.exe/);
  assert.match(workflow, /verify-update\.mjs artifact --artifact "target\/release\/distribution\/Rhythm_\$\{RELEASE_VERSION\}_x86_64\.AppImage"/);
  assert.match(workflow, /verify-update\.mjs binary --file "\$extracted\/squashfs-root\/usr\/bin\/rhythm"/);
  // The manifest is generated and verified before the draft is created.
  const generate = workflow.indexOf('update-manifest.mjs');
  const verify = workflow.indexOf('verify-update.mjs manifest --manifest release-assets/latest.json');
  const create = workflow.indexOf('gh release create');
  assert.ok(generate > 0 && generate < verify && verify < create);
});

test('manifest generator names every missing or malformed option', () => {
  assert.throws(() => parseArguments(['--assets', 'a', '--version', '1.0.0']), /Missing --repo, --tag, --output/);
  assert.throws(() => parseArguments(['--assets']), /Usage: update-manifest/);
  assert.throws(() => parseArguments(['assets', 'a']), /Usage: update-manifest/);
  const all = ['--assets', 'a', '--version', '1.0.0', '--repo', 'o/n', '--tag', 'v1.0.0', '--output', 'f'];
  assert.equal(parseArguments(all).tag, 'v1.0.0');
});

test('the verifier names every missing, unknown, repeated or empty option of its command', () => {
  assert.throws(() => parseCommand(['artifact', '--artifact', 'a.exe']), /^Error: artifact needs --version\.\nUsage: verify-update/);
  assert.throws(() => parseCommand(['manifest', '--manifest', 'latest.json', '--version', '1.0.0']),
    /manifest needs --assets, --repo, --tag\./);
  assert.throws(() => parseCommand(['bundle', '--version', '1.0.0']), /bundle needs --archive\./);
  assert.throws(() => parseCommand(['binary']), /binary needs --file\./);
  assert.throws(() => parseCommand([]), /Unknown command ""/);
  assert.throws(() => parseCommand(['verify', '--file', 'x']), /Unknown command "verify"/);
  assert.throws(() => parseCommand(['binary', '--file', 'x', '--version', '1.0.0']), /binary does not take --version/);
  assert.throws(() => parseCommand(['artifact', 'a.exe', '--version', '1.0.0']), /artifact does not take a\.exe/);
  assert.throws(() => parseCommand(['binary', '--file', 'x', '--file', 'y']), /binary got --file twice/);
  // An unset shell variable must not pass as a value or swallow the next flag.
  assert.throws(() => parseCommand(['artifact', '--artifact', 'a.exe', '--version', '']), /artifact needs a value after --version/);
  assert.throws(() => parseCommand(['artifact', '--version', '--artifact', 'a.exe']), /artifact needs a value after --version/);
  assert.throws(() => parseCommand(['artifact', '--artifact', 'a.exe', '--version']), /artifact needs a value after --version/);
  assert.deepEqual(parseCommand(['bundle', '--archive', 'R.tar.gz', '--version', '1.0.0', '--app-name', 'V.app']),
    { command: 'bundle', options: { archive: 'R.tar.gz', version: '1.0.0', 'app-name': 'V.app' } });
});

test('every verifier call in the release workflow names its required options', () => {
  const workflow = readFileSync(new URL('../.github/workflows/release.yml', import.meta.url), 'utf8');
  const calls = [...workflow.matchAll(/node scripts\/verify-update\.mjs (.+)$/gm)]
    .map(([, line]) => line.match(/"[^"]*"|\S+/g).map((word) => word.replace(/^"|"$/g, '')));
  assert.equal(calls.length, 7);
  for (const call of calls) assert.doesNotThrow(() => parseCommand(call), call.join(' '));
});

test('the verifier CLI refuses a missing option before reading any file', () => {
  const result = spawnSync(process.execPath, [fileURLToPath(new URL('../scripts/verify-update.mjs', import.meta.url)),
    'artifact', '--artifact', 'missing-package.exe'], { encoding: 'utf8', env: { ...process.env, RHYTHM_UPDATER_PUBKEY: '' } });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /^Update verification failed: artifact needs --version\./);
});
