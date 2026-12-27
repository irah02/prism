//! Copy, cut and paste, with other apps too: images travel as PNG.

use std::rc::Rc;

use ripplet::command::Value;
use ripplet::gpui::{AsyncApp, ClipboardEntry, ClipboardItem, Image, ImageFormat};
use ripplet::prelude::*;
use ripplet::ui::{Variant, button};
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

pub fn register(ws: Workspace, app: AsyncApp) -> Question {
    let question = Question::new(ws);
    let last: Signal<Option<Rc<Copied>>> = signal(None);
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
                if let Err(e) = paste_item(ws, question, item, last.get_untracked().as_deref(), into_new) {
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
    question
}

fn paste_item(
    ws: Workspace,
    question: Question,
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
        let (w, h) = doc.dims();
        if raster.width() > w || raster.height() > h {
            question.ask(doc, raster);
            return Ok(());
        }
        place(ws, doc, &raster, last.filter(|c| c.raster.data() == raster.data()).map(|c| c.at), false);
        return Ok(());
    }
    Err(NOTHING.into())
}

/// An image larger than the canvas, waiting for an answer.
struct Large {
    doc: Doc,
    image: Raster,
}

/// The question what to do with a pasted image larger than the canvas.
#[derive(Clone, Copy)]
pub struct Question {
    ws: Workspace,
    open: Signal<bool>,
    large: Signal<Option<Rc<Large>>>,
}

impl Question {
    fn new(ws: Workspace) -> Question {
        let this = Question { ws, open: signal(false), large: signal(None) };
        effect(move || {
            // Also when dismissed with Escape: don't keep the pixels.
            if !this.open.get() {
                this.large.set_always(None);
            }
        });
        this
    }

    fn ask(&self, doc: Doc, image: Raster) {
        batch(|| {
            self.large.set_always(Some(Rc::new(Large { doc, image })));
            self.open.set(true);
        });
    }

    fn answer(&self, enlarge: bool) {
        if let Some(large) = self.large.get_untracked()
            && self.ws.find(large.doc.id).is_ok()
        {
            place(self.ws, large.doc, &large.image, None, enlarge);
        }
        self.open.set(false);
    }

    /// The dialog, mounted once at the root.
    pub fn dialog(&self) -> impl IntoElement {
        let this = *self;
        modal(self.open, "Paste a larger image", move || {
            let t = use_theme();
            let Some(large) = this.large.get() else { return div() };
            let (w, h) = large.doc.dims();
            let (iw, ih) = (large.image.width(), large.image.height());
            div()
                .w(px(440.))
                .flex()
                .flex_col()
                .gap_3()
                .child(format!("The image is {iw} × {ih} px, the canvas {w} × {h} px."))
                .child(
                    div()
                        .text_color(t.muted)
                        .child("Enlarge the canvas to keep all of it, or cut off what doesn't fit."),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .pt_2()
                        .child(
                            button("paste-cancel", "Cancel", Variant::Ghost)
                                .on_click(move |_, _, _| this.open.set(false)),
                        )
                        .child(
                            button("paste-cut", "Cut off", Variant::Ghost)
                                .on_click(move |_, _, _| this.answer(false)),
                        )
                        .child(
                            button("paste-enlarge", "Enlarge canvas", Variant::Primary)
                                .on_click(move |_, _, _| this.answer(true)),
                        ),
                )
        })
    }
}

/// Adds `image` as a new layer at `at`, or centred (on the selection, if
/// there is one). `enlarge` first grows the canvas around its middle until
/// the image fits.
fn place(ws: Workspace, doc: Doc, image: &Raster, at: Option<(u32, u32)>, enlarge: bool) {
    let (iw, ih) = (image.width(), image.height());
    doc.history.transact("Paste", || {
        if enlarge {
            let (w, h) = doc.dims();
            let (nw, nh) = (w.max(iw), h.max(ih));
            let (x, y) = ((nw - w) as i64 / 2, (nh - h) as i64 / 2);
            doc.transform((nw, nh), |layer| Raster::placed(layer, nw, nh, x, y));
        }
        let (w, h) = doc.dims();
        let (x, y) = at.map_or_else(
            || {
                let selected = doc.selection.get_untracked().and_then(|m| m.bounds());
                let (sx, sy, sw, sh) = selected.unwrap_or((0, 0, w, h));
                let centre = |start: u32, len: u32, size: u32| start as i64 + (len as i64 - size as i64) / 2;
                (centre(sx, sw, iw), centre(sy, sh, ih))
            },
            |(x, y)| (x as i64, y as i64),
        );
        doc.deselect();
        doc.add_layer(None, Some(Raster::placed(image, w, h, x, y)));
    });
    ws.say(format!("Pasted {iw} × {ih} px"));
}
