# AT.Image production release gate

Items marked complete below have recorded evidence; every unchecked item remains an unexecuted production gate. Local unit tests, fixture matrices, test-signed packages, unsigned/ad-hoc macOS artifacts, and source reviews do not satisfy production acceptance. Record the authorized operator, date, immutable commit, run/artifact URL, target/session, digest and result beside each item when it is completed.

The Host branch `refactor/remove-all-builtins` must not enter `main` until every applicable item passes with evidence. No history-data migration, automatic installation, or Host fallback is permitted. Local implementation authorizes no remote mutation. **Every remote operation requires separate explicit authorization**, including each repository creation/configuration, push, secret change, Publisher authorization, tag, Release, Catalog publication/PR/merge, and final Host PR/merge. Approval for one operation or version does not authorize another. Do not run the release workflow before its remote publication effects are authorized.

## Repository, SDK and trust prerequisites

- [x] Repository creation completed 2026-12-01 under explicit authorization: created empty public repository `attsontools/atimage` at `https://github.com/attsontools/atimage`. Read-only verification reported `PUBLIC`, `isEmpty: true` and no default branch; no local remote, initialization, configuration or push was included.
- [x] Initial history publication completed 2026-12-01 under explicit authorization: added `origin` as `git@github.com:attsontools/atimage.git` and pushed the reviewed local history through commit `4ce82954567fa89a67c41287e1bf771ccecca6c0` to remote `main`. A fresh fetch resolved both `HEAD` and `origin/main` to that exact SHA with ahead/behind `0/0`; GitHub reported `main` as the default branch of the nonempty public repository. No protection, Environment, secret, tag or Release configuration was included.
- [x] Repository protection completed 2026-12-01 under explicit authorization after Ubuntu `quality` run `46635977100` succeeded at commit `bb724c1328a35bc99179e5b023554ed0e8c1b859`. On 2026-12-02 the sole owner explicitly removed the otherwise unsatisfiable external-review gate: approving reviews are now `0` and last-push approval is disabled. `main` still requires a pull request, the strict GitHub Actions `quality` check bound to App ID `15368`, stale-review dismissal and resolved conversations; administrators are enforced, with force-push and deletion disabled. Active tag ruleset `28471596` covers `refs/tags/v*`, has no bypass actors (`current_user_can_bypass: never`) and prohibits update and deletion.
- [x] `prod` Environment configured 2026-12-01 under explicit authorization as Environment ID `29149331948`: required reviewer is the repository's only organization member `attson` (user ID `119783163`), self-review remains permitted to avoid an otherwise permanent release deadlock, and administrator bypass is disabled. The sole custom deployment policy is ID `69030397`, type `tag`, pattern `v*`; protected-branch deployment is disabled. Remote workflow verification confirmed default `contents: read`, `prod` approval on build/release jobs and `contents: write` only on the Release publication job. The Environment currently contains no secrets.
- [x] SDK publication completed 2026-12-01 under explicit authorization: pushed clean branch `feat/image-platform-permissions-publish` at commit `c037669a13b98c5d63c6f19c8ee846a63e40c688` to `attsontools/attool-plugin-sdk`. Direct and proxy commit archives returned HTTP 200; stable patch ID `273574c6b8d42e238642aed3154f29cfcf855c36` matches the reviewed Image SDK change and excludes unrelated commit `ced27fd`.
- [x] Immutable SDK pin completed locally 2026-12-01: AT.Image, Host and the pending Image Catalog metadata use `https://gh-proxy.com/https://github.com/attsontools/attool-plugin-sdk/archive/c037669a13b98c5d63c6f19c8ee846a63e40c688.tar.gz`; both lockfiles record integrity `sha512-H78WBbirRQrgcQeiVwBVak8OahIJdoR8LUlMnMJUDwk/B+BGzYB5BYFGAfojgXznwLZdGmGqJmX4KTsxbD0w0A==`. Fresh temporary copies installed with `pnpm install --frozen-lockfile` without an SDK checkout; AT.Image passed 182 tests and both frontend builds, while Host passed 323 Vitest cases (2 skipped), 70 Catalog tests and its production frontend build.
- [x] Reviewed AT.Image application/workflow/checklist changes were published under explicit authorization through commit `355cbb702ece05251da761eb4dec9874c5e82d7a`, passed `quality` run `46684975896`, and merged by PR `#1` into public `main` at merge commit `4fd5cafaa8c3d7c113ed8102e9bb920eac4f5c80` on 2026-12-02. The immutable SDK source is publicly available at commit `c037669a13b98c5d63c6f19c8ee846a63e40c688` as recorded above.
- [ ] Separate authorization required: push the reviewed Host branch only after every applicable production gate below passes; verify the public source matches the approved Host commit.
- [x] `prod` secret `ATIMAGE_PUBLISHER_KEY_ID` configured 2026-12-01 under explicit authorization with the fixed value `attson-image-2026-01`; GitHub reported update time `2026-12-01T13:58:22Z`.
- [x] `prod` secret `ATIMAGE_PUBLISHER_PRIVATE_KEY` configured 2026-12-01 under explicit authorization from a newly generated production Ed25519 PKCS8 PEM. Before upload, the private file was verified as a regular non-symlink file with private permissions and matched the production public key; the operator explicitly confirmed an offline encrypted backup. The value was passed through standard input, was not logged and is not the public test key. GitHub reported update time `2026-12-01T13:58:25Z`.
- [x] `prod` secret `ATIMAGE_PUBLISHER_PUBLIC_KEY` configured 2026-12-01 under explicit authorization from the matching canonical 32-byte raw base64 key. Independent PKCS8/SPKI/raw comparison succeeded; the raw public-key SHA-256 fingerprint is `734a7c6d7f3e4b03753890359c2247f8c77a2f3a7237cf92305372e98c981031`. GitHub reported update time `2026-12-01T13:58:27Z`.
- [x] Production Root Publisher authorization completed 2026-12-01 under explicit authorization at Host commit `1c449217c18238020ab77b64e63ad359ca5ec72a`: signed Root sequence `12` delegates the single active key `attson-image-2026-01` under `com.attson` from `2026-12-01T15:25:58.000Z` through `2027-12-01T15:25:58.000Z`. Verification against the offline Root trust anchor succeeded; the delegated raw public-key SHA-256 `734a7c6d7f3e4b03753890359c2247f8c77a2f3a7237cf92305372e98c981031` matches the configured production identity. A structural delta check confirmed only Root sequence/issuedAt and this one Publisher key changed; Catalog keys and all prior Publisher keys remain identical. The pending registry binds `com.attson.image` to this fixed key ID, the Image Catalog policy rejects other identities, and the normal Catalog loader still preserves the external publication gate. The transfer bundle contains only signed public Root metadata, Key ID and public key, with no Publisher private material.
- [x] Pending production application policy completed locally 2026-12-01 under explicit authorization at Host commit `85c64f992827e80e1437727a95b43f8251672897`: the registry now fixes `com.attson.image` to public repository `attsontools/atimage`, artifact prefix and signed manifest name `AT.Image`, the restored Host description and `image` icon, Publisher/key-secret identity, Host API 2.x and the exact five Image permissions. The authorization-only loader validates required application fields and the fixed Publisher Key ID, while the normal Catalog loader still rejects Image behind `externalGate`. A structural audit confirmed all 12 published applications and Root metadata are unchanged and no version, Release URL, notes, digest, artifacts or channels were fabricated. Host verification passed 321 Vitest cases (2 skipped), 79 Catalog tests and the production frontend build.

## Five native runners

Each runner must build both distributions from the approved commit using locked dependencies, the immutable SDK and pinned runtime sources. Record native execution evidence; cross-target policy fixtures alone do not qualify.

- [ ] Separate authorization required: run the approved workflow on `macos-15`, target `aarch64-apple-darwin`; run tests, all-four-language OCR, service metadata/runtime verification and installer/package staging.
- [ ] Separate authorization required: run the approved workflow on `macos-15-intel`, target `x86_64-apple-darwin`; run the same native checks.
- [ ] Separate authorization required: run the approved workflow on `windows-latest`, target `x86_64-pc-windows-msvc`; run the same native checks and Windows path/filename/executable checks.
- [ ] Separate authorization required: run the approved workflow on `ubuntu-24.04`, target `x86_64-unknown-linux-gnu`; run the same native checks plus the staged GStreamer/libvpx WebM pipeline.
- [ ] Separate authorization required: run the approved workflow on `ubuntu-24.04-arm`, target `aarch64-unknown-linux-gnu`; run the same native checks plus the staged GStreamer/libvpx WebM pipeline.
- [ ] Verify exact Tesseract 5.5.3, four source-pinned models and license hashes, target-specific notices and native architecture; Linux must contain only its exact allowlisted GStreamer plugins/libvpx set. Reject extra/missing/tampered runtime files and foreign-runner execution.

## Two releases and two Catalog publications

For **each** version, the tag, package manifest, service record, `package.json`, both Cargo packages/locks and Tauri configuration must agree. Production verification must use the authorized Publisher identity and must reject `attson-image-test` and relabeled test material.

- [ ] Separate authorization required: create and push `v0.1.0-alpha.0` from the reviewed immutable commit, authorizing its workflow's Release publication effects.
- [ ] Separate authorization required: publish the production `0.1.0-alpha.0` Release only after all five runner jobs and complete signed-package/installer verification pass.
- [ ] Verify `0.1.0-alpha.0` contains exactly the ten nonempty regular assets listed below, with production signatures, immutable URLs, SHA-256 and sizes; no extra top-level assets.
- [ ] Separate authorization required: make the first production Catalog publication for `com.attson.image` version `0.1.0-alpha.0`; separately authorize its Catalog PR and protected merge, then verify the served signed sequence, Root/Publisher chain and all five target downloads.
- [ ] Separate authorization required: create and push `v0.1.0-alpha.1` from the reviewed follow-up immutable commit, authorizing that workflow's Release publication effects independently.
- [ ] Separate authorization required: publish the production `0.1.0-alpha.1` Release only after all five runner jobs and complete signed-package/installer verification pass.
- [ ] Verify `0.1.0-alpha.1` contains exactly the same ten asset names with its own version, production signatures, immutable URLs, SHA-256 and sizes; no extra top-level assets.
- [ ] Separate authorization required: make the second production Catalog publication for `com.attson.image` version `0.1.0-alpha.1`; separately authorize its Catalog PR and protected merge, then verify a strictly newer signed Catalog and all five target downloads without altering unrelated applications.

For each `V` in `0.1.0-alpha.0` and `0.1.0-alpha.1`, the exact asset set is:

```text
AT.Image_<V>_macos_aarch64.atpkg
AT.Image_<V>_macos_x86_64.atpkg
AT.Image_<V>_windows_x86_64.atpkg
AT.Image_<V>_linux_aarch64.atpkg
AT.Image_<V>_linux_x86_64.atpkg
AT.Image_<V>_macos_aarch64.dmg
AT.Image_<V>_macos_x86_64.dmg
AT.Image_<V>_windows_x86_64.exe
AT.Image_<V>_linux_aarch64.deb
AT.Image_<V>_linux_x86_64.deb
```

## Lifecycle acceptance

Run the following with production Catalog packages on all five targets and both Linux session types where supported. Record application version, Host commit, installed package digest, process/window/shortcut/resource cleanup and data checks for each operation. Any additional remote mutation encountered requires separate authorization.

- [ ] Clean Host starts with only application management; Image is absent until the user chooses installation. No automatic install or business command/window/runtime is present in Host source, dist or native bundle.
- [ ] Install `0.1.0-alpha.0` through the production Catalog; verify permission consent, healthy activation, correct dynamic entry and exactly one service/data owner.
- [ ] Open/close the Image main page and switch tools; background capture/recording shortcuts and service state remain available without duplicate service processes.
- [ ] Disable Image with main/overlay/pin windows open and recording/uploads active; stop recovery, close windows, unregister shortcuts, revoke tokens/resources and cancel tracked work. No Host fallback appears.
- [ ] Re-enable Image; revalidate package hashes, start one background service and restore the application's desired shortcuts without stale resources or registrations.
- [ ] Uninstall Image with active work; verify service, windows, shortcuts, sessions and temporary-work cleanup. Confirm the selected retain/delete policy affects only the new application's owned data.
- [ ] Reinstall `0.1.0-alpha.0`; verify new/existing application-data behavior under the chosen uninstall policy and no legacy access.
- [ ] Update via the second Catalog publication to `0.1.0-alpha.1`; verify pending health check, atomic current/previous replacement, one owner, new service identity and revocation of old generations/resources/shortcuts.
- [ ] Force first-launch/health failure and verify rollback to the working previous version with stable error/correlation evidence, no orphan service or half-installed version, and no Host fallback.
- [ ] Exercise explicit supported rollback/recovery from `.1` to `.0`, then recover/update to `.1`; preserve application-owned settings/results according to its contract.
- [ ] Exercise service crash/reconnect, bounded recovery, explicit disconnect, Host restart and Host exit; recovery must stop after disable/uninstall/disconnect, and active recording interruption must finish with stable terminal state.
- [ ] Install/run both standalone versions and switch between standalone and plugin clients; verify single service ownership, approved package/runtime discovery and deterministic replacement/disconnect behavior.

## Processing, capture, recording and security

- [ ] Processing: compress, convert, EXIF read/strip, annotation export, preview and save; verify content signatures, decoded size limits, batch bounds, malformed/decompression-bomb rejection and no arbitrary path I/O.
- [ ] OCR: test `eng`, `chi_sim`, `chi_tra`, `jpn`, permitted combinations and overlay OCR using the actual packaged runtime; missing/corrupt runtime fails closed without PATH/environment/Host fallback.
- [ ] Capture: region/window/full-screen selection, monitor scale/geometry, annotation, save/copy, cancel and clipboard failure; overlays must not capture their controls and failures must preserve actionable state.
- [ ] Pin: multiple windows, image loading/copy/save, resize/drag bounds, eight-instance ceiling, ownership and cleanup; reject video metadata and cross-frame/resource access.
- [ ] Recording: region/window/full-screen, source capability gating, audio/microphone where supported, countdown, pause/resume, shortcut stop, preview seeking, save/discard and cache cleanup; unsupported sources/audio must be explicit.
- [ ] Recording interruption: source end, overlay destruction, service crash, disconnect, disable/uninstall/update, late completion and concurrent save/preview replacement; verify bounded chunks, sequencing, cancellation and persisted terminal state without stale result resurrection.
- [ ] Shortcut security: exact background identity, declared targets, bounded payload, invalid/duplicate/conflicting accelerator rejection and atomic rollback; real keypress works after page closure and all registrations disappear on lifecycle teardown.
- [ ] Resource security: opaque single-use selection grants, no public absolute paths, exact MIME/length/root containment, symlink/traversal rejection, GET/HEAD/single-Range/416 behavior, no-store/nosniff/CORP, frame/origin/app/generation isolation and revocation after close/disable/uninstall/update/rollback/service replacement.
- [ ] Auxiliary security: only signed entries/presentations, overlay exclusivity, bounded geometry/input regions, pin instance rules and denial of main/incompatible-frame controls; reject forged activations, unknown fields/events and cross-application calls.
- [ ] Permission/package security: exact five Image permissions, 34 method allowlist, four UI entries, three auxiliary declarations, protocol-1 background service, unique version/target metadata and exact signed payload; test tampered/re-signed source pins, missing/extra files, unsafe ZIP paths/links and foreign targets.
- [ ] Errors/logs are bounded and path-free; no captured content, private directories, token secrets, native executable paths or Publisher secrets leak to plugin UI or public error output.
- [ ] Seed sentinel legacy `capture-config.json`, `recording-config.json`, screenshots, pins and recording caches; monitor access and verify byte/metadata identity across all lifecycle operations. Neither Host nor AT.Image may discover, read, migrate, modify or delete them.
- [ ] Verify every missing/disabled/uninstalled/unavailable Image path, old `lastTool=image`, old CLI/command and shortcut path has no hidden Host fallback and no automatic installation; unavailable historical navigation returns to dashboard.

## Real target/session evidence and Host integration gate

- [ ] macOS arm64: both distributions/versions, real screen permission grant/deny, multi-monitor/scale, screenshot/pin/OCR/recording/audio, shortcuts, resource/security and lifecycle checks.
- [ ] macOS x64: the complete real-device matrix independently; arm64 results do not substitute.
- [ ] Windows x64: the complete real-device matrix, source/audio support, path rules, installer/update and process/window teardown.
- [ ] Linux x64 X11: complete capture/window enumeration/recording/clipboard/shortcut/lifecycle matrix with actual packaged runtime.
- [ ] Linux x64 Wayland: Portal/PipeWire permission grant/deny, supported source behavior, unavailable window enumeration/capabilities, layer-shell/input regions, GStreamer pipeline, system `--plugin-window` shortcut activation and cleanup.
- [ ] Linux arm64 X11: the complete native matrix with the arm64 package, runtime and native execution evidence.
- [ ] Linux arm64 Wayland: the complete Portal/PipeWire/layer-shell/system-shortcut matrix independently with arm64 native execution evidence.
- [ ] Re-run Host final retirement/package-content tests, full Vitest including actual AT.Image adapter integration, Catalog tests, production frontend build, locked Rust tests, scoped rustfmt and native bundle/content scans; document ignored tests, platform cfg gaps and signer/installer-size limits.
- [ ] Re-run AT.Image frontend/package/runtime verifier matrices, standalone/plugin builds, locked service/desktop Rust tests and native package verification for the approved immutable SDK/application commits; all five signed production installers/packages must have evidence.
- [ ] Confirm all unchecked gates now have reviewed production evidence, including repository protection, Publisher/SDK trust, two Releases/two Catalog publications, native behavior, lifecycle, legacy isolation and no fallback. Local success alone cannot authorize integration.
- [ ] Separate authorization required: push the final reviewed Host branch and create its PR only after the gates pass; separately authorize protected merge of `refactor/remove-all-builtins` into `main`. Any later Host release/tag/push is a further separate authorization.
