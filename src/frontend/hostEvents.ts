import type { ImageEvent } from './host';

function resourceIds(value: unknown): string[] {
  if (!value || typeof value !== 'object') return [];
  const object = value as Record<string, unknown>;
  return [
    ...(typeof object.resourceId === 'string' ? [object.resourceId] : []),
    ...Object.values(object).flatMap(resourceIds)
  ];
}

export function createHostEvents() {
  const listeners = new Set<(event: ImageEvent) => void>();
  const replay = new Map<string, ImageEvent>();
  const released = new Set<string>();
  let active = true;
  return {
    deliver(event: ImageEvent) {
      if (!active) return;
      if (event.type === 'image.resource.release') {
        if (typeof event.resourceId === 'string') released.add(event.resourceId);
        for (const [key, cached] of replay) if (resourceIds(cached).some((id) => released.has(id))) replay.delete(key);
      } else if (resourceIds(event).some((id) => released.has(id))) {
        return;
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
    clear() { active = false; listeners.clear(); replay.clear(); released.clear(); }
  };
}
