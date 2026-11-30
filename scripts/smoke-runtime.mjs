import { execFileSync } from 'node:child_process';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { assertTesseractVersion, resolveReleaseTarget, runtimePolicy, validateRuntime } from './prepare-runtime.mjs';
import { rustHostTarget } from './stage-service.mjs';

function smokeImage() {
  const letters = {
    I: ['11111', '00100', '00100', '00100', '00100', '00100', '11111'],
    M: ['10001', '11011', '10101', '10101', '10001', '10001', '10001'],
    A: ['01110', '10001', '10001', '11111', '10001', '10001', '10001'],
    G: ['01110', '10001', '10000', '10111', '10001', '10001', '01110'],
    E: ['11111', '10000', '10000', '11110', '10000', '10000', '11111'],
    ' ': ['00000', '00000', '00000', '00000', '00000', '00000', '00000']
  };
  const text = 'IMAGE IMAGE', scale = 12, margin = 50;
  const width = (text.length * 7 - 2) * scale + 2 * margin, height = 7 * scale + 2 * margin;
  const pixels = Buffer.alloc(width * height, 255);
  [...text].forEach((letter, index) => letters[letter].forEach((row, y) => [...row].forEach((bit, x) => {
    if (bit === '1') for (let dy = 0; dy < scale; dy++) {
      const offset = (margin + y * scale + dy) * width + margin + (index * 7 + x) * scale;
      pixels.fill(0, offset, offset + scale);
    }
  })));
  return Buffer.concat([Buffer.from(`P5\n${width} ${height}\n255\n`), pixels]);
}

export async function smokeRuntime({ root, targetTriple, hostTarget = rustHostTarget(), run = execFileSync, env = process.env }) {
  if (hostTarget !== targetTriple) throw new Error('Runtime smoke requires the matching native runner');
  const target = resolveReleaseTarget(targetTriple), runtime = path.join(root, 'runtimes', targetTriple);
  await validateRuntime(runtime, target);
  const temporary = await mkdtemp(path.join(tmpdir(), 'atimage-runtime-smoke-'));
  try {
    const options = { encoding: 'utf8', env, timeout: 60_000, maxBuffer: 2 * 1024 * 1024 };
    const program = path.join(runtime, `tesseract/bin/tesseract${target.targetOs === 'windows' ? '.exe' : ''}`);
    const data = path.join(runtime, 'tesseract/tessdata');
    assertTesseractVersion(run(program, ['--version'], options));
    const languages = run(program, ['--list-langs', '--tessdata-dir', data], options).trim().split(/\r?\n/).slice(1).sort();
    if (JSON.stringify(languages) !== JSON.stringify([...runtimePolicy.tessdata.languages].sort())) throw new Error('Runtime must load exactly the four pinned languages');
    const image = path.join(temporary, 'ocr.pgm');
    await writeFile(image, smokeImage());
    const text = run(program, [image, 'stdout', '--tessdata-dir', data, '-l', runtimePolicy.tessdata.languages.join('+'), '--psm', '7'], options);
    if (!/IMAGE/.test(text)) throw new Error('Tesseract OCR smoke failed');
    if (target.targetOs === 'linux') {
      run('/usr/bin/python3', [path.join(root, 'scripts/smoke-gstreamer.py')], { ...options, env: {
        ...env, ATIMAGE_SMOKE_RUNTIME: runtime, ATIMAGE_SMOKE_OUTPUT: path.join(temporary, 'capture.webm'),
        GST_PLUGIN_PATH: '', GST_PLUGIN_SYSTEM_PATH: '',
        GST_PLUGIN_PATH_1_0: path.join(runtime, 'gstreamer/plugins'), GST_PLUGIN_SYSTEM_PATH_1_0: '',
        GST_REGISTRY_1_0: path.join(temporary, 'registry.bin'), GST_REGISTRY_FORK: 'no',
        LD_LIBRARY_PATH: path.join(runtime, 'gstreamer/lib')
      } });
    }
    return targetTriple;
  } finally { await rm(temporary, { recursive: true, force: true }); }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  console.log(`Pinned native runtime smoke passed: ${await smokeRuntime({ root: path.resolve(import.meta.dirname, '..'), targetTriple: process.argv[2] || process.env.ATIMAGE_RELEASE_TARGET })}`);
}
