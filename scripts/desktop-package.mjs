import { resolve } from 'node:path';

export function packageIdentity(packages) {
  const pkg = packages.find(({ name }) => name === 'rhythm-desktop');
  const { identifier, 'product-name': productName } = pkg?.metadata?.rhythm ?? {};
  if (typeof identifier !== 'string' || !/^[a-zA-Z0-9.-]+$/.test(identifier)
      || typeof productName !== 'string' || !productName.trim() || /[/\\:\u0000-\u001f]/.test(productName)) {
    throw new Error('Invalid rhythm-desktop package.metadata.rhythm identifier or product-name.');
  }
  const production = identifier === 'io.github.hiyabye.rhythm';
  if ((production && productName !== 'Rhythm') || (!production && /^rhythm(?:$|_)/i.test(productName))) {
    throw new Error('Only the production identifier io.github.hiyabye.rhythm can use product names equal to Rhythm or starting with Rhythm_, and it must use Rhythm.');
  }
  return { identifier, productName, version: pkg.version };
}

export function requireTargetDir(targetDir, expectedTargetDir, platform) {
  if (resolve(targetDir) !== expectedTargetDir) {
    throw new Error(`${platform} desktop builds require Cargo's target directory to be ${expectedTargetDir}. Cargo reports ${targetDir}.`);
  }
}

export function hasUpdaterKeys(env) {
  const privateKey = Boolean(env.TAURI_SIGNING_PRIVATE_KEY);
  const publicKey = Boolean(env.RHYTHM_UPDATER_PUBKEY);
  if (privateKey !== publicKey) {
    throw new Error('Set both TAURI_SIGNING_PRIVATE_KEY and RHYTHM_UPDATER_PUBKEY, or leave both unset.');
  }
  return privateKey;
}

export function withoutUpdaterSecrets(env) {
  // Windows environment names are case-insensitive.
  const privateSigningVars = /^TAURI_SIGNING_PRIVATE_KEY(?:_PASSWORD)?$/i;
  return Object.fromEntries(Object.entries(env).filter(([name]) => !privateSigningVars.test(name)));
}
