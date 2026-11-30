import { createPrivateKey, createPublicKey } from 'node:crypto';
import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { requireSemver } from './version.mjs';
import { parseManifest } from '@attson/plugin-sdk';
import { signManifest, verifyManifestSignature } from '@attson/plugin-sdk/node';
import { readArchive, writeArchive, MAX_PACKAGE_BYTES, safePath, assertPackageBudget } from './archive.mjs';
import { assertNativeTarget, boundedRead, collect, resolveReleaseTarget, runtimePayloadPaths, runtimeFileLimit, sha256, validateRuntime, validateRuntimeDescriptor } from './prepare-runtime.mjs';
export { resolveReleaseTarget } from './prepare-runtime.mjs';

const TEST_KEY_ID = 'attson-image-test', PUBLISHER_KEY_ID = 'attson-image-2026-01';
const PERMISSIONS = ['host.theme.read', 'host.ui.auxiliary', 'host.ui.shortcuts', 'host.image.process', 'host.image.capture'];
const WINDOWS = {
  'capture-overlay': { entry: 'ui/capture.html', presentation: 'fullscreenOverlay', instancePolicy: 'single' },
  'recording-overlay': { entry: 'ui/recording.html', presentation: 'fullscreenOverlay', instancePolicy: 'single' },
  pin: { entry: 'ui/pin.html', presentation: 'floatingPin', instancePolicy: 'multiple' }
};
export function pluginPackageFileName(version, target) { requireSemver(version); return `AT.Image_${version}_${target.targetOs}_${target.targetArch}.atpkg`; }
export function requiredPayloadPaths(target) {
  return ['LICENSE', 'THIRD_PARTY_NOTICES.md', `native/${target.serviceFileName}`, 'ui/index.html', 'ui/capture.html', 'ui/recording.html', 'ui/pin.html', 'runtime/manifest.json', ...runtimePayloadPaths(target).map(file => `runtime/${file}`)].sort();
}
function assertLayout(target, files) {
  const required = new Set(requiredPayloadPaths(target));
  for (const file of required) if (!files[file]) throw new Error(`Plugin payload is missing ${file}`);
  for (const file of Object.keys(files)) if (!safePath(file) || (!required.has(file) && !/^ui\/assets\/[A-Za-z0-9_-]+\.(?:js|css|png|svg|webp|woff2?)$/.test(file))) throw new Error(`Plugin contains unexpected payload: ${file}`);
}
export function createPluginManifest({ version, target, publisherKeyId, files }) {
  if (![TEST_KEY_ID, PUBLISHER_KEY_ID].includes(publisherKeyId)) throw new Error('Image Publisher Key ID mismatch');
  assertLayout(target, files);
  return parseManifest({ schemaVersion: 1, appId: 'com.attson.image', name: 'AT.Image', version,
    publisher: { id: 'com.attson', name: 'Attson', keyId: publisherKeyId },
    target: { os: target.targetOs, arch: target.targetArch }, hostApi: { min: '2.0.0', max: '2.x' },
    ui: { entry: 'ui/index.html', windows: WINDOWS }, permissions: PERMISSIONS,
    nativeService: { entry: `native/${target.serviceFileName}`, version, sha256: files[`native/${target.serviceFileName}`], protocolVersion: 1, lifecycle: 'background' }, files });
}
function fileLimit(file) {
  if (file.startsWith('native/')) return 128 * 1024 * 1024;
  if (file === 'manifest.json' || file === 'runtime/manifest.json') return 256 * 1024;
  if (file === 'manifest.sig') return 256;
  if (file.startsWith('runtime/')) return runtimeFileLimit(file.slice(8));
  if (file.startsWith('ui/')) return 8 * 1024 * 1024;
  return 2 * 1024 * 1024;
}
function assertBytes(file, bytes, target, version) {
  if (bytes.length < 1 || bytes.length > fileLimit(file)) throw new Error(`Payload size is invalid or too large: ${file}`);
  if (file.startsWith('native/')) {
    assertNativeTarget(bytes, target);
    if (!bytes.includes(Buffer.from('com.attson.image')) || !bytes.includes(Buffer.from(version))) throw new Error('Native service identity or version mismatch');
  }
  if (file.startsWith('runtime/tesseract/bin/') || file.startsWith('runtime/gstreamer/plugins/') || file.startsWith('runtime/gstreamer/lib/')) assertNativeTarget(bytes, target);
  else if (!file.startsWith('native/') && isExecutable(bytes)) throw new Error(`Unexpected executable payload: ${file}`);
}
function isExecutable(bytes) {
  return bytes.subarray(0, 2).toString() === 'MZ' || bytes.subarray(0, 4).equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46]))
    || (bytes.length >= 4 && [0xfeedfacf, 0xfeedface, 0xcafebabe, 0xbebafeca].includes(bytes.readUInt32LE(0)));
}
export async function buildPluginPackage({ root, version, targetTriple, signing }) {
  const target = resolveReleaseTarget(targetTriple), runtime = path.join(root, 'runtimes', targetTriple);
  const output = path.join(root, 'artifacts', pluginPackageFileName(version, target));
  try {
    await validateRuntime(runtime, target);
    const entries = new Map(); let totalBytes = 0;
    const addEntry = (file, bytes) => { assertPackageBudget(entries.size + 1, totalBytes += bytes.length); entries.set(file, bytes); };
    for (const file of await collect(path.join(root, 'dist-plugin'))) addEntry(`ui/${file}`, await boundedRead(path.join(root, 'dist-plugin', file), fileLimit(`ui/${file}`)));
    for (const file of ['LICENSE', 'THIRD_PARTY_NOTICES.md']) addEntry(file, await boundedRead(path.join(root, file), fileLimit(file)));
    addEntry(`native/${target.serviceFileName}`, await boundedRead(path.join(root, 'src-tauri/binaries', `atimage-service-${targetTriple}${target.targetOs === 'windows' ? '.exe' : ''}`), 128 * 1024 * 1024));
    for (const file of await collect(runtime)) addEntry(`runtime/${file}`, await boundedRead(path.join(runtime, file), fileLimit(`runtime/${file}`)));
    const files = {};
    for (const [file, bytes] of [...entries].sort(([a], [b]) => a.localeCompare(b))) { assertBytes(file, bytes, target, version); files[file] = sha256(bytes); }
    const manifest = createPluginManifest({ version, target, publisherKeyId: signing.keyId, files });
    addEntry('manifest.json', Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`));
    addEntry('manifest.sig', Buffer.from(`${signManifest(manifest, signing.privateKey)}\n`));
    const archive = writeArchive(entries);
    if (archive.length > MAX_PACKAGE_BYTES) throw new Error('Package size is too large');
    await mkdir(path.dirname(output), { recursive: true }); await writeFile(output, archive);
    await verifyPluginPackage(output, signing.publicKey, { version, target, publisherKeyId: signing.keyId });
    return { output, manifest };
  } catch (error) { await rm(output, { force: true }); throw error; }
}
export function buildTestPackage(options) { return buildPluginPackage({ ...options, signing: localTestSigningKey() }); }
export async function verifyPluginPackage(packagePath, publicKey, expected) {
  if (path.basename(packagePath) !== pluginPackageFileName(expected.version, expected.target)) throw new Error('Package file name does not match target or version');
  const entries = readArchive(await boundedRead(packagePath, MAX_PACKAGE_BYTES), { fileLimit });
  for (const [file, bytes] of entries) if (bytes.length > fileLimit(file)) throw new Error(`Payload size is too large: ${file}`);
  if (!entries.has('manifest.json') || !entries.has('manifest.sig')) throw new Error('Package manifest or signature is missing');
  const manifest = parseManifest(JSON.parse(entries.get('manifest.json').toString('utf8')));
  if (!verifyManifestSignature(manifest, entries.get('manifest.sig').toString().trim(), publicKey)) throw new Error('Plugin manifest signature is invalid');
  const contract = createPluginManifest({ version: expected.version, target: expected.target, publisherKeyId: expected.publisherKeyId, files: manifest.files });
  if (!isDeepStrictEqual(manifest, contract)) throw new Error('Package identity, version, target, permissions, windows, or lifecycle mismatch');
  if (expected.publisherKeyId === PUBLISHER_KEY_ID && rawPublic(publicKey) === rawPublic(localTestSigningKey().publicKey)) throw new Error('Production cannot use test signing key material');
  if (!isDeepStrictEqual([...entries.keys()].filter(file => !['manifest.json', 'manifest.sig'].includes(file)).sort(), Object.keys(manifest.files).sort())) throw new Error('Package files do not match the manifest');
  for (const [file, hash] of Object.entries(manifest.files)) {
    const bytes = entries.get(file);
    if (sha256(bytes) !== hash) throw new Error(`Package hash mismatch: ${file}`);
    assertBytes(file, bytes, expected.target, expected.version);
  }
  const descriptor = JSON.parse(entries.get('runtime/manifest.json').toString()); validateRuntimeDescriptor(descriptor, expected.target);
  for (const [file, hash] of Object.entries(descriptor.files)) if (sha256(entries.get(`runtime/${file}`)) !== hash) throw new Error(`Runtime hash mismatch: ${file}`);
  if (entries.get('runtime/tesseract/VERSION').toString() !== '5.5.3\n') throw new Error('Runtime Tesseract version mismatch');
  if (expected.target.targetOs === 'linux' && entries.get('runtime/gstreamer/VERSION').toString() !== '1.24\n') throw new Error('Runtime GStreamer version mismatch');
  if (!entries.get('THIRD_PARTY_NOTICES.md').equals(entries.get('runtime/notices/THIRD_PARTY_NOTICES.md'))) throw new Error('Runtime notices mismatch');
  return manifest;
}
export function loadPublisherSigningConfig(env) {
  const keyId = env.ATIMAGE_PUBLISHER_KEY_ID?.trim();
  if (!keyId) throw new Error('ATIMAGE_PUBLISHER_KEY_ID is required');
  if (keyId !== PUBLISHER_KEY_ID) throw new Error('Image Publisher Key ID must be attson-image-2026-01');
  if (!env.ATIMAGE_PUBLISHER_PRIVATE_KEY || !env.ATIMAGE_PUBLISHER_PUBLIC_KEY) throw new Error('Image Publisher private and public keys are required');
  const privateKey = createPrivateKey(env.ATIMAGE_PUBLISHER_PRIVATE_KEY);
  if (privateKey.asymmetricKeyType !== 'ed25519') throw new Error('Publisher requires an Ed25519 private key');
  const publicKey = createPublicKey(privateKey);
  if (!/^[A-Za-z0-9+/]{43}=$/.test(env.ATIMAGE_PUBLISHER_PUBLIC_KEY) || rawPublic(publicKey) !== env.ATIMAGE_PUBLISHER_PUBLIC_KEY) throw new Error('Publisher private key does not match configured public key');
  if (rawPublic(publicKey) === rawPublic(localTestSigningKey().publicKey)) throw new Error('Production cannot use test signing key material');
  return { keyId, privateKey, publicKey };
}
export function rawPublic(key) { return Buffer.from(key.export({ format: 'jwk' }).x, 'base64url').toString('base64'); }
export function localTestSigningKey() {
  const privateKey = createPrivateKey({ key: { kty: 'OKP', crv: 'Ed25519', d: Buffer.from('9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60', 'hex').toString('base64url'), x: Buffer.from('d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a', 'hex').toString('base64url') }, format: 'jwk' });
  return { keyId: TEST_KEY_ID, privateKey, publicKey: createPublicKey(privateKey) };
}
export function selectSigningConfig(env, { testSigning = false } = {}) {
  if (!testSigning) return loadPublisherSigningConfig(env);
  if (env.ATIMAGE_PUBLISHER_KEY_ID || env.ATIMAGE_PUBLISHER_PRIVATE_KEY || env.ATIMAGE_PUBLISHER_PUBLIC_KEY) throw new Error('Cannot mix production identity with test packaging');
  return localTestSigningKey();
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const root = path.resolve(import.meta.dirname, '..'), packageJson = JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8'));
  if (!process.env.ATIMAGE_RELEASE_TARGET) throw new Error('ATIMAGE_RELEASE_TARGET is required');
  console.log((await buildPluginPackage({ root, version: packageJson.version, targetTriple: process.env.ATIMAGE_RELEASE_TARGET, signing: selectSigningConfig(process.env, { testSigning: process.argv.includes('--test-signing') }) })).output);
}
