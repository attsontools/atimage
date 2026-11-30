import { describe, expect, it, vi } from 'vitest';

import { createStandaloneHost } from '../src/frontend/standaloneHost';

describe('standalone image host', () => {
  it('connects to the service and maps requests', async () => {
    const invoke = vi.fn(async () => ({ ok: true }));
    const host = createStandaloneHost({
      invoke,
      listen: vi.fn(async () => () => undefined),
      open: vi.fn(async () => null),
      save: vi.fn(async () => null)
    });

    await host.ready();
    await host.request('image.exif.read', { inputToken: '/tmp/sample.jpg' });

    expect(invoke).toHaveBeenNthCalledWith(1, 'image_service_connect');
    expect(invoke).toHaveBeenNthCalledWith(2, 'image_service_request', {
      method: 'image.exif.read',
      params: { inputToken: '/tmp/sample.jpg' }
    });
  });

  it('returns path-private selections to the UI', async () => {
    const host = createStandaloneHost({
      invoke: vi.fn(async () => undefined),
      listen: vi.fn(async () => () => undefined),
      open: vi.fn(async (options) => options.directory
        ? '/tmp/output'
        : ['/tmp/a.png', '/tmp/b.webp']),
      save: vi.fn(async () => '/tmp/export.png')
    });

    await expect(host.pickFiles({ multiple: true })).resolves.toEqual([
      { token: '/tmp/a.png', name: 'a.png', mime: 'image/png' },
      { token: '/tmp/b.webp', name: 'b.webp', mime: 'image/webp' }
    ]);
    await expect(host.pickDirectory()).resolves.toEqual({
      token: '/tmp/output',
      name: 'output'
    });
    await expect(host.pickSavePath({ suggestedName: 'export.png' })).resolves.toEqual({
      token: '/tmp/export.png',
      name: 'export.png'
    });
  });

  it('subscribes to the standalone service event', async () => {
    let deliver: ((event: { payload: unknown }) => void) | undefined;
    const host = createStandaloneHost({
      invoke: vi.fn(async () => undefined),
      listen: vi.fn(async (_event, listener) => {
        deliver = listener;
        return () => undefined;
      }),
      open: vi.fn(async () => null),
      save: vi.fn(async () => null)
    });
    const listener = vi.fn();
    host.onEvent(listener);
    await Promise.resolve();
    deliver?.({ payload: { type: 'image.recording.completed', resourceId: 'recording-1' } });
    expect(listener).toHaveBeenCalledWith({
      type: 'image.recording.completed',
      resourceId: 'recording-1'
    });
  });
});
