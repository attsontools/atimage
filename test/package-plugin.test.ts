// @ts-nocheck
import { createHash, generateKeyPairSync } from 'node:crypto';
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { signManifest } from '@attson/plugin-sdk/node';
import { buildTestPackage, createPluginManifest, loadPublisherSigningConfig, localTestSigningKey, requiredPayloadPaths, resolveReleaseTarget, verifyPluginPackage, pluginPackageFileName } from '../scripts/package-plugin.mjs';
import { readArchive, writeArchive } from '../scripts/archive.mjs';
import { createRuntimeDescriptor, runtimePayloadPaths } from '../scripts/prepare-runtime.mjs';

vi.mock('../scripts/runtime-policy.mjs', async importOriginal => {
  const { runtimePolicy } = await importOriginal();
  const { createHash } = await import('node:crypto');
  const policy = structuredClone(runtimePolicy);
  const fixtureHash = file => createHash('sha256').update(`fixture:${file}`).digest('hex');
  for (const language of policy.tessdata.languages) policy.tessdata.sha256[language] = fixtureHash(`tesseract/tessdata/${language}.traineddata`);
  policy.tessdata.licenseSha256 = fixtureHash('notices/tessdata-LICENSE');
  return { runtimePolicy: policy };
});

const roots = [];
const hash = (bytes) => createHash('sha256').update(bytes).digest('hex');
function serviceBinary(overrides = {}) {
  const binary = Buffer.alloc(128); binary.writeUInt32LE(0xfeedfacf); binary.writeUInt32LE(0x100000c, 4);
  binary.write('unrelated dependency 1.0.0', 32);
  const metadata = Buffer.from(JSON.stringify({ schemaVersion: 1, appId: 'com.attson.image', service: 'atimage-service', version: '0.1.0-alpha.0', target: 'aarch64-apple-darwin', ...overrides }));
  const length = Buffer.alloc(4); length.writeUInt32LE(metadata.length);
  return Buffer.concat([binary, Buffer.from('\0ATIMAGE_SERVICE_METADATA_V1\0'), length, metadata, Buffer.from('\0ATIMAGE_SERVICE_METADATA_END\0')]);
}
export async function fixture() {
  const root = await mkdtemp(path.join(tmpdir(), 'atimage-package-')); roots.push(root);
  const target = resolveReleaseTarget('aarch64-apple-darwin');
  const binary = serviceBinary();
  for (const page of ['index', 'capture', 'recording', 'pin']) {
    await mkdir(path.join(root, 'dist-plugin'), { recursive: true });
    await writeFile(path.join(root, 'dist-plugin', `${page}.html`), `<main>${page}</main>`);
  }
  await mkdir(path.join(root, 'src-tauri/binaries'), { recursive: true });
  await writeFile(path.join(root, 'src-tauri/binaries', 'atimage-service-aarch64-apple-darwin'), binary);
  for (const name of ['LICENSE', 'THIRD_PARTY_NOTICES.md']) await writeFile(path.join(root, name), name);
  const directory = path.join(root, 'runtimes', target.targetTriple);
  const bytes = {};
  for (const file of runtimePayloadPaths(target)) {
    bytes[file] = file.endsWith('/tesseract') ? binary : Buffer.from(file.endsWith('VERSION') ? '5.5.3\n' : file === 'notices/THIRD_PARTY_NOTICES.md' ? 'THIRD_PARTY_NOTICES.md' : `fixture:${file}`);
    await mkdir(path.dirname(path.join(directory, file)), { recursive: true });
    await writeFile(path.join(directory, file), bytes[file]);
  }
  const descriptor = createRuntimeDescriptor(target, Object.fromEntries(Object.entries(bytes).map(([name, bytes]) => [name, hash(bytes)])));
  await writeFile(path.join(directory, 'manifest.json'), JSON.stringify(descriptor));
  return { root, target, directory };
}
afterEach(async () => { await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true }))); });

const options = (target) => ({ version: '0.1.0-alpha.0', publisherKeyId: 'attson-image-test', target });
async function resign(entries, change) {
  const manifest = JSON.parse(entries.get('manifest.json').toString()); change(manifest);
  entries.set('manifest.json', Buffer.from(JSON.stringify(manifest)));
  entries.set('manifest.sig', Buffer.from(signManifest(manifest, localTestSigningKey().privateKey)));
}

describe('signed Image packages', () => {
  it.each(['0.1.0', '1.0.0'])('rejects a stale service when requested version %s occurs elsewhere in its bytes', async version => {
    const { root, target } = await fixture();
    await expect(buildTestPackage({ root, version, targetTriple: target.targetTriple })).rejects.toThrow(/service.*metadata|service.*version/i);
  });
  it.each([
    ['app identity', { appId: 'com.attson.other' }],
    ['service identity', { service: 'other-service' }],
    ['target', { target: 'x86_64-apple-darwin' }]
  ])('rejects re-signed service metadata with the wrong %s', async (_label, override) => {
    const { root, target } = await fixture(); const { output } = await buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple });
    const entries = readArchive(await readFile(output)); entries.set('native/atimage-service', serviceBinary(override));
    await resign(entries, manifest => {
      manifest.files['native/atimage-service'] = hash(entries.get('native/atimage-service'));
      manifest.nativeService.sha256 = manifest.files['native/atimage-service'];
    });
    await writeFile(output, writeArchive(entries));
    await expect(verifyPluginPackage(output, localTestSigningKey().publicKey, options(target))).rejects.toThrow(/service.*(?:metadata|identity)/i);
  });
  it('rejects multiple service metadata records despite matching byte substrings', async () => {
    const { root, target } = await fixture();
    await writeFile(path.join(root, 'src-tauri/binaries/atimage-service-aarch64-apple-darwin'), Buffer.concat([serviceBinary(), serviceBinary()]));
    await expect(buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple })).rejects.toThrow(/service.*metadata/i);
  });
  it('rejects unsafe or malformed version names before constructing an output path', () => {
    const target = resolveReleaseTarget('aarch64-apple-darwin');
    for (const version of ['../LICENSE', '0.1', '01.0.0', '0.1.0/other']) expect(() => pluginPackageFileName(version, target)).toThrow(/SemVer|version/i);
  });
  it('signs all four UI entries, five permissions, three windows, and background service', async () => {
    const { root, target } = await fixture();
    const { output, manifest } = await buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple });
    expect(path.basename(output)).toBe('AT.Image_0.1.0-alpha.0_macos_aarch64.atpkg');
    expect(manifest.appId).toBe('com.attson.image');
    expect(manifest.name).toBe('AT.Image');
    expect(manifest.permissions).toEqual(['host.theme.read', 'host.ui.auxiliary', 'host.ui.shortcuts', 'host.image.process', 'host.image.capture']);
    expect(manifest.ui).toEqual({ entry: 'ui/index.html', windows: {
      'capture-overlay': { entry: 'ui/capture.html', presentation: 'fullscreenOverlay', instancePolicy: 'single' },
      'recording-overlay': { entry: 'ui/recording.html', presentation: 'fullscreenOverlay', instancePolicy: 'single' },
      pin: { entry: 'ui/pin.html', presentation: 'floatingPin', instancePolicy: 'multiple' }
    }});
    expect(manifest.nativeService).toMatchObject({ entry: 'native/atimage-service', version: '0.1.0-alpha.0', protocolVersion: 1, lifecycle: 'background' });
    expect(Object.keys(manifest.files).sort()).toEqual(requiredPayloadPaths(target));
    await expect(verifyPluginPackage(output, localTestSigningKey().publicKey, options(target))).resolves.toEqual(manifest);
  });
  it('requires explicit production signing and rejects known test key material under a production ID', () => {
    const pair = generateKeyPairSync('ed25519');
    const env = (pair, keyId = 'attson-image-2026-01') => ({ ATIMAGE_PUBLISHER_KEY_ID: keyId, ATIMAGE_PUBLISHER_PRIVATE_KEY: pair.privateKey.export({ type: 'pkcs8', format: 'pem' }).toString(), ATIMAGE_PUBLISHER_PUBLIC_KEY: Buffer.from(pair.publicKey.export({ format: 'jwk' }).x, 'base64url').toString('base64') });
    expect(loadPublisherSigningConfig(env(pair)).keyId).toBe('attson-image-2026-01');
    expect(() => loadPublisherSigningConfig({})).toThrow(/required/);
    expect(() => loadPublisherSigningConfig(env(pair, 'other'))).toThrow(/Publisher/);
    expect(() => loadPublisherSigningConfig(env(localTestSigningKey()))).toThrow(/test signing/);
    expect(() => loadPublisherSigningConfig({ ...env(pair), ATIMAGE_PUBLISHER_PUBLIC_KEY: env(generateKeyPairSync('ed25519')).ATIMAGE_PUBLISHER_PUBLIC_KEY })).toThrow(/match/);
  });
  it.each([
    ['identity', m => { m.appId = 'com.attson.wrong'; }],
    ['version', m => { m.version = '0.2.0'; }],
    ['target', m => { m.target.arch = 'x86_64'; }],
    ['permissions', m => { m.permissions.pop(); }],
    ['windows', m => { m.ui.windows.pin.instancePolicy = 'single'; }],
    ['lifecycle', m => { m.nativeService.lifecycle = 'onDemand'; }]
  ])('rejects a valid signature over the wrong %s contract', async (_label, change) => {
    const { root, target } = await fixture(); const { output } = await buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple });
    const entries = readArchive(await readFile(output)); await resign(entries, change); await writeFile(output, writeArchive(entries));
    await expect(verifyPluginPackage(output, localTestSigningKey().publicKey, options(target))).rejects.toThrow();
  });
  it.each(['ui/index.html', 'runtime/tesseract/tessdata/eng.traineddata', 'native/atimage-service'])('rejects tampered %s bytes', async (entry) => {
    const { root, target } = await fixture(); const { output } = await buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple });
    const entries = readArchive(await readFile(output)); entries.set(entry, Buffer.from('tampered')); await writeFile(output, writeArchive(entries));
    await expect(verifyPluginPackage(output, localTestSigningKey().publicKey, options(target))).rejects.toThrow(/hash/);
  });
  it.each(['tesseract/tessdata/eng.traineddata', 'notices/tessdata-LICENSE'])('rejects rehashed pinned payload %s before packaging', async file => {
    const { root, target, directory } = await fixture();
    const modified = Buffer.from('modified source payload'); await writeFile(path.join(directory, file), modified);
    const descriptor = JSON.parse(await readFile(path.join(directory, 'manifest.json'), 'utf8'));
    descriptor.files[file] = hash(modified); await writeFile(path.join(directory, 'manifest.json'), JSON.stringify(descriptor));
    await expect(buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple })).rejects.toThrow(/pinned/);
  });
  it.each(['tesseract/tessdata/eng.traineddata', 'notices/tessdata-LICENSE'])('rejects rehashed pinned payload %s under a valid new package signature', async file => {
    const { root, target } = await fixture(); const { output } = await buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple });
    const entries = readArchive(await readFile(output)), modified = Buffer.from('modified source payload');
    entries.set(`runtime/${file}`, modified);
    const descriptor = JSON.parse(entries.get('runtime/manifest.json').toString()); descriptor.files[file] = hash(modified);
    entries.set('runtime/manifest.json', Buffer.from(JSON.stringify(descriptor)));
    await resign(entries, manifest => {
      manifest.files[`runtime/${file}`] = hash(modified);
      manifest.files['runtime/manifest.json'] = hash(entries.get('runtime/manifest.json'));
    });
    await writeFile(output, writeArchive(entries));
    await expect(verifyPluginPackage(output, localTestSigningKey().publicKey, options(target))).rejects.toThrow(/pinned/);
  });
  it('rejects executable additions even when signed under a UI asset path', async () => {
    const { root, target } = await fixture(); const { output } = await buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple });
    const entries = readArchive(await readFile(output)); entries.set('ui/assets/rogue.exe', Buffer.from('executable'));
    await resign(entries, m => { m.files['ui/assets/rogue.exe'] = hash(Buffer.from('executable')); }); await writeFile(output, writeArchive(entries));
    await expect(verifyPluginPackage(output, localTestSigningKey().publicKey, options(target))).rejects.toThrow(/unexpected/);
  });
  it('rejects extra runtime libraries before packaging', async () => {
    const { root, target, directory } = await fixture(); await writeFile(path.join(directory, 'rogue.dylib'), 'rogue');
    await expect(buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple })).rejects.toThrow(/exact|unexpected/);
  });
  it('rejects missing signed auxiliary HTML', () => {
    const target = resolveReleaseTarget('aarch64-apple-darwin'); const files = Object.fromEntries(requiredPayloadPaths(target).filter(p => p !== 'ui/pin.html').map(p => [p, 'a'.repeat(64)]));
    expect(() => createPluginManifest({ ...options(target), files })).toThrow(/missing/);
  });
});

it('refuses to mix production identity inputs with explicit test packaging', async () => {
  const { selectSigningConfig } = await import('../scripts/package-plugin.mjs');
  expect(selectSigningConfig({}, { testSigning: true }).keyId).toBe('attson-image-test');
  expect(() => selectSigningConfig({ ATIMAGE_PUBLISHER_KEY_ID: 'attson-image-2026-01' }, { testSigning: true })).toThrow(/mix|production/i);
});
it('bundles the validated target runtime under the standalone resource root', async () => {
  const { root, target } = await fixture();
  const { tauriBuildConfig } = await import('../scripts/tauri-build.mjs');
  expect(await tauriBuildConfig({ root, targetTriple: target.targetTriple })).toEqual({ bundle: { resources: { '../runtimes/aarch64-apple-darwin/': 'runtime/' } } });
});

it('rejects the wrong public key and a corrupted detached signature', async () => {
  const { root, target } = await fixture(); const { output } = await buildTestPackage({ root, version: '0.1.0-alpha.0', targetTriple: target.targetTriple });
  await expect(verifyPluginPackage(output, generateKeyPairSync('ed25519').publicKey, options(target))).rejects.toThrow(/signature/);
  const entries = readArchive(await readFile(output)); entries.set('manifest.sig', Buffer.from('a'.repeat(88))); await writeFile(output, writeArchive(entries));
  await expect(verifyPluginPackage(output, localTestSigningKey().publicKey, options(target))).rejects.toThrow(/signature/);
});
