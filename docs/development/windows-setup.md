# Windows x64

The Windows release uses Whisper with Vulkan and CPU fallback, plus Sherpa-ONNX
Parakeet on CPU. It installs for the current user through NSIS without elevation.
GPU acceleration needs a Vulkan 1.2 capable driver. Both engines can transcribe
on the CPU offline once their model is downloaded.

## Build and package

The [release workflow](../../.github/workflows/release.yaml) cross-builds the
x64 NSIS installer on Atlas in Thoth's Nix dev shell. The Windows row selects
`parakeet,vulkan` through `src-tauri/windows-release.conf.json` and disables the
default features. It stages the Vulkan import library and its Linux-host link
alias from the flake, then creates the `PathCch.lib` case alias in a job-local
directory.

The row runs in the flake's `windows` dev shell, which sets `VULKAN_SDK`, prefixes
`CMAKE_LIBRARY_PATH` with the Vulkan import library directory (nix re-derives it on
entry, so a caller cannot). It selects CMake's `MultiThreaded` runtime to match
Sherpa's static `/MT` archive. `SOURCE_DATE_EPOCH` selects GGML's portable CPU baseline and makes
its build timestamp reproducible.

`scripts/fetch-windows-vulkan-runtime.sh` verifies LunarG's pinned x64 runtime
archive and stages `vulkan-1.dll` and `VulkanRT-License.txt`. NSIS installs both
beside `thoth.exe`.

The app-local loader avoids a machine-wide Vulkan runtime installation and its
elevation requirement. Khronos
[discourages app-local loaders](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderApplicationInterface.md#bundling-the-loader-with-an-application)
because they can lag driver changes. Refresh the loader with the release SDK.

## Native dependencies and fallback

The pinned `whisper-rs-sys` 0.15.0 links Vulkan eagerly on Windows. Without
`vulkan-1.dll`, Windows fails before application code or CPU fallback runs.
Shipping the loader is therefore required even on CPU-only machines.

With the loader available but no usable driver, GGML's `ggml_backend_vk_reg`
catches Vulkan initialization errors and omits that backend. Whisper then
initializes its built-in CPU backend. Thoth also retains its existing CPU retry
when model initialization fails. GPU reporting reads the same exception-safe
registry.

Plain `parakeet` selects `sherpa-onnx-sys` 2.0.1's
`win-x64-static-MT-Release-lib` archive, including static ONNX Runtime. In the
release build, inspect the imports of `thoth.exe` and `vulkan-1.dll` before
bundling. The app-local loader and Windows 11 system libraries, including the
Universal CRT, cover the imports in the verified cross-build.

## Windows acceptance

Before release, install and launch the NSIS artifact as a standard user, then run
both a downloaded Whisper model and a Parakeet model. Repeat Whisper on a host
without a Vulkan driver and on one with a supported GPU. Confirm CPU fallback on
the first host, GPU use on the second, and that the installed loader sits beside
the executable.
