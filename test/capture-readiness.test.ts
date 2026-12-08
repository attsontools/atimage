import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ImageHost } from '../src/frontend/host';
import { deferred, initialCapture, installBrowserStubs, setupComponent } from './vueSetupHarness';

afterEach(() => vi.unstubAllGlobals());

function controllableImage() {
  const images: Array<{ onload: (() => void) | null; onerror: (() => void) | null }> = [];
  vi.stubGlobal('Image', class {
    onload = null; onerror = null; crossOrigin = ''; naturalWidth = 800; naturalHeight = 600;
    constructor() { images.push(this); }
    set src(_value: string) {}
  });
  return images;
}

function assertBlocked(view: ReturnType<typeof setupComponent>) {
  expect(view.state.backgroundHidden.value).toBe(true);
  expect(view.state.overlaySelectingEnabled.value).toBe(false);
  expect(view.state.showSelectionUi.value).toBe(false);
}

describe('capture readiness', () => {
  it('makes a reusable screenshot overlay inert before asking the host to close it', async () => {
    installBrowserStubs();
    let view!: ReturnType<typeof setupComponent>;
    let stateAtClose: { hidden: boolean; ready: boolean; selecting: boolean } | undefined;
    const closeWindow = vi.fn(async () => {
      stateAtClose = {
        hidden: view.state.backgroundHidden.value,
        ready: view.state.captureReady.value,
        selecting: view.state.overlaySelectingEnabled.value
      };
    });
    view = setupComponent('../src/components/image/CaptureOverlay.vue', { closeWindow });
    await view.mount();
    view.state.captureMode.value = 'screenshot';

    await view.state.cancel();

    expect(closeWindow).toHaveBeenCalledOnce();
    expect(closeWindow).toHaveBeenCalledWith({ retain: true });
    expect(stateAtClose).toEqual({ hidden: true, ready: false, selecting: false });
    view.unmount();
  });

  it('does not retain the shared overlay when it closes in recording mode', async () => {
    installBrowserStubs();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.mount();
    view.state.captureMode.value = 'recording';

    await view.state.closeOverlayWindow();

    expect(view.host.closeWindow).toHaveBeenCalledWith({ retain: false });
    view.unmount();
  });

  it('restores the screenshot overlay when the host cannot hide it', async () => {
    installBrowserStubs();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue', {
      closeWindow: vi.fn(async () => { throw new Error('hide failed'); })
    });
    await view.mount();
    view.state.captureMode.value = 'screenshot';
    view.state.selection.value = { x: 10, y: 20, w: 300, h: 200 };

    await view.state.cancel();

    expect(view.state.backgroundHidden.value).toBe(false);
    expect(view.state.captureReady.value).toBe(true);
    expect(view.state.overlaySelectingEnabled.value).toBe(true);
    expect(view.state.selection.value).toEqual({ x: 10, y: 20, w: 300, h: 200 });
    view.unmount();
  });

  it('loads a fresh background before a reused screenshot overlay becomes interactive', async () => {
    installBrowserStubs();
    const images = controllableImage();
    const nextCapture = deferred<typeof initialCapture>();
    let prepareCount = 0;
    const view = setupComponent('../src/components/image/CaptureOverlay.vue', {
      request: vi.fn(async (method) => {
        if (method === 'image.capture.prepare') {
          prepareCount += 1;
          return prepareCount === 1 ? initialCapture : nextCapture.promise;
        }
        return {};
      }) as ImageHost['request']
    });
    const mounting = view.mount();
    await vi.waitFor(() => expect(images).toHaveLength(1));
    images[0]!.onload!();
    await mounting;
    view.state.captureMode.value = 'screenshot';
    await view.state.cancel();
    assertBlocked(view);

    view.emit({ type: 'image.capture.activated', payload: { source: 'globalShortcut' } });
    await vi.waitFor(() => expect(prepareCount).toBe(2));
    assertBlocked(view);
    nextCapture.resolve({ ...initialCapture, resourceId: 'fresh', resourceUrl: 'trusted:fresh' });
    await vi.waitFor(() => expect(images).toHaveLength(2));
    assertBlocked(view);
    images[1]!.onload!();
    await vi.waitFor(() => expect(view.state.captureReady.value).toBe(true));
    expect(view.state.bgSrc.value).toBe('trusted:fresh');
    expect(view.state.backgroundHidden.value).toBe(false);
    view.unmount();
  });

  it('composes the complete selected area from the loaded frame dimensions', async () => {
    const context = { clearRect: vi.fn(), drawImage: vi.fn() };
    vi.stubGlobal('Image', class {
      onload: (() => void) | null = null;
      onerror: (() => void) | null = null;
      crossOrigin = '';
      naturalWidth = 1920;
      naturalHeight = 1080;
      set src(_value: string) { queueMicrotask(() => this.onload?.()); }
    });
    vi.stubGlobal('window', {
      innerWidth: 1920,
      innerHeight: 1080,
      screen: { availTop: 0, availHeight: 1080 },
      screenY: 0,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn()
    });
    vi.stubGlobal('document', {
      createElement: vi.fn(() => ({ width: 0, height: 0, getContext: () => context }))
    });
    vi.stubGlobal('requestAnimationFrame', (callback: () => void) => setTimeout(callback, 0));
    vi.stubGlobal('cancelAnimationFrame', (id: ReturnType<typeof setTimeout>) => clearTimeout(id));
    const view = setupComponent('../src/components/image/CaptureOverlay.vue', {
      request: vi.fn(async (method) => {
        if (method === 'image.capture.prepare') {
          return {
            ...initialCapture,
            screenWidth: 1920,
            screenHeight: 1080,
            scaleFactor: 0.4444
          };
        }
        if (method === 'image.capture.capabilities') return { ocr: false };
        if (method === 'image.recording.capabilities') {
          return { supported: false, systemAudioSupported: true, microphoneSupported: true, windowSupported: true };
        }
        return {};
      }) as ImageHost['request']
    });

    await view.mount();
    view.state.captureMode.value = 'screenshot';
    view.state.selection.value = { x: 120, y: 80, w: 952, h: 473 };
    const annotationCanvas = { width: 0, height: 0, getContext: () => context };
    view.state.canvasRef.value = annotationCanvas;
    view.state.setupCanvas();
    const canvas = await view.state.composeCanvas(false);

    expect(annotationCanvas).toMatchObject({ width: 952, height: 473 });
    expect(canvas).toMatchObject({ width: 952, height: 473 });
    expect(context.drawImage).toHaveBeenCalledWith(
      expect.anything(), 120, 80, 952, 473, 0, 0, 952, 473
    );
    view.unmount();
  });

  it('keeps selection and export disabled until desktop pixels load', async () => {
    installBrowserStubs();
    const images = controllableImage();
    const capture = deferred<typeof initialCapture>();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue', {
      request: vi.fn(async (method) => method === 'image.capture.prepare' ? capture.promise : {}) as ImageHost['request']
    });
    const mounting = view.mount();
    assertBlocked(view);
    view.state.selection.value = { x: 0, y: 0, w: 100, h: 100 };
    await view.state.confirm();
    expect(view.host.request).not.toHaveBeenCalledWith('image.blob.begin', expect.anything());
    capture.resolve(initialCapture);
    await vi.waitFor(() => expect(images).toHaveLength(1));
    assertBlocked(view);
    images[0]!.onload!();
    await mounting;
    expect(view.state.backgroundHidden.value).toBe(false);
    view.state.captureMode.value = 'screenshot';
    expect(view.state.overlaySelectingEnabled.value).toBe(true);
    view.unmount();
  });

  it('closes a denied capture and can retry successfully after permission is granted', async () => {
    installBrowserStubs();
    const images = controllableImage();
    let denied = true;
    const view = setupComponent('../src/components/image/CaptureOverlay.vue', {
      request: vi.fn(async (method) => {
        if (method !== 'image.capture.prepare') return {};
        if (denied) throw { code: 'IMAGE_CAPTURE_PERMISSION_REQUIRED', message: 'private native text' };
        return initialCapture;
      }) as ImageHost['request']
    });
    await view.mount();
    assertBlocked(view);
    expect(view.host.closeWindow).toHaveBeenCalledOnce();
    expect(images).toHaveLength(0);
    denied = false;
    const retry = view.state.prepareBackground();
    await vi.waitFor(() => expect(images).toHaveLength(1));
    images[0]!.onload!();
    await retry;
    expect(view.state.backgroundHidden.value).toBe(false);
    expect(view.state.captureReady.value).toBe(true);
    view.unmount();
  });

  it('closes instead of enabling selection when the background URL fails to load', async () => {
    installBrowserStubs();
    const images = controllableImage();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    const mounting = view.mount();
    await vi.waitFor(() => expect(images).toHaveLength(1));
    images[0]!.onerror!();
    await mounting;
    assertBlocked(view);
    expect(view.host.closeWindow).toHaveBeenCalledOnce();
    expect(view.state.bgSrc.value).toBe('');
    view.unmount();
  });

  it.each(['release', 'unmount'] as const)('cannot restore interaction after %s during background loading', async (action) => {
    installBrowserStubs();
    const images = controllableImage();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    const mounting = view.mount();
    await vi.waitFor(() => expect(images).toHaveLength(1));
    if (action === 'release') view.emit({ type: 'image.resource.release', resourceId: 'background' });
    else view.unmount();
    images[0]!.onload!();
    await mounting;
    assertBlocked(view);
    if (action === 'release') view.unmount();
  });

  it('does not close a fresh capture while the previous background is being retired', async () => {
    installBrowserStubs();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.mount();
    const capture = deferred<typeof initialCapture>();
    vi.mocked(view.host.request).mockImplementation(async (method) => method === 'image.capture.prepare' ? capture.promise : {});
    const preparing = view.state.prepareBackground();
    view.emit({ type: 'image.resource.release', resourceId: 'background' });
    capture.resolve({ ...initialCapture, resourceId: 'new', resourceUrl: 'trusted:new' });
    await preparing;
    expect(view.host.closeWindow).not.toHaveBeenCalled();
    expect(view.state.captureReady.value).toBe(true);
    expect(view.state.bgSrc.value).toBe('trusted:new');
    view.unmount();
  });

  it('keeps active recording controls usable when only the old screenshot is released', async () => {
    installBrowserStubs();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.mount();
    view.state.captureMode.value = 'recording';
    view.state.recordingState.value = 'recording';
    view.state.nativeSessionId = 'active-session';
    view.emit({ type: 'image.resource.release', resourceId: 'background' });
    expect(view.state.captureReady.value).toBe(true);
    expect(view.state.backgroundHidden.value).toBe(false);
    expect(view.host.closeWindow).not.toHaveBeenCalled();
    view.unmount();
  });

  it('keeps a localized permission error in the main tool after the overlay closes', async () => {
    const view = setupComponent('../src/components/image/ImageTool.vue');
    await view.mount();
    view.emit({ type: 'image.capture.failed', code: 'IMAGE_CAPTURE_PERMISSION_REQUIRED', message: 'Image service operation failed' });
    expect(view.message.error).toHaveBeenCalledWith(expect.stringContaining('屏幕录制'), expect.anything());
    expect(view.message.error).not.toHaveBeenCalledWith(expect.stringContaining('Image service'), expect.anything());
    view.unmount();
    view.message.error.mockClear();
    view.emit({ type: 'image.capture.failed', code: 'IMAGE_CAPTURE_FAILED' });
    expect(view.message.error).not.toHaveBeenCalled();
  });
});
