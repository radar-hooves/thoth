fn main() {
    // whisper-rs Metal code uses @available() checks that require the Clang runtime
    // (___isPlatformVersionAtLeast). When sherpa-rs is excluded (no parakeet feature),
    // this runtime isn't linked transitively, so we must link it explicitly.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        if let Ok(output) = std::process::Command::new("clang")
            .arg("--print-runtime-dir")
            .output()
        {
            let runtime_dir = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !runtime_dir.is_empty() {
                println!("cargo:rustc-link-search={runtime_dir}");
                println!("cargo:rustc-link-lib=dylib=clang_rt.osx");
            }
        }

        // FluidAudio links Swift runtime (swiftCore) dynamically. On deployment targets
        // < macOS 15.0, libswift_Concurrency.dylib resolves via @rpath, so the binary
        // needs rpath entries pointing to Swift runtime library directories.
        #[cfg(feature = "fluidaudio")]
        {
            // Supported macOS versions ship Swift; never search the build host's Xcode.
            println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
        }
    }

    // The shared Sherpa-ONNX libraries are copied beside the binary; a dependency's
    // build script cannot set our rpath, so running the binary directly needs this.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && std::env::var_os("CARGO_FEATURE_PARAKEET").is_some()
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }

    tauri_build::build();
}
