import { describe, expect, it, vi } from 'vitest';
import { prepareCaptureEntry, createResourceSlot, pinSize, takeGrant, createCompletionInbox } from '../src/frontend/uiLifecycle';
import type { ImageHost } from '../src/frontend/host';

describe('image UI lifecycle', () => {
  it('hides overlay content before capturing and restores it after a failed capture', async () => {
    const order: string[] = [];
    const request = vi.fn(async () => { order.push('capture'); throw new Error('denied'); });
    await expect(prepareCaptureEntry({ request } as unknown as ImageHost, 'recording', {
      hide: async () => { order.push('hidden'); }, show: () => { order.push('shown'); }
    })).rejects.toThrow('denied');
    expect(order).toEqual(['hidden', 'capture', 'shown']);
  });
  it.each(['screenshot', 'recording'] as const)('prepares a screenshot background for the fixed %s entry', async (mode) => {
    const request = vi.fn(async () => ({ resourceId: 'background', resourceUrl: 'trusted:background' }));
    const result = await prepareCaptureEntry({ request } as unknown as ImageHost, mode);
    expect(request).toHaveBeenCalledWith('image.capture.prepare', { mode: 'screenshot' });
    expect(result.initialMode).toBe(mode);
  });

  it('replaces resource URLs, ignores unrelated revocations, and clears released resources', () => {
    const revoke = vi.fn();
    const slot = createResourceSlot(revoke);
    slot.replace({ resourceId: 'one', resourceUrl: 'blob:first' });
    slot.replace({ resourceId: 'one', resourceUrl: 'blob:replacement' });
    expect(revoke).toHaveBeenCalledWith('blob:first');
    slot.release('other');
    expect(slot.current?.resourceUrl).toBe('blob:replacement');
    slot.release('one');
    expect(slot.current).toBeNull();
    slot.replace({ resourceId: 'two', resourceUrl: 'trusted:second' });
    slot.clear();
    expect(revoke.mock.calls).toEqual([['blob:first'], ['blob:replacement']]);
  });

  it('bounds pin zoom to a usable size and the host maximum while preserving aspect ratio', () => {
    expect(pinSize(800, 400, 2)).toEqual({ width: 1600, height: 800 });
    expect(pinSize(800, 400, 100)).toEqual({ width: 4096, height: 2048 });
    expect(pinSize(800, 400, 0.001)).toEqual({ width: 128, height: 64 });
    expect(() => pinSize(0, 100, 1)).toThrow('IMAGE_PIN_SIZE_INVALID');
  });
  it('keeps simultaneous pin instances independent during activation and teardown', () => {
    const first = createResourceSlot(), second = createResourceSlot();
    first.replace({ resourceId: 'pin-one', resourceUrl: 'trusted:one' });
    second.replace({ resourceId: 'pin-two', resourceUrl: 'trusted:two' });
    first.clear();
    expect(first.current).toBeNull();
    expect(second.current).toEqual({ resourceId: 'pin-two', resourceUrl: 'trusted:two' });
  });

  it('takes a selection grant before an operation so it cannot be reused on failure', () => {
    const selected = { value: { token: 'single-use', name: 'photo.jpg' } as { token: string; name: string } | null };
    expect(takeGrant(selected)?.token).toBe('single-use');
    expect(takeGrant(selected)).toBeNull();
  });

  it('recovers a terminal recording once, refreshes its URL on replay, and rejects revoked replays', () => {
    const inbox = createCompletionInbox();
    const event = { type: 'image.recording.completed', resourceId: 'video', resourceUrl: 'trusted:first', mime: 'video/mp4', byteLength: 1234 };
    expect(inbox.accept(event)).toMatchObject({ resourceId: 'video', size: 1234, extension: 'mp4' });
    expect(inbox.accept(event)).toBeNull();
    expect(inbox.accept({ ...event, resourceUrl: 'trusted:refreshed' })?.resourceUrl).toBe('trusted:refreshed');
    inbox.release('video');
    expect(inbox.accept(event)).toBeNull();
  });
});
