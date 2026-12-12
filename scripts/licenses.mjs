export const macosLicenses = new Map([
  ['Rhythm-GPL-3.0.txt', 'LICENSE'],
  ...[
    'Interlude-OFL.txt',
    'eclass-cli-MIT.txt',
    'chrono-LICENSE.txt',
    'encoding_rs-NOTICE.txt',
    'native-tls-MIT.txt',
    'hyper-tls-MIT.txt',
    'tokio-native-tls-MIT.txt',
    'mac-usernotifications-MIT.txt',
    'mac-usernotifications-Apache-2.0.txt',
    'tray-icon-MIT.txt',
    'tray-icon-Apache-2.0.txt',
    'llama.cpp-MIT.txt',
    'Tauri-template-MIT.txt',
    'minisign-verify-MIT.txt',
    'semver-MIT.txt',
    'gpui-Apache-2.0.txt',
    'gpui-component-Apache-2.0.txt',
    'Lucide-ISC.txt',
  ].map((name) => [name, 'assets/licenses/' + name]),
]);

export const windowsLicenses = new Map([
  ...macosLicenses,
  ...[
    'Microsoft-VC-Runtime-NOTICE.txt',
  ].map((name) => [name, 'assets/licenses/' + name]),
]);
