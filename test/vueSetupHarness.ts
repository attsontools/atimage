import { readFileSync } from 'node:fs';
import { parse, compileScript } from 'vue/compiler-sfc';
import ts from 'typescript';
import * as vue from 'vue';
import { vi } from 'vitest';
import type { ImageEvent, ImageHost } from '../src/frontend/host';
import * as uiLifecycle from '../src/frontend/uiLifecycle';
import * as recordingUpload from '../src/frontend/recordingUpload';
import * as recording from '../src/components/recording/recording';
import * as appState from '../src/components/image/appState';
import * as shortcut from '../src/components/image/shortcut';
import * as captureRegion from '../src/components/image/captureRegion';
import * as captureOcr from '../src/components/image/captureOcr';
import * as captureRecording from '../src/components/recording/captureRecording';
import * as blobUpload from '../src/frontend/blobUpload';

export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

export const initialCapture = {
  resourceId: 'background', resourceUrl: 'trusted:background',
  screenWidth: 800, screenHeight: 600, scaleFactor: 1, windows: []
};

export function setupComponent(file: string, overrides: Partial<ImageHost> = {}) {
  const mounted: Array<() => unknown> = [], beforeUnmount: Array<() => unknown> = [], unmounted: Array<() => unknown> = [];
  const listeners = new Set<(event: ImageEvent) => void>();
  const host = {
    request: vi.fn(async (method: string) => {
      if (method === 'image.capture.prepare') return initialCapture;
      if (method === 'image.recording.capabilities') return { supported: false, systemAudioSupported: true, microphoneSupported: true, windowSupported: true };
      return {};
    }),
    pickSavePath: vi.fn(async () => null),
    openWindow: vi.fn(async () => {}),
    closeWindow: vi.fn(async () => {}),
    setInputRegion: vi.fn(async () => {}),
    onEvent: (listener: (event: ImageEvent) => void) => { listeners.add(listener); return () => listeners.delete(listener); },
    ...overrides
  } as unknown as ImageHost;
  const { descriptor } = parse(readFileSync(new URL(file, import.meta.url), 'utf8'), { filename: file });
  const script = compileScript(descriptor, { id: file }).content;
  const compiled = ts.transpileModule(script, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText;
  const message = { error: vi.fn(), success: vi.fn(), info: vi.fn() };
  const imports: Record<string, unknown> = {
    vue: { ...vue, onMounted: (fn: () => unknown) => mounted.push(fn), onBeforeUnmount: (fn: () => unknown) => beforeUnmount.push(fn), onUnmounted: (fn: () => unknown) => unmounted.push(fn) },
    '@runtime-host': { host },
    'naive-ui': { useMessage: () => message },
    '../../frontend/uiLifecycle': uiLifecycle,
    '../../frontend/recordingUpload': recordingUpload,
    '../../frontend/blobUpload': blobUpload,
    './recording': recording,
    '../recording/recording': recording,
    '../recording/captureRecording': captureRecording,
    '../image/appState': appState,
    './appState': appState,
    '../image/shortcut': shortcut,
    './captureRegion': captureRegion,
    './captureOcr': captureOcr
  };
  const module = { exports: {} as { default?: { setup: (...args: any[]) => any } } };
  new Function('require', 'module', 'exports', compiled)((name: string) => {
    if (name.endsWith('.vue')) return {};
    if (!(name in imports)) throw new Error(`Missing setup test dependency: ${name}`);
    return imports[name];
  }, module, module.exports);
  const scope = vue.effectScope();
  const state = scope.run(() => module.exports.default!.setup({ initialMode: 'recording', shortcutTrigger: 0 }, { expose() {}, emit() {} }))!;
  return {
    state, host, message,
    emit(event: ImageEvent) { for (const listener of listeners) listener(event); },
    async mount() { await Promise.all(mounted.map((fn) => fn())); },
    unmount() { for (const fn of beforeUnmount) fn(); scope.stop(); for (const fn of unmounted) fn(); }
  };
}

export function installBrowserStubs() {
  vi.stubGlobal('Image', class {
    onload: (() => void) | null = null; onerror: (() => void) | null = null;
    crossOrigin = ''; naturalWidth = 800; naturalHeight = 600;
    set src(_value: string) { queueMicrotask(() => this.onload?.()); }
  });
  const context = { drawImage: vi.fn(), getImageData: vi.fn(() => ({ data: new Uint8Array([0, 0, 0, 255]) })) };
  const video = { muted: false, playsInline: false, srcObject: null, play: vi.fn(async () => {}), videoWidth: 800, videoHeight: 600, addEventListener: vi.fn() };
  vi.stubGlobal('window', { innerWidth: 800, innerHeight: 600, screen: { availTop: 0, availHeight: 600 }, screenY: 0, addEventListener: vi.fn(), removeEventListener: vi.fn() });
  vi.stubGlobal('document', { createElement: vi.fn((tag: string) => tag === 'video' ? { ...video } : { width: 0, height: 0, getContext: () => context, toDataURL: () => 'data:image/png;base64,preview', captureStream: () => ({ getVideoTracks: () => [{}] }) }) });
  vi.stubGlobal('requestAnimationFrame', (callback: () => void) => setTimeout(callback, 0));
  vi.stubGlobal('cancelAnimationFrame', (id: ReturnType<typeof setTimeout>) => clearTimeout(id));
  return { context, video };
}
