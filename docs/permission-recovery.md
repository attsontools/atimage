# Screen capture permission recovery

On macOS, CoreGraphics can retain a denied screen capture decision for the life of a process. The Image native service is a background owner and can outlive both the AT Tool host and the standalone desktop client. Restarting only the desktop client therefore does not guarantee that a new permission grant is visible to capture requests.

After `IMAGE_CAPTURE_PERMISSION_REQUIRED`, the service schedules retirement. It delivers accepted request replies before exiting, then releases its endpoint and singleton lease. AT Tool's existing background supervisor launches a new instance; the standalone desktop client also maintains its service connection and restores the event forwarder and shortcut registration after a generation change. A later capture request checks permissions in that new instance.

Retirement requires all of the following:

- No active domain request or pending transport reply, including requests from another client.
- No native recording, paused/prepared native recording or external recording upload.
- No image blob upload.
- No registered resource, including previews, pin sources and completed recording results.
- No unconsumed file, directory or save-target grant.

The service checks these conditions under its exclusive lifecycle guard. File grants use the same lifecycle guard, so a new grant cannot be issued after retirement begins. A successful capture clears a pending retirement if permission becomes usable without a process restart. Ordinary services that have not reported a permission error keep their background lifetime.

Recovery is deliberately deferred while any of this state remains. Saving an output does not necessarily release its preview resource; a retained preview or grant can continue to defer recovery. This conservative path cannot refresh a busy service immediately. The recovery path never resets macOS privacy settings, edits existing application data or kills a busy service.

The standalone connection maintenance loop retries every 500 ms and is suppressed by an explicit disconnect. Connection setup and disconnect are serialized to prevent a recovery attempt from undoing a disconnect.

`tests/permission_recovery.rs` exercises the real authenticated TCP transport, response delivery, lease release, a fresh capture instance and deferred retirement. Screen pixels in these tests are generated fixtures. The earlier user-reported macOS failure was recovered by restarting only the stale Image service; the new automatic path still needs an interactive grant-and-retry check in a packaged desktop build.
