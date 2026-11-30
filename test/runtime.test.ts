// @ts-nocheck
import { describe, expect, it } from 'vitest';
import { createRuntimeDescriptor, runtimePayloadPaths, validateRuntimeDescriptor, assertNativeTarget, assertTesseractVersion } from '../scripts/prepare-runtime.mjs';
import { resolveReleaseTarget } from '../scripts/package-plugin.mjs';
import { readArchive, writeArchive } from '../scripts/archive.mjs';

const mac = resolveReleaseTarget('aarch64-apple-darwin');
describe('runtime boundary', () => {
  it('requires all four pinned language data files on every supported target and limits Linux plugins', () => {
    for (const triple of ['aarch64-apple-darwin', 'x86_64-apple-darwin', 'aarch64-unknown-linux-gnu', 'x86_64-unknown-linux-gnu', 'x86_64-pc-windows-msvc']) {
      const paths = runtimePayloadPaths(resolveReleaseTarget(triple));
      for (const language of ['eng', 'chi_sim', 'chi_tra', 'jpn']) expect(paths).toContain(`tesseract/tessdata/${language}.traineddata`);
      expect(paths.some(p => p.startsWith('gstreamer/'))).toBe(triple.includes('linux'));
      if (triple.includes('linux')) expect(paths.filter(p => p.startsWith('gstreamer/plugins/'))).toEqual(['gstreamer/plugins/libgstapp.so', 'gstreamer/plugins/libgstcoreelements.so', 'gstreamer/plugins/libgstmatroska.so', 'gstreamer/plugins/libgstvideoconvertscale.so', 'gstreamer/plugins/libgstvideocrop.so', 'gstreamer/plugins/libgstvpx.so']);
    }
  });
  it('rejects descriptor target, source pins, runtime versions, hashes, and extra files', () => {
    const files = Object.fromEntries(runtimePayloadPaths(mac).map(p => [p, 'a'.repeat(64)]));
    const descriptor = createRuntimeDescriptor(mac, files);
    expect(() => validateRuntimeDescriptor(descriptor, mac)).not.toThrow();
    for (const mutate of [d => d.target = 'x86_64-apple-darwin', d => d.tesseract.version = '5.5.2', d => d.tesseract.vcpkgCommit = 'a'.repeat(40), d => d.tessdata.commit = 'b'.repeat(40), d => d.tessdata.languages.pop(), d => d.files['rogue.dll'] = 'a'.repeat(64), d => d.files['tesseract/VERSION'] = 'no']) {
      const bad = structuredClone(descriptor); mutate(bad); expect(() => validateRuntimeDescriptor(bad, mac)).toThrow();
    }
  });
  it('rejects a version substring and accepts only exact Tesseract 5.5.3', () => {
    expect(() => assertTesseractVersion('tesseract 5.5.3\n leptonica-1.85.0')).not.toThrow();
    for (const text of ['tesseract 5.5.30', 'tesseract 5.5.3-dev', 'not-tesseract 5.5.3']) expect(() => assertTesseractVersion(text)).toThrow();
  });
  it('rejects an executable for the wrong CPU or an arbitrary script', () => {
    const binary = Buffer.alloc(128); binary.writeUInt32LE(0xfeedfacf); binary.writeUInt32LE(0x100000c, 4);
    expect(() => assertNativeTarget(binary, mac)).not.toThrow(); binary.writeUInt32LE(0x1000007, 4);
    expect(() => assertNativeTarget(binary, mac)).toThrow(/target/);
    expect(() => assertNativeTarget(Buffer.from('#!/bin/sh\necho tesseract 5.5.3'), mac)).toThrow();
  });
  it.each(['../escape', '/absolute', 'a\\b', 'C:/escape', 'a/../escape', 'a//b'])('rejects unsafe archive entry %s before reading a payload', (name) => {
    expect(() => readArchive(writeArchive([[name, Buffer.from('test')]]))).toThrow(/unsafe/);
  });
  it('rejects duplicate archive entries', () => {
    expect(() => readArchive(writeArchive([['same', Buffer.from('a')], ['same', Buffer.from('b')]]))).toThrow(/duplicate/);
  });
  it('rejects declared file/package sizes before decompression', () => {
    const archive = writeArchive([['test', Buffer.from('test')]]); const offset = archive.indexOf(Buffer.from([0x50, 0x4b, 0x01, 0x02]));
    archive.writeUInt32LE(0x7fffffff, offset + 24);
    expect(() => readArchive(archive)).toThrow(/large|size/);
  });
});

describe('service and desktop staging', () => {
  it('stages only the target service and applies release path remapping', async () => {
    const { serviceBuildPlan } = await import('../scripts/stage-service.mjs');
    const release = serviceBuildPlan({ root: '/project', targetTriple: 'x86_64-pc-windows-msvc', release: true, env: {}, homeDirectory: '/developer' });
    expect(release.args).toEqual(['build', '--locked', '--bin', 'atimage-service', '--target', 'x86_64-pc-windows-msvc', '--release']);
    expect(release.destination).toBe('/project/src-tauri/binaries/atimage-service-x86_64-pc-windows-msvc.exe');
    expect(release.env.CARGO_ENCODED_RUSTFLAGS).toContain('--remap-path-prefix=/developer=/build');
    expect(() => serviceBuildPlan({ root: '/project', targetTriple: 'wrong', release: true })).toThrow(/Unsupported/);
  });
  it('rejects missing runtime resources before invoking the desktop bundler', async () => {
    const { tauriBuildConfig } = await import('../scripts/tauri-build.mjs');
    await expect(tauriBuildConfig({ root: '/missing', targetTriple: 'aarch64-apple-darwin' })).rejects.toThrow();
  });
});

describe('pinned source data', () => {
  it('rejects language models that differ from the pinned upstream bytes', async () => {
    const { assertTessdataHash } = await import('../scripts/prepare-runtime.mjs');
    expect(() => assertTessdataHash('eng', Buffer.from('untrusted model'))).toThrow(/pinned/);
    expect(() => assertTessdataHash('unknown', Buffer.from('untrusted model'))).toThrow(/pinned/);
  });
  it('enforces payload-specific size limits before inflation', () => {
    expect(() => readArchive(writeArchive([['manifest.json', Buffer.from('oversized')]]), { fileLimit: () => 4 })).toThrow(/size/);
  });
});

describe('static dependency notices', () => {
  it('covers the resolved pinned static dependency closure without shipping build tools', () => {
    const paths = runtimePayloadPaths(mac);
    for (const dependency of ['bzip2', 'curl', 'libarchive', 'liblzma', 'libspng', 'libxml2', 'lz4', 'mbedtls', 'openssl', 'zstd']) expect(paths).toContain(`notices/licenses/${dependency}-copyright`);
    expect(paths.some(p => p.includes('vcpkg-cmake'))).toBe(false);
    const linux = runtimePayloadPaths(resolveReleaseTarget('x86_64-unknown-linux-gnu'));
    expect(linux).not.toContain('notices/licenses/mbedtls-copyright');
  });
});

describe('package budgets', () => {
  it('rejects excessive file counts and aggregate payload sizes before accumulating bytes', async () => {
    const { assertPackageBudget } = await import('../scripts/archive.mjs');
    expect(() => assertPackageBudget(4097, 1)).toThrow(/count/);
    expect(() => assertPackageBudget(1, 384 * 1024 * 1024 + 1)).toThrow(/size/);
    expect(() => assertPackageBudget(32, 40 * 1024 * 1024)).not.toThrow();
  });
});

it('rejects archive links and case-colliding entries before payload access', () => {
  const archive = writeArchive([['link', Buffer.from('target')]]);
  const central = archive.indexOf(Buffer.from([0x50, 0x4b, 0x01, 0x02]));
  archive.writeUInt32LE((0o120777 * 65536) >>> 0, central + 38);
  expect(() => readArchive(archive)).toThrow(/regular/);
  expect(() => readArchive(writeArchive([['Case', Buffer.from('a')], ['case', Buffer.from('b')]]))).toThrow(/duplicate/);
});

it.each(['ui/assets/CON.js', 'ui/assets/nul.css', 'ui/assets/LPT1.png', 'trailing.', 'trailing '])('rejects unsafe Windows filename semantics in %s', name => {
  expect(() => readArchive(writeArchive([[name, Buffer.from('test')]]))).toThrow(/unsafe/);
});
