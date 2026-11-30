import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open, save } from '@tauri-apps/plugin-dialog';

import type {
  ImageEvent,
  ImageHost,
  ImageMime,
  ImageMethod,
  PickedDirectory,
  PickedImageFile,
  PickedSavePath
} from './host';

interface OpenOptions {
  multiple?: boolean;
  directory?: boolean;
  filters?: Array<{ name: string; extensions: string[] }>;
}

interface SaveOptions {
  defaultPath?: string;
}

export interface StandaloneDependencies {
  invoke(command: string, args?: unknown): Promise<unknown>;
  listen(event: string, listener: (event: { payload: unknown }) => void): Promise<() => void>;
  open(options: OpenOptions): Promise<string | string[] | null>;
  save(options: SaveOptions): Promise<string | null>;
}

export function createStandaloneHost(
  dependencies: StandaloneDependencies = browserDependencies()
): ImageHost {
  const removers = new Set<() => void>();
  const pendingListeners = new Set<Promise<void>>();

  return {
    async ready() {
      await dependencies.invoke('image_service_connect');
    },
    async request<T>(method: ImageMethod, params: unknown = {}): Promise<T> {
      return await dependencies.invoke('image_service_request', { method, params }) as T;
    },
    async pickFiles(options): Promise<PickedImageFile[]> {
      const selected = await dependencies.open({
        multiple: options.multiple,
        filters: [{ name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp'] }]
      });
      const paths = typeof selected === 'string' ? [selected] : selected ?? [];
      return paths.map((path) => ({
        token: path,
        name: fileName(path),
        mime: imageMime(path)
      }));
    },
    async pickDirectory(): Promise<PickedDirectory | null> {
      const selected = await dependencies.open({ directory: true, multiple: false });
      if (typeof selected !== 'string') return null;
      return { token: selected, name: fileName(selected) };
    },
    async pickSavePath(options): Promise<PickedSavePath | null> {
      const selected = await dependencies.save({ defaultPath: options.suggestedName });
      return selected ? { token: selected, name: fileName(selected) } : null;
    },
    async openWindow(windowId, payload = {}) {
      await dependencies.invoke('image_open_auxiliary_window', { windowId, payload });
    },
    async resizeWindow(size) {
      await dependencies.invoke('image_resize_window', size);
    },
    async startWindowDrag() {
      await dependencies.invoke('image_start_window_drag');
    },
    async setInputRegion(region) {
      await dependencies.invoke('image_set_input_region', { region });
    },
    async closeWindow() {
      await dependencies.invoke('image_close_window');
    },
    onEvent(listener) {
      let active = true;
      let registeredRemove: (() => void) | null = null;
      const registration = dependencies.listen('image://event', (event) => {
        listener(event.payload as ImageEvent);
      }).then((remove) => {
        if (!active) {
          remove();
          return;
        }
        registeredRemove = remove;
        removers.add(remove);
      }).finally(() => pendingListeners.delete(registration));
      pendingListeners.add(registration);
      return () => {
        if (!active) return;
        active = false;
        if (registeredRemove) {
          registeredRemove();
          removers.delete(registeredRemove);
        }
      };
    },
    async dispose() {
      await Promise.allSettled([...pendingListeners]);
      for (const remove of removers) remove();
      removers.clear();
    }
  };
}

function browserDependencies(): StandaloneDependencies {
  return {
    invoke,
    listen: async (event, listener) => await listen(event, listener),
    open: (options) => open(options as Parameters<typeof open>[0]),
    save: (options) => save(options as Parameters<typeof save>[0])
  };
}

function fileName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

function imageMime(path: string): ImageMime {
  const extension = path.split('.').pop()?.toLowerCase();
  if (extension === 'png') return 'image/png';
  if (extension === 'webp') return 'image/webp';
  return 'image/jpeg';
}
