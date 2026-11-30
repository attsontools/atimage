import { afterEach, describe, expect, it, vi } from 'vitest';
import { publishRecordingResult, usePendingRecordingResult } from '../src/components/image/appState';
import type { ImageHost } from '../src/frontend/host';
import { deferred, setupComponent } from './vueSetupHarness';

const recording = (resourceId: string, extension: 'webm' | 'mp4' = 'webm') => ({ resourceId, resourceUrl: `blob:${resourceId}`, name: `recording.${extension}`, extension, size: 10, elapsedMs: 1, sourceLabel: 'screen' });

afterEach(() => { usePendingRecordingResult().consume(); vi.restoreAllMocks(); });

describe('recording view ownership and saving', () => {
  it('transfers an owned preview URL across unmount/remount and revokes only on final discard', async () => {
    const revoke = vi.spyOn(URL, 'revokeObjectURL');
    const first = setupComponent('../src/components/recording/RecordingTool.vue');
    await first.state.applyOverlayResult(recording('first'));
    first.unmount();
    expect(revoke).not.toHaveBeenCalledWith('blob:first');
    const second = setupComponent('../src/components/recording/RecordingTool.vue');
    second.state.drainOverlayResult();
    expect(second.state.previewUrl.value).toBe('blob:first');
    second.state.discardCachedRecording();
    expect(revoke).toHaveBeenCalledExactlyOnceWith('blob:first');
    second.unmount();
  });

  it('saves the snapshotted recording when a new completion arrives during the save dialog', async () => {
    const dialog = deferred<{ token: string; name: string } | null>();
    const write = deferred<{ name: string; byteLength: number }>();
    const calls: Array<{ method: string; params: unknown }> = [];
    const view = setupComponent('../src/components/recording/RecordingTool.vue', {
      pickSavePath: vi.fn(() => dialog.promise),
      request: vi.fn(async (method: string, params: unknown) => { calls.push({ method, params }); return method === 'image.recording.save' ? await write.promise : {}; }) as ImageHost['request']
    });
    await view.state.applyOverlayResult(recording('intended', 'webm'));
    const saving = view.state.saveCompletedRecording();
    await view.state.applyOverlayResult(recording('replacement', 'mp4'));
    expect(calls.some((call) => call.method === 'image.recording.discard')).toBe(false);
    dialog.resolve({ token: 'save-grant', name: 'selected.webm' });
    await Promise.resolve(); await Promise.resolve();
    expect(calls).toContainEqual({ method: 'image.recording.save', params: { resourceId: 'intended', outputToken: 'save-grant' } });
    await view.state.applyOverlayResult(recording('newest', 'mp4'));
    expect(calls.some((call) => call.method === 'image.recording.discard' && (call.params as { resourceId: string }).resourceId === 'intended')).toBe(false);
    write.resolve({ name: 'selected.webm', byteLength: 42 });
    await saving;
    expect(view.state.recordingResourceId.value).toBe('newest');
    expect(view.state.savedName.value).toBe('');
    expect(view.state.bytesWritten.value).toBe(10);
    expect(calls.filter((call) => call.method === 'image.recording.discard' && (call.params as { resourceId: string }).resourceId === 'intended')).toHaveLength(1);
    view.state.discardCachedRecording(); view.unmount();
  });

  it('does not replace a newer pending completion when retaining an older view', async () => {
    const revoke = vi.spyOn(URL, 'revokeObjectURL');
    const view = setupComponent('../src/components/recording/RecordingTool.vue');
    await view.state.applyOverlayResult(recording('old'));
    publishRecordingResult(recording('new'));
    view.unmount();
    expect(usePendingRecordingResult().consume()?.resourceId).toBe('new');
    expect(revoke).toHaveBeenCalledWith('blob:old');
  });
  it('does not revoke a URL already owned by an identical pending handoff', async () => {
    const revoke = vi.spyOn(URL, 'revokeObjectURL');
    const first = setupComponent('../src/components/recording/RecordingTool.vue');
    await first.state.applyOverlayResult(recording('same'));
    publishRecordingResult(recording('same'));
    first.unmount();
    expect(revoke).not.toHaveBeenCalledWith('blob:same');
    const second = setupComponent('../src/components/recording/RecordingTool.vue');
    second.state.drainOverlayResult();
    expect(second.state.previewUrl.value).toBe('blob:same');
    second.state.discardCachedRecording(); second.unmount();
    expect(revoke).toHaveBeenCalledExactlyOnceWith('blob:same');
  });
});
