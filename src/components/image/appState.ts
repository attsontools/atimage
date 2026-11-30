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
  if (onlyIfEmpty && pendingRecordingResult.value) return;
  pendingRecordingResult.value = result;
}

export function releaseImageResource(resourceId: string) {
  if (pendingRecordingResult.value?.resourceId === resourceId) pendingRecordingResult.value = null;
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
