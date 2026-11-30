import { describe, expect, it } from 'vitest';

import {
  IMAGE_CAPTURE_METHODS,
  IMAGE_PROCESS_METHODS
} from '../src/frontend/host';

describe('image host method contract', () => {
  it('keeps the exact processing and capture service methods', () => {
    expect(IMAGE_PROCESS_METHODS).toEqual([
      'image.compress',
      'image.convert',
      'image.exif.read',
      'image.exif.strip',
      'image.ocr.run',
      'image.file.preview',
      'image.output.write',
      'image.blob.begin',
      'image.blob.append',
      'image.blob.finish',
      'image.blob.cancel'
    ]);
    expect(IMAGE_CAPTURE_METHODS).toEqual([
      'image.capture.capabilities',
      'image.capture.prepare',
      'image.capture.commit',
      'image.capture.ocr',
      'image.capture.pin',
      'image.clipboard.copy',
      'image.capture.shortcut.get',
      'image.capture.shortcut.set',
      'image.recording.shortcut.get',
      'image.recording.shortcut.set',
      'image.recording.capabilities',
      'image.recording.prepare',
      'image.recording.start',
      'image.recording.pause',
      'image.recording.resume',
      'image.recording.stop',
      'image.recording.cancel',
      'image.recording.file.begin',
      'image.recording.file.append',
      'image.recording.file.finish',
      'image.recording.file.cancel',
      'image.recording.save',
      'image.recording.discard'
    ]);
    expect(new Set([...IMAGE_PROCESS_METHODS, ...IMAGE_CAPTURE_METHODS]).size).toBe(34);
  });
});
