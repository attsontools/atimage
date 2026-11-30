# Packaging AT.Image

Use Node 22, the pinned pnpm version, and native runners for the five targets in runtime-manifest.json. The manifest pins Tesseract 5.5.3, the vcpkg baseline, all four language model hashes, the Linux GStreamer ABI, and the exact runtime file and notice sets. Runtime output is generated under runtimes/<target>; binaries, build sources, and artifacts stay ignored.

Prepare the native prefix from vcpkg commit 67972e92edd181d433927b42d8ab4bfa52ac164a using the root vcpkg.json and the target's static triplet. The Tesseract executable must link third-party dependencies statically. Runtime preparation rejects third-party dynamic dependencies and never searches PATH for Tesseract. Obtain the four tessdata_fast models and LICENSE from commit 65727574dfcd264acbb0c3e07860e4e9e9b22185. Their hashes are checked even when supplied locally.

Set these explicit input locations:

- ATIMAGE_RELEASE_TARGET: a target triple from runtime-manifest.json.
- ATIMAGE_TESSERACT_PATH: the prefix's tools/tesseract/tesseract (tesseract.exe on Windows).
- ATIMAGE_NATIVE_RUNTIME_PREFIX: the target's vcpkg installed prefix.
- ATIMAGE_TESSDATA_DIR: the directory containing the four pinned models and LICENSE.
- ATIMAGE_GST_INSPECT_PATH: Linux only, the explicit gst-inspect-1.0 from GStreamer 1.24.x. Install the Ubuntu 24.04 GStreamer base/good packages, libvpx9, and patchelf. Only the six allowlisted plugins and libvpx.so.9 are staged; the GStreamer core remains an operating-system dependency.

Run:

```sh
pnpm install --frozen-lockfile
pnpm build:runtime
pnpm stage:service --release
pnpm build:plugin
pnpm package:plugin
pnpm tauri:build --target "$ATIMAGE_RELEASE_TARGET"
```

Production packaging requires ATIMAGE_PUBLISHER_KEY_ID=attson-image-2026-01, ATIMAGE_PUBLISHER_PRIVATE_KEY as an Ed25519 PKCS8 PEM, and ATIMAGE_PUBLISHER_PUBLIC_KEY as the raw 32-byte Ed25519 public key in base64. Pass secrets through the release environment. Production verification requires the public identity explicitly and never defaults to a test key.

Local smoke packaging uses `pnpm package:plugin --test-signing`. The RFC 8032 fixture key has the distinct ID attson-image-test. It is public test material and is rejected as production key material even when relabeled with the production key ID. Local package checks must pass `--test-signing` explicitly:

```sh
pnpm verify:release versions v0.1.0-alpha.0
pnpm verify:release package artifacts/AT.Image_0.1.0-alpha.0_macos_aarch64.atpkg 0.1.0-alpha.0 --test-signing
```

The ZIP verifier reads the central and local directories before decompression, rejects unsafe paths, links, duplicates (including case collisions), hidden payloads, encryption, unsupported ZIP features, and excessive file/package sizes. Every payload is a signed manifest entry. The four HTML pages are fixed; generated UI assets are restricted to web asset extensions. Extra executable/library payloads fail verification.

Service staging and package verification require exactly one embedded metadata record binding com.attson.image, atimage-service, the full Cargo package version, and the Rust target triple. Rebuild the service after a version change. Model and tessdata license payload digests must equal their pinned source digests even when the runtime descriptor and package signature are regenerated.

The service loads OCR only from the complete runtime descriptor beside the installed package or within the standalone bundle's resources. Linux DEB resources reside in /usr/lib/AT.Image/runtime beside the /usr/bin installation prefix; libvpx SONAME source symlinks are resolved and validated before staging regular library bytes. Missing or invalid runtime descriptors leave OCR unavailable. There is no environment, PATH, or legacy application runtime discovery. Linux configures GStreamer from that validated runtime before initializing recording.

Each release directory must contain exactly ten nonempty regular files: five .atpkg packages, two DMGs, two DEBs, and one Windows installer. Run `pnpm verify:release assets <directory> <version>` with the production public identity before publication. Version checks cover package.json, src-tauri/tauri.conf.json, Cargo.toml, and src-tauri/Cargo.toml. Platform smoke tests, signing/notarization, Catalog publication, and installation lifecycle qualification remain separate release requirements.

The tag workflow in `.github/workflows/release.yml` tests first, then builds on native macOS arm64/x64, Ubuntu 24.04 arm64/x64, and Windows x64 runners. It syncs all four project versions and their Cargo lockfile entries from the v-prefixed tag. Each runner caches only the target's pinned build inputs, rebuilds or reuses the static vcpkg prefix, prepares the exact runtime, and runs four-language OCR before staging the service and building both distributions. Linux also runs a real appsrc-to-WebM GStreamer pipeline using only the staged plugins and libvpx. `scripts/verify-release.mjs stage <directory> <version> <target>` selects exactly one installer from that target's bundle directory and stages it with the signed package under the canonical asset names. The publication job merges the five artifacts and verifies the complete ten-file set before creating the release.

The current SDK file dependency requires a sibling checkout at `attool-plugin-sdk/.worktrees/image-platform-permissions`. CI checks out and builds the immutable SDK revision `28ce036d0bc6a784222dd30134149d4f9cc1b14e` at that path. That revision must be published to `attsontools/attool-plugin-sdk` before CI can run; the workflow has no revision fallback. Production distribution signing/notarization and the three Image Publisher secrets must be configured separately. Catalog state is not changed by this workflow.
