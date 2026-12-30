export const macosLicenses = new Map([
  ['Rhythm-GPL-3.0.txt', 'LICENSE'],
  ...[
    'Interlude-OFL.txt',
    'eclass-cli-MIT.txt',
    'jiff-MIT.txt',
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
    // The mail extension's IMAP client and what it brings in (#586).
    'async-imap-MIT.txt',
    'imap-proto-MIT.txt',
    'chrono-LICENSE.txt',
    'stop-token-MIT.txt',
    'async-channel-MIT.txt',
    'event-listener-MIT.txt',
    'pin-utils-MIT.txt',
    'self_cell-Apache-2.0.txt',
    'thiserror-MIT.txt',
    // Its MIME parser for synced mail.
    'mail-parser-MIT.txt',
    'encodify-MIT.txt',
    'zstd-BSD-3-Clause.txt',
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

// The AppImage (#647) adds what it bundles beyond the app: the runtime at its
// start, the build system's OpenSSL, and libstdc++/libgomp beside llama-server;
// and tokio-openssl, which only the Linux app links (the Sogang mail server, #586).
// The macOS-only mac-usernotifications notice stays, as it does on Windows.
export const linuxLicenses = new Map([
  ...macosLicenses,
  ...[
    'AppImage-runtime-NOTICE.txt',
    'OpenSSL-Apache-2.0.txt',
    'GCC-Runtime-Library-Exception-3.1.txt',
    'tokio-openssl-MIT.txt',
  ].map((name) => [name, 'assets/licenses/' + name]),
]);
