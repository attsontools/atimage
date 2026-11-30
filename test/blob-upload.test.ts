import { describe, expect, it, vi } from 'vitest';

import { uploadBlob } from '../src/frontend/blobUpload';
import type { ImageHost } from '../src/frontend/host';

function fakeHost(request: ImageHost['request']): ImageHost {
  return {
    ready: vi.fn(),
    request,
    pickFiles: vi.fn(),
    pickDirectory: vi.fn(),
    pickSavePath: vi.fn(),
    openWindow: vi.fn(),
    resizeWindow: vi.fn(),
    startWindowDrag: vi.fn(),
    setInputRegion: vi.fn(),
    closeWindow: vi.fn(),
    onEvent: vi.fn(() => () => undefined),
    dispose: vi.fn()
  };
}

describe('image blob upload', () => {
  it('rejects chunk sizes above the service limit before opening a session', async () => {
    const request = vi.fn() as ImageHost['request'];
    await expect(uploadBlob(fakeHost(request), new Blob(['a']), 'image/png', 1024 * 1024 + 1)).rejects.toThrow('IMAGE_BLOB_CHUNK_SIZE_INVALID');
    expect(request).not.toHaveBeenCalled();
  });
  it('rejects empty blobs before opening a session', async () => {
    const request = vi.fn() as ImageHost['request'];
    await expect(uploadBlob(fakeHost(request), new Blob([]), 'image/png')).rejects.toThrow('IMAGE_BLOB_SIZE_INVALID');
    expect(request).not.toHaveBeenCalled();
  });
  it('sends bounded chunks in order and finishes with the byte length and sha256', async () => {
    const calls: Array<{ method: string; params: unknown }> = [];
    const request = vi.fn(async (method: string, params?: unknown) => {
      calls.push({ method, params });
      if (method === 'image.blob.begin') return { sessionId: 'upload-1' };
      if (method === 'image.blob.finish') return { resourceId: 'resource-1' };
      return {};
    }) as ImageHost['request'];
    const bytes = new Uint8Array([0, 1, 2, 3, 4]);

    await expect(uploadBlob(fakeHost(request), new Blob([bytes]), 'image/png', 2)).resolves.toEqual({
      resourceId: 'resource-1'
    });

    expect(calls).toEqual([
      {
        method: 'image.blob.begin',
        params: { mime: 'image/png', byteLength: 5 }
      },
      {
        method: 'image.blob.append',
        params: { sessionId: 'upload-1', sequence: 0, base64: 'AAE=' }
      },
      {
        method: 'image.blob.append',
        params: { sessionId: 'upload-1', sequence: 1, base64: 'AgM=' }
      },
      {
        method: 'image.blob.append',
        params: { sessionId: 'upload-1', sequence: 2, base64: 'BA==' }
      },
      {
        method: 'image.blob.finish',
        params: {
          sessionId: 'upload-1',
          byteLength: 5,
          sha256: '08bb5e5d6eaac1049ede0893d30ed022b1a4d9b5b48db414871f51c9cb35283d'
        }
      }
    ]);
  });

  it('cancels an opened upload when a later request fails', async () => {
    const methods: string[] = [];
    const request = vi.fn(async (method: string) => {
      methods.push(method);
      if (method === 'image.blob.begin') return { sessionId: 'upload-2' };
      if (method === 'image.blob.append') throw new Error('write failed');
      return {};
    }) as ImageHost['request'];

    await expect(uploadBlob(fakeHost(request), new Blob(['data']), 'image/png', 2))
      .rejects.toThrow('write failed');
    expect(methods).toEqual([
      'image.blob.begin',
      'image.blob.append',
      'image.blob.cancel'
    ]);
  });
});
