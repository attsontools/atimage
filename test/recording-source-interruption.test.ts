import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ImageHost } from '../src/frontend/host';
import { deferred, installBrowserStubs, setupComponent } from './vueSetupHarness';

function source() {
  const track = new EventTarget() as EventTarget & { readyState: string; getSettings(): object; stop(): void; label: string };
  Object.assign(track, { readyState: 'live', label: 'screen', getSettings: () => ({ displaySurface: 'monitor' }), stop: vi.fn(() => { track.readyState = 'ended'; }) });
  const stream = { getVideoTracks: () => [track], getAudioTracks: () => [], getTracks: () => [track] };
  return { track, stream, end() { track.readyState = 'ended'; track.dispatchEvent(new Event('ended')); } };
}

afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

it('sends cloneable native recording settings and starts the selected region after countdown', async () => {
  installBrowserStubs();
  vi.useFakeTimers();
  const requests: unknown[] = [];
  const view = setupComponent('../src/components/image/CaptureOverlay.vue', {
    request: vi.fn(async (method, params) => {
      requests.push(structuredClone({ method, params }));
      if (method === 'image.recording.prepare') {
        return {
          sessionId: 'session', sourceLabel: 'screen', sourceWidth: 800, sourceHeight: 600,
          preview: { resourceId: 'preview', resourceUrl: 'trusted:preview' }
        };
      }
      return {};
    }) as ImageHost['request']
  });
  const { state } = view;
  state.nativeCapabilitiesLoaded.value = true;
  state.nativeCapabilities.value.supported = true;
  state.viewportW.value = 800;
  state.viewportH.value = 600;
  state.recordingState.value = 'selecting-region';
  state.selection.value = { x: 10, y: 20, w: 640, h: 480 };
  const options = { resolution: '720', frameRate: 60, systemAudio: false, microphone: true };
  state.recordingOptions.value = { ...options };

  const starting = state.startRecording();
  await vi.advanceTimersByTimeAsync(4000);
  await starting;

  expect(view.message.error).not.toHaveBeenCalled();
  expect(requests).toEqual([
    { method: 'image.recording.prepare', params: { source: 'region', options } },
    { method: 'image.recording.start', params: {
      sessionId: 'session', region: { x: 10, y: 20, width: 640, height: 480 }, resolution: '720', frameRate: 60
    } }
  ]);
  expect(state.recordingState.value).toBe('recording');
  view.unmount();
});

describe('display source interruption', () => {
  it.each(['recording', 'paused'] as const)('preserves stop-and-save behavior when an active %s source ends', async (phase) => {
    installBrowserStubs();
    const selected = source();
    vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia: vi.fn(async () => selected.stream) } });
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.state.prepareWebSource();
    view.state.recordingState.value = phase;
    const stop = vi.fn();
    view.state.recorder = { state: phase, stop };
    selected.end();
    expect(view.state.recordingState.value).toBe('stopping');
    expect(stop).toHaveBeenCalledOnce();
    view.unmount();
  });

  it('does not close or overwrite a newer source when an old upload finishes after cancellation', async () => {
    installBrowserStubs();
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    const finishing = deferred<{ resourceId: string; resourceUrl: string; mime: string; byteLength: number }>();
    const upload = { finish: () => finishing.promise, cancel: vi.fn(async () => {}) };
    view.state.fileUpload = upload;
    view.state.recordingState.value = 'stopping';
    const stopped = view.state.finishWebRecording(upload);
    await view.state.cleanupRecordingSource();
    view.state.fileUpload = { cancel: vi.fn(async () => {}) };
    view.state.discardWebRecording = false;
    view.state.recordingState.value = 'recording';
    finishing.resolve({ resourceId: 'old', resourceUrl: 'trusted:old', mime: 'video/webm', byteLength: 10 });
    await stopped;
    expect(view.state.recordingState.value).toBe('recording');
    expect(view.host.closeWindow).not.toHaveBeenCalled();
    expect(view.host.request).toHaveBeenCalledWith('image.recording.discard', { resourceId: 'old' });
    view.unmount();
  });
  it('interrupts source preparation while video playback is awaiting permission/metadata', async () => {
    const { video } = installBrowserStubs();
    const playing = deferred<void>();
    video.play.mockImplementation(() => playing.promise);
    const selected = source();
    vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia: vi.fn(async () => selected.stream) } });
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    view.state.recordingState.value = 'preparing-source';
    const preparing = view.state.prepareWebSource();
    const rejected = expect(preparing).rejects.toThrow('录制来源已结束');
    for (let i = 0; i < 20 && !video.play.mock.calls.length; i++) await Promise.resolve();
    expect(video.play).toHaveBeenCalledOnce();
    selected.end();
    await rejected;
    expect(view.state.recordingState.value).toBe('error');
    expect(view.state.sourceVideo).toBeNull();
    expect(selected.track.stop).toHaveBeenCalled();
    view.unmount();
  });

  it('never starts a recorder after its display source ends during the actual countdown', async () => {
    installBrowserStubs();
    const selected = source();
    vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia: vi.fn(async () => selected.stream) } });
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.state.prepareWebSource();
    view.state.recordingSource.value = 'fullscreen';
    view.state.recordingState.value = 'selecting-region';
    view.state.nativeCapabilitiesLoaded.value = true;
    vi.useFakeTimers();
    const starting = view.state.startRecording();
    await vi.advanceTimersByTimeAsync(1000);
    selected.end();
    await vi.advanceTimersByTimeAsync(5000);
    await starting;
    expect(view.state.recordingState.value).toBe('error');
    expect(view.state.countdown.value).toBe(0);
    expect(view.host.request).not.toHaveBeenCalledWith('image.recording.file.begin', expect.anything());
    expect(view.state.recorder).toBeNull();
    view.unmount();
  });
  it.each(['selecting-region', 'countdown'] as const)('terminalizes a source that ends while %s and cancels an open upload', async (state) => {
    installBrowserStubs();
    const selected = source();
    vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia: vi.fn(async () => selected.stream) } });
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.state.prepareWebSource();
    view.state.recordingState.value = state;
    view.state.countdown.value = 2;
    const cancel = vi.fn(async () => {});
    view.state.fileUpload = { cancel };
    const revision = view.state.countdownToken;
    selected.end();
    await Promise.resolve(); await Promise.resolve();
    expect(view.state.recordingState.value).toBe('error');
    expect(view.state.countdown.value).toBe(0);
    expect(view.state.countdownToken).toBeGreaterThan(revision);
    expect(view.state.displayStream).toBeNull();
    expect(cancel).toHaveBeenCalledOnce();
    expect(view.state.recordingError.value).toMatch(/中断|结束|失效/);
    view.unmount();
  });

  it('ignores an ended callback from an old source after a new source was selected', async () => {
    installBrowserStubs();
    const old = source(), current = source();
    vi.stubGlobal('navigator', { mediaDevices: { getDisplayMedia: vi.fn().mockResolvedValueOnce(old.stream).mockResolvedValueOnce(current.stream) } });
    const view = setupComponent('../src/components/image/CaptureOverlay.vue');
    await view.state.prepareWebSource();
    await view.state.cleanupRecordingSource();
    await view.state.prepareWebSource();
    view.state.recordingState.value = 'recording';
    old.end();
    await Promise.resolve(); await Promise.resolve();
    expect(view.state.recordingState.value).toBe('recording');
    expect(view.state.displayStream).toBe(current.stream);
    expect(current.track.stop).not.toHaveBeenCalled();
    view.unmount();
  });
});
