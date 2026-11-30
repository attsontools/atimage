// @ts-nocheck
import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { afterEach, expect, it, vi } from 'vitest';
import { createRuntimeDescriptor, resolveReleaseTarget, runtimePayloadPaths } from '../scripts/prepare-runtime.mjs';

vi.mock('../scripts/runtime-policy.mjs', async importOriginal => {
  const { runtimePolicy } = await importOriginal();
  const policy = structuredClone(runtimePolicy);
  for (const language of policy.tessdata.languages) policy.tessdata.sha256[language] = createHash('sha256').update('model').digest('hex');
  policy.tessdata.licenseSha256 = createHash('sha256').update('notice').digest('hex');
  return { runtimePolicy: policy };
});

const temporary = [];
afterEach(async () => { await Promise.all(temporary.splice(0).map(root => rm(root, { recursive: true, force: true }))); });
async function smokeModule() {
  expect(existsSync('scripts/smoke-runtime.mjs'), 'native runtime smoke implementation').toBe(true);
  return import('../scripts/smoke-runtime.mjs');
}
async function fixture(targetTriple) {
  const root = await mkdtemp(path.join(tmpdir(), 'atimage-runtime-smoke-test-')); temporary.push(root);
  const target = resolveReleaseTarget(targetTriple), runtime = path.join(root, 'runtimes', targetTriple), files = {};
  const native = Buffer.alloc(64);
  if (target.targetOs === 'linux') { Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1]).copy(native); native.writeUInt16LE(target.targetArch === 'aarch64' ? 183 : 62, 18); }
  else if (target.targetOs === 'windows') { native.write('MZ'); native.writeUInt32LE(40, 0x3c); native.writeUInt32LE(0x4550, 40); native.writeUInt16LE(0x8664, 44); }
  else { native.writeUInt32LE(0xfeedfacf); native.writeUInt32LE(target.targetArch === 'aarch64' ? 0x100000c : 0x1000007, 4); }
  for (const file of runtimePayloadPaths(target)) {
    const bytes = file.endsWith('.traineddata') ? Buffer.from('model') : file === 'tesseract/VERSION' ? Buffer.from('5.5.3\n') : file === 'gstreamer/VERSION' ? Buffer.from('1.24\n') : file.startsWith('tesseract/bin/') || file.startsWith('gstreamer/plugins/') || file.startsWith('gstreamer/lib/') ? native : Buffer.from('notice');
    await mkdir(path.dirname(path.join(runtime, file)), { recursive: true }); await writeFile(path.join(runtime, file), bytes);
    files[file] = createHash('sha256').update(bytes).digest('hex');
  }
  await writeFile(path.join(runtime, 'manifest.json'), JSON.stringify(createRuntimeDescriptor(target, files)));
  return { root, runtime, targetTriple };
}
function tools(fixture, { languages = 'chi_sim\nchi_tra\neng\njpn', recognized = 'IMAGE IMAGE', failure = false } = {}) {
  const calls = [];
  const run = (program, args, options) => {
    calls.push({ program, args, options });
    if (failure) throw new Error('native tool failed');
    if (args[0] === '--version') return 'tesseract 5.5.3\n';
    if (args[0] === '--list-langs') {
      expect(args.slice(1)).toEqual(['--tessdata-dir', path.join(fixture.runtime, 'tesseract/tessdata')]);
      return `List of available languages (4):\n${languages}\n`;
    }
    if (program === '/usr/bin/python3') {
      expect(args).toEqual([path.join(fixture.root, 'scripts/smoke-gstreamer.py')]);
      expect(options.env.GST_PLUGIN_SYSTEM_PATH_1_0).toBe('');
      expect(options.env.GST_PLUGIN_SYSTEM_PATH).toBe('');
      expect(options.env.GST_PLUGIN_PATH_1_0).toBe(path.join(fixture.runtime, 'gstreamer/plugins'));
      expect(options.env.LD_LIBRARY_PATH).toBe(path.join(fixture.runtime, 'gstreamer/lib'));
      expect(options.env.GST_REGISTRY_1_0).toMatch(/registry\.bin$/);
      expect(options.env.GST_REGISTRY_FORK).toBe('no');
      return 'Pinned GStreamer pipeline smoke passed\n';
    }
    expect(args.slice(1)).toEqual(['stdout', '--tessdata-dir', path.join(fixture.runtime, 'tesseract/tessdata'), '-l', 'eng+chi_sim+chi_tra+jpn', '--psm', '7']);
    expect(readFileSync(args[0]).subarray(0, 2).toString()).toBe('P5');
    return recognized;
  };
  return { calls, run };
}

it.each(['aarch64-apple-darwin', 'x86_64-apple-darwin', 'aarch64-unknown-linux-gnu', 'x86_64-unknown-linux-gnu', 'x86_64-pc-windows-msvc'])('smokes only the validated %s native runtime, including every language and Linux pipeline', async targetTriple => {
  const { smokeRuntime } = await smokeModule();
  const input = await fixture(targetTriple), native = tools(input);
  await smokeRuntime({ ...input, hostTarget: targetTriple, run: native.run });
  expect(native.calls.map(call => call.args[0] === '--version' ? 'version' : call.args[0] === '--list-langs' ? 'languages' : call.program === '/usr/bin/python3' ? 'gstreamer' : 'ocr'))
    .toEqual(targetTriple.includes('linux') ? ['version', 'languages', 'ocr', 'gstreamer'] : ['version', 'languages', 'ocr']);
  expect(native.calls[0].program).toBe(path.join(input.runtime, `tesseract/bin/tesseract${targetTriple.includes('windows') ? '.exe' : ''}`));
});

it('rejects a foreign runner and corrupted payload before executing any runtime tool', async () => {
  const { smokeRuntime } = await smokeModule();
  const input = await fixture('aarch64-apple-darwin'), native = tools(input);
  await expect(smokeRuntime({ ...input, hostTarget: 'x86_64-apple-darwin', run: native.run })).rejects.toThrow(/native runner/);
  await writeFile(path.join(input.runtime, 'tesseract/tessdata/eng.traineddata'), 'tampered');
  await expect(smokeRuntime({ ...input, hostTarget: input.targetTriple, run: native.run })).rejects.toThrow(/hash mismatch/);
  expect(native.calls).toHaveLength(0);
});

it.each([{ failure: true, error: /native tool failed/ }, { languages: 'eng', error: /four pinned languages/ }, { recognized: 'garbled', error: /OCR smoke/ }])('fails closed on runtime tool, language, or OCR failures: %j', async options => {
  const { smokeRuntime } = await smokeModule();
  const input = await fixture('aarch64-apple-darwin'), native = tools(input, options);
  await expect(smokeRuntime({ ...input, hostTarget: input.targetTriple, run: native.run })).rejects.toThrow(options.error);
});

it('propagates a native Linux GStreamer pipeline failure after successful OCR', async () => {
  const { smokeRuntime } = await smokeModule();
  const input = await fixture('aarch64-unknown-linux-gnu'), native = tools(input);
  await expect(smokeRuntime({ ...input, hostTarget: input.targetTriple, run: (program, args, options) => {
    if (program === '/usr/bin/python3') throw new Error('GStreamer pipeline failed');
    return native.run(program, args, options);
  } })).rejects.toThrow(/GStreamer pipeline failed/);
});
