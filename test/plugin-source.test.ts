import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { extname, join } from 'node:path';
import { describe, expect, it } from 'vitest';

const sourceRoots = [
  new URL('../src/components', import.meta.url),
  new URL('../src/App.vue', import.meta.url),
  new URL('../src/main.ts', import.meta.url),
  new URL('../src/frontend/pluginEntry.ts', import.meta.url),
  new URL('../src/frontend/pluginHost.ts', import.meta.url)
];

const forbiddenPatterns = [
  /@tauri-apps\//,
  /asset:\/\//,
  /\bconvertFileSrc\b/,
  /\b(?:compress_images|convert_images|read_image_exif|strip_image_exif|ocr_image)\b/,
  /\b(?:get_capture_shortcut|set_capture_shortcut|get_recording_shortcut|set_recording_shortcut)\b/,
  /\b(?:open_capture_overlay|close_capture_overlay|mark_capture_overlay_ready)\b/,
  /\b(?:begin_recording_file|append_recording_chunk|finish_recording_file|cancel_recording_file)\b/,
  /\b(?:prepare_native_recording|start_native_recording|pause_native_recording|resume_native_recording|stop_native_recording|cancel_native_recording)\b/,
  /\b(?:commit_capture_overlay|pin_capture_overlay|copy_pin_image|copy_pin_to|write_binary_file)\b/
];

describe('plugin source boundary', () => {
  it('keeps plugin-reachable source independent from Tauri and legacy commands', () => {
    const violations = sourceRoots
      .filter((url) => !existsSync(url))
      .map((url) => `${url.pathname}: missing entry`);
    violations.push(...collectSourceFiles().flatMap((file) => {
      const source = readFileSync(file, 'utf8');
      return forbiddenPatterns
        .filter((pattern) => pattern.test(source))
        .map((pattern) => `${file}: ${pattern.source}`);
    }));

    expect(violations).toEqual([]);
  });
});

function collectSourceFiles(): string[] {
  return sourceRoots
    .filter((url) => existsSync(url))
    .flatMap((url) => collect(url.pathname));
}

function collect(path: string): string[] {
  const entries = safeReadDirectory(path);
  if (!entries) return [path];
  return entries.flatMap((entry) => collect(join(path, entry)));
}

function safeReadDirectory(path: string): string[] | null {
  try {
    return readdirSync(path)
      .filter((entry) => ['.ts', '.vue'].includes(extname(entry)) || !extname(entry));
  } catch {
    return null;
  }
}
