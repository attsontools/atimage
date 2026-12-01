// @ts-nocheck
import { describe, expect, it } from 'vitest';
import { lstat, mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createRuntimeDescriptor, runtimePolicy, runtimePayloadPaths, validateRuntimeDescriptor, assertNativeTarget, assertTesseractVersion, assertWindowsSystemDependencies, stageRuntimeLibrary } from '../scripts/prepare-runtime.mjs';
import { resolveReleaseTarget } from '../scripts/package-plugin.mjs';
import { readArchive, writeArchive } from '../scripts/archive.mjs';

const mac = resolveReleaseTarget('aarch64-apple-darwin');
function runtimeFiles() {
  const files = Object.fromEntries(runtimePayloadPaths(mac).map(p => [p, 'a'.repeat(64)]));
  for (const language of runtimePolicy.tessdata.languages) files[`tesseract/tessdata/${language}.traineddata`] = runtimePolicy.tessdata.sha256[language];
  files['notices/tessdata-LICENSE'] = runtimePolicy.tessdata.licenseSha256;
  return files;
}
it.skipIf(process.platform === 'win32')('stages Linux SONAME symlinks as regular native library bytes', async () => {
  const root = await mkdtemp(path.join(tmpdir(), 'atimage-soname-'));
  try {
    const binary = Buffer.alloc(64); binary.set([0x7f, 0x45, 0x4c, 0x46, 2, 1]); binary.writeUInt16LE(62, 18);
    await writeFile(path.join(root, 'libvpx.so.9.0.0'), binary);
    await symlink('libvpx.so.9.0.0', path.join(root, 'libvpx.so.9'));
    const destination = path.join(root, 'runtime/gstreamer/lib/libvpx.so.9');
    await stageRuntimeLibrary(path.join(root, 'libvpx.so.9'), destination, resolveReleaseTarget('x86_64-unknown-linux-gnu'));
    expect((await lstat(destination)).isFile()).toBe(true);
    expect((await lstat(destination)).isSymbolicLink()).toBe(false);
    expect(await readFile(destination)).toEqual(binary);
    await expect(stageRuntimeLibrary(path.join(root, 'libvpx.so.9'), destination, resolveReleaseTarget('aarch64-unknown-linux-gnu'))).rejects.toThrow(/target/);
  } finally { await rm(root, { recursive: true, force: true }); }
});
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
    const files = runtimeFiles();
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
  it('rejects hidden bytes after the DEFLATE stream inside a compressed entry', () => {
    const archive = writeArchive([['signed.txt', Buffer.from('signed payload')]]);
    expect(readArchive(archive).get('signed.txt').toString()).toBe('signed payload');
    const central = archive.readUInt32LE(archive.length - 6), hidden = Buffer.from('unsigned hidden bytes');
    const altered = Buffer.concat([archive.subarray(0, central), hidden, archive.subarray(central)]);
    const compressedLength = archive.readUInt32LE(18) + hidden.length;
    altered.writeUInt32LE(compressedLength, 18);
    altered.writeUInt32LE(compressedLength, central + hidden.length + 20);
    altered.writeUInt32LE(central + hidden.length, altered.length - 6);
    expect(() => readArchive(altered)).toThrow(/compressed|DEFLATE|trailing/);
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
  it.each(['eng', 'chi_sim', 'chi_tra', 'jpn', 'license'])('binds the descriptor payload digest for %s to its source pin', name => {
    const descriptor = createRuntimeDescriptor(mac, runtimeFiles());
    const file = name === 'license' ? 'notices/tessdata-LICENSE' : `tesseract/tessdata/${name}.traineddata`;
    descriptor.files[file] = '0'.repeat(64);
    expect(() => validateRuntimeDescriptor(descriptor, mac)).toThrow(/pinned/);
    expect(() => createRuntimeDescriptor(mac, descriptor.files)).toThrow(/pinned/);
  });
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
  it('accepts Windows system DLLs and names rejected third-party dependencies', () => {
    const systemDlls = new Set(['kernel32.dll', 'wldap32.dll']);
    const systemOnly = `
      Image has the following dependencies:

        KERNEL32.dll
        WLDAP32.dll
        api-ms-win-core-file-l1-1-0.dll
        ext-ms-win-shell-shell32-l1-2-0.dll
    `;
    expect(() => assertWindowsSystemDependencies(systemOnly, systemDlls)).not.toThrow();

    const thirdParty = `${systemOnly}\n        libtesseract-5.dll\n`;
    expect(() => assertWindowsSystemDependencies(thirdParty, systemDlls))
      .toThrow(/libtesseract-5\.dll/);
  });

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
