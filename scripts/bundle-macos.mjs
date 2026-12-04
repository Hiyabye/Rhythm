import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { macosLicenses } from './licenses.mjs';
import { checksumLine } from './release-common.mjs';
import { signUpdateFile } from './sign-update.mjs';

export const llamaResources = join('apps', 'desktop', 'binaries', 'llama');

function infoPlist({ identifier, productName, version }) {
  const fields = {
    CFBundleDevelopmentRegion: 'English',
    CFBundleDisplayName: productName,
    CFBundleExecutable: 'rhythm',
    CFBundleIconFile: 'icon.icns',
    CFBundleIdentifier: identifier,
    CFBundleInfoDictionaryVersion: '6.0',
    CFBundleName: productName,
    CFBundlePackageType: 'APPL',
    CFBundleShortVersionString: version,
    CFBundleVersion: version,
    CSResourcesFileMapped: true,
    LSMinimumSystemVersion: '11.0',
    LSRequiresCarbon: true,
    NSHighResolutionCapable: true,
  };
  const escape = (value) => value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
  const entries = Object.entries(fields).map(([key, value]) => {
    const element = value === true ? '<true/>' : '<string>' + escape(value) + '</string>';
    return '  <key>' + key + '</key>\n  ' + element;
  });
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
    '<plist version="1.0">',
    '<dict>',
    ...entries,
    '</dict>',
    '</plist>',
    '',
  ].join('\n');
}

export function bundleMacos(profileDir, identity, { distribution, updaterEnv, run }) {
  const bundle = join(profileDir, 'bundle');
  rmSync(bundle, { recursive: true, force: true });
  const appName = identity.productName + '.app';
  const appDir = join(bundle, 'macos');
  const app = join(appDir, appName);
  const contents = join(app, 'Contents');
  const executables = join(contents, 'MacOS');
  const resources = join(contents, 'Resources');
  const plist = join(contents, 'Info.plist');

  mkdirSync(executables, { recursive: true });
  // Preserve the v2 login item's executable path.
  copyFileSync(join(profileDir, 'rhythm-desktop'), join(executables, 'rhythm'));
  writeFileSync(plist, infoPlist(identity));
  run('plutil', ['-lint', plist]);
  mkdirSync(join(resources, 'licenses'), { recursive: true });
  copyFileSync(join('assets', 'icons', 'icon.icns'), join(resources, 'icon.icns'));
  cpSync(llamaResources, join(resources, 'llama'), { recursive: true, verbatimSymlinks: true });
  for (const [name, source] of macosLicenses) {
    copyFileSync(source, join(resources, 'licenses', name));
  }

  run('codesign', ['--force', '--sign', '-', '--options', 'runtime', app]);
  run('codesign', ['--verify', '--strict', '--deep', app]);
  const details = run('codesign', ['-dvv', app], { capture: true });
  const flags = details.stderr.match(/^CodeDirectory .*\bflags=0x[\da-f]+\(([^)]+)\)/mi)?.[1].split(',') ?? [];
  if (!flags.includes('adhoc') || !flags.includes('runtime')) {
    throw new Error('Expected ad-hoc signing and hardened runtime: ' + details.stderr.trim());
  }
  if (!distribution) return;

  const name = identity.productName + '_' + identity.version + '_aarch64.dmg';
  const dmgDir = join(bundle, 'dmg');
  const dmg = join(dmgDir, name);
  mkdirSync(dmgDir);
  const stage = mkdtempSync(join(bundle, 'dmg-stage-'));
  try {
    run('ditto', [app, join(stage, appName)]);
    symlinkSync('/Applications', join(stage, 'Applications'));
    run('hdiutil', ['create', '-volname', identity.productName, '-srcfolder', stage, '-fs', 'HFS+', '-format', 'UDZO', '-ov', dmg]);
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }

  const pending = mkdtempSync(distribution + '-');
  try {
    const finalDmg = join(pending, name);
    copyFileSync(dmg, finalDmg);
    const { digest, text } = checksumLine(name, readFileSync(finalDmg));
    writeFileSync(join(pending, name + '.sha256'), text);
    const files = [name, name + '.sha256 (' + digest + ')'];
    if (updaterEnv) {
      const archiveName = appName + '.tar.gz';
      const archive = join(pending, archiveName);
      run('tar', ['--no-mac-metadata', '--no-xattrs', '--no-acls', '--no-fflags', '-czf', archive, '-C', appDir, '--', appName],
        { envOverrides: { COPYFILE_DISABLE: '1' } });
      // Tauri extracts entries individually after stripping the bundle prefix.
      const listing = run('tar', ['-tvzf', archive], { capture: true });
      if (/^h/m.test(listing.stdout)) throw new Error('Updater archive contains a hard link.');
      signUpdateFile(archive, identity.version, updaterEnv);
      files.push(archiveName, archiveName + '.sig');
    }
    renameSync(pending, distribution);
    console.log('Distribution files in ' + distribution + ':\n  ' + files.join('\n  '));
  } finally {
    rmSync(pending, { recursive: true, force: true });
  }
}
