// What the macOS, Linux (desktop.mjs) and Windows (desktop-windows.mjs)
// desktop commands share: arguments, commands, the package identity and the
// updater keys.
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const productionIdentifier = 'io.github.hiyabye.rhythm';
const validationSwitch = 'RHYTHM_VALIDATION_BUILD';
// Where scripts/stage-llama.mjs stages the pinned llama.cpp build.
export const llamaResources = join('apps', 'desktop', 'binaries', 'llama');

/**
 * Parses `<mode> [args]`. `dev` forwards its arguments to the app; `build`
 * accepts only `--debug` (debug profile) and `--no-bundle` (compile only).
 */
export function desktopArgs([mode = 'dev', ...rest], platform) {
  if (mode !== 'dev' && mode !== 'build') throw new Error(`Unknown ${platform} desktop mode: ` + mode);
  if (mode === 'build') {
    const unknown = rest.find((arg) => arg !== '--debug' && arg !== '--no-bundle');
    if (unknown !== undefined) throw new Error(`Unknown ${platform} build flag: ` + unknown);
  }
  return {
    mode,
    rest,
    release: mode === 'build' && !rest.includes('--debug'),
    bundle: mode === 'build' && !rest.includes('--no-bundle'),
  };
}

/**
 * Returns `run(command, args, { env, envOverrides, capture })`, which throws
 * when the command cannot start or exits unsuccessfully. Commands get `env`
 * unless a call passes its own.
 */
export function commandRunner({ spawn = spawnSync, cwd, env }) {
  return function run(command, args, { env: commandEnv = env, envOverrides, capture = false } = {}) {
    const result = spawn(command, args, {
      cwd, env: { ...commandEnv, ...envOverrides }, windowsHide: true, stdio: capture ? 'pipe' : 'inherit', encoding: 'utf8',
    });
    if (result.error) throw result.error;
    if (result.status !== 0) {
      const stderr = capture ? result.stderr?.trim() : '';
      throw new Error(`${command} ${args.join(' ')} failed (${result.signal ?? result.status}).${stderr ? '\n' + stderr : ''}`);
    }
    return result;
  };
}

/**
 * A distributed build must run on any CPU of its architecture, so it refuses
 * `target-cpu=native` in the Rust flags Cargo reads from the environment for
 * `triple`. Rust flags set in Cargo config files are not visible here.
 */
export function refuseNativeCpu(env, triple, platform) {
  const targetFlags = 'CARGO_TARGET_' + triple.toUpperCase().replaceAll('-', '_') + '_RUSTFLAGS';
  const flags = [env.RUSTFLAGS, env.CARGO_ENCODED_RUSTFLAGS, env.CARGO_BUILD_RUSTFLAGS, env[targetFlags]]
    .filter(Boolean).join(' ');
  if (/target-cpu\s*=\s*native/.test(flags)) throw new Error(`Portable ${platform} releases cannot use target-cpu=native.`);
}

/**
 * Reads the workspace from `cargo metadata`, refuses a target directory other
 * than the checkout's, and returns it with the identity of the `kind` build.
 */
export function cargoIdentity(run, expectedTargetDir, platform, kind) {
  const metadata = run('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked'], { capture: true });
  const { target_directory: targetDir, packages } = JSON.parse(metadata.stdout);
  if (resolve(targetDir) !== expectedTargetDir) {
    throw new Error(`${platform} desktop builds require Cargo's target directory to be ${expectedTargetDir}. Cargo reports ${targetDir}.`);
  }
  return { targetDir, identity: packageIdentity(packages, kind) };
}

/**
 * The identity a build is expected to compile in (`Kind::select` in
 * apps/desktop/src/identity.rs): debug builds are always the validation app,
 * and a release build is the production app unless the switch is exactly 1.
 * Rust also makes a release build with debug assertions forced on a
 * validation build; Cargo config can do that unseen here, so
 * checkBinaryIdentity refuses such a binary instead of shipping it.
 */
export function identityKind(release, env) {
  const value = env[validationSwitch];
  if (value !== undefined && value !== '1') {
    throw new Error(validationSwitch + ' must be 1 or unset, found ' + JSON.stringify(value) + '.');
  }
  return release && value === undefined ? 'production' : 'validation';
}

/** Reads both identities from `[package.metadata.rhythm.*]` and returns the one for `kind`. */
function packageIdentity(packages, kind) {
  const pkg = packages.find(({ name }) => name === 'rhythm');
  const identities = {};
  for (const table of ['production', 'validation']) {
    const { identifier, 'product-name': productName } = pkg?.metadata?.rhythm?.[table] ?? {};
    if (typeof identifier !== 'string' || !/^[a-zA-Z0-9.-]+$/.test(identifier)
        || typeof productName !== 'string' || !productName.trim() || /[/\\:\u0000-\u001f]/.test(productName)) {
      throw new Error('Invalid rhythm package.metadata.rhythm.' + table + ' identifier or product-name.');
    }
    const production = identifier === productionIdentifier;
    if ((production && productName !== 'Rhythm') || (!production && /^rhythm(?:$|_)/i.test(productName))) {
      throw new Error('Only the production identifier io.github.hiyabye.rhythm can use product names equal to Rhythm or starting with Rhythm_, and it must use Rhythm.');
    }
    // `.validation` keeps the validation app off the real profile, even where
    // case or trailing dots alias names.
    if (table === 'production' ? !production : !identifier.endsWith('.validation')) {
      throw new Error('package.metadata.rhythm.production must use ' + productionIdentifier +
        ' and package.metadata.rhythm.validation an identifier ending with .validation.');
    }
    identities[table] = { identifier, productName };
  }
  // `[package] authors` names the publisher Windows shows (build.rs makes it
  // the executable's CompanyName). The installer quotes it as an NSIS string.
  const [publisher, ...others] = pkg.authors ?? [];
  if (others.length || typeof publisher !== 'string' || !publisher.trim() || /["$\\:\u0000-\u001f]/.test(publisher)) {
    throw new Error('The rhythm package must name exactly one plain publisher in authors.');
  }
  return { kind, ...identities[kind], publisher, validationIdentifier: identities.validation.identifier, version: pkg.version };
}

/**
 * The binary must embed the identifier its bundle is named for, so a stale or
 * mismatched build never ships under the other name. The production
 * identifier is a prefix of the validation one, so a production binary must
 * also lack the validation identifier.
 */
export function checkBinaryIdentity(binary, { kind, identifier, validationIdentifier }) {
  const bytes = readFileSync(binary);
  const embeds = (text) => bytes.includes(Buffer.from(text));
  if (!embeds(identifier) || (kind === 'production' && embeds(validationIdentifier))) {
    throw new Error(binary + ' was not compiled with the ' + kind + ' identity ' + identifier + '.');
  }
}

/** Says which app a desktop command builds or runs. */
export function describeIdentity({ kind, identifier, productName }) {
  return 'Rhythm desktop identity: ' + kind + ', ' + productName + ' (' + identifier + ')';
}

export function hasUpdaterKeys(env) {
  const privateKey = Boolean(env.RHYTHM_UPDATER_PRIVATE_KEY);
  const publicKey = Boolean(env.RHYTHM_UPDATER_PUBKEY);
  if (privateKey !== publicKey) {
    throw new Error('Set both RHYTHM_UPDATER_PRIVATE_KEY and RHYTHM_UPDATER_PUBKEY, or leave both unset.');
  }
  return privateKey;
}

export function withoutUpdaterSecrets(env) {
  // Windows environment names are case-insensitive. The TAURI_SIGNING_*
  // names are the old ones, which a developer shell may still export.
  const privateSigningVars = /^(?:RHYTHM_UPDATER|TAURI_SIGNING)_PRIVATE_KEY(?:_PASSWORD)?$/i;
  return Object.fromEntries(Object.entries(env).filter(([name]) => !privateSigningVars.test(name)));
}
