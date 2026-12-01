// @ts-nocheck
import { existsSync, readFileSync } from 'node:fs';
import { mkdtemp, mkdir, readFile, readdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import * as release from '../scripts/verify-release.mjs';

const workflow = existsSync('.github/workflows/release.yml') ? readFileSync('.github/workflows/release.yml', 'utf8') : '';
const sdkArchive = 'https://gh-proxy.com/https://github.com/attsontools/attool-plugin-sdk/archive/c037669a13b98c5d63c6f19c8ee846a63e40c688.tar.gz';
const targets = [
  { runner: 'macos-15', target: 'aarch64-apple-darwin', triplet: 'arm64-osx', os: 'macos', arch: 'aarch64', bundle: 'dmg', exe: '' },
  { runner: 'macos-15-intel', target: 'x86_64-apple-darwin', triplet: 'x64-osx', os: 'macos', arch: 'x86_64', bundle: 'dmg', exe: '' },
  { runner: 'ubuntu-24.04-arm', target: 'aarch64-unknown-linux-gnu', triplet: 'arm64-linux', os: 'linux', arch: 'aarch64', bundle: 'deb', exe: '' },
  { runner: 'ubuntu-24.04', target: 'x86_64-unknown-linux-gnu', triplet: 'x64-linux', os: 'linux', arch: 'x86_64', bundle: 'deb', exe: '' },
  { runner: 'windows-latest', target: 'x86_64-pc-windows-msvc', triplet: 'x64-windows-static', os: 'windows', arch: 'x86_64', bundle: 'nsis', exe: '.exe' }
];
function job(name) {
  return workflow.match(new RegExp(`^  ${name}:\\n([\\s\\S]*?)(?=^  [a-z]+:|$(?![\\s\\S]))`, 'm'))?.[1] || '';
}
function steps(name) {
  return job(name).split(/^      - /m).slice(1).map(raw => ({
    raw, name: raw.match(/^name: (.+)$/m)?.[1], uses: raw.match(/^uses: (.+)$/m)?.[1],
    run: raw.match(/^        run: \|\n((?:          .*\n|\n)*)/m)?.[1]?.replace(/^          /gm, '')
      || raw.match(/^run: (.+)$/m)?.[1] || raw.match(/^        run: (.+)$/m)?.[1]
  }));
}
function step(name, title) {
  const result = steps(name).find(entry => entry.name === title);
  expect(result, `${name}: ${title}`).toBeDefined();
  return result;
}
function ordered(name, titles) {
  const all = steps(name).map(entry => entry.name);
  const positions = titles.map(title => {
    expect(all, `${name}: missing ${title}`).toContain(title);
    return all.indexOf(title);
  });
  expect(positions).toEqual([...positions].sort((a, b) => a - b));
}

describe('native Image release workflow', () => {
  it('gates all five native builds on tests and only publishes v-prefixed tags', () => {
    expect(workflow).toMatch(/on:\n  push:\n    tags:\n      - 'v\*'/);
    expect(job('build')).toMatch(/^    needs: test$/m);
    expect(job('release')).toMatch(/^    needs: build$/m);
    expect(job('release')).toContain("if: startsWith(github.ref, 'refs/tags/v')");
    const matrix = [...job('build').matchAll(/^          - (\{.+\})$/gm)].map(match => JSON.parse(match[1]));
    expect(matrix).toEqual(targets);
    expect(job('build')).toContain('runs-on: ${{ matrix.runner }}');
    expect(steps('test').filter(s => s.run).map(s => s.run)).toEqual(expect.arrayContaining([
      'pnpm test', 'pnpm build', 'pnpm build:plugin', 'cargo fmt --check --all',
      'cargo fmt --check --manifest-path src-tauri/Cargo.toml', 'cargo test --locked',
      'cargo test --locked --manifest-path src-tauri/Cargo.toml'
    ]));
  });

  it.each(['test', 'build', 'release'])('installs the immutable SDK archive without a sibling checkout in %s', name => {
    expect(workflow).toContain('working-directory: atimage');
    const checkout = steps(name).filter(s => s.uses === 'actions/checkout@v4');
    expect(checkout).toHaveLength(1);
    expect(checkout[0].raw).toContain('path: atimage');
    expect(step(name, 'Install Image dependencies').run).toBe('pnpm install --frozen-lockfile');
  });

  it('pins the SDK dependency and lockfile to the verified immutable archive', () => {
    const packageJson = JSON.parse(readFileSync('package.json', 'utf8'));
    const lockfile = readFileSync('pnpm-lock.yaml', 'utf8');
    expect(packageJson.dependencies['@attson/plugin-sdk']).toBe(sdkArchive);
    expect(lockfile).toContain(sdkArchive);
    expect(workflow).not.toContain('attool-plugin-sdk/.worktrees');
    expect(workflow).not.toContain('Build pinned SDK');
  });

  it('stages a bounded release sidecar before the standalone build script runs on a clean test runner', () => {
    expect(step('test', 'Stage test native service').run).toBe('pnpm stage:service --release');
    ordered('test', ['Test native service', 'Stage test native service', 'Test standalone shell']);
    expect(step('test', 'Test native service').run).toBe('cargo test --locked');
    expect(step('test', 'Test standalone shell').run).toBe('cargo test --locked --manifest-path src-tauri/Cargo.toml');
  });

  it('prepares, validates and smokes the pinned native runtime before building either distribution', () => {
    const cache = steps('build').find(s => s.uses === 'actions/cache@v4');
    expect(cache).toBeDefined();
    expect(cache.raw).toContain('atimage/.runtime-build/installed');
    expect(cache.raw).toContain('atimage/.runtime-build/vcpkg/downloads');
    expect(cache.raw).toContain('atimage/.runtime-build/tessdata');
    expect(cache.raw).toContain("${{ matrix.target }}-${{ hashFiles('atimage/runtime-manifest.json', 'atimage/vcpkg.json') }}");
    expect(cache.raw).not.toContain('restore-keys:');
    expect(steps('build').findIndex(s => s.uses === 'actions/cache@v4')).toBeLessThan(steps('build').findIndex(s => s.name === 'Fetch pinned runtime sources'));
    ordered('build', ['Sync release versions', 'Verify release versions', 'Fetch pinned runtime sources',
      'Bootstrap vcpkg on Unix', 'Bootstrap vcpkg on Windows', 'Build static Tesseract', 'Fetch pinned language models',
      'Prepare pinned runtime', 'Smoke pinned runtime', 'Stage native service',
      'Build standalone installer', 'Build plugin UI', 'Sign and verify plugin package', 'Stage exact release assets']);
    expect(job('build')).toContain('ATIMAGE_RELEASE_TARGET: ${{ matrix.target }}');
    expect(job('build')).toContain('/.runtime-build/installed/${{ matrix.triplet }}');
    expect(job('build')).toContain('/tools/tesseract/tesseract${{ matrix.exe }}');
    const fetch = step('build', 'Fetch pinned runtime sources');
    expect(fetch.run).toContain("require('./runtime-manifest.json').tesseract.vcpkgCommit");
    expect(fetch.run).toContain('fetch --depth 1 origin "$VCPKG_COMMIT"');
    expect(fetch.run).toContain('checkout --detach "$VCPKG_COMMIT"');
    expect(step('build', 'Build static Tesseract').run).toContain('install --triplet "${{ matrix.triplet }}"');
    expect(step('build', 'Build static Tesseract').run).toContain('vcpkg${{ matrix.exe }}');
    expect(step('build', 'Build static Tesseract').run).toContain('for attempt in 1 2 3');
    expect(step('build', 'Build static Tesseract').run).toContain("Couldn't resolve host name");
    expect(step('build', 'Build static Tesseract').run).toContain('exit "$status"');
    expect(steps('build').find(s => s.uses === 'dtolnay/rust-toolchain@stable')?.raw).toContain('targets: ${{ matrix.target }}');
    const models = step('build', 'Fetch pinned language models');
    expect(models.run).toContain('${tessdata.commit}/${file}');
    expect(models.run).toContain("tessdata.languages.map(language => `${language}.traineddata`)");
    expect(models.run).toContain("createHash('sha256').update(bytes).digest('hex') !== expected");
    expect(step('build', 'Prepare pinned runtime').run).toBe('pnpm build:runtime');
    expect(step('build', 'Smoke pinned runtime').run).toBe('node scripts/smoke-runtime.mjs "${{ matrix.target }}"');
    for (const title of ['Prepare pinned runtime', 'Smoke pinned runtime', 'Stage native service', 'Build standalone installer', 'Sign and verify plugin package']) expect(step('build', title).raw).not.toMatch(/^        if:/m);
    expect(step('build', 'Stage native service').run).toBe('pnpm stage:service --release');
    expect(step('build', 'Build standalone installer').run).toBe('pnpm tauri:build --target ${{ matrix.target }} --bundles ${{ matrix.bundle }}');
  });

  it('uses native Linux GStreamer and the Windows compiler environment for their own runners', () => {
    const linux = step('build', 'Install Linux dependencies');
    expect(linux.raw).toContain("if: runner.os == 'Linux'");
    for (const pkg of ['gstreamer1.0-tools', 'gstreamer1.0-plugins-base', 'gstreamer1.0-plugins-good', 'libvpx9', 'patchelf', 'python3-gi', 'python3-gst-1.0']) expect(linux.run).toContain(pkg);
    expect(job('build')).toContain('ATIMAGE_GST_INSPECT_PATH: /usr/bin/gst-inspect-1.0');
    const msvc = steps('build').find(s => s.uses === 'ilammy/msvc-dev-cmd@v1');
    expect(msvc?.raw).toContain("if: runner.os == 'Windows'");
    expect(msvc?.raw).toContain('arch: x64');
    const linker = step('build', 'Pin MSVC linker');
    expect(linker.raw).toContain("if: runner.os == 'Windows'");
    expect(linker.raw).toContain('shell: pwsh');
    expect(linker.run).toContain('$env:VCToolsInstallDir');
    expect(linker.run).toContain('Hostx64\\x64\\link.exe');
    expect(linker.run).toContain('CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER');
    expect(linker.run).toContain('$env:GITHUB_ENV');
    expect(step('build', 'Bootstrap vcpkg on Windows').raw).toContain("if: runner.os == 'Windows'");
    expect(step('build', 'Bootstrap vcpkg on Unix').raw).toContain("if: runner.os != 'Windows'");
  });

  it('limits production signing to the three Image secrets and verifies before upload and publication', () => {
    const secrets = [...workflow.matchAll(/secrets\.([A-Z0-9_]+)/g)].map(m => m[1]);
    expect([...new Set(secrets)].sort()).toEqual(['ATIMAGE_PUBLISHER_KEY_ID', 'ATIMAGE_PUBLISHER_PRIVATE_KEY', 'ATIMAGE_PUBLISHER_PUBLIC_KEY']);
    expect(workflow).not.toContain('--test-signing');
    const sign = step('build', 'Sign and verify plugin package');
    expect(sign.run).toBe('pnpm package:plugin');
    for (const name of ['KEY_ID', 'PRIVATE_KEY', 'PUBLIC_KEY']) expect(sign.raw).toContain(`ATIMAGE_PUBLISHER_${name}: \${{ secrets.ATIMAGE_PUBLISHER_${name} }}`);
    const upload = steps('build').find(s => s.uses === 'actions/upload-artifact@v4');
    expect(upload?.raw).toContain('name: image-${{ matrix.target }}');
    expect(upload?.raw).toContain('if-no-files-found: error');
    expect(steps('build').findIndex(s => s.uses === 'actions/upload-artifact@v4')).toBeGreaterThan(steps('build').findIndex(s => s.name === 'Stage exact release assets'));
    const download = steps('release').find(s => s.uses === 'actions/download-artifact@v4');
    expect(download?.raw).toContain('pattern: image-*');
    expect(download?.raw).toContain('merge-multiple: true');
    ordered('release', ['Install Image dependencies', 'Verify release asset set', 'Publish release']);
    expect(step('release', 'Verify release asset set').run).toContain('node scripts/verify-release.mjs assets release-assets "${GITHUB_REF_NAME#v}"');
    expect(step('release', 'Publish release').run).toContain('gh release create "${GITHUB_REF_NAME}" release-assets/*');
    expect(step('build', 'Sync release versions').run).toBe('node scripts/verify-release.mjs sync "${GITHUB_REF_NAME}"');
    expect(step('build', 'Verify release versions').run).toBe('node scripts/verify-release.mjs versions "${GITHUB_REF_NAME}"');
    expect(step('build', 'Stage exact release assets').run).toBe('node scripts/verify-release.mjs stage "${RUNNER_TEMP}/stage" "${GITHUB_REF_NAME#v}" "${{ matrix.target }}"');
  });
});

const temporary = [];
afterEach(async () => { const { rm } = await import('node:fs/promises'); await Promise.all(temporary.splice(0).map(root => rm(root, { recursive: true, force: true }))); });
async function fixture() { const root = await mkdtemp(path.join(tmpdir(), 'atimage-release-')); temporary.push(root); await mkdir(path.join(root, 'src-tauri'), { recursive: true }); return root; }

describe('release orchestration on real files', () => {
  it('syncs and verifies all four versions without altering dependency versions or accepting an invalid tag', async () => {
    expect(release.syncProjectVersions).toBeTypeOf('function');
    const root = await fixture();
    await writeFile(path.join(root, 'package.json'), JSON.stringify({ name: 'atimage', version: '0.1.0', dependencies: { vue: '3.5.33' } }));
    await writeFile(path.join(root, 'src-tauri/tauri.conf.json'), JSON.stringify({ identifier: 'com.attson.image', version: '0.1.0' }));
    const cargo = '[package]\nname = "atimage"\nversion = "0.1.0"\n\n[dependencies]\nother = { version = "9.8.7" }\n';
    for (const file of ['Cargo.toml', 'src-tauri/Cargo.toml']) await writeFile(path.join(root, file), cargo);
    const lock = 'version = 4\n\n[[package]]\nname = "atimage"\nversion = "0.1.0"\n\n[[package]]\nname = "atimage-desktop"\nversion = "0.1.0"\n\n[[package]]\nname = "other"\nversion = "9.8.7"\n';
    for (const file of ['Cargo.lock', 'src-tauri/Cargo.lock']) await writeFile(path.join(root, file), lock);
    await expect(release.syncProjectVersions(root, 'v2.3.4-alpha.5')).resolves.toBe('2.3.4-alpha.5');
    await expect(release.verifyProjectVersions(root, 'v2.3.4-alpha.5')).resolves.toBe('2.3.4-alpha.5');
    expect(JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8')).dependencies.vue).toBe('3.5.33');
    for (const file of ['Cargo.lock', 'src-tauri/Cargo.lock']) {
      const content = await readFile(path.join(root, file), 'utf8');
      expect(content).toContain('name = "atimage"\nversion = "2.3.4-alpha.5"');
      expect(content).toContain('name = "atimage-desktop"\nversion = "2.3.4-alpha.5"');
      expect(content).toContain('name = "other"\nversion = "9.8.7"');
    }
    for (const file of ['Cargo.toml', 'src-tauri/Cargo.toml']) {
      expect(await readFile(path.join(root, file), 'utf8')).toContain('other = { version = "9.8.7" }');
      await writeFile(path.join(root, file), cargo);
      await expect(release.verifyProjectVersions(root, 'v2.3.4-alpha.5')).rejects.toThrow(/must all match/);
      await release.syncProjectVersions(root, 'v2.3.4-alpha.5');
    }
    const before = await readFile(path.join(root, 'package.json'), 'utf8');
    await expect(release.syncProjectVersions(root, 'v1.2.3;echo bad')).rejects.toThrow(/SemVer/);
    expect(await readFile(path.join(root, 'package.json'), 'utf8')).toBe(before);
  });

  it('validates the complete version input set before changing any project files', async () => {
    const root = await fixture();
    const original = '{"version":"0.1.0"}';
    for (const file of ['package.json', 'src-tauri/tauri.conf.json']) await writeFile(path.join(root, file), original);
    await writeFile(path.join(root, 'Cargo.toml'), '[package]\nname = "atimage"\n\n[dependencies.other]\nversion = "9.8.7"\n');
    await expect(release.syncProjectVersions(root, 'v1.2.3')).rejects.toThrow(/Cargo package version/);
    expect(await readFile(path.join(root, 'package.json'), 'utf8')).toBe(original);
  });

  it.each(targets)('stages only the exact $os/$arch target installer and package', async target => {
    expect(release.stageReleaseAssets).toBeTypeOf('function');
    const root = await fixture(), version = '1.2.3-alpha.4', output = path.join(root, 'stage');
    const extension = target.bundle === 'nsis' ? 'exe' : target.bundle;
    const installer = path.join(root, 'src-tauri/target', target.target, 'release/bundle', target.bundle, `original.${extension}`);
    await mkdir(path.dirname(installer), { recursive: true }); await writeFile(installer, 'native installer');
    await mkdir(path.join(root, 'artifacts')); await writeFile(path.join(root, 'artifacts', `AT.Image_${version}_${target.os}_${target.arch}.atpkg`), 'signed package');
    const stale = path.join(root, 'src-tauri/target/wrong-target/release/bundle', target.bundle, `stale.${extension}`);
    await mkdir(path.dirname(stale), { recursive: true }); await writeFile(stale, 'stale target');
    await release.stageReleaseAssets({ root, directory: output, version, targetTriple: target.target });
    expect((await readdir(output)).sort()).toEqual([`AT.Image_${version}_${target.os}_${target.arch}.${extension}`, `AT.Image_${version}_${target.os}_${target.arch}.atpkg`].sort());
    expect(await readFile(path.join(output, `AT.Image_${version}_${target.os}_${target.arch}.${extension}`), 'utf8')).toBe('native installer');
    await writeFile(path.join(path.dirname(installer), `duplicate.${extension}`), 'duplicate');
    await expect(release.stageReleaseAssets({ root, directory: output, version, targetTriple: target.target })).rejects.toThrow(/exactly one/);
  });

  it.each(['empty installer', 'directory installer', 'missing package', 'empty package', 'extra stage file'])('rejects %s rather than uploading an incomplete asset pair', async problem => {
    const root = await fixture(), directory = path.join(root, 'stage');
    const source = path.join(root, 'src-tauri/target/aarch64-apple-darwin/release/bundle/dmg/installer.dmg');
    await mkdir(path.dirname(source), { recursive: true });
    if (problem === 'directory installer') await mkdir(source);
    else await writeFile(source, problem === 'empty installer' ? '' : 'installer');
    await mkdir(path.join(root, 'artifacts'));
    if (problem !== 'missing package') await writeFile(path.join(root, 'artifacts/AT.Image_1.2.3_macos_aarch64.atpkg'), problem === 'empty package' ? '' : 'package');
    if (problem === 'extra stage file') { await mkdir(directory); await writeFile(path.join(directory, 'stale.atpkg'), 'extra'); }
    await expect(release.stageReleaseAssets({ root, directory, version: '1.2.3', targetTriple: 'aarch64-apple-darwin' })).rejects.toThrow();
  });
});
