import { readFile } from 'node:fs/promises';

export const runtimePolicy = JSON.parse(await readFile(new URL('../runtime-manifest.json', import.meta.url), 'utf8'));
