# AT.Image third-party notices

AT.Image packages the following runtime components. Each target uses the same pinned static Tesseract build and four language models. Component copyright and full license texts are included in the signed runtime/notices directory. These licenses apply to their components independently of the application license.

| Component | Pinned source | License |
|---|---|---|
| Tesseract | 5.5.3 | Apache-2.0 |
| tessdata_fast: eng, chi_sim, chi_tra, jpn | 65727574dfcd264acbb0c3e07860e4e9e9b22185 | Apache-2.0 |
| Leptonica | vcpkg baseline 67972e92edd181d433927b42d8ab4bfa52ac164a | BSD-2-Clause |
| curl | same vcpkg baseline | curl, ISC, BSD-3-Clause |
| libarchive | same vcpkg baseline | BSD and component notices |
| BLAKE2 implementation bundled in libarchive | same vcpkg baseline | CC0-1.0, OpenSSL, or Apache-2.0; retained in libarchive-copyright |
| libjpeg-turbo | same vcpkg baseline | IJG, BSD-3-Clause, Zlib |
| libpng | same vcpkg baseline | libpng-2.0 |
| TIFF | same vcpkg baseline | libtiff |
| zlib | same vcpkg baseline | Zlib |
| libwebp | same vcpkg baseline | BSD-3-Clause |
| giflib | same vcpkg baseline | MIT |
| OpenJPEG | same vcpkg baseline | BSD-2-Clause |
| bzip2 | same vcpkg baseline | bzip2-1.0.6 |
| liblzma / XZ | same vcpkg baseline | 0BSD and component notices |
| libspng | same vcpkg baseline | BSD-2-Clause |
| LZ4 | same vcpkg baseline | BSD-2-Clause |
| OpenSSL | same vcpkg baseline | Apache-2.0 |
| Zstandard | same vcpkg baseline | BSD-3-Clause and GPL-2.0 alternative |
| Mbed TLS | same vcpkg baseline, macOS only | Apache-2.0 |
| libxml2 | same vcpkg baseline, macOS and Linux | MIT |
| GStreamer plugins: app, coreelements, matroska, videoconvertscale, videocrop, vpx | 1.24.x ABI 1.0, Linux only | LGPL-2.1-or-later and component notices |
| libvpx.so.9 | Ubuntu 24.04 libvpx9, Linux only | BSD-3-Clause and component notices |

Tesseract's third-party native dependencies are linked statically. The signed notices/licenses/*-copyright entries retain each pinned vcpkg package's complete upstream notices. Build-only vcpkg helper ports are not distributed. No unrelated runtime tools are included.

Linux uses the operating system's GStreamer core ABI 1.0 and standard system C/C++ libraries; only the six required encoding plugins and their libvpx dependency are included. Plugin RPATH resolves the bundled libvpx beside those plugins. The included Linux copyright files cover the plugins and libvpx.

Sources: https://github.com/tesseract-ocr/tesseract ; https://github.com/tesseract-ocr/tessdata_fast ; https://github.com/microsoft/vcpkg/tree/67972e92edd181d433927b42d8ab4bfa52ac164a ; https://gitlab.freedesktop.org/gstreamer/gstreamer ; https://chromium.googlesource.com/webm/libvpx

The Native Service and UI also include the locked Rust and JavaScript dependencies declared in Cargo.lock, src-tauri/Cargo.lock, and pnpm-lock.yaml. Their upstream licenses remain applicable. The application does not bundle fonts.
