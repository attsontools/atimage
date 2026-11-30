import { createHash } from 'node:crypto';
import { expect, it } from 'vitest';
import { StreamingSha256 } from '../src/frontend/sha256';

it.each([0, 1, 55, 56, 63, 64, 65, 127, 128, 1024 * 1024])('matches SHA-256 for %i bytes across chunk and padding boundaries', (length) => {
  const bytes = Uint8Array.from({ length }, (_, index) => index % 251);
  const hash = new StreamingSha256();
  for (let offset = 0; offset < length; offset += 37) hash.update(bytes.subarray(offset, offset + 37));
  expect(hash.hex()).toBe(createHash('sha256').update(bytes).digest('hex'));
});
