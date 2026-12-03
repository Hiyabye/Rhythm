import assert from 'node:assert/strict';
import { test } from 'node:test';
import { verifyArtifact } from '../scripts/verify-update.mjs';
import { readFixture, signatureLayout, signatureTimestamp, signingEnv } from './fixtures/updater-signing/fixture.mjs';

test('the Node signer matches the committed Tauri signature layout and both signatures verify', async () => {
  const { signArtifact } = await import('../scripts/sign-update.mjs');
  const fileName = 'payload.txt';
  const bytes = Buffer.from(readFixture(fileName));
  const tauriSignature = readFixture(fileName + '.sig');
  const version = '9.9.9';
  const timestamp = signatureTimestamp(tauriSignature);
  const signature = signArtifact({
    bytes, fileName, version, timestamp,
    privateKey: signingEnv.TAURI_SIGNING_PRIVATE_KEY, password: signingEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD,
  });
  assert.equal(signatureLayout(signature), signatureLayout(tauriSignature));
  const verify = (signature) => verifyArtifact({
    bytes, fileName, version, signature, publicKey: signingEnv.RHYTHM_UPDATER_PUBKEY,
  });
  const fields = { timestamp: String(timestamp), file: fileName, version };
  assert.deepEqual(verify(signature), fields);
  assert.deepEqual(verify(tauriSignature), fields);
});
