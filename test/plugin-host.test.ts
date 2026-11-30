import { describe, expect, it, vi } from 'vitest';

import { createPluginHost } from '../src/frontend/pluginHost';

const capabilities = [
  'host.theme.read',
  'host.ui.auxiliary',
  'host.ui.shortcuts',
  'host.image.process',
  'host.image.capture'
];

function connection(overrides: Partial<ReturnType<typeof baseConnection>> = {}) {
  return { ...baseConnection(), ...overrides };
}

function baseConnection() {
  return {
    handshake: vi.fn(async () => ({ theme: 'dark' as const, capabilities })),
    call: vi.fn(async (method: string) => {
      if (method === 'host.image.pickFiles') {
        return {
          cancelled: false,
          files: [{ token: 'file-1', name: 'sample.png', mime: 'image/png' }]
        };
      }
      return { ok: true };
    }),
    onNotification: vi.fn((_method: string, _listener: (event: unknown) => void) => () => undefined),
    onThemeChange: vi.fn((_listener: (theme: 'dark' | 'light') => void) => () => undefined),
    close: vi.fn()
  };
}

describe('plugin image host', () => {
  it('requires the complete capability set and routes exact service domains', async () => {
    const active = connection();
    const applyTheme = vi.fn();
    const host = createPluginHost(async (appId) => {
      expect(appId).toBe('com.attson.image');
      return active;
    }, { applyTheme });

    await host.ready();
    await host.request('image.compress', { inputTokens: ['file-1'] });
    await host.request('image.capture.prepare', { mode: 'screenshot' });

    expect(applyTheme).toHaveBeenCalledWith('dark');
    expect(active.call).toHaveBeenNthCalledWith(1, 'host.image.process', {
      method: 'image.compress',
      params: { inputTokens: ['file-1'] }
    });
    expect(active.call).toHaveBeenNthCalledWith(2, 'host.image.capture', {
      method: 'image.capture.prepare',
      params: { mode: 'screenshot' }
    });
  });

  it('validates opaque file selections and auxiliary window calls', async () => {
    const active = connection();
    const host = createPluginHost(async () => active);
    await host.ready();

    await expect(host.pickFiles({ multiple: true })).resolves.toEqual([
      { token: 'file-1', name: 'sample.png', mime: 'image/png' }
    ]);
    await host.openWindow('pin', { resourceId: 'resource-1' });
    await host.resizeWindow({ width: 640, height: 480 });
    await host.startWindowDrag();
    await host.setInputRegion({ x: 2, y: 3, width: 400, height: 40 });
    await host.closeWindow();

    expect(active.call).toHaveBeenCalledWith('host.ui.open', {
      windowId: 'pin',
      payload: { resourceId: 'resource-1' }
    });
    expect(active.call).toHaveBeenCalledWith('host.ui.resize', { width: 640, height: 480 });
    expect(active.call).toHaveBeenCalledWith('host.ui.startDrag', {});
    expect(active.call).toHaveBeenCalledWith('host.ui.setInputRegion', {
      region: { x: 2, y: 3, width: 400, height: 40 }
    });
    expect(active.call).toHaveBeenCalledWith('host.ui.close', {});
  });

  it('delivers image events and rejects a missing capability', async () => {
    let notify: ((event: unknown) => void) | undefined;
    const active = connection({
      onNotification: vi.fn((_method: string, listener: (event: unknown) => void) => {
        notify = listener;
        return () => undefined;
      })
    });
    const host = createPluginHost(async () => active);
    await host.ready();
    const listener = vi.fn();
    host.onEvent(listener);
    notify?.({ type: 'image.capture.failed', code: 'IMAGE_CAPTURE_FAILED' });
    expect(listener).toHaveBeenCalledWith({
      type: 'image.capture.failed',
      code: 'IMAGE_CAPTURE_FAILED'
    });

    const incomplete = connection({
      handshake: vi.fn(async () => ({
        theme: 'dark' as const,
        capabilities: capabilities.filter((value) => value !== 'host.image.capture')
      }))
    });
    await expect(createPluginHost(async () => incomplete).ready()).rejects.toThrow(
      'HOST_PERMISSION_DENIED: host.image.capture'
    );
  });
});
