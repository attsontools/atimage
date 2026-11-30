import type { ImageEvent } from './host';

export function createHostEvents() {
  const listeners = new Set<(event: ImageEvent) => void>();
  const replay = new Map<string, ImageEvent>();
  let active = true;
  return {
    deliver(event: ImageEvent) {
      if (!active) return;
      if (event.type === 'image.resource.release') {
        for (const [key, cached] of replay) if (cached.resourceId === event.resourceId) replay.delete(key);
      } else if (['image.pin.activated', 'image.capture.activated', 'image.window.activated', 'image.recording.completed'].includes(event.type)) {
        replay.set(event.type, event);
      }
      for (const listener of listeners) listener(event);
    },
    subscribe(listener: (event: ImageEvent) => void) {
      if (!active) return () => {};
      listeners.add(listener);
      for (const event of replay.values()) listener(event);
      return () => { listeners.delete(listener); };
    },
    clear() { active = false; listeners.clear(); replay.clear(); }
  };
}
