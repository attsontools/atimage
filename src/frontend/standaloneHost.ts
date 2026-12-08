import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open, save } from '@tauri-apps/plugin-dialog';
import { createHostEvents } from './hostEvents';

import type {
  ImageEvent,
  ImageHost,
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
  const events = createHostEvents();
  let started = false;
  let disposed = false;

  return {
    async ready() {
      await dependencies.invoke('image_service_connect');
    },
    async request<T>(method: ImageMethod, params: unknown = {}): Promise<T> {
      return await dependencies.invoke('image_service_request', { method, params }) as T;
    },
    async pickFiles(options): Promise<PickedImageFile[]> {
      return await dependencies.invoke('image_pick_files', { multiple: options.multiple }) as PickedImageFile[];
    },
    async pickDirectory(): Promise<PickedDirectory | null> {
      return await dependencies.invoke('image_pick_directory') as PickedDirectory | null;
    },
    async pickSavePath(options): Promise<PickedSavePath | null> {
      return await dependencies.invoke('image_pick_save_path', { suggestedName: options.suggestedName }) as PickedSavePath | null;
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
    async closeWindow(options) {
      await dependencies.invoke('image_close_window', { retain: options?.retain === true });
    },
    onEvent(listener) {
      const removeListener = events.subscribe(listener);
      if (started || disposed) return removeListener;
      started = true;
      const registration = dependencies.listen('image://event', (event) => {
        events.deliver(event.payload as ImageEvent);
      }).then((remove) => {
        if (disposed) {
          remove();
          return;
        }
        removers.add(remove);
        void dependencies.invoke('image_window_ready').catch(() => undefined);
      }).catch(() => { started = false; }).finally(() => pendingListeners.delete(registration));
      pendingListeners.add(registration);
      return removeListener;
    },
    async dispose() {
      disposed = true;
      events.clear();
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
