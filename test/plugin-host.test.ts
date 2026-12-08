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
  it('keeps one event subscription and replays activation to a mounted pin instance', async () => {
    let notify!: (event: unknown) => void;
    const active = connection({ onNotification: vi.fn((method: string, listener: typeof notify) => { if (method === 'host.image.event') notify = listener; return () => undefined; }) });
    const host = createPluginHost(async () => active);
    await host.ready();
    host.onEvent(vi.fn());
    notify({ type: 'image.pin.activated', resourceId: 'pin-two', resourceUrl: 'trusted:two' });
    const pin = vi.fn();
    host.onEvent(pin);
    expect(pin).toHaveBeenCalledWith({ type: 'image.pin.activated', resourceId: 'pin-two', resourceUrl: 'trusted:two' });
    expect(active.onNotification).toHaveBeenCalledTimes(2);
    await host.dispose();
  });
  it('maps auxiliary activation into the image boundary for pins and recording settings', async () => {
    const notifications = new Map<string, (event: unknown) => void>();
    const active = connection({ onNotification: vi.fn((method: string, listener: (event: unknown) => void) => { notifications.set(method, listener); return () => undefined; }) });
    const host = createPluginHost(async () => active);
    await host.ready();
    const listener = vi.fn();
    host.onEvent(listener);
    const payload = { resourceId: 'pin', resourceUrl: 'trusted:pin' };
    notifications.get('host.ui.activated')?.({ windowId: 'pin', payload });
    expect(listener).toHaveBeenCalledWith({ ...payload, type: 'image.pin.activated' });
    notifications.get('host.ui.activated')?.({ windowId: 'recording-overlay', payload: { source: 'main' } });
    expect(listener).toHaveBeenCalledWith({ type: 'image.window.activated', payload: { source: 'main' } });
    await host.dispose();
  });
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

  it('requests a retained close and falls back only when an old host rejects the parameter', async () => {
    const active = connection({
      call: vi.fn(async (method: string, params?: unknown) => {
        if (method === 'host.ui.close' && typeof params === 'object' && params && 'retain' in params) {
          throw { code: 'HOST_INVALID_PARAMS' };
        }
        return { ok: true };
      })
    });
    const host = createPluginHost(async () => active);
    await host.ready();

    await host.closeWindow({ retain: true });

    expect(active.call).toHaveBeenNthCalledWith(1, 'host.ui.close', { retain: true });
    expect(active.call).toHaveBeenNthCalledWith(2, 'host.ui.close', {});
  });

  it('propagates retained close failures that are not old-host parameter errors', async () => {
    const failure = { code: 'HOST_UI_WINDOW_HIDE_FAILED' };
    const active = connection({
      call: vi.fn(async (method: string) => {
        if (method === 'host.ui.close') throw failure;
        return { ok: true };
      })
    });
    const host = createPluginHost(async () => active);
    await host.ready();

    await expect(host.closeWindow({ retain: true })).rejects.toBe(failure);
    expect(active.call).toHaveBeenCalledTimes(1);
  });

  it('delivers image events and rejects a missing capability', async () => {
    let notify: ((event: unknown) => void) | undefined;
    const active = connection({
      onNotification: vi.fn((method: string, listener: (event: unknown) => void) => {
        if (method === 'host.image.event') notify = listener;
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
