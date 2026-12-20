#!/bin/sh
# Cross-compile the Windows .exe on a Mac (or Linux). Needs: brew install llvm ninja; cargo install cargo-xwin;
# rustup target add x86_64-pc-windows-msvc
set -e
cd "$(dirname "$0")/.."
export PATH="/opt/homebrew/opt/llvm/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
# Portable CPU build: any x86-64 CPU with AVX2 (Intel 2013+, AMD 2015+), not just the build machine's.
export GGML_NATIVE=OFF GGML_AVX=ON GGML_AVX2=ON GGML_FMA=ON GGML_F16C=ON
# Static C/C++ runtime so the .exe runs without the Visual C++ Redistributable.
export CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded CMAKE_POLICY_DEFAULT_CMP0091=NEW
export CMAKE_C_FLAGS_RELEASE="/MT /O2 /Ob2 /DNDEBUG" CMAKE_CXX_FLAGS_RELEASE="/MT /O2 /Ob2 /DNDEBUG"
# target-cpu=haswell: the same AVX2/FMA baseline for the Rust code. The translator (candle) picks its fast
# AVX2 maths at build time, not at run time; without this it runs generic code, several times slower.
export RUSTFLAGS="-C target-feature=+crt-static -C target-cpu=haswell"
cargo xwin build --release --target x86_64-pc-windows-msvc
mkdir -p dist
cp target/x86_64-pc-windows-msvc/release/hushtype.exe dist/hushtype.exe
echo "Built dist/hushtype.exe"
