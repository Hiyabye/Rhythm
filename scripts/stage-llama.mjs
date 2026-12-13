// Stages the pinned upstream llama.cpp build for the host into
// apps/desktop/binaries/llama/<variant>/ for the desktop bundle.
// Archives are downloaded once into target/llama-cache/ and must match the
// size and SHA-256 recorded in scripts/llama-cpp.json before anything is used.
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { ensurePinned, systemTar } from './pinned-download.mjs';

const pinned = JSON.parse(readFileSync(new URL('./llama-cpp.json', import.meta.url), 'utf8'));
// macOS ships one build (Metal with CPU fallback); Windows and Linux ship the
// CPU build. Each staged variant names its archive in llama-cpp.json.
const hostVariants = {
  'darwin-arm64': [{ variant: 'metal', asset: 'macos-metal' }],
  'win32-x64': [{ variant: 'cpu', asset: 'windows-cpu' }],
  'linux-x64': [{ variant: 'cpu', asset: 'linux-cpu' }],
};
// The app-local VC runtime that scripts/stage-vc-runtime.ps1 stages (its
// verifier, vc-runtime.ps1, keeps the same list). The Windows llama.cpp DLLs
// import it and the archives lack it; the app and its installer ship it too.
export const vcRuntime = ['msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'];

export function variantsFor(platform, arch) {
  const variants = hostVariants[`${platform}-${arch}`];
  if (!variants) throw new Error('llama.cpp staging supports macOS Apple Silicon, Windows 11 x64 and Linux x86_64.');
  return variants;
}

// Extracts with the system tar, which reads both the tar and zip archives.
function systemExtract(archive, directory, platform, run) {
  run(systemTar(platform, process.env), ['-xf', archive, '-C', directory]);
}

// The libraries llama-server loads through @rpath, followed transitively.
// Archive symlinks (libX.0.dylib -> libX.0.Y.dylib) become regular files
// under the name the loader asks for.
function macLibraries(directory, run) {
  const needed = new Set();
  const pending = ['llama-server'];
  while (pending.length) {
    const output = run('otool', ['-L', join(directory, pending.pop())], true).stdout;
    for (const [, name] of output.matchAll(/^\s+@rpath\/(\S+)/gm)) {
      if (!needed.has(name)) {
        needed.add(name);
        pending.push(name);
      }
    }
  }
  return [...needed].sort();
}

// The shared libraries llama-server loads through its $ORIGIN RUNPATH,
// followed transitively (system libraries are not in the archive), plus the
// CPU-variant backends ggml loads at runtime. Archive symlinks
// (libX.so.0 -> libX.so.0.8.0) become regular files under the name the loader
// asks for.
function linuxFiles(directory, run, readdir) {
  const present = new Set(readdir(directory));
  const needed = new Set();
  const pending = ['llama-server'];
  while (pending.length) {
    const output = run('readelf', ['-d', join(directory, pending.pop())], true).stdout;
    for (const [, name] of output.matchAll(/\(NEEDED\)\s+Shared library: \[([^\]]+)\]/g)) {
      if (present.has(name) && !needed.has(name)) {
        needed.add(name);
        pending.push(name);
      }
    }
  }
  const backends = [...present].filter((name) => /^libggml-cpu-[\w-]+\.so$/.test(name));
  return ['llama-server', 'LICENSE', ...needed, ...backends].sort();
}

// ggml loads its CPU-variant DLLs at runtime, so keep every DLL except the
// implementation libraries of the other llama.cpp tools.
function windowsFiles(directory, readdir) {
  return readdir(directory).filter((name) => /\.dll$/i.test(name) && !/^llama-(?!server-).*-impl\.dll$/i.test(name))
    .concat('llama-server.exe', 'LICENSE-LLVM-OpenMP').sort();
}

function defaultRun(command, args, capture = false) {
  const result = spawnSync(command, args, { windowsHide: true, ...(capture ? { encoding: 'utf8' } : { stdio: 'inherit' }) });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} failed (${result.status ?? 'signal'}).`);
  return result;
}

export async function stageLlama({ cwd = process.cwd(), platform = process.platform, arch = process.arch,
  pins = pinned, fetchImpl = fetch, run = defaultRun, extract = systemExtract, readdir = readdirSync,
  copy = copyFileSync, log = console.log, wait } = {}) {
  const variants = variantsFor(platform, arch);
  const cache = resolve(cwd, 'target', 'llama-cache');
  const output = resolve(cwd, 'apps', 'desktop', 'binaries', 'llama');
  mkdirSync(cache, { recursive: true });
  // Remove earlier variants and builds so the bundle holds exactly this pin.
  rmSync(output, { recursive: true, force: true });
  for (const { variant, asset } of variants) {
    const pin = pins.assets[asset];
    const archive = join(cache, pin.file);
    await ensurePinned(`https://github.com/ggml-org/llama.cpp/releases/download/${pins.build}/${pin.file}`, archive, pin,
      { fetchImpl, wait, log, what: `llama.cpp ${pins.build} (${variant})` });
    const unpacked = join(cache, `${pins.build}-${variant}`);
    rmSync(unpacked, { recursive: true, force: true });
    mkdirSync(unpacked);
    extract(archive, unpacked, platform, run);
    // The macOS and Linux archives have one top-level folder; the Windows ones are flat.
    const root = platform === 'win32' ? unpacked : join(unpacked, `llama-${pins.build}`);
    const names = platform === 'darwin' ? ['llama-server', 'LICENSE', ...macLibraries(root, run)]
      : platform === 'linux' ? linuxFiles(root, run, readdir) : windowsFiles(root, readdir);
    const destination = join(output, variant);
    mkdirSync(destination, { recursive: true });
    for (const name of names) copy(join(root, name), join(destination, name));
    if (platform === 'win32') {
      for (const name of vcRuntime) copy(join(cwd, 'apps', 'desktop', 'binaries', 'vc-runtime', name), join(destination, name));
    }
    rmSync(unpacked, { recursive: true, force: true });
    log(`Staged llama.cpp ${pins.build} (${variant}) in ${destination}.`);
  }
  return { build: pins.build, variants: variants.map(({ variant }) => variant), output };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) await stageLlama();
