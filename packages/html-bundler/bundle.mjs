#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(__dirname, '..', '..');
const distDir = path.resolve(root, 'packages', 'web-viewport', 'dist');

function usage() {
  console.error('Usage: node bundle.mjs <input.pdf> [output.html]');
  process.exit(1);
}

const [, , inputArg, outputArg] = process.argv;
if (!inputArg) usage();

const inputPath = path.resolve(process.cwd(), inputArg);
if (!fs.existsSync(inputPath)) {
  console.error(`Input PDF not found: ${inputPath}`);
  process.exit(1);
}

const outputPath = outputArg
  ? path.resolve(process.cwd(), outputArg)
  : path.join(path.dirname(inputPath), `${path.basename(inputPath, path.extname(inputPath))}.pdfdecomp.html`);

const indexHtml = fs.readFileSync(path.join(distDir, 'index.html'), 'utf8');
const appJs = fs.readFileSync(path.join(distDir, 'assets', 'app.js'), 'utf8');
const css = fs.readFileSync(path.join(distDir, 'assets', 'index.css'), 'utf8');
const wasm = fs.readFileSync(path.join(distDir, 'assets', 'pdfdecomp_wasm_bg.wasm'));
const pdf = fs.readFileSync(inputPath);

const bodyMatch = indexHtml.match(/<body>([\s\S]*?)<\/body>/i);
if (!bodyMatch) {
  console.error('Could not locate <body> in built index.html');
  process.exit(1);
}
const body = bodyMatch[1]
  .replace(/<script[\s\S]*?<\/script>/gi, '')
  .replace(/<link[\s\S]*?>/gi, '')
  .trim();

const wasmB64 = wasm.toString('base64');
const pdfB64 = pdf.toString('base64');
const safeJs = appJs.replace(/<\/script/gi, '<\\/script');
const safeCss = css.replace(/<\/style/gi, '<\\/style');
const name = path.basename(inputPath);
const epochRaw = process.env.SOURCE_DATE_EPOCH;
const epoch = epochRaw !== undefined && epochRaw !== '' ? Number(epochRaw) : NaN;
const bundledAt = Number.isFinite(epoch) ? new Date(epoch * 1000).toISOString() : new Date().toISOString();

const html = `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>${name} · PdfDecomp Living Document</title>
<style>${safeCss}</style>
</head>
<body>
${body}
<script>
window.__PDFDECOMP_WASM_BASE64__ = "${wasmB64}";
window.__PDFDECOMP_OPEN_NAME__ = ${JSON.stringify(name)};
window.__PDFDECOMP_OPEN_BYTES__ = Uint8Array.from(atob("${pdfB64}"), function (c) { return c.charCodeAt(0); });
window.__PDFDECOMP_BUNDLE_STATE__ = { source: ${JSON.stringify(name)}, bytes: ${pdf.length}, bundledAt: ${JSON.stringify(bundledAt)} };
</script>
<script type="module">${safeJs}</script>
</body>
</html>
`;

fs.mkdirSync(path.dirname(outputPath), { recursive: true });
fs.writeFileSync(outputPath, html);
const sizeMb = (Buffer.byteLength(html) / (1024 * 1024)).toFixed(2);
console.log(`Bundled ${name} -> ${outputPath} (${sizeMb} MiB)`);
