//! Copy, cut and paste, with other apps too: images travel as PNG.

use ripplet::command::Value;
use ripplet::gpui::{AsyncApp, ClipboardEntry, ClipboardItem, Image, ImageFormat};
use ripplet::prelude::*;
use ripplet_prism::engine::Raster;
use ripplet_prism::filters::crop;
use ripplet_prism::selection::Mask;

use crate::commands::{open_dropped, open_image};
use crate::doc::{Doc, Workspace};

/// What was copied here last, and where it was, so that pasting it back
/// lands in the same place.
struct Copied {
    raster: Raster,
    at: (u32, u32),
}

/// The part of `raster` inside `mask` (all of it without one), cut down to
/// the mask's bounds, and where that was.
fn cut_out(raster: &Raster, mask: Option<&Mask>) -> Option<Copied> {
    let Some(mask) = mask else { return Some(Copied { raster: raster.clone(), at: (0, 0) }) };
    let (x, y, w, h) = mask.bounds()?;
    let mut part = crop(raster, x, y, w, h);
    part.map_all(|px, py, mut c| {
        // Soft edges (a feathered selection) become soft transparency.
        let alpha = (c[3] as u32 * mask.coverage(x + px, y + py) as u32 + 127) / 255;
        c[3] = alpha as u8;
        Some(c)
    });
    Some(Copied { raster: part, at: (x, y) })
}

pub fn register(ws: Workspace, app: AsyncApp) {
    let last: Signal<Option<std::rc::Rc<Copied>>> = signal(None);
    let has_doc = move || ws.doc().is_some();
    let copy = {
        let app = app.clone();
        move |doc: Doc, source: &Raster| -> Result<(), String> {
            let mask = doc.selection.get_untracked();
            let copied = cut_out(source, mask.as_deref())
                .filter(|c| c.raster.stats().0 < c.raster.data().len() / 4)
                .ok_or("there is nothing to copy here: the area is transparent")?;
            let (w, h) = (copied.raster.width(), copied.raster.height());
            let image = Image::from_bytes(ImageFormat::Png, copied.raster.to_png());
            last.set_always(Some(copied.into()));
            let app = app.clone();
            // The app is busy running this command: write right after it.
            spawn_local(async move {
                app.update(|cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
            })
            .detach();
            ws.say(format!("Copied {w} × {h} px"));
            Ok(())
        }
    };
    let active_pixels = |doc: Doc| {
        let layer = doc.find(doc.active.get_untracked())?;
        if layer.is_adjustment() {
            return Err(format!("“{}” is an adjustment layer: it has no pixels to copy", layer.name));
        }
        Ok(layer.raster)
    };

    let edit = move |id: &'static str, label: &'static str, keys: &'static str| {
        Command::new(id, label).category("Edit").keys(keys).yield_to_text_input().no_automation()
    };
    command::register(edit("edit.copy", "Copy", "mod-c").enabled_when(has_doc).run_with({
        let copy = copy.clone();
        move |_| {
            let doc = ws.require()?;
            copy(doc, &*active_pixels(doc)?)?;
            Ok(Value::Null)
        }
    }));
    command::register(edit("edit.cut", "Cut", "mod-x").enabled_when(has_doc).run_with({
        let copy = copy.clone();
        move |_| {
            let doc = ws.require()?;
            copy(doc, &*active_pixels(doc)?)?;
            command::run("edit.clear", Args::new())
        }
    }));
    command::register(edit("edit.copy-merged", "Copy Merged", "mod-shift-c").enabled_when(has_doc).run_with(
        move |_| {
            let doc = ws.require()?;
            copy(doc, &doc.flattened())?;
            Ok(Value::Null)
        },
    ));
    let paste = move |into_new: bool| {
        let app = app.clone();
        move || {
            let app = app.clone();
            spawn_local(async move {
                let item = app.update(|cx| cx.read_from_clipboard());
                if let Err(e) = paste_item(ws, item, last.get_untracked().as_deref(), into_new) {
                    toast::error(e);
                }
            })
            .detach();
        }
    };
    command::register(edit("edit.paste", "Paste", "mod-v").run(paste(false)));
    command::register(
        edit("document.from-clipboard", "New from Clipboard", "mod-alt-n").category("File").run(paste(true)),
    );
}

fn paste_item(
    ws: Workspace,
    item: Option<ClipboardItem>,
    last: Option<&Copied>,
    into_new: bool,
) -> Result<(), String> {
    const NOTHING: &str = "the clipboard has no image";
    for entry in item.ok_or(NOTHING)?.into_entries() {
        let image = match entry {
            ClipboardEntry::Image(image) => image,
            // Files copied in a file manager.
            ClipboardEntry::ExternalPaths(paths) => {
                open_dropped(ws, paths.paths());
                return Ok(());
            }
            ClipboardEntry::String(_) => continue,
        };
        let raster = Raster::from_image_bytes(image.bytes())?;
        let doc = ws.require().ok().filter(|_| !into_new);
        let Some(doc) = doc else {
            open_image(ws, "Pasted image".into(), raster);
            return Ok(());
        };
        place(ws, doc, &raster, last.filter(|c| c.raster.data() == raster.data()).map(|c| c.at));
        return Ok(());
    }
    Err(NOTHING.into())
}

/// Adds `image` as a new layer at `at`, or centred (on the selection, if
/// there is one).
fn place(ws: Workspace, doc: Doc, image: &Raster, at: Option<(u32, u32)>) {
    let (w, h) = doc.dims();
    let (iw, ih) = (image.width(), image.height());
    let (x, y) = at.map_or_else(
        || {
            let (sx, sy, sw, sh) = doc.selection_bounds.get_untracked().unwrap_or((0, 0, w, h));
            let centre = |start: u32, len: u32, size: u32| start as i64 + (len as i64 - size as i64) / 2;
            (centre(sx, sw, iw), centre(sy, sh, ih))
        },
        |(x, y)| (x as i64, y as i64),
    );
    let layer = Raster::placed(image, w, h, x, y);
    doc.history.transact("Paste", || {
        doc.deselect();
        doc.add_layer(None, Some(layer));
    });
    if iw > w || ih > h {
        ws.say(format!("Pasted {iw} × {ih} px, cut to the canvas. New from Clipboard keeps all of it."));
    } else {
        ws.say(format!("Pasted {iw} × {ih} px"));
    }
}
