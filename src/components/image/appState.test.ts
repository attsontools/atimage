import { describe, expect, it } from 'vitest';
import {
  publishAnnotateImage,
  publishRecordingResult,
  releaseImageResource,
  requestCaptureMode,
  usePendingAnnotateImage,
  usePendingRecordingResult,
  useRequestedCaptureMode
} from './appState';

describe('application image handoffs', () => {
  it('keeps a newer pending completion when an old view is retained during teardown', () => {
    const result = { resourceId: 'new', resourceUrl: 'trusted:new', name: 'new.mp4', size: 10, sourceLabel: '录屏', elapsedMs: 100, extension: 'mp4' as const };
    publishRecordingResult(result);
    publishRecordingResult({ ...result, resourceId: 'old' }, true);
    expect(usePendingRecordingResult().consume()?.resourceId).toBe('new');
  });
  it('drops pending handoffs for a revoked resource', () => {
    publishAnnotateImage({ resourceId: 'revoked', resourceUrl: 'trusted:revoked', name: 'image' });
    releaseImageResource('revoked');
    expect(usePendingAnnotateImage().consume()).toBeNull();
  });
  it('hands a recording toggle request to the capture workspace once', () => {
    requestCaptureMode('recording', true);
    const request = useRequestedCaptureMode();

    expect(request.consume()).toEqual({ mode: 'recording', toggle: true });
    expect(request.consume()).toBeNull();
  });

  it('hands an image resource to the annotation workspace once', () => {
    publishAnnotateImage({
      resourceId: 'image-1',
      resourceUrl: '/__image_resource/image-1',
      name: 'capture.png'
    });

    expect(usePendingAnnotateImage().consume()).toEqual({
      resourceId: 'image-1',
      resourceUrl: '/__image_resource/image-1',
      name: 'capture.png'
    });
    expect(usePendingAnnotateImage().consume()).toBeNull();
  });

  it('hands a completed recording resource to the capture workspace once', () => {
    publishRecordingResult({
      resourceId: 'recording-1',
      resourceUrl: '/__image_resource/recording-1',
      name: 'capture.webm',
      size: 4096,
      sourceLabel: '区域 800 × 600',
      elapsedMs: 3200,
      extension: 'webm'
    });

    expect(usePendingRecordingResult().consume()).toEqual({
      resourceId: 'recording-1',
      resourceUrl: '/__image_resource/recording-1',
      name: 'capture.webm',
      size: 4096,
      sourceLabel: '区域 800 × 600',
      elapsedMs: 3200,
      extension: 'webm'
    });
    expect(usePendingRecordingResult().consume()).toBeNull();
  });
});
