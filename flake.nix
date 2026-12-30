{
  description = "Private, offline voice transcription for macOS, Linux and Windows: press a key, speak, and the text lands at your cursor";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay.url = "github:oxalica/rust-overlay";
    rust-overlay.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { self, nixpkgs, flake-utils, rust-overlay, ... }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        overlays = [ (import rust-overlay) ];
        pkgs = import nixpkgs {
          inherit system overlays;
          config = {
            allowUnfree = true;  # Required for CUDA packages
            allowBroken = true;  # webkitgtk for Tauri on Linux
            cudaSupport = true;
          };
        };

        pkg = builtins.fromJSON (builtins.readFile ./package.json);
        # The kit crates are git dependencies of one repository, so one hash
        # covers them all; `scripts/update-kit-hash.sh` sets it from Cargo.lock.
        kitHash = "sha256-qPxjwEg7/f9WXEVS7XCkm93wzUHAaZqurPN4sMlIsJY=";

        # Rust toolchain with Tauri prerequisites
        rustToolchain = pkgs.rust-bin.stable.latest.default.override {
          extensions = [ "rust-src" "rust-analyzer" ];
          targets = pkgs.lib.optionals pkgs.stdenv.isLinux [ "x86_64-pc-windows-msvc" ];
        };

        # Windows import libraries for the Linux cross-build; no loader runs here.
        windowsVulkanSdk = pkgs.runCommand "thoth-windows-vulkan-sdk" {
          nativeBuildInputs = [ pkgs.llvmPackages.llvm ];
        } ''
          mkdir -p "$out/Lib"
          ln -s ${pkgs.vulkan-headers}/include "$out/include"
          echo EXPORTS > vulkan.def
          grep -hoE 'VKAPI_CALL vk[A-Za-z0-9_]+' ${pkgs.vulkan-headers}/include/vulkan/*.h \
            | cut -d ' ' -f 2 | sort -u >> vulkan.def
          test "$(wc -l < vulkan.def)" -gt 1
          llvm-dlltool -m i386:x86-64 -D vulkan-1.dll -d vulkan.def -l "$out/Lib/vulkan-1.lib"
          # whisper-rs-sys 0.15.0 selects this name from its Linux build host.
          cp "$out/Lib/vulkan-1.lib" "$out/Lib/vulkan.lib"
        '';

        # Build the package with this newer toolchain too — nixpkgs' default rustc
        # (from the pinned nixpkgs) is too old for some deps (e.g. libsqlite3-sys
        # uses the `cfg_select!` macro).
        rustPlatform = pkgs.makeRustPlatform {
          cargo = rustToolchain;
          rustc = rustToolchain;
        };

        # CUDA packages for whisper.cpp GPU acceleration
        cudaPackages = pkgs.cudaPackages_12;

        # CUDA-enabled sherpa-onnx prebuilt (k2-fsa release) for GPU Parakeet.
        # The `parakeet-cuda` cargo feature links sherpa-onnx as `shared`, and
        # SHERPA_ONNX_LIB_DIR points it here instead of downloading the CPU build.
        # This archive ships libsherpa-onnx-c-api.so + libonnxruntime.so with the
        # CUDA execution provider (libonnxruntime_providers_cuda.so). cuDNN/cudart
        # are supplied via LD_LIBRARY_PATH in the `cuda` dev shell below.
        # The version is the crate's, read from Cargo.lock: a library from another
        # release has a different C ABI and segfaults on model load. After a bump,
        # the hash below fails until it is updated to match.
        sherpaVersion = (pkgs.lib.findFirst (c: c.name == "sherpa-onnx-sys")
          (throw "sherpa-onnx-sys is not in Cargo.lock")
          (builtins.fromTOML (builtins.readFile ./src-tauri/Cargo.lock)).package).version;

        sherpaOnnxCuda = pkgs.stdenvNoCC.mkDerivation {
          pname = "sherpa-onnx-cuda";
          version = sherpaVersion;
          src = pkgs.fetchurl {
            # The version in the name makes a warm store refetch after a bump
            # instead of reusing the old archive under the old hash.
            name = "sherpa-onnx-cuda-${sherpaVersion}.tar.bz2";
            url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v${sherpaVersion}/sherpa-onnx-v${sherpaVersion}-cuda-12.x-cudnn-9.x-onnxruntime1.28.2-linux-x64-gpu.tar.bz2";
            hash = "sha256-Jme8CpmU1M8H0/ISv5aKW+9+SiqYmoDmidNFqd79HLE=";
          };
          dontConfigure = true;
          dontBuild = true;
          installPhase = "mkdir -p $out && cp -r lib $out/lib";
        };

        # The same libraries without CUDA, for the thoth-vulkan package.
        sherpaOnnxCpu = sherpaOnnxCuda.overrideAttrs {
          pname = "sherpa-onnx-cpu";
          src = pkgs.fetchurl {
            name = "sherpa-onnx-cpu-${sherpaVersion}.tar.bz2";
            url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v${sherpaVersion}/sherpa-onnx-v${sherpaVersion}-linux-x64-shared-lib.tar.bz2";
            hash = "sha256-qmwYHcAChbtWrQydfcznflNtROJl+Wy4faKcyHYaskI=";
          };
        };

        # Dev-shell packages (shared by both shells).
        commonPackages = with pkgs; [
          # Rust / Tauri
          rustToolchain
          cargo
          rustc
          rust-analyzer

          # Tauri dependencies (platform-specific)
          openssl
          pkg-config
        ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [
          # Linux-only Tauri dependencies
          webkitgtk_4_1
          libappindicator-gtk3
          librsvg
          alsa-lib
          # Windows NSIS cross-build and archive extraction.
          cargo-xwin
          llvmPackages.clang-unwrapped
          lld
          llvm
          nsis
          ninja
          unzip
          # whisper.cpp needs libclang for bindgen
          llvmPackages.libclang
          # X11 development libraries for x11rb (mouse tracking, display detection)
          libx11
          libxcursor
          libxrandr
          libxi
          # Vulkan for whisper.cpp GPU acceleration (AMD & NVIDIA)
          vulkan-loader
          vulkan-headers
          vulkan-tools
          # Shader compiler for Vulkan
          shaderc
          # GCC for the C/C++ build scripts (whisper.cpp, sherpa-onnx)
          gcc
        ] ++ pkgs.lib.optionals pkgs.stdenv.isDarwin [
          # macOS: applesoft libraries (via Xcode) are used automatically
          libiconv
          # libclang for bindgen (whisper.cpp)
          llvmPackages.libclang
          # Scoped `swift` shim (issue #93). FluidAudio's vendored build.rs runs a
          # bare `swift build`, which inherits the nixpkgs apple-sdk-14.4 setup-hook's
          # leaked SDKROOT/DEVELOPER_DIR (a Swift 5.10 SDK) — but /usr/bin/swift is
          # Xcode's swiftc 6.2.x, which rejects the 5.10 SDK ("no such module
          # 'SwiftShims'" / "SDK not supported by the compiler"). This shim, placed
          # ahead of /usr/bin on PATH, peels the leaked vars off only for the Swift
          # build and points it at the real Xcode toolchain, leaving the nix
          # cc-wrapper / rustc paths (which want the Nix SDK) untouched. The `unset`
          # before xcode-select and the explicit PATH prepend are both load-bearing.
          (pkgs.writeShellScriptBin "swift" ''
            if [ -d /Applications/Xcode.app ]; then
              unset SDKROOT DEVELOPER_DIR
              export DEVELOPER_DIR="$(/usr/bin/xcode-select -p 2>/dev/null || echo /Applications/Xcode.app/Contents/Developer)"
              export PATH="/usr/bin:/bin:$PATH"
              export MACOSX_DEPLOYMENT_TARGET=14.0
            fi
            exec /usr/bin/swift "$@"
          '')
        ] ++ [
          # Frontend
          nodejs_24
          pnpm_10 # unversioned pnpm moves major with nixpkgs

          # Build tools
          cmake
          jq
        ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [
          glib
          libsecret
          # Native Wayland keyboard simulation (alternative to X11-based enigo)
          wtype
        ];

        # whisper-rs-sys runs bindgen over ggml-vulkan.h. bindgen invokes libclang
        # directly, bypassing the nix cc-wrapper, so it cannot find the libc headers
        # (stdio.h) or clang's own builtin headers (stddef.h). bindgen then errors and
        # whisper-rs-sys SILENTLY falls back to its bundled no-Vulkan bindings, so the
        # ggml_backend_vk_* symbols go missing and whisper-rs fails to compile its
        # Vulkan module (issue #64). Feed bindgen the cc-wrapper's libc flags plus
        # clang's resource dir. A standard apt system finds these in /usr/include and
        # lib/clang, so CI does not need this.
        bindgenHook = pkgs.lib.optionalString pkgs.stdenv.isLinux ''

          export BINDGEN_EXTRA_CLANG_ARGS="$(< ${pkgs.stdenv.cc}/nix-support/libc-cflags) -idirafter ${pkgs.llvmPackages.libclang.lib}/lib/clang/${pkgs.lib.versions.major pkgs.llvmPackages.libclang.version}/include"
        '';

        # macOS (issue #93): the `swift` shim builds FluidAudio's objects against
        # the real Xcode runtime, but the FINAL Rust link still fails for two
        # reasons, both because the nix linker is pointed at the apple-sdk-14.4
        # (Swift 5.10) SDK via the leaked SDKROOT:
        #   1. `ld: library not found for -lswiftCore` — the 14.4 SDK has no Swift
        #      runtime stubs; add `-L <xcode-sdk>/usr/lib/swift`.
        #   2. `_OBJC_CLASS_$_MLState` / CoreML `MLModel.makeState()` undefined —
        #      FluidAudio's streaming ASR uses the stateful CoreML API, which is
        #      `API_AVAILABLE(macos 15.0)` and exists ONLY in the Xcode SDK's
        #      CoreML.framework (it is entirely absent from apple-sdk-14.4's
        #      CoreML.tbd); add a framework search path (`-L framework=<xcode-sdk>/
        #      System/Library/Frameworks`) so `framework=CoreML` resolves there. ld
        #      weak-imports the 15.0 symbols against the 14.0 deployment target,
        #      matching the runtime backend gate.
        # Both paths MUST be computed with the leaked apple-sdk vars unset —
        # otherwise `xcrun` resolves to the Nix 14.4 SDK (no swiftCore, no MLState)
        # instead of Xcode's. Done in the shellHook (not a static mkShell attr) so
        # `xcrun` runs at shell entry, and added to (not clobbering) RUSTFLAGS.
        #
        # The link itself runs on Xcode's own clang and ld: nix's ld cannot read
        # the Xcode SDK's .tbd stubs ("malformed file ... unknown architecture").
        # Nix rustc injects its own SDKROOT when invoking the linker, and that SDK
        # redirects iconv to the store, so the Xcode SDK's library search goes
        # first. Dev builds, tests and the release build (scripts/tauri-release.sh)
        # all link through this one hook.
        darwinSwiftLinkHook = pkgs.lib.optionalString pkgs.stdenv.isDarwin ''

          __thoth_xcode="$(env -u SDKROOT -u DEVELOPER_DIR /usr/bin/xcode-select -p 2>/dev/null)"
          __thoth_xcode_sdk="$(env -u SDKROOT -u DEVELOPER_DIR /usr/bin/xcrun --sdk macosx --show-sdk-path 2>/dev/null)"
          if [ -n "$__thoth_xcode_sdk" ] && [ -d "$__thoth_xcode_sdk/usr/lib/swift" ]; then
            export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=/usr/bin/cc
            export RUSTFLAGS="-L native=$__thoth_xcode_sdk/usr/lib ''${RUSTFLAGS:+$RUSTFLAGS }-L $__thoth_xcode_sdk/usr/lib/swift -L framework=$__thoth_xcode_sdk/System/Library/Frameworks -C link-arg=-fuse-ld=$__thoth_xcode/Toolchains/XcodeDefault.xctoolchain/usr/bin/ld"
          fi
          unset __thoth_xcode __thoth_xcode_sdk
        '';

        # CUDA toolkit for whisper.cpp / GPU Parakeet. Unfree, so no binary cache
        # serves it and a runner unpacks every redist archive; only the `cuda` shell
        # carries it, so the default shell (tests, CI) never fetches it.
        cudaToolchain = [
          cudaPackages.cudatoolkit
          cudaPackages.cuda_nvcc
          cudaPackages.cuda_cudart
          cudaPackages.cuda_cccl
          cudaPackages.libcublas
        ];

        # One dev-shell definition, optionally wired for GPU Parakeet (CUDA).
        mkThothShell = { gpuParakeet ? false }: pkgs.mkShell ({
          # Platform-specific library paths (Linux). With gpuParakeet, also expose
          # the CUDA sherpa-onnx libs + cuDNN so the CUDA execution provider loads.
          LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.isLinux
            (pkgs.lib.makeLibraryPath ([
              pkgs.libappindicator-gtk3
              pkgs.vulkan-loader
              pkgs.xz # The Tauri CLI's Linux binding loads liblzma.so.5.
            ] ++ pkgs.lib.optionals gpuParakeet [
              cudaPackages.cuda_cudart
              cudaPackages.cuda_cccl
              cudaPackages.libcublas
              sherpaOnnxCuda           # libsherpa-onnx-c-api.so + onnxruntime CUDA EP
              cudaPackages.cudnn       # libcudnn.so.9
              # The onnxruntime CUDA execution provider dlopen()s the full CUDA
              # math-library set; a single missing one makes it abort (no CPU
              # fallback), so provide all of them.
              cudaPackages.libcurand   # libcurand.so.10
              cudaPackages.libcufft    # libcufft.so.11
              cudaPackages.libcusparse # libcusparse.so.12
            ]) + ":/run/opengl-driver/lib");  # NVIDIA driver (libcuda.so)

          # Workaround for webkit2gtk Wayland issues (Linux only)
          # See: https://github.com/tauri-apps/tauri/issues/9460
          WEBKIT_DISABLE_COMPOSITING_MODE = pkgs.lib.optionalString pkgs.stdenv.isLinux "1";

          # libclang for whisper.cpp bindgen
          LIBCLANG_PATH = pkgs.lib.makeLibraryPath [ pkgs.llvmPackages.libclang ];

          # This SDK's headers are available to the pinned cargo-xwin.
          XWIN_SDK_VERSION = pkgs.lib.optionalString pkgs.stdenv.isLinux "10.0.22621";

          # Only the Windows release row promotes this to VULKAN_SDK.
          THOTH_WINDOWS_VULKAN_SDK = pkgs.lib.optionalString pkgs.stdenv.isLinux "${windowsVulkanSdk}";

          # CUDA environment variables for whisper.cpp
          CUDA_PATH = pkgs.lib.optionalString (gpuParakeet && pkgs.stdenv.isLinux) "${cudaPackages.cudatoolkit}";
          CUDA_HOME = pkgs.lib.optionalString (gpuParakeet && pkgs.stdenv.isLinux) "${cudaPackages.cudatoolkit}";

          # Linker search path for CUDA driver (libcuda.so)
          RUSTFLAGS = pkgs.lib.optionalString pkgs.stdenv.isLinux "-L /run/opengl-driver/lib";

          packages = commonPackages
            ++ pkgs.lib.optionals (gpuParakeet && pkgs.stdenv.isLinux) (cudaToolchain ++ [ cudaPackages.cudnn ]);

          shellHook = ''
            echo "𓅝 Thoth Development Environment${pkgs.lib.optionalString gpuParakeet " (GPU Parakeet / CUDA)"}"
            echo "================================"
            echo "  Rust: $(rustc --version)"
            echo "  Node: $(node --version)"
            echo "  pnpm: $(pnpm --version)"
            echo ""
          '' + (if gpuParakeet then ''
            echo "GPU Parakeet (NVIDIA CUDA) is wired up. Build/run with:"
            echo "  pnpm tauri dev --no-default-features --features parakeet-cuda,vulkan"
            echo "  pnpm tauri build --no-default-features --features parakeet-cuda,vulkan"
            echo ""
            echo "Then transcribe and watch 'nvidia-smi' to confirm the GPU engages."
            echo "Logs show 'Attempting CUDA provider...' / 'CUDA provider initialised'."
          '' else ''
            echo "Commands:"
            echo "  pnpm install        - Install dependencies"
            echo "  pnpm tauri dev      - Start development build"
            echo "  cargo test          - Run Rust tests (from src-tauri/)"
            echo ""
            echo "GPU Acceleration (Linux):"
            echo "  --features vulkan   - Cross-platform (Whisper)"
            echo "  nix develop .#cuda  - NVIDIA CUDA (Whisper --features cuda, GPU Parakeet)"
          '') + bindgenHook + darwinSwiftLinkHook + pkgs.lib.optionalString pkgs.stdenv.isLinux ''

            # Without the GSettings schemas GTK reports a font DPI of -1 and
            # WebKit lays every window out at -96x.
            export XDG_DATA_DIRS="$GSETTINGS_SCHEMAS_PATH''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
          '';
        } // pkgs.lib.optionalAttrs gpuParakeet {
          # Make sherpa-onnx-sys link the CUDA libs instead of downloading CPU ones.
          SHERPA_ONNX_LIB_DIR = "${sherpaOnnxCuda}/lib";
        });

        # Runtime libraries the wrapped binary loads (CUDA EP + Vulkan + tray).
        runtimeLibs = cuda: [
          pkgs.libappindicator-gtk3
          pkgs.vulkan-loader
          (if cuda then sherpaOnnxCuda else sherpaOnnxCpu)
        ] ++ pkgs.lib.optionals cuda [
          cudaPackages.cudnn
          cudaPackages.libcurand
          cudaPackages.libcufft
          cudaPackages.libcusparse
          cudaPackages.cuda_cudart
          cudaPackages.libcublas
        ];

        # ---------------------------------------------------------------------
        # Installable, importable package:
        #   inputs.thoth.packages.${system}.default
        #
        # Builds GPU Parakeet (CUDA, via the prebuilt sherpa-onnx pinned above)
        # plus Whisper (Vulkan). The binary is wrapped with the Wayland runtime
        # tools (wl-clipboard, wtype) and the CUDA/Vulkan libraries it dlopen()s.
        # `hyprctl` is taken from the user's PATH (present on any Hyprland system).
        #
        # thoth-vulkan is the same without CUDA, for AMD and Intel GPUs: Whisper
        # on Vulkan, Parakeet on the CPU, and no NVIDIA libraries downloaded.
        #
        # Refresh the two hashes whenever Cargo.lock / pnpm-lock.yaml change:
        # set both to lib.fakeHash, run `nix build`, paste the reported pnpmDeps
        # hash, run again, paste the cargoHash, run once more to compile.
        # ---------------------------------------------------------------------
        mkThoth = { cuda }:
        let sherpaOnnx = if cuda then sherpaOnnxCuda else sherpaOnnxCpu;
        in rustPlatform.buildRustPackage (finalAttrs: {
          pname = "thoth";
          # package.json is the one source: scripts/bump-version.sh.
          inherit (pkg) version;
          src = ./.;

          cargoRoot = "src-tauri";
          buildAndTestSubdir = "src-tauri";
          # crates.io rate-limits the bulk vendor fetch (random 403s), so use
          # cargoLock instead of cargoHash: each crate becomes its own fetchurl
          # derivation — cached individually and retried by nix — so a throttled
          # `nix build --max-jobs 2` makes steady progress through the limit.
          # Registry checksums come from Cargo.lock; only the git dep needs a hash.
          cargoLock = {
            lockFile = ./src-tauri/Cargo.lock;
            outputHashes = {
              "fluidaudio-rs-0.10.0" = "sha256-z7c8tibtfevefrYAwh3hJM/sr/OWnbSrxjDS4Tda8+k=";
            } // builtins.listToAttrs (map
              (c: { name = "${c.name}-${c.version}"; value = kitHash; })
              (builtins.filter
                (c: pkgs.lib.hasPrefix "git+https://github.com/radar-hooves/app-factory" (c.source or ""))
                (builtins.fromTOML (builtins.readFile ./src-tauri/Cargo.lock)).package));
          };

          # Parakeet (sherpa-onnx via SHERPA_ONNX_LIB_DIR, CUDA or CPU) + Whisper
          # (Vulkan). No default features (drops fluidaudio, a macOS-only git dep).
          buildNoDefaultFeatures = true;
          buildFeatures = [ (if cuda then "parakeet-cuda" else "parakeet") "vulkan" ];

          pnpmDeps = pkgs.fetchPnpmDeps {
            inherit (finalAttrs) pname version src;
            pnpm = pkgs.pnpm_10;
            fetcherVersion = 3;
            hash = "sha256-SjnsqLYcuDyeVAi1nBCl3jLUYRzeZQgTK7cr/0yZg0A=";
          };

          nativeBuildInputs = with pkgs; [
            cargo-tauri.hook
            nodejs
            pnpmConfigHook
            pnpm_10
            pkg-config
            cmake
            git
            llvmPackages.libclang
            shaderc # glslc — compiles whisper.cpp's Vulkan shaders
            wrapGAppsHook4
            makeWrapper
          ];

          buildInputs = with pkgs; [
            openssl
            webkitgtk_4_1
            glib
            glib-networking
            libsecret
            libappindicator-gtk3
            alsa-lib
            librsvg
            libx11
            libxcursor
            libxrandr
            libxi
            vulkan-loader
            vulkan-headers
            shaderc
            sherpaOnnx # Parakeet C API, linked via SHERPA_ONNX_LIB_DIR
            # WebKitGTK plays recordings through GStreamer; wrapGAppsHook4 puts
            # these on the plugin path.
            gst_all_1.gstreamer
            gst_all_1.gst-plugins-base
            gst_all_1.gst-plugins-good
          ];

          env = {
            LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
            WEBKIT_DISABLE_COMPOSITING_MODE = "1";
            SHERPA_ONNX_LIB_DIR = "${sherpaOnnx}/lib";
          };

          # whisper-rs-sys bindgen needs the cc-wrapper libc flags + clang headers
          # (issue #64); `$(< … )` must run at build time, so it lives here.
          preConfigure = bindgenHook;

          # The macOS signing runner and bundle check are for Darwin releases; on
          # Linux the relative runner path does not resolve inside the sandbox.
          tauriBuildFlags = [
            "--runner"
            "cargo"
            "--config"
            ''{"build":{"beforeBundleCommand":""}}''
          ];

          postFixup = ''
            wrapProgram $out/bin/thoth \
              --prefix PATH : ${pkgs.lib.makeBinPath [
                pkgs.wl-clipboard      # wl-copy / wl-paste
                pkgs.wtype             # Wayland keyboard simulation
                pkgs.glib.bin          # gsettings (theme detection)
                pkgs.libcanberra-gtk3  # canberra-gtk-play (sound feedback)
              ]} \
              --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath (runtimeLibs cuda)}:/run/opengl-driver/lib \
              --set WEBKIT_DISABLE_COMPOSITING_MODE 1
          '';

          doCheck = false; # tests need audio hardware

          meta = with pkgs.lib; {
            inherit (pkg) description;
            homepage = "https://github.com/radar-hooves/thoth";
            license = licenses.mit;
            platforms = [ "x86_64-linux" ];
            mainProgram = "thoth";
          };
        });

      in {
        # `nix build` / `inputs.thoth.packages.${system}.default`
        packages.default = mkThoth { cuda = true; };
        packages.thoth = mkThoth { cuda = true; };
        packages.thoth-vulkan = mkThoth { cuda = false; };

        devShells.default = mkThothShell { };
        devShells.cuda = mkThothShell { gpuParakeet = true; };

        # Windows release row. nix re-derives CMAKE_LIBRARY_PATH on entry, so the
        # cross-build environment is set here, inside the shell, never by the caller.
        devShells.windows = self.devShells.${system}.default.overrideAttrs (old: {
          shellHook = old.shellHook + pkgs.lib.optionalString pkgs.stdenv.isLinux ''

            export VULKAN_SDK="$THOTH_WINDOWS_VULKAN_SDK"
            export CMAKE_LIBRARY_PATH="$THOTH_WINDOWS_VULKAN_SDK/Lib''${CMAKE_LIBRARY_PATH:+:$CMAKE_LIBRARY_PATH}"
            export CMAKE_POLICY_DEFAULT_CMP0091=NEW
            export CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded
          '';
        });

        # Module instantiation checks (issue #117).
        #
        # The modules below are the only outputs nothing else exercises: a
        # package break shows up in `nix build`, but a module that stopped
        # instantiating — a renamed package attribute, an option type that no
        # longer accepts its default — is invisible until a NixOS user tries
        # to rebuild. These make `nix flake check` catch that, which the Nix
        # workflow runs on every PR (.github/workflows/nix-check.yaml).
        #
        # Evaluation IS the assertion here, so these stay cheap and are still
        # meaningful under `nix flake check --no-build`.
        checks = nixpkgs.lib.optionalAttrs (system == "x86_64-linux") {
          # package.json's packageManager pin and the pnpm this flake supplies
          # are two copies of one version, and nothing used to assert they
          # agreed (the "Single source of truth" rule in .claude/CLAUDE.md).
          #
          # They must agree because they are used in the same build: CI's
          # pnpm/action-setup reads packageManager to pick a pnpm, while
          # fetchPnpmDeps and the dev shell use the nixpkgs one. A mismatch
          # means the lockfile is resolved by one pnpm and consumed by
          # another, and the pnpmDeps hash is computed against a store layout
          # the other may not reproduce.
          #
          # This is why the pnpm bump in #123 was held back rather than
          # applied to package.json alone: nixpkgs is the constraint, so the
          # two must move together. This check makes that non-optional — the
          # next attempt to bump one side fails here with both versions named,
          # instead of drifting quietly the way the app version, the shortcut
          # defaults, and the desktop-file-utils list each did.
          pnpm-version-matches =
            let
              declared =
                (builtins.fromJSON (builtins.readFile ./package.json)).packageManager;
              expected = "pnpm@${pkgs.pnpm_10.version}";
            in
            if declared != expected then
              throw ''
                pnpm version drift between package.json and nixpkgs.

                  package.json packageManager : ${declared}
                  nixpkgs pnpm                : ${expected}

                These must match. To change the pnpm version, move BOTH:
                update the packageManager field and bump the nixpkgs input to
                one carrying that pnpm (check with
                `nix eval --raw nixpkgs#pnpm_10.version`). Bumping package.json
                alone leaves the Nix build resolving the lockfile with a
                different pnpm than CI does.
              ''
            else
              pkgs.runCommand "thoth-pnpm-version-check" { } "touch $out";

          # Full NixOS evaluation. Proves the module imports, that
          # `programs.thoth.enable` wires the package default through
          # `self.packages`, and that the package lands in systemPackages.
          nixos-module =
            let
              sys = nixpkgs.lib.nixosSystem {
                inherit system;
                modules = [
                  self.nixosModules.default
                  {
                    programs.thoth.enable = true;
                    # Minimum a NixOS evaluation needs to be complete.
                    boot.loader.grub.devices = [ "/dev/sda" ];
                    fileSystems."/" = { device = "/dev/sda1"; fsType = "ext4"; };
                    system.stateVersion = "25.05";
                  }
                ];
              };
              hasThoth = builtins.any
                (p: (p.pname or "") == "thoth")
                sys.config.environment.systemPackages;
            in
            assert hasThoth;
            pkgs.runCommand "thoth-nixos-module-check" { } "touch $out";

          # The home-manager module, evaluated against stub option
          # declarations rather than real home-manager.
          #
          # Deliberate: taking home-manager as a flake input would drag it
          # into the lock of every downstream consumer of `inputs.thoth`,
          # purely for a test. The stubs cover what actually rots here — the
          # module's own option declarations, the package wiring, and the
          # generated systemd unit. They do NOT verify compatibility with
          # home-manager's real option types; that is the gap this trades
          # for not inflating consumers' dependency graphs.
          home-manager-module =
            let
              evaluated = nixpkgs.lib.evalModules {
                modules = [
                  self.homeManagerModules.default
                  {
                    # Stand-ins for the home-manager options the module sets.
                    options = {
                      home.packages = nixpkgs.lib.mkOption {
                        type = nixpkgs.lib.types.listOf nixpkgs.lib.types.package;
                        default = [ ];
                      };
                      systemd.user.services = nixpkgs.lib.mkOption {
                        type = nixpkgs.lib.types.attrsOf (nixpkgs.lib.types.attrsOf nixpkgs.lib.types.anything);
                        default = { };
                      };
                    };
                  }
                  { _module.args.pkgs = pkgs; }
                  { services.thoth.enable = true; }
                ];
              };
              unit = evaluated.config.systemd.user.services.thoth;
              # The module assigns ExecStart as a plain string; real
              # home-manager coerces it to a list, the stubs above do not.
              # Accept either so this does not depend on that coercion.
              execStart =
                if builtins.isList unit.Service.ExecStart
                then builtins.head unit.Service.ExecStart
                else unit.Service.ExecStart;
              startsThoth = nixpkgs.lib.hasSuffix "/bin/thoth" execStart;
              autostarts = builtins.elem "graphical-session.target" unit.Install.WantedBy;
            in
            assert startsThoth;
            assert autostarts;
            pkgs.runCommand "thoth-home-manager-module-check" { } "touch $out";
        };
      })
    // {
      # NixOS and home-manager modules (issue #117). Defined outside
      # eachDefaultSystem: they are system-agnostic, and the package default
      # is wired lazily via `self.packages` when a user's configuration
      # evaluates, so `inputs.thoth.nixosModules.default` gives a working
      # declarative install out of the box.
      nixosModules.default = {
        lib,
        pkgs,
        ...
      }: {
        imports = [ ./nix/module.nix ];
        programs.thoth.package =
          lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.thoth;
      };

      homeManagerModules.default = {
        lib,
        pkgs,
        ...
      }: {
        imports = [ ./nix/hm-module.nix ];
        services.thoth.package =
          lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.thoth;
      };

      # macOS home-manager module. Thoth does not yet build for darwin through
      # this flake (the package is meta.platforms x86_64-linux only), so there
      # is no package default to wire — darwin users must set
      # `services.thoth.package` to a darwin-capable build themselves.
      homeManagerModules.darwin = {
        ...
      }: {
        imports = [ ./nix/hm-module-darwin.nix ];
      };
    };
}
