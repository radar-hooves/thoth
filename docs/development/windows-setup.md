# Windows x64

The Windows release uses Whisper with Vulkan and CPU fallback, plus Sherpa-ONNX
Parakeet on CPU. It installs for the current user through NSIS without elevation.
GPU acceleration needs a Vulkan 1.2 capable driver. Both engines can transcribe
on the CPU offline once their model is downloaded.

## Build and package

Use an x64 MSVC Rust toolchain, Node/pnpm, CMake, LLVM/libclang, and the Vulkan SDK
(`VULKAN_SDK` set). After applying the factory's Windows stamp, pass Thoth's
resource and feature config to the Windows release row. It selects
`parakeet,vulkan`. Set these variables in the Windows row and disable the default
features when invoking Tauri.

```powershell
$env:CMAKE_POLICY_DEFAULT_CMP0091 = 'NEW'
$env:CMAKE_MSVC_RUNTIME_LIBRARY = 'MultiThreaded'
$env:SOURCE_DATE_EPOCH = git log -1 --format=%ct
pnpm tauri build --target x86_64-pc-windows-msvc --bundles nsis --config src-tauri/windows-release.conf.json -- --no-default-features
```

The CMake settings match Whisper's MSVC runtime to Sherpa's static `/MT`
archive. `SOURCE_DATE_EPOCH` makes GGML build for a portable CPU baseline as
well as making its build timestamp reproducible.

Before bundling, the release pipeline must stage these x64 runtime files:

| Source under `src-tauri/windows-runtime/` | Installed beside `thoth.exe` |
| --- | --- |
| `vulkan-1.dll` | `vulkan-1.dll` |
| `Vulkan-Loader-LICENSE.txt` | `Vulkan-Loader-LICENSE.txt` |

Use the [Khronos Vulkan Loader](https://github.com/KhronosGroup/Vulkan-Loader)
from the pinned Vulkan SDK/runtime distribution, with its corresponding
[license](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/LICENSE.txt)
and any accompanying notices. The loader is Apache-2.0 with more permissive
exceptions. Stage it at build time. Thoth's release config requires both files.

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
native release, inspect the imports of `thoth.exe` and `vulkan-1.dll` before
bundling. The app-local loader and Windows 11 system libraries, including the
Universal CRT, cover the imports in the verified cross-build.

## Windows acceptance

Before release, install and launch the NSIS artifact as a standard user, then run
both a downloaded Whisper model and a Parakeet model. Repeat Whisper on a host
without a Vulkan driver and on one with a supported GPU. Confirm CPU fallback on
the first host, GPU use on the second, and that the installed loader sits beside
the executable.
