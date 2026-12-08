import { describe, expect, it, vi } from 'vitest';

import { createStandaloneHost } from '../src/frontend/standaloneHost';

describe('standalone image host', () => {
  it('registers one global listener and replays activation to a later pin subscriber', async () => {
    let deliver!: (event: { payload: unknown }) => void;
    const invoke = vi.fn(async (_command: string) => undefined);
    const listen = vi.fn(async (_event: string, listener: typeof deliver) => { deliver = listener; return () => undefined; });
    const host = createStandaloneHost({ invoke, listen, open: vi.fn(async () => null), save: vi.fn(async () => null) });
    const first = vi.fn(), second = vi.fn();
    host.onEvent(first);
    await Promise.resolve(); await Promise.resolve();
    deliver({ payload: { type: 'image.pin.activated', resourceId: 'pin-one', resourceUrl: 'trusted:pin' } });
    const remove = host.onEvent(second);
    expect(second).toHaveBeenCalledWith({ type: 'image.pin.activated', resourceId: 'pin-one', resourceUrl: 'trusted:pin' });
    expect(listen).toHaveBeenCalledTimes(1);
    expect(invoke.mock.calls.filter(([command]) => command === 'image_window_ready')).toHaveLength(1);
    remove();
    deliver({ payload: { type: 'image.resource.release', resourceId: 'pin-one' } });
    expect(second).toHaveBeenCalledTimes(1);
    await host.dispose();
  });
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

  it('passes the retained close intent to the native window command', async () => {
    const invoke = vi.fn(async () => undefined);
    const host = createStandaloneHost({
      invoke,
      listen: vi.fn(async () => () => undefined),
      open: vi.fn(async () => null),
      save: vi.fn(async () => null)
    });

    await host.closeWindow({ retain: true });

    expect(invoke).toHaveBeenCalledWith('image_close_window', { retain: true });
  });

  it('uses native dialogs and opaque selection grants', async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === 'image_pick_files') return [{ token: 'opaque-file', name: 'a.png', mime: 'image/png' }];
      if (command === 'image_pick_directory') return { token: 'opaque-directory', name: 'output' };
      if (command === 'image_pick_save_path') return { token: 'opaque-save', name: 'export.png' };
      return undefined;
    });
    const open = vi.fn(async () => null);
    const save = vi.fn(async () => null);
    const host = createStandaloneHost({ invoke, listen: vi.fn(async () => () => undefined), open, save });
    await expect(host.pickFiles({ multiple: true })).resolves.toEqual([{ token: 'opaque-file', name: 'a.png', mime: 'image/png' }]);
    await expect(host.pickDirectory()).resolves.toEqual({ token: 'opaque-directory', name: 'output' });
    await expect(host.pickSavePath({ suggestedName: 'export.png' })).resolves.toEqual({ token: 'opaque-save', name: 'export.png' });
    expect(invoke).toHaveBeenCalledWith('image_pick_files', { multiple: true });
    expect(invoke).toHaveBeenCalledWith('image_pick_directory');
    expect(invoke).toHaveBeenCalledWith('image_pick_save_path', { suggestedName: 'export.png' });
    expect(open).not.toHaveBeenCalled();
    expect(save).not.toHaveBeenCalled();
    await host.dispose();
    expect(invoke).not.toHaveBeenCalledWith('image_service_disconnect');
  });

  it('requests activation only after the native event listener is registered', async () => {
    const calls: string[] = [];
    const host = createStandaloneHost({
      invoke: vi.fn(async (command) => { calls.push(command); }),
      listen: vi.fn(async () => { calls.push('listen'); return () => undefined; }),
      open: vi.fn(async () => null), save: vi.fn(async () => null)
    });
    host.onEvent(() => undefined);
    await Promise.resolve(); await Promise.resolve();
    expect(calls).toEqual(['listen', 'image_window_ready']);
    await host.dispose();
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
