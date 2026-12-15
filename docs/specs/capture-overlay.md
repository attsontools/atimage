# Capture Overlay

## Lifecycle

- Screenshot completion or cancellation makes the overlay hidden and non-interactive before asking the host to close it.
- Screenshot mode requests a retained close. The standalone shell retains only `capture-overlay`; the Plugin Adapter maps the request to `host.ui.close({ retain: true })`.
- Recording mode, pin windows, failed capture cleanup, application shutdown, and ordinary close paths destroy their windows.
- When an older plugin host rejects `retain` with `HOST_INVALID_PARAMS`, the Plugin Adapter retries the ordinary close contract. Other close failures propagate so the overlay can restore its prior visible and interactive state.

## Reuse

- Reopening a retained overlay refreshes the current monitor geometry and resets the input region before showing or focusing it.
- Activation failure hides a reused window again.
- The frontend remains hidden and non-interactive until a fresh capture resource has loaded. Released or stale resources cannot restore the previous background.
- Application disable, uninstall, upgrade, rollback, exit, or resource/session cleanup destroys retained plugin windows and revokes their sessions.

## Compatibility

- `ImageHost.closeWindow` accepts optional `{ retain?: boolean }`; omission and `false` preserve ordinary destructive close behavior.
- Retention does not change screenshot shortcuts, selection, annotation, copy, save, pin, recording, image service methods, permissions, or persistent data.

## Linux Clipboard

- With `DISPLAY` available, the image service uses X11 first, including in mixed XWayland sessions. It reuses one clipboard helper across capture commits and image copies. A write succeeds after the helper has confirmed selection ownership.
- The helper publishes PNG, BMP and JPEG images. It fills a single X11 property before sending the selection notification, splitting writes at the server's maximum request size when necessary. Readers receive the requested image format directly.
- Losing the selection releases the current image. The helper can claim it again on the next copy and exits when the service disconnects. If communication fails, the service retries the image with a fresh helper once.
- If X11 is unavailable or fails, the service uses the native Wayland clipboard when `WAYLAND_DISPLAY` is present.
- Success from either backend completes the existing capture commit. If every available backend fails, the service returns `IMAGE_CLIPBOARD_FAILED` and the overlay remains available for retry, save or pin.
