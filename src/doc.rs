//! The model: a workspace of open documents, plus the editor state shared
//! by all of them (tool, colours, brush).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use ripplet::gpui;
use ripplet::prelude::*;
use ripplet::reactive::Root;
use ripplet::widgets::{hsv_to_hsla, parse_hex, to_hex};
use ripplet_prism::engine::{Backdrop, Blend, Color, Dab, LayerView, Raster, TILE, flatten};
use ripplet_prism::filters::{Adjustment, Compiled};
use ripplet_prism::selection::{Combine, Mask};

// ===========================================================================
// Layers
// ===========================================================================

/// An adjustment layer's settings, compiled once for the compositor.
pub struct Adjust {
    pub adjustment: Adjustment,
    pub compiled: Compiled,
}

impl Adjust {
    pub fn new(adjustment: Adjustment) -> Arc<Adjust> {
        let compiled = adjustment.compile();
        Arc::new(Adjust { adjustment, compiled })
    }
}

/// One layer. Pixels are shared (`Rc`) and copied on first write, so undo
/// snapshots cost nothing until a layer is painted.
#[derive(Clone)]
pub struct Layer {
    pub id: u64,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub opacity: f32,
    pub blend: Blend,
    /// Empty (0×0) for adjustment layers.
    pub raster: Arc<Raster>,
    /// Set for adjustment layers: changes everything below.
    pub adjust: Option<Arc<Adjust>>,
}

impl PartialEq for Layer {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.visible == other.visible
            && self.locked == other.locked
            && self.opacity == other.opacity
            && self.blend == other.blend
            && Arc::ptr_eq(&self.raster, &other.raster)
            && match (&self.adjust, &other.adjust) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Layer {
    pub fn view<'a>(&'a self, preview: Option<&'a (u64, Arc<Raster>)>) -> LayerView<'a> {
        let raster = match preview {
            Some((id, r)) if *id == self.id => r,
            _ => &self.raster,
        };
        LayerView {
            raster,
            opacity: self.opacity,
            blend: self.blend,
            visible: self.visible,
            adjust: self.adjust.as_ref().map(|a| &a.compiled),
        }
    }

    pub fn kind(&self) -> &'static str {
        match &self.adjust {
            Some(a) => a.adjustment.label(),
            None => "Pixel",
        }
    }

    pub fn is_adjustment(&self) -> bool {
        self.adjust.is_some()
    }
}

// ===========================================================================
// Tools
// ===========================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Move,
    Marquee,
    Ellipse,
    Lasso,
    Crop,
    Picker,
    Brush,
    Eraser,
    Fill,
    Gradient,
    Hand,
    Zoom,
}

impl Tool {
    /// Toolbar order, in groups.
    pub const GROUPS: &[&[Tool]] = &[
        &[Tool::Move, Tool::Marquee, Tool::Ellipse, Tool::Lasso, Tool::Crop, Tool::Picker],
        &[Tool::Brush, Tool::Eraser, Tool::Fill, Tool::Gradient],
        &[Tool::Hand, Tool::Zoom],
    ];

    pub fn all() -> impl Iterator<Item = Tool> {
        Tool::GROUPS.iter().flat_map(|g| g.iter().copied())
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Move => "Move",
            Tool::Marquee => "Rectangular Marquee",
            Tool::Ellipse => "Elliptical Marquee",
            Tool::Lasso => "Lasso",
            Tool::Crop => "Crop",
            Tool::Picker => "Eyedropper",
            Tool::Brush => "Brush",
            Tool::Eraser => "Eraser",
            Tool::Fill => "Paint Bucket",
            Tool::Gradient => "Gradient",
            Tool::Hand => "Hand",
            Tool::Zoom => "Zoom",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Tool::Move => Icon::Move,
            Tool::Marquee => Icon::SquareDashed,
            Tool::Ellipse => Icon::CircleDashed,
            Tool::Lasso => Icon::Lasso,
            Tool::Crop => Icon::Crop,
            Tool::Picker => Icon::Pipette,
            Tool::Brush => Icon::Brush,
            Tool::Eraser => Icon::Eraser,
            Tool::Fill => Icon::PaintBucket,
            Tool::Gradient => Icon::Blend,
            Tool::Hand => Icon::Hand,
            Tool::Zoom => Icon::ZoomIn,
        }
    }

    /// Photoshop's single-key shortcuts.
    pub fn key(self) -> &'static str {
        match self {
            Tool::Move => "v",
            Tool::Marquee => "m",
            Tool::Ellipse => "shift-m",
            Tool::Lasso => "l",
            Tool::Crop => "c",
            Tool::Picker => "i",
            Tool::Brush => "b",
            Tool::Eraser => "e",
            Tool::Fill => "g",
            Tool::Gradient => "shift-g",
            Tool::Hand => "h",
            Tool::Zoom => "z",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Tool::Move => "move",
            Tool::Marquee => "marquee",
            Tool::Ellipse => "ellipse",
            Tool::Lasso => "lasso",
            Tool::Crop => "crop",
            Tool::Picker => "picker",
            Tool::Brush => "brush",
            Tool::Eraser => "eraser",
            Tool::Fill => "fill",
            Tool::Gradient => "gradient",
            Tool::Hand => "hand",
            Tool::Zoom => "zoom",
        }
    }
}

/// Brush settings: a field-level store, so the size readout doesn't
/// re-render when hardness changes.
#[derive(Store, Inspect, Clone, PartialEq)]
pub struct Brush {
    #[inspect(min = 1, max = 1000, step = 1, suffix = "px")]
    pub size: f32,
    #[inspect(min = 0, max = 1, step = 0.01)]
    pub hardness: f32,
    #[inspect(min = 0.01, max = 1, step = 0.01)]
    pub flow: f32,
    #[inspect(min = 0.02, max = 1, step = 0.01)]
    pub spacing: f32,
}

// ===========================================================================
// Document
// ===========================================================================

/// One open image. `Copy`: a bundle of signals, valid until it's closed.
#[derive(Clone, Copy)]
pub struct Doc {
    pub id: u64,
    /// Made blank, rather than from an image.
    pub untitled: bool,
    pub name: Signal<String>,
    pub path: Signal<Option<PathBuf>>,
    pub size: Signal<(u32, u32)>,
    pub layers: Signal<Vec<Layer>>,
    pub active: Signal<u64>,
    next_id: Signal<u64>,
    pub selection: Signal<Option<Rc<Mask>>>,
    /// A filter being previewed on a layer, before it's applied.
    pub preview: Signal<Option<(u64, Arc<Raster>)>>,
    /// Bumped on every change to the image; compared with `saved`.
    pub revision: Signal<u64>,
    /// Bumped when the image changes, but held back while a brush stroke is
    /// open so expensive panels (histogram, thumbnails, stats) recompute once
    /// per stroke instead of once per mouse move.
    pub settled: Signal<u64>,
    /// A precomputed selection bounding box, updated when the selection changes.
    pub selection_bounds: Signal<Option<(u32, u32, u32, u32)>>,
    pub saved: Signal<u64>,
    /// The latest finished save ([`Workspace::next_save`]).
    pub last_save: Signal<u64>,
    /// True while a brush/eraser drag is being painted.
    stroking: Signal<bool>,
    pub zoom: Signal<f32>,
    pub pan: Signal<(f32, f32)>,
    /// Keep the image fitted to the window, until the user zooms or pans.
    pub auto_fit: Signal<bool>,
    pub viewport: Signal<(f32, f32)>,
    pub cursor: Signal<Option<(f32, f32)>>,
    pub history: UndoHistory,
}

/// A document at one moment. It can be sent to another thread.
pub struct Snapshot {
    pub size: (u32, u32),
    /// Bottom first.
    pub layers: Vec<Layer>,
    /// Index of the active layer.
    pub active: usize,
    pub revision: u64,
}

impl Snapshot {
    /// All visible layers flattened (adjustments applied).
    pub fn flattened(&self) -> Raster {
        flatten_layers(&self.layers, self.size)
    }
}

fn flatten_layers(layers: &[Layer], (w, h): (u32, u32)) -> Raster {
    let views: Vec<_> = layers.iter().map(|l| l.view(None)).collect();
    let flat = flatten(&views);
    if flat.width() == w && flat.height() == h { flat } else { Raster::new(w, h) }
}

impl std::fmt::Debug for Doc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Doc({})", self.id)
    }
}

impl PartialEq for Doc {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Doc {
    /// Runs `f` in this document's reactive scope: what it creates is
    /// freed when the document closes. Runs in the current scope if the
    /// document has none (in tests that build a `Doc` directly).
    pub fn in_scope<R>(&self, f: impl FnOnce() -> R) -> R {
        let id = self.id;
        let root = ROOTS.with(|r| r.borrow().get(&id).map(|root| root.id()));
        match root {
            Some(root) => ripplet::reactive::with_owner(Some(root), f),
            None => f(),
        }
    }

    fn create(id: u64, name: String, layers: Vec<Layer>, size: (u32, u32), untitled: bool) -> Doc {
        let history = UndoHistory::new().with_limit(80);
        let first_active = layers.last().map_or(0, |l| l.id);
        let next = layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        let doc = Doc {
            id,
            untitled,
            name: signal(name),
            path: signal(None),
            size: history.track(signal(size)),
            layers: history.track(signal(layers)),
            active: history.track(signal(first_active)),
            next_id: signal(next),
            selection: history.track(signal(None)),
            preview: signal(None),
            revision: signal(0),
            settled: signal(0),
            selection_bounds: signal(None),
            saved: signal(0),
            last_save: signal(0),
            stroking: signal(false),
            zoom: signal(1.),
            pan: signal((0., 0.)),
            auto_fit: signal(true),
            viewport: signal((800., 600.)),
            cursor: signal(None),
            history,
        };
        // Any change to the image (including undo) makes it unsaved.
        let mut first = true;
        effect(move || {
            doc.layers.with(|_| ());
            doc.size.with(|_| ());
            if !std::mem::take(&mut first) {
                untrack(|| {
                    doc.revision.update(|r| *r += 1);
                    if !doc.stroking.get_untracked() {
                        doc.settled.update(|s| *s += 1);
                    }
                });
            }
        });
        // Selection bounds scan the mask; keep them for panels that render
        // every frame instead of rescanning on each image change.
        effect(move || {
            let bounds = doc.selection.with(|s| s.as_ref().and_then(|m| m.bounds()));
            untrack(|| {
                if doc.selection_bounds.get_untracked() != bounds {
                    doc.selection_bounds.set(bounds);
                }
            });
        });
        doc
    }

    pub fn dims(&self) -> (u32, u32) {
        self.size.get_untracked()
    }

    pub fn dirty(&self) -> bool {
        self.revision.get() != self.saved.get()
    }

    /// Untouched since it was made, and not from a file.
    pub fn is_pristine(&self) -> bool {
        untrack(|| !self.dirty() && self.path.get().is_none() && self.untitled)
    }

    /// The name to suggest when saving.
    pub fn file_name(&self) -> String {
        let name = self.name.get_untracked().replace(['/', '\\'], "-");
        let stem = name.strip_suffix(".prism").unwrap_or(&name);
        format!("{stem}.prism")
    }

    /// The image as it is now, for saving in the background. Cheap: the
    /// pixels are shared until someone paints.
    pub fn snapshot(&self) -> Snapshot {
        let layers = self.layers.get_untracked();
        let active = self.active.get_untracked();
        Snapshot {
            size: self.dims(),
            active: layers.iter().position(|l| l.id == active).unwrap_or(0),
            layers,
            revision: self.revision.get_untracked(),
        }
    }

    /// The image is on disk as it was at `revision`.
    pub fn mark_saved(&self, revision: u64) {
        self.saved.set(revision);
    }

    // ---- layers ----------------------------------------------------------

    pub fn find(&self, id: u64) -> Result<Layer, String> {
        self.layers
            .with_untracked(|ls| ls.iter().find(|l| l.id == id).cloned())
            .ok_or(format!("no layer {id}"))
    }

    pub fn active_layer(&self) -> Option<Layer> {
        let id = self.active.get();
        self.layers.with(|ls| ls.iter().find(|l| l.id == id).cloned())
    }

    /// The layer a command targets: `id`, or the active one.
    pub fn target(&self, id: Option<u64>) -> Result<u64, String> {
        let id = id.unwrap_or_else(|| self.active.get_untracked());
        self.find(id).map(|l| l.id)
    }

    fn insert(&self, layer: Layer) -> u64 {
        let id = layer.id;
        let active = self.active.get_untracked();
        batch(|| {
            self.layers.update(|ls| {
                let at = ls.iter().position(|l| l.id == active).map_or(ls.len(), |i| i + 1);
                ls.insert(at, layer);
            });
            self.active.set(id);
        });
        id
    }

    fn take_id(&self) -> u64 {
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        id
    }

    pub fn add_layer(&self, name: Option<String>, raster: Option<Raster>) -> u64 {
        let id = self.take_id();
        let (w, h) = self.dims();
        self.insert(Layer {
            id,
            name: name.unwrap_or_else(|| format!("Layer {}", id - 1)),
            visible: true,
            locked: false,
            opacity: 1.,
            blend: Blend::Normal,
            raster: Arc::new(raster.unwrap_or_else(|| Raster::new(w, h))),
            adjust: None,
        })
    }

    pub fn add_adjustment(&self, adjustment: Adjustment) -> u64 {
        let id = self.take_id();
        let n = self.layers.with_untracked(|ls| {
            ls.iter()
                .filter(|l| l.adjust.as_ref().is_some_and(|a| a.adjustment.label() == adjustment.label()))
                .count()
        });
        self.insert(Layer {
            id,
            name: format!("{} {}", adjustment.label(), n + 1),
            visible: true,
            locked: false,
            opacity: 1.,
            blend: Blend::Normal,
            raster: Arc::new(Raster::new(0, 0)),
            adjust: Some(Adjust::new(adjustment)),
        })
    }

    pub fn set_adjustment(&self, id: u64, adjustment: Adjustment) {
        self.edit_layer(id, |l| l.adjust = Some(Adjust::new(adjustment)));
    }

    pub fn delete_layer(&self, id: u64) -> Result<(), String> {
        if self.layers.with_untracked(Vec::len) <= 1 {
            return Err("can't delete the only layer".into());
        }
        let mut next = None;
        self.layers.update(|ls| {
            if let Some(i) = ls.iter().position(|l| l.id == id) {
                ls.remove(i);
                next = ls.get(i.saturating_sub(1)).map(|l| l.id);
            }
        });
        if self.active.get_untracked() == id
            && let Some(next) = next
        {
            self.active.set(next);
        }
        Ok(())
    }

    pub fn duplicate_layer(&self, id: u64) -> Result<u64, String> {
        let layer = self.find(id)?;
        let new = self.take_id();
        Ok(self.insert(Layer { id: new, name: format!("{} copy", layer.name), ..layer }))
    }

    pub fn move_layer(&self, id: u64, up: bool) {
        self.layers.update(|ls| {
            if let Some(i) = ls.iter().position(|l| l.id == id) {
                let j = if up { i + 1 } else { i.wrapping_sub(1) };
                if j < ls.len() {
                    ls.swap(i, j);
                }
            }
        });
    }

    /// Moves layer `id` to index `to` (0 = bottom).
    pub fn reorder(&self, id: u64, to: usize) {
        self.layers.update(|ls| {
            if let Some(i) = ls.iter().position(|l| l.id == id) {
                let layer = ls.remove(i);
                ls.insert(to.min(ls.len()), layer);
            }
        });
    }

    pub fn merge_down(&self, id: u64) -> Result<(), String> {
        let (i, below) = self
            .layers
            .with_untracked(|ls| {
                let i = ls.iter().position(|l| l.id == id)?;
                Some((i, ls.get(i.checked_sub(1)?)?.clone()))
            })
            .ok_or("nothing below to merge into")?;
        if below.is_adjustment() {
            return Err("can't merge into an adjustment layer".into());
        }
        let top = self.layers.with_untracked(|ls| ls[i].clone());
        self.layers.update(|ls| {
            if let Some(b) = ls.iter_mut().find(|l| l.id == below.id) {
                let raster = Arc::make_mut(&mut b.raster);
                match &top.adjust {
                    Some(a) => ripplet_prism::filters::apply(raster, &a.adjustment),
                    None => raster.merge_from(&top.raster, top.opacity, top.blend),
                }
            }
            ls.retain(|l| l.id != id);
        });
        self.active.set(below.id);
        Ok(())
    }

    /// Flattens everything into one layer.
    pub fn flatten_all(&self) {
        let flat = self.flattened();
        let id = self.take_id();
        batch(|| {
            self.layers.set(vec![Layer {
                id,
                name: "Background".into(),
                visible: true,
                locked: false,
                opacity: 1.,
                blend: Blend::Normal,
                raster: Arc::new(flat),
                adjust: None,
            }]);
            self.active.set(id);
        });
    }

    pub fn edit_layer(&self, id: u64, f: impl FnOnce(&mut Layer)) {
        self.layers.update(|ls| {
            if let Some(l) = ls.iter_mut().find(|l| l.id == id) {
                f(l);
            }
        });
    }

    /// Checks that `id` is a visible, unlocked pixel layer, without cloning
    /// its raster (which would defeat copy-on-write in `paint`).
    fn paint_target(&self, id: u64) -> Result<(), String> {
        self.layers.with_untracked(|ls| {
            let Some(layer) = ls.iter().find(|l| l.id == id) else {
                return Err(format!("no layer {id}"));
            };
            if layer.locked {
                return Err(format!("“{}” is locked", layer.name));
            }
            if !layer.visible {
                return Err(format!("“{}” is hidden", layer.name));
            }
            if layer.is_adjustment() {
                return Err(format!(
                    "“{}” is an adjustment layer: select a pixel layer to paint",
                    layer.name
                ));
            }
            Ok(())
        })
    }

    fn raster_rc(&self, id: u64) -> Option<Arc<Raster>> {
        self.layers.with_untracked(|ls| ls.iter().find(|l| l.id == id).map(|l| l.raster.clone()))
    }

    /// Changes a layer's pixels, limited to the selection if there is one.
    /// Fails on a locked, hidden or adjustment layer.
    pub fn paint<R>(&self, id: u64, f: impl FnOnce(&mut Raster) -> R) -> Result<R, String> {
        self.paint_target(id)?;
        let mask = self.selection.get_untracked();
        let mut out = None;
        self.edit_layer(id, |l| {
            let raster = Arc::make_mut(&mut l.raster);
            out = Some(ripplet_prism::selection::masked(raster, mask.as_deref(), f));
        });
        out.ok_or_else(|| format!("no layer {id}"))
    }

    /// Starts a brush/eraser stroke on layer `id` and returns its raster as
    /// it was before the stroke (for the single undo step).
    ///
    /// While the stroke is open, [`settled`](Self::settled) does not advance,
    /// so panels doing whole-image work wait for [`end_stroke`](Self::end_stroke).
    pub fn begin_stroke(&self, id: u64) -> Result<Arc<Raster>, String> {
        self.paint_target(id)?;
        let before = self.raster_rc(id).ok_or_else(|| format!("no layer {id}"))?;
        untrack(|| self.stroking.set(true));
        Ok(before)
    }

    /// Paints one brush/eraser segment as part of an open stroke.
    ///
    /// Unlike [`paint`](Self::paint), no history transaction is recorded, so
    /// the layer's raster stays uniquely owned and `Arc::make_mut` does not
    /// copy it between segments. With a selection active only the segment's
    /// dab bounding box is snapshotted and masked.
    pub fn paint_stroke_segment(
        &self,
        id: u64,
        from: (f32, f32),
        to: (f32, f32),
        dab: &Dab,
        spacing: f32,
        carry: &mut f32,
    ) -> Result<(), String> {
        self.paint_target(id)?;
        let mask = self.selection.get_untracked();
        let bounds = stroke_bounds(from, to, dab);
        let mut done = false;
        self.edit_layer(id, |l| {
            done = true;
            let raster = Arc::make_mut(&mut l.raster);
            match (mask.as_deref(), bounds) {
                (Some(mask), Some((x0, y0, x1, y1))) => {
                    ripplet_prism::selection::masked_in_rect(raster, Some(mask), x0, y0, x1, y1, |r| {
                        r.stroke_segment(from, to, dab, spacing, carry)
                    });
                }
                _ => raster.stroke_segment(from, to, dab, spacing, carry),
            }
        });
        if done { Ok(()) } else { Err(format!("no layer {id}")) }
    }

    /// Finishes a stroke started with [`begin_stroke`](Self::begin_stroke):
    /// records one undoable step ("Brush stroke"/"Erase") if any pixel
    /// actually changed, and lets deferred panels refresh.
    pub fn end_stroke(&self, id: u64, label: impl Into<SharedString>, before: Arc<Raster>) {
        if let Some(after) = self.raster_rc(id) {
            let changed = !Arc::ptr_eq(&before, &after) && raster_differs(&before, &after);
            if changed {
                let undo_doc = *self;
                let redo_doc = *self;
                let undo_raster = before.clone();
                let redo_raster = after.clone();
                self.history.push(
                    label,
                    move || undo_doc.edit_layer(id, |l| l.raster = undo_raster.clone()),
                    move || redo_doc.edit_layer(id, |l| l.raster = redo_raster.clone()),
                );
            }
        }
        untrack(|| {
            self.stroking.set(false);
            self.settled.update(|s| *s += 1);
        });
        self.history.seal();
    }

    /// Replaces every layer's pixels with `f(raster)` and the canvas size
    /// with `size`: for crop, resize, rotate.
    pub fn transform(&self, size: (u32, u32), f: impl Fn(&Raster) -> Raster) {
        batch(|| {
            self.layers.update(|ls| {
                for l in ls.iter_mut().filter(|l| !l.is_adjustment()) {
                    l.raster = Arc::new(f(&l.raster));
                }
            });
            self.size.set(size);
            self.selection.set(None);
            self.auto_fit.set(true);
        });
        self.fit();
    }

    // ---- selection -------------------------------------------------------

    pub fn select(&self, mask: Mask, how: Combine) {
        let current = self.selection.get_untracked();
        let next = ripplet_prism::selection::combine(current.as_deref(), mask, how);
        self.selection.set(next.map(Rc::new));
    }

    pub fn select_all(&self) {
        let (w, h) = self.dims();
        self.selection.set(Some(Rc::new(Mask::all(w, h))));
    }

    pub fn deselect(&self) {
        self.selection.set(None);
    }

    pub fn invert_selection(&self) {
        let (w, h) = self.dims();
        let mut mask =
            self.selection.get_untracked().map(|m| (*m).clone()).unwrap_or_else(|| Mask::none(w, h));
        mask.invert();
        self.selection.set((!mask.is_empty()).then(|| Rc::new(mask)));
    }

    // ---- pixels ------------------------------------------------------------

    /// The composited colour at a document point (topmost visible pixel of
    /// a pixel layer).
    pub fn sample(&self, x: f32, y: f32) -> Option<Color> {
        let (w, h) = self.dims();
        if x < 0. || y < 0. || x >= w as f32 || y >= h as f32 {
            return None;
        }
        self.layers.with_untracked(|ls| {
            ls.iter()
                .rev()
                .filter(|l| l.visible && !l.is_adjustment())
                .map(|l| l.raster.pixel(x as u32, y as u32))
                .find(|p| p[3] > 0)
        })
    }

    /// All visible layers flattened (adjustments applied).
    pub fn flattened(&self) -> Raster {
        self.layers.with_untracked(|ls| flatten_layers(ls, self.dims()))
    }

    // ---- view --------------------------------------------------------------

    /// Fits the image in the viewport with a margin.
    pub fn fit(&self) {
        let (vw, vh) = self.viewport.get_untracked();
        let (w, h) = self.dims();
        let z = ((vw - 48.) / w as f32).min((vh - 48.) / h as f32).clamp(0.01, 32.);
        batch(|| {
            self.zoom.set(z);
            self.pan.set(((vw - w as f32 * z) / 2., (vh - h as f32 * z) / 2.));
            self.auto_fit.set(true);
        });
    }

    /// Zooms by `factor` keeping the viewport point `at` fixed.
    pub fn zoom_at(&self, factor: f32, at: (f32, f32)) {
        let z = self.zoom.get_untracked();
        let nz = (z * factor).clamp(0.01, 32.);
        let (px, py) = self.pan.get_untracked();
        let k = nz / z;
        batch(|| {
            self.zoom.set(nz);
            self.pan.set((at.0 - (at.0 - px) * k, at.1 - (at.1 - py) * k));
            self.auto_fit.set(false);
        });
    }

    pub fn zoom_center(&self, factor: f32) {
        let (vw, vh) = self.viewport.get_untracked();
        self.zoom_at(factor, (vw / 2., vh / 2.));
    }

    /// Sets an absolute zoom, keeping the centre.
    pub fn zoom_to(&self, zoom: f32) {
        self.zoom_center(zoom / self.zoom.get_untracked());
    }

    /// Pans the view by (dx, dy) screen pixels.
    pub fn pan_by(&self, dx: f32, dy: f32) {
        batch(|| {
            self.pan.update(|(x, y)| {
                *x += dx;
                *y += dy;
            });
            self.auto_fit.set(false);
        });
    }

    /// Centres the view on a document point.
    pub fn center_on(&self, x: f32, y: f32) {
        let (vw, vh) = self.viewport.get_untracked();
        let z = self.zoom.get_untracked();
        batch(|| {
            self.pan.set((vw / 2. - x * z, vh / 2. - y * z));
            self.auto_fit.set(false);
        });
    }

    /// Viewport point to document point.
    pub fn doc_point(&self, p: (f32, f32)) -> (f32, f32) {
        let z = self.zoom.get_untracked();
        let (px, py) = self.pan.get_untracked();
        ((p.0 - px) / z, (p.1 - py) / z)
    }
}

/// Bounding rectangle of every dab a stroke segment can touch, in pixel
/// coordinates (end exclusive). `None` when the segment is invalid and
/// [`Raster::stroke_segment`] will do nothing.
fn stroke_bounds(from: (f32, f32), to: (f32, f32), dab: &Dab) -> Option<(i64, i64, i64, i64)> {
    if !from.0.is_finite()
        || !from.1.is_finite()
        || !to.0.is_finite()
        || !to.1.is_finite()
        || !dab.radius.is_finite()
    {
        return None;
    }
    let margin = dab.radius.max(0.5) + 1.0;
    let x0 = (from.0.min(to.0) - margin).floor() as i64;
    let x1 = (from.0.max(to.0) + margin).ceil() as i64;
    let y0 = (from.1.min(to.1) - margin).floor() as i64;
    let y1 = (from.1.max(to.1) + margin).ceil() as i64;
    Some((x0, y0, x1, y1))
}

/// Whether `after` differs from `before` in any tile whose revision changed.
/// Tiles with equal revisions are identical by construction; comparing the
/// changed tiles' bytes avoids scanning whichever tiles were restored (for
/// example outside a selection) and costs O(tiles + changed pixels).
fn raster_differs(before: &Raster, after: &Raster) -> bool {
    if before.width() != after.width() || before.height() != after.height() {
        return true;
    }
    let width = after.width() as usize;
    let row_bytes = width * 4;
    for ty in 0..after.tiles_y() {
        for tx in 0..after.tiles_x() {
            if before.tile_rev(tx, ty) == after.tile_rev(tx, ty) {
                continue;
            }
            let x0 = tx * TILE;
            let y0 = ty * TILE;
            let x1 = (x0 + TILE).min(after.width());
            let y1 = (y0 + TILE).min(after.height());
            let start = x0 as usize * 4;
            let end = x1 as usize * 4;
            for y in y0..y1 {
                let row = y as usize * row_bytes;
                if before.data()[row + start..row + end] != after.data()[row + start..row + end] {
                    return true;
                }
            }
        }
    }
    false
}

// ===========================================================================
// Workspace
// ===========================================================================

thread_local! {
    /// Each document's reactive root: dropping it frees the document. Never
    /// dropped at thread exit, when the reactive runtime may already be gone.
    static ROOTS: std::mem::ManuallyDrop<RefCell<HashMap<u64, Root>>> = std::mem::ManuallyDrop::new(RefCell::new(HashMap::new()));
}

/// Settings of the selection tools.
#[derive(Store, Clone, PartialEq)]
pub struct SelectOptions {
    pub feather: f32,
    pub tolerance: f32,
}

/// Everything open, plus editor-wide state. `Copy`.
#[derive(Clone, Copy)]
pub struct Workspace {
    pub docs: Signal<Vec<Doc>>,
    pub current: Signal<Option<u64>>,
    next_doc: Signal<u64>,
    pub tool: Signal<Tool>,
    pub color: Signal<Hsla>,
    pub secondary: Signal<Hsla>,
    pub brush: BrushStore,
    pub select: SelectOptionsStore,
    pub combine: Signal<Combine>,
    pub gradient: Signal<Vec<GradientStop>>,
    pub gradient_selected: Signal<Option<usize>>,
    pub backdrop: Signal<Backdrop>,
    /// (tiles composited, tiles reused) in the last frame.
    pub tile_stats: Signal<(usize, usize)>,
    /// The status bar's message.
    pub message: Signal<String>,
    /// Files being written in the background.
    pub writing: Signal<usize>,
    /// Counts saves, so a slow one can't undo a later one.
    save_count: Signal<u64>,
    /// Files opened or saved lately, newest first. Remembered.
    pub recent: Signal<Vec<PathBuf>>,
}

impl Workspace {
    pub fn new() -> Workspace {
        Workspace {
            docs: signal(Vec::new()),
            current: signal(None),
            next_doc: signal(1),
            tool: signal(Tool::Brush),
            color: signal(hsv_to_hsla(0.6, 0.78, 0.92, 1.)),
            secondary: signal(hsla(0., 0., 1., 1.)),
            brush: field_store(Brush { size: 24., hardness: 0.6, flow: 0.9, spacing: 0.12 }),
            select: field_store(SelectOptions { feather: 0., tolerance: 32. }),
            combine: signal(Combine::Replace),
            gradient: signal(vec![
                GradientStop::new(0., hsv_to_hsla(0.62, 0.8, 0.35, 1.)),
                GradientStop::new(0.55, hsv_to_hsla(0.9, 0.55, 0.85, 1.)),
                GradientStop::new(1., hsv_to_hsla(0.1, 0.7, 1., 1.)),
            ]),
            gradient_selected: signal(None),
            backdrop: signal(Backdrop::Checker),
            tile_stats: signal((0, 0)),
            message: signal("Ready".into()),
            writing: signal(0),
            save_count: signal(0),
            recent: persisted("recent-files", Vec::new()),
        }
    }

    /// The open document, if any (tracked).
    pub fn doc(&self) -> Option<Doc> {
        let id = self.current.get()?;
        self.docs.with(|d| d.iter().find(|d| d.id == id).copied())
    }

    /// The number of the next save, larger than every one before.
    pub fn next_save(&self) -> u64 {
        self.save_count.update(|n| *n += 1);
        self.save_count.get_untracked()
    }

    /// The open document, for commands.
    pub fn require(&self) -> Result<Doc, String> {
        untrack(|| self.doc()).ok_or_else(|| "no document is open: create one with document.new".to_string())
    }

    pub fn find(&self, id: u64) -> Result<Doc, String> {
        self.docs
            .with_untracked(|d| d.iter().find(|d| d.id == id).copied())
            .ok_or(format!("no document {id}"))
    }

    /// Opens a document with these layers (bottom first) and shows it.
    pub fn open(&self, name: String, size: (u32, u32), layers: Vec<Layer>, path: Option<PathBuf>) -> Doc {
        // The blank document Prism starts with makes way, if it's unused.
        let blank = self.docs.with_untracked(|d| match d[..] {
            [only] if only.is_pristine() => Some(only.id),
            _ => None,
        });
        let doc = self.add(name, size, layers, path, false);
        if let Some(blank) = blank {
            self.close(blank);
        }
        doc
    }

    fn add(
        &self,
        name: String,
        size: (u32, u32),
        layers: Vec<Layer>,
        path: Option<PathBuf>,
        untitled: bool,
    ) -> Doc {
        let id = self.next_doc.get_untracked();
        self.next_doc.set(id + 1);
        let (root, doc) = Root::new(|| Doc::create(id, name, layers, size, untitled));
        ROOTS.with(|r| r.borrow_mut().insert(id, root));
        doc.path.set(path);
        batch(|| {
            self.docs.update(|d| d.push(doc));
            self.current.set(Some(id));
        });
        doc
    }

    /// A new document: a white (or transparent) background and one empty layer.
    pub fn new_document(&self, name: Option<String>, size: (u32, u32), transparent: bool) -> Doc {
        let n = self.next_doc.get_untracked();
        let bg = Layer {
            id: 1,
            name: "Background".into(),
            visible: true,
            locked: false,
            opacity: 1.,
            blend: Blend::Normal,
            raster: Arc::new(if transparent {
                Raster::new(size.0, size.1)
            } else {
                Raster::filled(size.0, size.1, [255; 4])
            }),
            adjust: None,
        };
        let layer = Layer {
            id: 2,
            name: "Layer 1".into(),
            raster: Arc::new(Raster::new(size.0, size.1)),
            ..bg.clone()
        };
        self.add(name.unwrap_or_else(|| format!("Untitled-{n}")), size, vec![bg, layer], None, true)
    }

    pub fn close(&self, id: u64) {
        let next = self.docs.with_untracked(|d| {
            let i = d.iter().position(|d| d.id == id)?;
            d.get(i + 1).or_else(|| i.checked_sub(1).and_then(|j| d.get(j))).map(|d| d.id)
        });
        batch(|| {
            self.docs.update(|d| d.retain(|d| d.id != id));
            if self.current.get_untracked() == Some(id) {
                self.current.set(next);
            }
        });
        // Free the document's signals after this change has settled.
        spawn_local(async move { ROOTS.with(|r| r.borrow_mut().remove(&id)) }).detach();
    }

    pub fn dab(&self, erase: bool) -> Dab {
        let size = self.brush.size.get_untracked();
        Dab {
            radius: (size / 2.).max(0.5),
            hardness: self.brush.hardness.get_untracked(),
            color: to_color(self.color.get_untracked()),
            flow: self.brush.flow.get_untracked(),
            erase,
        }
    }

    pub fn gradient_stops(&self) -> Vec<(f32, Color)> {
        self.gradient.get_untracked().iter().map(|s| (s.position, to_color(s.color))).collect()
    }

    pub fn remember_file(&self, path: &std::path::Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent.update(|r| {
            r.retain(|p| *p != path);
            r.insert(0, path);
            r.truncate(8);
        });
    }

    pub fn say(&self, message: impl Into<String>) {
        self.message.set(message.into());
    }
}

// ===========================================================================
// Colours
// ===========================================================================

pub fn to_color(c: Hsla) -> Color {
    let rgb = c.to_rgb();
    let b = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
    [b(rgb.r), b(rgb.g), b(rgb.b), b(rgb.a)]
}

pub fn from_color(c: Color) -> Hsla {
    gpui::Rgba { r: c[0] as f32 / 255., g: c[1] as f32 / 255., b: c[2] as f32 / 255., a: c[3] as f32 / 255. }
        .into()
}

pub fn parse_color(text: &str) -> Result<Color, String> {
    parse_hex(text).map(to_color).ok_or_else(|| format!("not a colour: `{text}` (use #rrggbb or #rrggbbaa)"))
}

pub fn color_hex(c: Color) -> String {
    to_hex(from_color(c))
}
