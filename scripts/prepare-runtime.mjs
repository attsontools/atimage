import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmod, cp, lstat, mkdir, open, readFile, readdir, realpath, rename, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { runtimePolicy } from './runtime-policy.mjs';

export { runtimePolicy } from './runtime-policy.mjs';
export const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
export function resolveReleaseTarget(targetTriple) {
  const target = runtimePolicy.targets[targetTriple];
  if (!target) throw new Error(`Unsupported release target: ${targetTriple}`);
  return { targetTriple, targetOs: target.os, targetArch: target.arch, serviceFileName: target.os === 'windows' ? 'atimage-service.exe' : 'atimage-service' };
}
export function licensesForTarget(target) { return [...runtimePolicy.licenses, ...runtimePolicy.targets[target.targetTriple].licenses]; }
export function runtimePayloadPaths(target) {
  return [
    `tesseract/bin/tesseract${target.targetOs === 'windows' ? '.exe' : ''}`,
    'tesseract/VERSION',
    ...runtimePolicy.tessdata.languages.map(language => `tesseract/tessdata/${language}.traineddata`),
    ...licensesForTarget(target).map(name => `notices/licenses/${name}-copyright`),
    'notices/tessdata-LICENSE',
    'notices/THIRD_PARTY_NOTICES.md',
    ...(target.targetOs === 'linux' ? [
      'gstreamer/VERSION', ...runtimePolicy.gstreamer.plugins.map(name => `gstreamer/plugins/${name}`),
      ...runtimePolicy.gstreamer.libraries.map(name => `gstreamer/lib/${name}`),
      'notices/GStreamer-LGPL-2.1.txt', 'notices/gstreamer-plugins-base-copyright',
      'notices/gstreamer-plugins-good-copyright', 'notices/libvpx-copyright'
    ] : [])
  ].sort();
}
export function createRuntimeDescriptor(target, files) {
  const descriptor = {
    schemaVersion: 1, target: target.targetTriple,
    tesseract: runtimePolicy.tesseract, tessdata: runtimePolicy.tessdata,
    ...(target.targetOs === 'linux' ? { gstreamer: runtimePolicy.gstreamer } : {}), files
  };
  validateRuntimeDescriptor(descriptor, target); return descriptor;
}
export function validateRuntimeDescriptor(descriptor, target) {
  const expected = { schemaVersion: 1, target: target.targetTriple, tesseract: runtimePolicy.tesseract, tessdata: runtimePolicy.tessdata,
    ...(target.targetOs === 'linux' ? { gstreamer: runtimePolicy.gstreamer } : {}) };
  const { files, ...metadata } = descriptor;
  if (JSON.stringify(metadata) !== JSON.stringify(expected)) throw new Error('Runtime target, version, or pinned metadata mismatch');
  if (!files || JSON.stringify(Object.keys(files).sort()) !== JSON.stringify(runtimePayloadPaths(target))
    || Object.values(files).some(hash => typeof hash !== 'string' || !/^[0-9a-f]{64}$/.test(hash))) throw new Error('Runtime files must match the exact bounded manifest');
  for (const language of runtimePolicy.tessdata.languages) {
    if (files[`tesseract/tessdata/${language}.traineddata`] !== runtimePolicy.tessdata.sha256[language]) throw new Error('Tessdata payload digest differs from the pinned source');
  }
  if (files['notices/tessdata-LICENSE'] !== runtimePolicy.tessdata.licenseSha256) throw new Error('Tessdata license payload digest differs from the pinned source');
}
export function assertNativeTarget(bytes, target) {
  let valid = false;
  if (target.targetOs === 'macos' && bytes.length >= 32) valid = bytes.readUInt32LE(0) === 0xfeedfacf && bytes.readUInt32LE(4) === (target.targetArch === 'aarch64' ? 0x100000c : 0x1000007);
  if (target.targetOs === 'linux' && bytes.length >= 64) valid = bytes.subarray(0, 4).equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46])) && bytes[4] === 2 && bytes[5] === 1 && bytes.readUInt16LE(18) === (target.targetArch === 'aarch64' ? 183 : 62);
  if (target.targetOs === 'windows' && bytes.length >= 64 && bytes.toString('ascii', 0, 2) === 'MZ') {
    const pe = bytes.readUInt32LE(0x3c);
    valid = pe + 24 <= bytes.length && bytes.readUInt32LE(pe) === 0x4550 && bytes.readUInt16LE(pe + 4) === 0x8664;
  }
  if (!valid) throw new Error('Native executable target mismatch');
}
export function assertTessdataHash(language, bytes) {
  if (!Object.hasOwn(runtimePolicy.tessdata.sha256, language) || sha256(bytes) !== runtimePolicy.tessdata.sha256[language]) throw new Error('Tessdata differs from the pinned source');
}
export function assertTesseractVersion(text) {
  if (!/^tesseract 5\.5\.3\r?$/m.test(text)) throw new Error('Exact Tesseract 5.5.3 is required');
}
export async function collect(directory, prefix = '') {
  const files = [];
  for (const entry of await readdir(path.join(directory, prefix), { withFileTypes: true })) {
    const relative = path.posix.join(prefix, entry.name);
    if (entry.isDirectory()) files.push(...await collect(directory, relative));
    else if (entry.isFile()) files.push(relative);
    else throw new Error(`Payload entries must be regular files: ${relative}`);
  }
  return files.sort();
}
export async function boundedRead(file, limit) {
  const stat = await lstat(file);
  if (!stat.isFile() || stat.size < 1 || stat.size > limit) throw new Error('Payload file size is invalid or too large');
  const handle = await open(file, 'r');
  try {
    const current = await handle.stat();
    if (!current.isFile() || current.size < 1 || current.size > limit) throw new Error('Payload file size is invalid or too large');
    const chunks = [];
    for await (const chunk of handle.createReadStream({ start: 0, end: limit, autoClose: false })) chunks.push(chunk);
    const bytes = Buffer.concat(chunks);
    if (bytes.length < 1 || bytes.length > limit) throw new Error('Payload file size is invalid or too large');
    return bytes;
  } finally { await handle.close(); }
}
export async function validateRuntime(directory, target) {
  const descriptor = JSON.parse(await boundedRead(path.join(directory, 'manifest.json'), 256 * 1024));
  validateRuntimeDescriptor(descriptor, target);
  if (JSON.stringify(await collect(directory)) !== JSON.stringify([...runtimePayloadPaths(target), 'manifest.json'].sort())) throw new Error('Runtime directory does not match the exact manifest');
  for (const [file, hash] of Object.entries(descriptor.files)) {
    const bytes = await boundedRead(path.join(directory, file), runtimeFileLimit(file));
    if (sha256(bytes) !== hash) throw new Error(`Runtime hash mismatch: ${file}`);
    if (file.startsWith('tesseract/bin/') || file.startsWith('gstreamer/plugins/') || file.startsWith('gstreamer/lib/')) assertNativeTarget(bytes, target);
  }
  if ((await readFile(path.join(directory, 'tesseract/VERSION'), 'utf8')) !== '5.5.3\n') throw new Error('Runtime Tesseract version mismatch');
  return descriptor;
}
export function runtimeFileLimit(file) {
  return file.startsWith('tesseract/bin/') ? 64 * 1024 * 1024 : file.endsWith('.traineddata') ? 16 * 1024 * 1024 : file.startsWith('gstreamer/') ? 32 * 1024 * 1024 : 2 * 1024 * 1024;
}
function run(program, args) {
  const result = spawnSync(program, args, { encoding: 'utf8', timeout: 60_000, maxBuffer: 2 * 1024 * 1024 });
  if (result.error || result.status !== 0) throw new Error(`Runtime tool failed: ${path.basename(program)}`);
  return `${result.stdout}\n${result.stderr}`;
}
export async function prepareRuntime({ root, targetTriple, env = process.env }) {
  const target = resolveReleaseTarget(targetTriple);
  if (!env.ATIMAGE_TESSERACT_PATH || !env.ATIMAGE_NATIVE_RUNTIME_PREFIX || !env.ATIMAGE_TESSDATA_DIR) throw new Error('Explicit ATIMAGE_TESSERACT_PATH, ATIMAGE_NATIVE_RUNTIME_PREFIX, and ATIMAGE_TESSDATA_DIR are required');
  const source = await realpath(env.ATIMAGE_TESSERACT_PATH), prefix = await realpath(env.ATIMAGE_NATIVE_RUNTIME_PREFIX), data = await realpath(env.ATIMAGE_TESSDATA_DIR);
  if (!source.startsWith(`${prefix}${path.sep}`)) throw new Error('Tesseract must belong to the explicit pinned prefix');
  assertNativeTarget(await boundedRead(source, 64 * 1024 * 1024), target);
  assertTesseractVersion(run(source, ['--version']));
  let windowsSystemDlls = new Set();
  if (target.targetOs === 'windows') {
    const systemRoot = env.SystemRoot || env.SYSTEMROOT;
    if (!systemRoot) throw new Error('Windows SystemRoot is required to validate native dependencies');
    windowsSystemDlls = new Set((await readdir(path.join(systemRoot, 'System32'))).map(name => name.toLowerCase()));
  }
  assertStaticTesseract(source, target, windowsSystemDlls);
  for (const language of runtimePolicy.tessdata.languages) assertTessdataHash(language, await boundedRead(path.join(data, `${language}.traineddata`), 16 * 1024 * 1024));
  if (sha256(await boundedRead(path.join(data, 'LICENSE'), 2 * 1024 * 1024)) !== runtimePolicy.tessdata.licenseSha256) throw new Error('Tessdata license differs from the pinned source');
  const output = path.join(root, 'runtimes', targetTriple), stage = `${output}.stage`;
  await rm(stage, { recursive: true, force: true }); await mkdir(stage, { recursive: true });
  try {
    const copy = async (source, relative) => { await boundedRead(source, runtimeFileLimit(relative)); await mkdir(path.dirname(path.join(stage, relative)), { recursive: true }); await cp(source, path.join(stage, relative), { dereference: true }); };
    await copy(source, `tesseract/bin/tesseract${target.targetOs === 'windows' ? '.exe' : ''}`);
    if (target.targetOs !== 'windows') await chmod(path.join(stage, 'tesseract/bin/tesseract'), 0o755);
    await writeFile(path.join(stage, 'tesseract/VERSION'), '5.5.3\n');
    for (const language of runtimePolicy.tessdata.languages) await copy(path.join(data, `${language}.traineddata`), `tesseract/tessdata/${language}.traineddata`);
    for (const dependency of licensesForTarget(target)) await copy(path.join(prefix, 'share', dependency, 'copyright'), `notices/licenses/${dependency}-copyright`);
    await copy(path.join(data, 'LICENSE'), 'notices/tessdata-LICENSE');
    await copy(path.join(root, 'THIRD_PARTY_NOTICES.md'), 'notices/THIRD_PARTY_NOTICES.md');
    if (target.targetOs === 'linux') await stageGStreamer(stage, target, env, copy);
    const files = {};
    for (const file of await collect(stage)) files[file] = sha256(await boundedRead(path.join(stage, file), runtimeFileLimit(file)));
    const descriptor = createRuntimeDescriptor(target, files);
    await writeFile(path.join(stage, 'manifest.json'), `${JSON.stringify(descriptor, null, 2)}\n`);
    await validateRuntime(stage, target);
    run(path.join(stage, `tesseract/bin/tesseract${target.targetOs === 'windows' ? '.exe' : ''}`), ['--list-langs', '--tessdata-dir', path.join(stage, 'tesseract/tessdata')]);
    await rm(output, { recursive: true, force: true }); await rename(stage, output); return output;
  } finally { await rm(stage, { recursive: true, force: true }); }
}
export function assertWindowsSystemDependencies(text, systemDllNames) {
  const system = new Set([...systemDllNames].map(name => name.toLowerCase()));
  const unexpected = [...text.matchAll(/^\s+([^\s]+\.dll)\s*$/gim)]
    .map(match => match[1])
    .filter(name => !/^(api|ext)-ms-win-.*\.dll$/i.test(name) && !system.has(name.toLowerCase()));
  if (unexpected.length) throw new Error(`Tesseract must use static third-party dependencies; unexpected DLLs: ${[...new Set(unexpected)].sort().join(', ')}`);
}
function assertStaticTesseract(source, target, windowsSystemDlls) {
  if (target.targetOs === 'macos') {
    const dependencies = run('otool', ['-L', source]).split('\n').slice(1).map(line => line.trim().split(' (')[0]).filter(Boolean);
    if (dependencies.some(name => !name.startsWith('/usr/lib/') && !name.startsWith('/System/Library/'))) throw new Error('Tesseract must use static third-party dependencies');
  } else if (target.targetOs === 'linux') {
    const dynamic = run('readelf', ['-d', source]);
    const allowed = /^(libc\.so\.6|libm\.so\.6|libpthread\.so\.0|libdl\.so\.2|librt\.so\.1|libstdc\+\+\.so\.6|libgcc_s\.so\.1|ld-linux[^/]*\.so\.[0-9]+)$/;
    if ([...dynamic.matchAll(/Shared library: \[([^\]]+)\]/g)].some(match => !allowed.test(match[1]))) throw new Error('Tesseract must use static third-party dependencies');
  } else {
    const deps = run('dumpbin', ['/DEPENDENTS', source]);
    assertWindowsSystemDependencies(deps, windowsSystemDlls);
  }
}
export async function stageRuntimeLibrary(source, destination, target) {
  const bytes = await boundedRead(await realpath(source), 32 * 1024 * 1024);
  assertNativeTarget(bytes, target);
  await mkdir(path.dirname(destination), { recursive: true });
  await writeFile(destination, bytes);
}
async function stageGStreamer(stage, target, env, copy) {
  if (!env.ATIMAGE_GST_INSPECT_PATH) throw new Error('Explicit ATIMAGE_GST_INSPECT_PATH is required on Linux');
  const inspect = await realpath(env.ATIMAGE_GST_INSPECT_PATH), config = runtimePolicy.gstreamer;
  if (!/^GStreamer 1\.24\.[0-9]+\r?$/m.test(run(inspect, ['--version']))) throw new Error('Pinned GStreamer 1.24.x is required');
  const plugins = new Map();
  for (const element of config.elements) {
    const file = run(inspect, [element]).match(/^\s*Filename\s+(.+)$/m)?.[1]?.trim();
    if (!file || !config.plugins.includes(path.basename(file))) throw new Error(`Unexpected GStreamer plugin for ${element}`);
    plugins.set(path.basename(file), file);
  }
  if (JSON.stringify([...plugins.keys()].sort()) !== JSON.stringify(config.plugins)) throw new Error('GStreamer exact plugin set mismatch');
  const libraries = new Map();
  for (const [name, source] of plugins) {
    await copy(source, `gstreamer/plugins/${name}`);
    for (const match of run('ldd', [source]).matchAll(/^\s*(libvpx\.so\.[^\s]+)\s+=>\s+(\/[^\s]+)/gm)) {
      if (!config.libraries.includes(match[1])) throw new Error('Unexpected GStreamer library'); libraries.set(match[1], match[2]);
    }
    run('patchelf', ['--set-rpath', '$ORIGIN/../lib', path.join(stage, `gstreamer/plugins/${name}`)]);
  }
  if (JSON.stringify([...libraries.keys()].sort()) !== JSON.stringify(config.libraries)) throw new Error('GStreamer exact library set mismatch');
  for (const [name, source] of libraries) await stageRuntimeLibrary(source, path.join(stage, `gstreamer/lib/${name}`), target);
  await writeFile(path.join(stage, 'gstreamer/VERSION'), '1.24\n');
  for (const [source, destination] of [
    ['/usr/share/common-licenses/LGPL-2.1', 'GStreamer-LGPL-2.1.txt'],
    ['/usr/share/doc/gstreamer1.0-plugins-base/copyright', 'gstreamer-plugins-base-copyright'],
    ['/usr/share/doc/gstreamer1.0-plugins-good/copyright', 'gstreamer-plugins-good-copyright'],
    ['/usr/share/doc/libvpx9/copyright', 'libvpx-copyright']
  ]) await copy(source, `notices/${destination}`);
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const root = path.resolve(import.meta.dirname, '..');
  console.log(await prepareRuntime({ root, targetTriple: process.env.ATIMAGE_RELEASE_TARGET || process.argv[2] }));
}
