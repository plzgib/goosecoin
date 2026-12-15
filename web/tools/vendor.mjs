// Copies the few outside JavaScript files the web wallet uses into web/vendor/, unchanged, and writes
// web/vendor/VENDOR.json (package, version, every file's SHA-256) and web/vendor/importmap.json.
//
//   node web/tools/vendor.mjs NODE_MODULES_DIR     copy from an npm install (see web/README.md)
//   node web/tools/vendor.mjs --check              check every file in web/vendor against VENDOR.json
//
// Only the files that are really imported (followed from the entry points below) are copied.
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, posix } from 'node:path';
import { fileURLToPath } from 'node:url';

const VENDOR = join(dirname(fileURLToPath(import.meta.url)), '..', 'vendor');
const ENTRIES = [
  '@noble/post-quantum/ml-dsa.js',
  '@noble/hashes/sha3.js',
  '@noble/hashes/argon2.js',
  '@noble/hashes/utils.js',
  '@noble/ciphers/chacha.js',
  '@scure/bip39/index.js',
  '@scure/bip39/wordlists/english.js',
];
const importMap = (pkgs) =>
  JSON.stringify({ imports: Object.fromEntries(pkgs.map((p) => [p + '/', './vendor/' + p + '/'])) }, null, 1) + '\n';
const sha256 = (b) => createHash('sha256').update(b).digest('hex');

function walk(dir, base = '') {
  return readdirSync(join(dir, base), { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(dir, posix.join(base, e.name)) : [posix.join(base, e.name)]);
}

function check() {
  const v = JSON.parse(readFileSync(join(VENDOR, 'VENDOR.json'), 'utf8'));
  let bad = 0;
  const listed = new Set(['VENDOR.json', 'importmap.json']);
  for (const [pkg, info] of Object.entries(v.packages)) {
    for (const [f, h] of Object.entries(info.files)) {
      listed.add(pkg + '/' + f);
      const p = join(VENDOR, pkg, f);
      if (!existsSync(p) || sha256(readFileSync(p)) !== h) { console.error('changed or missing:', pkg + '/' + f); bad++; }
    }
  }
  for (const f of walk(VENDOR)) if (!listed.has(f)) { console.error('not in VENDOR.json:', f); bad++; }
  if (readFileSync(join(VENDOR, 'importmap.json'), 'utf8') !== importMap(Object.keys(v.packages))) {
    console.error('importmap.json is not the one VENDOR.json gives'); bad++;
  }
  console.log(bad ? `${bad} vendored file(s) do not match VENDOR.json` : 'vendored files match VENDOR.json');
  process.exit(bad ? 1 : 0);
}

// The specifiers a module really imports: `import ... from '...'` and `export ... from '...'` at the start
// of a line (examples inside comments start with ` *` or `//`, so they are skipped).
function imports(src) {
  const out = [];
  const re = /^(?:import|export)\s[^;]*?from\s*['"]([^'"]+)['"]/gms;
  for (const m of src.matchAll(re)) out.push(m[1]);
  return out;
}

function copy(nm) {
  const seen = new Set();
  const todo = [...ENTRIES];
  while (todo.length) {
    const spec = todo.pop();
    if (seen.has(spec)) continue;
    seen.add(spec);
    if (!/^@[a-z0-9-]+\/[a-z0-9-]+\/[A-Za-z0-9_./-]+\.js$/.test(spec) || spec.split('/').includes('..')) {
      throw new Error(`refusing an import outside a package: ${spec}`);
    }
    const src = readFileSync(join(nm, spec), 'utf8');
    for (const i of imports(src)) {
      if (i.startsWith('.')) todo.push(posix.normalize(posix.join(posix.dirname(spec), i)));
      else todo.push(i);
    }
  }
  // Everything is copied into a new folder first; the old vendor/ is replaced only when all went well.
  const OUT = VENDOR + '.new';
  rmSync(OUT, { recursive: true, force: true });
  const packages = {};
  for (const spec of [...seen].sort()) {
    const parts = spec.split('/');
    const pkg = parts.slice(0, 2).join('/');
    const file = parts.slice(2).join('/');
    if (!packages[pkg]) {
      const meta = JSON.parse(readFileSync(join(nm, pkg, 'package.json'), 'utf8'));
      packages[pkg] = { version: meta.version, license: meta.license, files: {} };
      mkdirSync(join(OUT, pkg), { recursive: true });
      cpSync(join(nm, pkg, 'LICENSE'), join(OUT, pkg, 'LICENSE'));
      packages[pkg].files.LICENSE = sha256(readFileSync(join(nm, pkg, 'LICENSE')));
    }
    mkdirSync(dirname(join(OUT, pkg, file)), { recursive: true });
    cpSync(join(nm, spec), join(OUT, pkg, file));
    packages[pkg].files[file] = sha256(readFileSync(join(nm, spec)));
  }
  writeFileSync(join(OUT, 'VENDOR.json'), JSON.stringify({ packages }, null, 1) + '\n');
  writeFileSync(join(OUT, 'importmap.json'), importMap(Object.keys(packages)));
  rmSync(VENDOR, { recursive: true, force: true });
  renameSync(OUT, VENDOR);
  console.log(Object.entries(packages).map(([p, i]) => `${p} ${i.version}: ${Object.keys(i.files).length} files`).join('\n'));
}

if (process.argv[2] === '--check') check();
else if (process.argv[2]) copy(process.argv[2]);
else { console.error('usage: node web/tools/vendor.mjs NODE_MODULES_DIR | --check'); process.exit(2); }
