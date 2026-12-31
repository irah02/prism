# What's new in Prism

Each release's section here is what its release page shows.

## Unreleased

- **Movable panels.** Drag panels by their tabs to rearrange them. **View → Reset Panels** puts them
  back where they started.
- The window opens where it was, at the size it had.
- Built on Ripplet 3.0.

## 0.2.0

- **Background save and export.** Saving a `.prism` document or exporting PNG, JPEG or WebP now runs
  in the background so the window stays usable. Saves write to a temporary file first so a crash
  or full disk cannot leave a half-written file.
- **Ask before losing work.** Closing a document or quitting asks to save if there are unsaved
  changes.
- **Copy, cut and paste.** Copy, cut and paste images within Prism and with other apps. Pasting an
  image larger than the canvas asks whether to enlarge the canvas or cut off what does not fit.
- **Opening files.** Drop image files on the window to open them, reopen recent files from the File
  menu, and open photos the right way up from their EXIF orientation.
- Refits the view after resizing the window, and fixes a crash on some selection outlines.

## 0.1.1

- **Text on macOS.** Fixes missing text across the interface on macOS.

## 0.1.0

First standalone release of Prism, with prebuilt downloads for Windows, macOS and Linux.

- **Layered canvas and tools.** Pixel layers with blend modes, opacity, visibility and lock. Paint
  with Brush, Eraser, Paint Bucket and Gradient, sample with Eyedropper, transform with Move and
  Crop, and pan or zoom with Hand and Zoom.
- **Documents and undo.** Open several documents in tabs, each with its own undo history. Each
  brush or eraser stroke is one undo step.
- **Selections and filters.** Rectangular Marquee, Elliptical Marquee and Lasso selections confine
  painting and filters. Includes Gaussian Blur, Motion Blur, Unsharp Mask, Add Noise, Pixelate,
  Emboss, Find Edges and Vignette with live previews.
- **Adjustment layers.** Non-destructive Curves, Levels, Hue/Saturation, Brightness/Contrast,
  Vibrance, Black & White, Invert, Posterize, Threshold and Color Balance layers, edited in the
  Properties panel.
- **Workspace and files.** Docked Properties, Adjustments, Colour, Swatches, Navigator, Histogram,
  Layers and History panels, command palette (Ctrl+Shift+P), layered `.prism` save files and image
  export, and `prism --mcp` for AI agents.
