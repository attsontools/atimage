import { describe, expect, it, vi } from 'vitest';
import { createRecordingUpload } from '../src/frontend/recordingUpload';
import type { ImageHost } from '../src/frontend/host';

function setup(options = {}) {
  const calls: Array<{ method: string; params: any }> = [];
  const request = vi.fn(async (method: string, params: unknown) => {
    calls.push({ method, params });
    if (method.endsWith('begin')) return { sessionId: 'session' };
    if (method.endsWith('finish')) return { resourceId: 'video' };
    return {};
  }) as ImageHost['request'];
  return { calls, upload: createRecordingUpload({ request } as ImageHost, { mimeType: 'video/webm', extension: 'webm', label: 'WebM' }, options) };
}

describe('bounded fallback recording upload', () => {
  it('terminalizes an empty recording without sending invalid finish parameters', async () => {
    const { calls, upload } = setup();
    await upload.begin();
    await expect(upload.finish()).rejects.toThrow('IMAGE_RECORDING_EMPTY');
    expect(calls.map((call) => call.method)).toEqual(['image.recording.file.begin', 'image.recording.file.cancel']);
  });
  it('serializes concurrent blobs into bounded chunks and finishes with a streaming checksum', async () => {
    const { calls, upload } = setup({ chunkBytes: 2 });
    await upload.begin();
    await Promise.all([upload.append(new Blob([new Uint8Array([0, 1, 2])])), upload.append(new Blob([new Uint8Array([3, 4])]))]);
    await upload.finish();
    expect(calls.filter((call) => call.method.endsWith('append')).map((call) => call.params)).toEqual([
      { sessionId: 'session', sequence: 0, base64: 'AAE=' },
      { sessionId: 'session', sequence: 1, base64: 'Ag==' },
      { sessionId: 'session', sequence: 2, base64: 'AwQ=' }
    ]);
    expect(calls.at(-1)).toEqual({ method: 'image.recording.file.finish', params: { sessionId: 'session', extension: 'webm', byteLength: 5, sha256: '08bb5e5d6eaac1049ede0893d30ed022b1a4d9b5b48db414871f51c9cb35283d' } });
    await expect(upload.append(new Blob(['late']))).rejects.toThrow('IMAGE_RECORDING_SESSION_ENDED');
  });

  it('cancels on backpressure and never finishes an interrupted recording', async () => {
    const { calls, upload } = setup({ maxPendingBytes: 2 });
    await upload.begin();
    await expect(upload.append(new Blob(['oversized']))).rejects.toThrow('IMAGE_RECORDING_BUFFER_FULL');
    await upload.cancel();
    await expect(upload.finish()).rejects.toThrow('IMAGE_RECORDING_SESSION_ENDED');
    expect(calls.filter((call) => call.method.endsWith('cancel'))).toHaveLength(1);
    expect(calls.some((call) => call.method.endsWith('finish'))).toBe(false);
  });

  it('cancels a session opened after teardown', async () => {
    let resolve!: (value: unknown) => void;
    const request = vi.fn((method: string) => method.endsWith('begin') ? new Promise((r) => { resolve = r; }) : Promise.resolve({})) as ImageHost['request'];
    const upload = createRecordingUpload({ request } as ImageHost, { mimeType: 'video/webm', extension: 'webm', label: '' });
    const opening = upload.begin();
    await upload.cancel();
    resolve({ sessionId: 'late' });
    await expect(opening).rejects.toThrow('IMAGE_RECORDING_SESSION_ENDED');
    expect(request).toHaveBeenCalledWith('image.recording.file.cancel', { sessionId: 'late' });
  });
  it('cancels an in-flight append without sending another chunk or a terminal finish', async () => {
    let resolve!: (value: unknown) => void;
    const methods: string[] = [];
    const request = vi.fn(async (method: string) => {
      methods.push(method);
      if (method.endsWith('begin')) return { sessionId: 'active' };
      if (method.endsWith('append')) return await new Promise((r) => { resolve = r; });
      return {};
    }) as ImageHost['request'];
    const upload = createRecordingUpload({ request } as ImageHost, { mimeType: 'video/webm', extension: 'webm', label: '' }, { chunkBytes: 1 });
    await upload.begin();
    const writing = upload.append(new Blob(['ab']));
    while (!resolve) await new Promise((r) => setTimeout(r, 0));
    await upload.cancel();
    resolve({});
    await expect(writing).rejects.toThrow('IMAGE_RECORDING_SESSION_ENDED');
    await expect(upload.finish()).rejects.toThrow('IMAGE_RECORDING_SESSION_ENDED');
    expect(methods).toEqual(['image.recording.file.begin', 'image.recording.file.append', 'image.recording.file.cancel']);
  });
});
