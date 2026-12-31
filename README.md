# Prism

A layered image editor in the style of pro suites, built with
[Ripplet](https://github.com/irah02/ripplet), a reactive framework for [GPUI](https://www.gpui.rs).

![Prism](docs/prism.png)

## Features

* Documents in tabs, each with its own undo history.
* A tiled canvas: only the tiles a change touches are recomposited.
* Pixel layers with blend modes, opacity and locks. Non-destructive adjustment layers: curves,
  levels, hue/saturation and more.
* Marquee, ellipse and lasso selections that confine painting and filters.
* Blur, sharpen, noise and stylize filters, previewed live off the UI thread. Crop, resize and
  rotate.
* Brush, eraser, fill, gradient, eyedropper, move and zoom tools.
* Docked Properties, Adjustments, Colour, Swatches, Navigator, Histogram, Layers and History
  panels. Drag them by their tabs to arrange them your way.
* Copy, cut and paste, also to and from other apps. Pasting an image larger than the canvas offers
  to enlarge the canvas. Drop image files on the window to open them.
* Open PNG, JPEG and WebP (photos the right way up); save layered `.prism` documents; export.
* Saving and exporting run in the background. Closing or quitting asks before unsaved work is lost,
  and saving never leaves a half-written file.
* Every action is a command, with a shortcut, a menu item and a palette entry (Ctrl+Shift+P).
  AI agents can edit images with it over MCP: `prism --mcp`.

## Download

Prebuilt binaries are on the [releases page](https://github.com/irah02/prism/releases):

* **Windows**: `Prism-windows-x86_64.zip`, then run `prism.exe`.
* **macOS** (Apple Silicon and Intel): `Prism-macos-universal.zip`. The app isn't notarized by
  Apple, so macOS blocks it the first time. Move `Prism.app` to Applications and try to open it,
  then go to **System Settings → Privacy & Security** and click **Open Anyway**. Or run
  `xattr -dr com.apple.quarantine /Applications/Prism.app` once (this also fixes a "damaged"
  message).
* **Linux**: `Prism-linux-x86_64.AppImage`: `chmod +x` it and run it.

## Build

Prism needs Rust 1.100 or later and, on Linux, the usual GPUI dependencies (Wayland or X11,
Vulkan, fontconfig, xkbcommon).

```sh
git clone https://github.com/irah02/prism && cd prism
cargo run --release -- [image]
cargo test   # headless UI tests
```

Prism was developed inside the Ripplet repository (`apps/prism`) and moved here with its history.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT), at
your option.
