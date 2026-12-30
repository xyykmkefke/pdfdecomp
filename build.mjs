#!/usr/bin/env node
// Standard PdfDecomp build entrypoint: WASM -> web viewport -> shells -> single-file HTML.
// Usage: node build.mjs [--skip-wasm] [--skip-web] [--no-optimize] [--installer]
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(fileURLToPath(import.meta.url));
const args = new Set(process.argv.slice(2));
if (args.has('--help') || args.has('-h')) {
  console.log(`Usage: node build.mjs [options]

Options:
  --skip-wasm     Reuse existing packages/web-viewport/src/wasm/pkg
  --skip-web      Reuse existing web/shell assets
  --no-optimize   Skip wasm-opt size optimization
  --installer     Also build the Tauri NSIS installer
  --help, -h      Show this help

Environment:
  CARGO_HOME         Rust toolchain home (default: ~/.cargo)
  WASM_OPT           Path to wasm-opt (auto-detected from PATH or npm cache)
  SOURCE_DATE_EPOCH  Fixed timestamp for reproducible single-file HTML bundles`);
  process.exit(0);
}
const skipWasm = args.has('--skip-wasm');
const skipWeb = args.has('--skip-web');
const noOptimize = args.has('--no-optimize');
const withInstaller = args.has('--installer');

const cargoBin = path.join(process.env.CARGO_HOME || path.join(os.homedir(), '.cargo'), 'bin');
const toolPath = [cargoBin, process.env.PATH || ''].filter(Boolean).join(path.delimiter);

function runCapture(cmd, cmdArgs) {
  return spawnSync(cmd, cmdArgs, {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, PATH: toolPath },
  });
}

function resolveNpm() {
  if (process.platform !== 'win32') return 'npm';
  const candidates = [
    process.env.ProgramFiles && path.join(process.env.ProgramFiles, 'nodejs', 'npm.cmd'),
    process.env['ProgramFiles(x86)'] && path.join(process.env['ProgramFiles(x86)'], 'nodejs', 'npm.cmd'),
    'npm.cmd',
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (path.isAbsolute(candidate) && !fs.existsSync(candidate)) continue;
    const probe = spawnSync(`"${candidate}" --version`, [], {
      cwd: root,
      shell: true,
      encoding: 'utf8',
      env: { ...process.env, PATH: toolPath },
    });
    if (!probe.error && probe.status === 0) return candidate;
  }
  return 'npm.cmd';
}

const npmCmd = resolveNpm();

function resolveTool(name) {
  const exe = process.platform === 'win32' ? `${name}.exe` : name;
  for (const candidate of [name, exe, path.join(cargoBin, exe), path.join(cargoBin, name)]) {
    const probe = runCapture(candidate, ['--version']);
    if (!probe.error && probe.status === 0) return candidate;
  }
  return process.platform === 'win32' ? exe : name;
}

const cargoCmd = resolveTool('cargo');
const wasmBindgenCmd = resolveTool('wasm-bindgen');

function run(cmd, cmdArgs, options = {}) {
  console.log(`\n$ ${cmd} ${cmdArgs.join(' ')}`);
  const quote = (value) => (/[\s"]/.test(value) ? `"${value.replace(/"/g, '\\"')}"` : value);
  const useShell = process.platform === 'win32' && cmd.toLowerCase().endsWith('.cmd');
  const result = spawnSync(
    useShell ? [quote(cmd), ...cmdArgs.map(quote)].join(' ') : cmd,
    useShell ? [] : cmdArgs,
    {
      cwd: root,
      stdio: 'inherit',
      shell: useShell,
      env: { ...process.env, PATH: toolPath },
      ...options,
    },
  );
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${cmd} exited with code ${result.status}`);
  }
}

function copyFile(src, dst) {
  fs.mkdirSync(path.dirname(dst), { recursive: true });
  fs.copyFileSync(src, dst);
}

function copyDir(src, dst) {
  fs.mkdirSync(dst, { recursive: true });
  for (const entry of fs.readdirSync(src, { withFileTypes: true })) {
    const from = path.join(src, entry.name);
    const to = path.join(dst, entry.name);
    if (entry.isDirectory()) copyDir(from, to);
    else copyFile(from, to);
  }
}

function resolveWasmOpt() {
  if (process.env.WASM_OPT) return { cmd: process.env.WASM_OPT, prefix: [] };
  const direct = runCapture('wasm-opt', ['--version']);
  if (!direct.error && direct.status === 0) return { cmd: 'wasm-opt', prefix: [] };
  const caches = [
    process.platform === 'win32'
      ? path.join(os.homedir(), 'AppData', 'Local', 'npm-cache', '_npx')
      : path.join(os.homedir(), '.npm', '_npx'),
  ];
  for (const cache of caches) {
    if (!fs.existsSync(cache)) continue;
    for (const entry of fs.readdirSync(cache)) {
      const script = path.join(cache, entry, 'node_modules', 'binaryen', 'bin', 'wasm-opt');
      if (!fs.existsSync(script)) continue;
      const viaNode = runCapture(process.execPath, [script, '--version']);
      if (!viaNode.error && viaNode.status === 0) return { cmd: process.execPath, prefix: [script] };
      const native = runCapture(script, ['--version']);
      if (!native.error && native.status === 0) return { cmd: script, prefix: [] };
    }
  }
  return null;
}

function sha256(file) {
  const hash = crypto.createHash('sha256');
  hash.update(fs.readFileSync(file));
  return hash.digest('hex');
}

function appVersion() {
  const cargo = fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8');
  const match = cargo.match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/);
  return match ? match[1] : '0.1.0';
}

function installerName() {
  return `PdfDecomp_${appVersion()}_x64-setup.exe`;
}

function updateSums() {
  const release = path.join(root, 'release');
  fs.mkdirSync(release, { recursive: true });
  const names = [installerName(), 'paper_01.pdfdecomp.html'];
  const lines = names
    .filter((name) => fs.existsSync(path.join(release, name)))
    .map((name) => `${sha256(path.join(release, name))}  ${name}`);
  fs.writeFileSync(path.join(release, 'SHA256SUMS.txt'), `${lines.join('\n')}\n`);
}

function buildWasm() {
  const target = path.join(root, 'target', 'wasm32-unknown-unknown', 'wasm-release', 'pdfdecomp_wasm.wasm');
  const pkg = path.join(root, 'packages', 'web-viewport', 'src', 'wasm', 'pkg');
  run(cargoCmd, ['build', '-p', 'pdfdecomp-wasm', '--target', 'wasm32-unknown-unknown', '--profile', 'wasm-release']);
  run(wasmBindgenCmd, [target, '--out-dir', pkg, '--target', 'web', '--out-name', 'pdfdecomp_wasm']);
  if (noOptimize) return;
  const wasmOpt = resolveWasmOpt();
  if (!wasmOpt) {
    console.warn('warning: wasm-opt not found (set WASM_OPT); skipping size optimization');
    return;
  }
  const input = path.join(pkg, 'pdfdecomp_wasm_bg.wasm');
  const output = path.join(pkg, 'pdfdecomp_wasm_bg.opt.wasm');
  run(wasmOpt.cmd, [...wasmOpt.prefix, input, '-Oz', '--strip-debug', '--strip-producers', '-o', output]);
  fs.renameSync(output, input);
}

function buildWeb() {
  run(npmCmd, ['--prefix', path.join(root, 'packages', 'web-viewport'), 'run', 'build']);
  const dist = path.join(root, 'packages', 'web-viewport', 'dist');
  copyFile(path.join(root, 'tests', 'fixtures', 'paper_01.pdf'), path.join(dist, 'sample.pdf'));
  copyFile(path.join(root, 'tests', 'fixtures', 'scan_01.pdf'), path.join(dist, 'scan_01.pdf'));
  const model = path.join(root, 'models', 'doclayout_yolo_docstructbench_imgsz1024.onnx');
  if (fs.existsSync(model)) copyFile(model, path.join(dist, 'models', path.basename(model)));

  const edge = path.join(root, 'packages', 'shell-edge-ext');
  copyFile(path.join(dist, 'index.html'), path.join(edge, 'viewer.html'));
  fs.rmSync(path.join(edge, 'assets'), { recursive: true, force: true });
  copyDir(path.join(dist, 'assets'), path.join(edge, 'assets'));

  const ui = path.join(root, 'packages', 'shell-desktop', 'ui');
  fs.rmSync(ui, { recursive: true, force: true });
  fs.mkdirSync(ui, { recursive: true });
  copyFile(path.join(dist, 'index.html'), path.join(ui, 'index.html'));
  copyDir(path.join(dist, 'assets'), path.join(ui, 'assets'));
  copyFile(path.join(dist, 'sample.pdf'), path.join(ui, 'sample.pdf'));
  copyFile(path.join(dist, 'scan_01.pdf'), path.join(ui, 'scan_01.pdf'));

  const bundle = path.join(root, 'packages', 'html-bundler', 'bundle.mjs');
  const out = path.join(root, 'packages', 'html-bundler', 'out', 'paper_01.pdfdecomp.html');
  run(process.execPath, [bundle, path.join(root, 'tests', 'fixtures', 'paper_01.pdf'), out]);
  copyFile(out, path.join(root, 'release', 'paper_01.pdfdecomp.html'));
  updateSums();
}

function buildInstaller() {
  run(npmCmd, ['exec', '--yes', '@tauri-apps/cli@2', '--', 'build', '--bundles', 'nsis'], {
    cwd: path.join(root, 'packages', 'shell-desktop'),
  });
  const name = installerName();
  const built = path.join(root, 'packages', 'shell-desktop', 'src-tauri', 'target', 'release', 'bundle', 'nsis', name);
  copyFile(built, path.join(root, 'release', name));
  copyFile(built, path.join(root, 'packages', 'shell-desktop', 'dist', name));
  updateSums();
}

try {
  if (!skipWasm) buildWasm();
  if (!skipWeb) buildWeb();
  if (withInstaller) buildInstaller();
  console.log('\nPdfDecomp build complete.');
} catch (err) {
  console.error(`\nbuild failed: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
