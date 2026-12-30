# WizTree Android

Ultra-lightweight (~406 KB) pure-Rust **NativeActivity** disk-usage analyzer for Android (no Java/Kotlin DEX, software-rendered dark utility UI).

## Features (v0.3.4)
- **Thermal Heatmap Treemap**: 5-stop logarithmic heatmap (`#4EA8DE` cool blue → `#E85D5A` hot red) highlighting the biggest space hogs instantly.
- **Google Maps-Style Zoom & Pan**: 2-finger pinch zoom (`1x–12x`), 1-finger pan, and floating `+` / `-` / reset controls.
- **File Browser (List) Mode with Multi-Select & Smooth Fling Scroll**: ZArchiver-inspired sorted largest-first file browser toggled from the header, with thermal heat strip, folder/extension badge, item metadata, proportion bar, smooth 60fps fling inertia scrolling, and **multi-select for both files & folders** (`TO TRASH`, `ALL`/`NONE`, `CANCEL`).
- **Instant In-Memory Delete & Non-Blocking Safety Net (Trash)**: Deleting files/folders runs on a background thread with live progress and immediately prunes the in-memory tree (updating ancestor folder sizes, heatmap, and layout in-place with **no full storage rescan**). All state access across render, input, lifecycle, and worker threads is `Mutex`-synchronized.
- **Pure Rust, Zero DEX**: Single `libwiztree.so` (`aarch64-linux-android`) built on-device in Termux.

## Project Structure
```text
wiztree-android/
├── app/
│   ├── Cargo.toml
│   ├── res/              # Adaptive launcher icons & resources
│   └── src/
│       ├── lib.rs        # NativeActivity, scanner, treemap, list & renderer
│       ├── trash.rs      # Safety Net / Trash storage & restore logic
│       ├── font.rs       # 5x7 u64 bitmap font table
│       └── AndroidManifest.xml
├── docs/DESIGN.md        # UI & interaction design spec
├── tools/
│   ├── genfont5x7.py     # Bitmap font generator
│   └── mkicon.py         # Adaptive icon generator
└── build.sh              # On-device Termux APK build & sign script
```

## Build (Termux ARM64)
1. Create a local signing keystore at `signing/release.keystore` (excluded from Git).
2. Run:
   ```bash
   ./build.sh 16 0.3.4
   ```
   Output APK: `build/wiztree-v0.3.4-signed.apk`.
