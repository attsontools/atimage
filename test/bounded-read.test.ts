// @ts-nocheck
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { expect, it, vi } from 'vitest';
import { boundedRead } from '../scripts/prepare-runtime.mjs';

vi.mock('node:fs/promises', async importOriginal => {
  const actual = await importOriginal();
  return { ...actual, lstat: async file => {
    const metadata = await actual.lstat(file);
    if (path.basename(file) === 'growing.bin') await actual.writeFile(file, 'grew beyond the cap');
    return metadata;
  } };
});

it('rejects a payload that grows after the initial size check', async () => {
  const directory = await mkdtemp(path.join(tmpdir(), 'atimage-growth-'));
  try {
    const file = path.join(directory, 'growing.bin'); await writeFile(file, 'a');
    await expect(boundedRead(file, 4)).rejects.toThrow(/size|large/);
  } finally { await rm(directory, { recursive: true, force: true }); }
});
