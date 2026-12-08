import type {
  ImageEvent,
  ImageHost,
  ImageMime,
  ImageMethod,
  PickedDirectory,
  PickedImageFile,
  PickedSavePath
} from './host';
import { isProcessMethod } from './host';
import { createHostEvents } from './hostEvents';

const APP_ID = 'com.attson.image';
const REQUIRED_CAPABILITIES = [
  'host.theme.read',
  'host.ui.auxiliary',
  'host.ui.shortcuts',
  'host.image.process',
  'host.image.capture'
] as const;

interface PluginConnection {
  handshake(): Promise<{ theme: 'dark' | 'light'; capabilities: string[] }>;
  call(method: string, params?: unknown): Promise<unknown>;
  onNotification(method: string, listener: (event: unknown) => void): () => void;
  onThemeChange?(listener: (theme: 'dark' | 'light') => void): () => void;
  close(): void;
}

type ConnectPlugin = (appId: string) => Promise<PluginConnection>;

export function createPluginHost(
  connect: ConnectPlugin,
  dependencies: { applyTheme(theme: 'dark' | 'light'): void } = { applyTheme() {} }
): ImageHost {
  let connection: PluginConnection | null = null;
  let removeThemeListener: (() => void) | null = null;
  const eventListeners = new Set<() => void>();
  let events = createHostEvents();
  let removeNotification: (() => void) | null = null;
  let removeActivation: (() => void) | null = null;

  function requireConnection() {
    if (!connection) throw new Error('IMAGE_SERVICE_NOT_CONNECTED');
    return connection;
  }

  function removeEvents() {
    for (const remove of eventListeners) remove();
    eventListeners.clear();
    removeNotification?.();
    removeNotification = null;
    removeActivation?.();
    removeActivation = null;
    events.clear();
    events = createHostEvents();
  }

  return {
    async ready() {
      removeThemeListener?.();
      removeThemeListener = null;
      removeEvents();
      connection?.close();
      connection = await connect(APP_ID);
      const handshake = await connection.handshake();
      const missing = REQUIRED_CAPABILITIES.find(
        (capability) => !handshake.capabilities.includes(capability)
      );
      if (missing) {
        connection.close();
        connection = null;
        throw new Error(`HOST_PERMISSION_DENIED: ${missing}`);
      }
      dependencies.applyTheme(handshake.theme);
      removeThemeListener = connection.onThemeChange?.(dependencies.applyTheme) ?? null;
      removeNotification = connection.onNotification('host.image.event', (event) => events.deliver(parseImageEvent(event)));
      removeActivation = connection.onNotification('host.ui.activated', (value) => {
        const activation = asRecord(value);
        const payload = asRecord(activation.payload ?? {});
        if (activation.windowId === 'pin') events.deliver({ ...payload, type: 'image.pin.activated' });
        else if (activation.windowId === 'capture-overlay' || activation.windowId === 'recording-overlay') {
          events.deliver({ type: 'image.window.activated', payload });
          events.deliver({ type: activation.windowId === 'capture-overlay' ? 'image.capture.activated' : 'image.recording.toggle', payload });
        }
      });
    },
    async request<T>(method: ImageMethod, params: unknown = {}): Promise<T> {
      const hostMethod = isProcessMethod(method) ? 'host.image.process' : 'host.image.capture';
      return await requireConnection().call(hostMethod, { method, params }) as T;
    },
    async pickFiles(options): Promise<PickedImageFile[]> {
      const response = asRecord(await requireConnection().call('host.image.pickFiles', options));
      if (response.cancelled === true) return [];
      if (response.cancelled !== false || !Array.isArray(response.files)) invalidResponse();
      return response.files.map(parsePickedFile);
    },
    async pickDirectory(): Promise<PickedDirectory | null> {
      const response = asRecord(await requireConnection().call('host.image.pickDirectory', {}));
      if (response.cancelled === true) return null;
      if (response.cancelled !== false) invalidResponse();
      return parseNamedToken(response);
    },
    async pickSavePath(options): Promise<PickedSavePath | null> {
      const response = asRecord(await requireConnection().call('host.image.pickSavePath', options));
      if (response.cancelled === true) return null;
      if (response.cancelled !== false) invalidResponse();
      return parseNamedToken(response);
    },
    async openWindow(windowId, payload = {}) {
      await requireConnection().call('host.ui.open', { windowId, payload });
    },
    async resizeWindow(size) {
      await requireConnection().call('host.ui.resize', size);
    },
    async startWindowDrag() {
      await requireConnection().call('host.ui.startDrag', {});
    },
    async setInputRegion(region) {
      await requireConnection().call('host.ui.setInputRegion', { region });
    },
    async closeWindow(options) {
      const retain = options?.retain === true;
      try {
        await requireConnection().call('host.ui.close', retain ? { retain: true } : {});
      } catch (error) {
        if (!retain || !hasErrorCode(error, 'HOST_INVALID_PARAMS')) throw error;
        await requireConnection().call('host.ui.close', {});
      }
    },
    onEvent(listener) {
      requireConnection();
      const removeListener = events.subscribe(listener);
      let active = true;
      const remove = () => {
        if (!active) return;
        active = false;
        eventListeners.delete(remove);
        removeListener();
      };
      eventListeners.add(remove);
      return remove;
    },
    async dispose() {
      removeThemeListener?.();
      removeThemeListener = null;
      removeEvents();
      connection?.close();
      connection = null;
    }
  };
}

function asRecord(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) invalidResponse();
  return value as Record<string, unknown>;
}

function hasErrorCode(error: unknown, code: string): boolean {
  return !!error && typeof error === 'object' && 'code' in error && error.code === code;
}

function parseNamedToken(value: Record<string, unknown>): PickedDirectory {
  if (typeof value.token !== 'string' || typeof value.name !== 'string') invalidResponse();
  return { token: value.token, name: value.name };
}

function parsePickedFile(value: unknown): PickedImageFile {
  const file = asRecord(value);
  if (
    typeof file.token !== 'string' ||
    typeof file.name !== 'string' ||
    !isImageMime(file.mime)
  ) invalidResponse();
  return { token: file.token, name: file.name, mime: file.mime };
}

function isImageMime(value: unknown): value is ImageMime {
  return value === 'image/png' || value === 'image/jpeg' || value === 'image/webp';
}

function parseImageEvent(value: unknown): ImageEvent {
  const event = asRecord(value);
  if (typeof event.type !== 'string' || event.type.length === 0) invalidResponse();
  return event as ImageEvent;
}

function invalidResponse(): never {
  throw new Error('IMAGE_HOST_RESPONSE_INVALID');
}
