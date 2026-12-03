import { afterEach, describe, expect, it, vi } from 'vitest';
import { createHostEvents } from '../src/frontend/hostEvents';
import { deferred, initialCapture, installBrowserStubs, setupComponent } from './vueSetupHarness';

afterEach(() => vi.unstubAllGlobals());

describe('terminal resource release', () => {
  it('does not reactivate a pin whose release arrived before its activation', async () => {
    installBrowserStubs();
    const view = setupComponent('../src/components/image/CapturePinWindow.vue');
    await view.mount();
    view.emit({ type: 'image.resource.release', resourceId: 'released-pin' });
    view.emit({ type: 'image.pin.activated', resourceId: 'released-pin', resourceUrl: 'blob:released-pin' });
    expect(view.state.resourceId.value).toBe('');
    expect(view.state.resourceUrl.value).toBe('');
    view.unmount();
  });
  it.each(['image.capture.activated', 'image.pin.activated'])('rejects cached and later stale %s with nested resource IDs', (type) => {
    const events = createHostEvents();
    const stale = { type, payload: { resourceId: 'released', resourceUrl: 'blob:released' } };
    events.deliver(stale);
    events.deliver({ type: 'image.resource.release', resourceId: 'released' });
    const listener = vi.fn();
    events.subscribe(listener);
    events.deliver(stale);
    events.deliver({ ...stale.payload, type });
    expect(listener).not.toHaveBeenCalled();
    events.deliver({ type, payload: { resourceId: 'fresh', resourceUrl: 'trusted:fresh' } });
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it('cannot restore a capture released during awaited initialization cleanup', async () => {
    installBrowserStubs();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.mount();
    const cleanup = deferred<void>();
    view.state.fileUpload = { cancel: () => cleanup.promise };
    const applying = view.state.applyInitPayload({ ...initialCapture, resourceId: 'released', resourceUrl: 'blob:released' });
    view.emit({ type: 'image.resource.release', resourceId: 'released' });
    cleanup.resolve();
    await applying;
    expect(view.state.screenshotResource.current?.resourceId).not.toBe('released');
    expect(view.state.screenshotBgSrc.value).not.toBe('blob:released');
    await view.state.applyInitPayload({ ...initialCapture, resourceId: 'released', resourceUrl: 'blob:stale-replay' });
    expect(view.state.screenshotBgSrc.value).not.toBe('blob:stale-replay');
    view.unmount();
  });

  it.each(['release', 'replacement'] as const)('does not repopulate a mosaic sampler after %s while its image is loading', async (action) => {
    const { context } = installBrowserStubs();
    let loaded!: () => void;
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.mount();
    vi.stubGlobal('Image', class {
      crossOrigin = ''; naturalWidth = 800; naturalHeight = 600;
      set onload(callback: () => void) { loaded = callback; }
      set onerror(_callback: () => void) {}
      set src(_value: string) {}
    });
    const sampling = view.state.ensureSourceSampler();
    const sampleLoaded = loaded;
    if (action === 'release') view.emit({ type: 'image.resource.release', resourceId: 'background' });
    else {
      const applying = view.state.applyInitPayload({ ...initialCapture, resourceId: 'new', resourceUrl: 'trusted:new' });
      await vi.waitFor(() => expect(view.state.screenshotResource.current?.resourceId).toBe('new'));
      loaded();
      await applying;
      loaded = sampleLoaded;
    }
    loaded();
    expect(await sampling).toBeNull();
    expect(view.state.sourceCtx).toBeNull();
    expect(context.drawImage).not.toHaveBeenCalled();
    view.unmount();
  });
  it('does not sample a cached mosaic context after release during the await boundary', async () => {
    const { context } = installBrowserStubs();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.mount();
    view.state.sourceCtx = context;
    view.state.selection.value = { x: 0, y: 0, w: 100, h: 100 };
    const sampling = view.state.sampleMosaicBlock(0, 0);
    view.emit({ type: 'image.resource.release', resourceId: 'background' });
    expect(await sampling).toBeNull();
    expect(context.getImageData).not.toHaveBeenCalled();
    view.unmount();
  });
});
