// Tauri's shared notices remain in its config for the Windows installer.
export const macosLicenses = new Map([
  ['Rhythm-GPL-3.0.txt', 'LICENSE'],
  ...[
    'Pretendard-OFL.txt',
    'eclass-cli-MIT.txt',
    'chrono-LICENSE.txt',
    'encoding_rs-NOTICE.txt',
    'native-tls-MIT.txt',
    'hyper-tls-MIT.txt',
    'tokio-native-tls-MIT.txt',
    'mac-usernotifications-MIT.txt',
    'mac-usernotifications-Apache-2.0.txt',
    'llama.cpp-MIT.txt',
    'gpui-pre-Apache-2.0.txt',
    'gpui-component-Apache-2.0.txt',
    'Lucide-ISC.txt',
  ].map((name) => [name, 'assets/licenses/' + name]),
]);
