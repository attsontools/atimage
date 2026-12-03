import type { ImageHost } from './host';
import type { CaptureMode, RecordingResult } from '../components/image/appState';

export interface ResourceReference { resourceId: string; resourceUrl: string }

export async function prepareCaptureEntry<T extends ResourceReference>(
  host: ImageHost,
  initialMode: CaptureMode,
  visibility?: { hide(): Promise<void> }
): Promise<T & { initialMode: CaptureMode }> {
  await visibility?.hide();
  const background = await host.request<T>('image.capture.prepare', { mode: 'screenshot' });
  return { ...background, initialMode };
}

export function createResourceSlot(revoke = (url: string) => URL.revokeObjectURL(url)) {
  let current: ResourceReference | null = null;
  const released = new Set<string>();
  function clear() {
    if (current?.resourceUrl.startsWith('blob:')) revoke(current.resourceUrl);
    current = null;
  }
  return {
    get current() { return current; },
    replace(resource: ResourceReference) {
      if (released.has(resource.resourceId)) return false;
      if (current?.resourceUrl !== resource.resourceUrl) clear();
      current = resource;
      return true;
    },
    release(id: string) { released.add(id); if (current?.resourceId === id) clear(); },
    isReleased(id: string) { return released.has(id); },
    detach() { const resource = current; current = null; return resource; },
    clear
  };
}

export function pinSize(width: number, height: number, zoom: number) {
  if (![width, height, zoom].every((value) => Number.isFinite(value) && value > 0)) throw new Error('IMAGE_PIN_SIZE_INVALID');
  const factor = Math.min(4096 / Math.max(width, height), Math.max(64 / Math.min(width, height), zoom));
  return { width: Math.max(1, Math.round(width * factor)), height: Math.max(1, Math.round(height * factor)) };
}

export function takeGrant<T>(selection: { value: T | null }): T | null {
  const value = selection.value;
  selection.value = null;
  return value;
}

export function createCompletionInbox() {
  const seen = new Map<string, string>();
  const released = new Set<string>();
  return {
    accept(event: Readonly<Record<string, unknown>>): RecordingResult | null {
      if (event.type !== 'image.recording.completed' || typeof event.resourceId !== 'string' || typeof event.resourceUrl !== 'string' || released.has(event.resourceId)) return null;
      if (seen.get(event.resourceId) === event.resourceUrl) return null;
      seen.set(event.resourceId, event.resourceUrl);
      const extension = event.mime === 'video/mp4' ? 'mp4' : 'webm';
      return {
        resourceId: event.resourceId, resourceUrl: event.resourceUrl,
        name: `recording.${extension}`, extension,
        size: typeof event.byteLength === 'number' ? event.byteLength : 0,
        sourceLabel: typeof event.sourceLabel === 'string' ? event.sourceLabel : '录屏',
        elapsedMs: typeof event.elapsedMs === 'number' ? event.elapsedMs : 0
      };
    },
    release(id: string) { released.add(id); seen.delete(id); }
  };
}

export function captureFailureMessage(error: unknown): string {
  const code = error && typeof error === 'object' && 'code' in error ? error.code : error;
  if (code === 'IMAGE_CAPTURE_PERMISSION_REQUIRED') {
    return '无法截图：请在系统设置 → 隐私与安全性 → 屏幕录制（或屏幕与系统音频录制）中为当前应用开启权限，然后重试。图片服务会在空闲时自动重连；为保护当前图片与录屏，有任务或预览时会延后。';
  }
  if (code === 'IMAGE_CAPTURE_CANCELLED') return '截图已取消，请重试。';
  return '无法准备截图，请检查屏幕访问权限后重试。';
}
