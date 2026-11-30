import { ref } from 'vue';

export type CaptureMode = 'screenshot' | 'recording';

export interface ImageResourceReference {
  resourceId: string;
  resourceUrl: string;
  name: string;
}

export interface RecordingResult extends ImageResourceReference {
  size: number;
  sourceLabel: string;
  elapsedMs: number;
  extension: 'webm' | 'mp4';
}

interface CaptureModeRequest {
  mode: CaptureMode;
  toggle: boolean;
}

const pendingAnnotate = ref<ImageResourceReference | null>(null);
const requestedTab = ref<string | null>(null);
const requestedCaptureMode = ref<CaptureModeRequest | null>(null);
const pendingRecordingResult = ref<RecordingResult | null>(null);
const recordingRetains = new Map<string, { count: number; discard?: () => void }>();

export function retainRecordingResource(resourceId: string) {
  const retained = recordingRetains.get(resourceId) ?? { count: 0 };
  retained.count++;
  recordingRetains.set(resourceId, retained);
  return () => {
    if (--retained.count !== 0) return;
    recordingRetains.delete(resourceId);
    retained.discard?.();
  };
}

export function discardRecordingResource(resourceId: string, discard: () => void) {
  const retained = recordingRetains.get(resourceId);
  if (retained) retained.discard = discard;
  else discard();
}

function clearPendingRecording() {
  const url = pendingRecordingResult.value?.resourceUrl;
  if (url?.startsWith('blob:')) URL.revokeObjectURL(url);
  pendingRecordingResult.value = null;
}

export function publishAnnotateImage(resource: ImageResourceReference) {
  pendingAnnotate.value = resource;
}

export function requestImageTab(name: string) {
  requestedTab.value = name;
}

export function requestCaptureMode(mode: CaptureMode, toggle = false) {
  requestedCaptureMode.value = { mode, toggle };
}

export function publishRecordingResult(result: RecordingResult, onlyIfEmpty = false) {
  if (onlyIfEmpty && pendingRecordingResult.value) return false;
  if (pendingRecordingResult.value?.resourceUrl !== result.resourceUrl) clearPendingRecording();
  pendingRecordingResult.value = result;
  return true;
}

export function releaseImageResource(resourceId: string) {
  if (pendingRecordingResult.value?.resourceId === resourceId) clearPendingRecording();
  if (pendingAnnotate.value?.resourceId === resourceId) pendingAnnotate.value = null;
}

export function usePendingAnnotateImage() {
  return consumable(pendingAnnotate);
}

export function useRequestedTab() {
  return {
    requested: requestedTab,
    consume(): string | null {
      const value = requestedTab.value;
      requestedTab.value = null;
      return value;
    }
  };
}

export function useRequestedCaptureMode() {
  return consumable(requestedCaptureMode);
}

export function usePendingRecordingResult() {
  return consumable(pendingRecordingResult);
}

function consumable<T>(state: { value: T | null }) {
  return {
    pending: state,
    requested: state,
    consume(): T | null {
      const value = state.value;
      state.value = null;
      return value;
    }
  };
}
