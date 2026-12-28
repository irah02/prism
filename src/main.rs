//! Prism: a layered paint and image editor built on Ripplet.
//!
//! What it shows off:
//! - several documents in tabs, each with its own layers, selection, view
//!   and undo history;
//! - a tiled canvas composited on the CPU, where only changed tiles are
//!   re-rendered (`FrameImages::paint_in`) and panning/zooming re-renders none;
//! - pixel layers with blend modes, opacity and locks, non-destructive
//!   adjustment layers, selections that confine painting and filters, and
//!   filters previewed live off the UI thread;
//! - pro controls (colour picker, curves, gradient editor, scrubbable number
//!   fields), docked panel groups in resizable panes, Lucide icons;
//! - every action as a command: menus, shortcuts, the palette, and MCP tools
//!   so an AI agent can edit images (`prism --mcp`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod canvas;
mod clipboard;
mod commands;
mod dialogs;
mod doc;
mod format;
mod panels;
mod properties;
mod safety;

use canvas::{CanvasState, canvas_view, finish_thumbnails};
use dialogs::Dialog;
use doc::{Tool, Workspace};
use ripplet::gpui::{ExternalPaths, FontWeight};
use ripplet::prelude::*;
use ripplet::ui::{Theme, Variant, button, icon_button};
use ripplet_prism::selection::Combine;
use safety::Safety;

fn main() {
    let files = image_args(std::env::args().skip(1));
    App::new("Prism")
        .app_id("dev.ripplet.Prism")
        .size(1480., 920.)
        .theme(Theme::studio())
        .automation(true)
        .run(move || {
            component(move || {
                let ws = Workspace::new();
                let mut opened = false;
                for f in &files {
                    match commands::open_path(ws, std::path::Path::new(f)) {
                        Ok(_) => opened = true,
                        Err(e) => eprintln!("prism: {e}"),
                    }
                }
                if !opened {
                    ws.new_document(None, (1600, 1000), false);
                }
                move |_, _| app(ws)
            })
        });
}

/// The files to open: the arguments that aren't automation flags (or a
/// `--run` command and its JSON arguments).
fn image_args(args: impl Iterator<Item = String>) -> Vec<String> {
    let mut files = Vec::new();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        if arg == "--run" {
            args.next();
            if args.peek().is_some_and(|a| a.trim_start().starts_with('{')) {
                args.next();
            }
        } else if !arg.starts_with("--") {
            files.push(arg);
        }
    }
    files
}

/// The panels as they start out; people drag them elsewhere by their tabs.
fn default_panels() -> DockLayout {
    DockLayout::rows(
        0.33,
        DockLayout::tabs(["properties", "adjustments"]),
        DockLayout::rows(
            0.52,
            DockLayout::tabs(["color", "swatches", "navigator", "histogram"]),
            DockLayout::tabs(["layers", "history"]),
        ),
    )
}

fn app(ws: Workspace) -> Component {
    component_with(move |window, cx| {
        let canvas = CanvasState::new();
        let safety = Safety::new(ws, cx.to_async());
        window.on_window_should_close(cx, move |_, _| safety.allow_quit());
        let dialog = signal(None::<Dialog>);
        dialogs::remember(ws);
        commands::register(ws, canvas, dialog, safety);
        let large_paste = clipboard::register(ws, cx.to_async());
        app_menus(cx, move || menus(ws));
        let right = persisted("panels-width", 376f32);
        let layout = persisted("panels", default_panels());
        let panels = Dock::new(layout);
        command::register(
            Command::new("view.reset-panels", "Reset Panels")
                .category("View")
                .description("Put every panel back where it started")
                .run(move || layout.set(default_panels())),
        );
        // Show the Properties panel when an adjustment layer is picked.
        effect(move || {
            if let Some(doc) = ws.doc()
                && doc.active_layer().is_some_and(|l| l.is_adjustment())
            {
                untrack(|| panels.show("properties"));
            }
        });
        move |_, _| {
            let t = use_theme();
            let center =
                div().size_full().flex().flex_col().min_w_0().child(document_tabs(ws, safety)).child(
                    div().flex_1().min_h_0().child(match ws.doc() {
                        Some(doc) => canvas_view(ws, doc, canvas).into_any_element(),
                        None => welcome(ws).into_any_element(),
                    }),
                );
            let side = dock("panels", panels, |name| panel(ws, name));
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(t.background)
                .text_color(t.text)
                .text_size(t.scaled(14.))
                .on_drop(move |paths: &ExternalPaths, _, _| commands::open_dropped(ws, paths.paths()))
                .child(title_bar(ws))
                .child(options_bar(ws, canvas))
                .child(
                    div().flex_1().min_h_0().flex().child(toolbar(ws)).child(
                        div().flex_1().min_w_0().child(
                            split(
                                "main",
                                right,
                                center,
                                div()
                                    .size_full()
                                    .flex()
                                    .border_l_1()
                                    .border_color(t.border)
                                    .child(rail(panels))
                                    .child(div().flex_1().min_w_0().child(side)),
                            )
                            .size_second()
                            .min(260.)
                            .max(560.)
                            .reset_to(376.),
                        ),
                    ),
                )
                .child(status_bar(ws))
                .child(dialogs::dialogs(ws, dialog))
                .child(safety.dialog())
                .child(large_paste.dialog())
                .child(command_palette())
                .child(finish_thumbnails())
        }
    })
}

fn menus(ws: Workspace) -> Vec<AppMenu> {
    let items = |ids: &[&str]| -> Vec<MenuItem> {
        ids.iter().map(|id| if *id == "-" { MenuItem::separator() } else { command::menu_item(id) }).collect()
    };
    let mut file = items(&["document.new", "document.from-clipboard", "document.open"]);
    let recent = ws.recent.get();
    if !recent.is_empty() {
        file.push(MenuItem::separator());
        file.extend(recent.into_iter().map(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            MenuItem::new(name, move || commands::open_dropped(ws, std::slice::from_ref(&path)))
        }));
    }
    file.extend(items(&[
        "-",
        "document.save",
        "document.save-as",
        "document.export",
        "document.quick-export",
        "-",
        "document.close",
        "-",
        "app.quit",
    ]));
    let mut filter = Vec::new();
    for (i, g) in ["Blur", "Sharpen", "Noise", "Stylize"].iter().enumerate() {
        if i > 0 {
            filter.push(MenuItem::separator());
        }
        filter.extend(
            dialogs::FILTERS
                .iter()
                .filter(|f| f.group == *g)
                .map(|f| command::menu_item(&format!("filter.{}", f.id))),
        );
    }
    vec![
        AppMenu::new("File", file),
        AppMenu::new(
            "Edit",
            items(&[
                "edit.undo",
                "edit.redo",
                "-",
                "edit.cut",
                "edit.copy",
                "edit.copy-merged",
                "edit.paste",
                "edit.clear",
                "-",
                "edit.fill",
                "-",
                "color.swap",
                "color.reset",
                "-",
                "palette.open",
            ]),
        ),
        AppMenu::new(
            "Image",
            items(&[
                "image.size",
                "image.crop",
                "-",
                "image.rotate-cw",
                "image.rotate-ccw",
                "image.flip-h",
                "image.flip-v",
                "-",
                "image.auto-levels",
                "image.invert",
                "image.desaturate",
                "-",
                "image.flatten",
            ]),
        ),
        AppMenu::new(
            "Layer",
            items(&[
                "layer.new",
                "layer.duplicate",
                "layer.merge-down",
                "-",
                "layer.raise",
                "layer.lower",
                "-",
                "layer.delete",
            ]),
        ),
        AppMenu::new("Select", items(&["select.all", "select.none", "select.invert", "-", "select.feather"])),
        AppMenu::new("Filter", filter),
        AppMenu::new(
            "View",
            items(&[
                "view.zoom-in",
                "view.zoom-out",
                "view.fit",
                "view.actual",
                "-",
                "view.transparency",
                "view.reset-panels",
            ]),
        ),
    ]
}

// ===========================================================================
// Chrome
// ===========================================================================

fn title_bar(ws: Workspace) -> impl IntoElement {
    let t = use_theme();
    let title = ws.doc().map(|d| (d.name.get(), d.dirty()));
    // Centred between the menus and the search box, so it never covers them.
    let centered = div().flex_1().min_w_0().flex().justify_center().text_color(t.muted).children(title.map(
        |(name, dirty)| {
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(div().min_w_0().truncate().child(name))
                .when(dirty, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(t.muted)))
        },
    ));
    div()
        .relative()
        .h(px(34.))
        .flex_none()
        .flex()
        .items_center()
        .px_2()
        .gap_2()
        .bg(t.surface)
        .border_b_1()
        .border_color(t.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .pr_2()
                .child(div().text_color(t.accent).child(icon(Icon::Sparkles)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Prism")),
        )
        .child(div().flex_none().child(menu_bar()))
        .child(centered)
        .child(
            div()
                .id("search")
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .w(px(220.))
                .h(px(24.))
                .px_2()
                .rounded_md()
                .bg(t.background)
                .border_1()
                .border_color(t.border)
                .text_color(t.muted)
                .text_xs()
                .cursor_pointer()
                .on_click(|_, _, _| command::trigger("palette.open", Args::new()))
                .child(icon(Icon::Search).size(px(13.)))
                .child(div().flex_1().child("Search commands"))
                .child(command::format_keys("mod-shift-p")),
        )
}

/// The options of the current tool, above the canvas.
fn options_bar(ws: Workspace, canvas: canvas::CanvasState) -> impl IntoElement {
    let t = use_theme();
    let tool = ws.tool.get();
    let sep = || div().w(px(1.)).h(px(18.)).bg(t.border);
    let hint = |text: &'static str| div().text_xs().text_color(t.muted).child(text);
    let field =
        |id: &'static str, label: &'static str, s: Signal<f32>, min: f32, max: f32, suffix: &'static str| {
            // Fractions get two decimals; pixel counts none.
            let (digits, step) = if max <= 1. { (2, 0.01) } else { (0, 1.) };
            let input =
                number_field(id, s).label(label).range(min, max).suffix(suffix).precision(digits).step(step);
            div().w(px(132.)).child(input)
        };
    let row = || div().flex().items_center().gap_3();
    let options: AnyElement = match tool {
        Tool::Brush | Tool::Eraser => row()
            .child(field("opt-size", "Size", ws.brush.size, 1., 1000., "px"))
            .child(field("opt-hardness", "Hardness", ws.brush.hardness, 0., 1., ""))
            .child(field("opt-flow", "Flow", ws.brush.flow, 0.01, 1., ""))
            .child(field("opt-spacing", "Spacing", ws.brush.spacing, 0.02, 1., ""))
            .child(hint("[ and ] resize"))
            .into_any_element(),
        Tool::Marquee | Tool::Ellipse | Tool::Lasso => row()
            .child(segmented(
                "combine",
                ws.combine,
                [
                    (Combine::Replace, "New"),
                    (Combine::Add, "Add"),
                    (Combine::Subtract, "Subtract"),
                    (Combine::Intersect, "Intersect"),
                ],
            ))
            .child(sep())
            .child(field("opt-feather", "Feather", ws.select.feather, 0., 250., "px"))
            .child(hint("Shift adds · Alt subtracts · both intersect"))
            .into_any_element(),
        Tool::Crop => match canvas.crop.get() {
            Some(r) => {
                let (_, _, w, h) = r.normalized();
                row()
                    .child(div().text_xs().child(format!("{w:.0} × {h:.0} px")))
                    .child(
                        button("crop-apply", "Apply", Variant::Primary)
                            .on_click(|_, _, _| command::trigger("crop.apply", Args::new())),
                    )
                    .child(
                        button("crop-cancel", "Cancel", Variant::Ghost)
                            .on_click(move |_, _, _| canvas.crop.set(None)),
                    )
                    .child(hint("Enter applies · Esc cancels"))
                    .into_any_element()
            }
            None => hint("Drag over the image to choose what to keep").into_any_element(),
        },
        Tool::Fill => row()
            .child(field("opt-tolerance", "Tolerance", ws.select.tolerance, 0., 255., ""))
            .child(hint("Fills the connected area of similar colour"))
            .into_any_element(),
        Tool::Gradient => row()
            .child(div().w(px(320.)).child(gradient_editor(
                "opt-gradient",
                ws.gradient,
                ws.gradient_selected,
            )))
            .child(hint("Drag across the image"))
            .into_any_element(),
        Tool::Picker => {
            hint("Click to pick the foreground colour · Alt+click for the background").into_any_element()
        }
        Tool::Move => hint("Drag to move the active layer").into_any_element(),
        Tool::Hand => hint("Drag to pan · middle or right drag pans with any tool").into_any_element(),
        Tool::Zoom => row()
            .child(hint("Click to zoom in · Alt+click to zoom out"))
            .child(
                icon_button("opt-fit", Icon::Maximize, "Fit on screen", false)
                    .on_click(|_, _, _| command::trigger("view.fit", Args::new())),
            )
            .into_any_element(),
    };
    div()
        .h(px(40.))
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .bg(t.surface)
        .border_b_1()
        .border_color(t.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icon(tool.icon()))
                .child(div().font_weight(FontWeight::MEDIUM).child(tool.label())),
        )
        .child(sep())
        .child(options)
}

fn toolbar(ws: Workspace) -> impl IntoElement {
    let t = use_theme();
    let current = ws.tool.get();
    let (fg, bg) = (ws.color.get(), ws.secondary.get());
    let tool_button = move |tool: Tool| {
        let tip = format!("{} ({})", tool.label(), command::format_keys(tool.key()));
        icon_button(SharedString::from(format!("tool-{}", tool.id())), tool.icon(), tip, current == tool)
            .on_click(move |_, _, _| command::trigger(&format!("tool.{}", tool.id()), Args::new()))
    };
    let swatch =
        |c: Hsla| div().size(px(22.)).rounded_sm().border_1().border_color(hsla(0., 0., 1., 0.5)).bg(c);
    div()
        .w(px(68.))
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .py_2()
        .bg(t.surface)
        .border_r_1()
        .border_color(t.border)
        .children(Tool::GROUPS.iter().enumerate().map(move |(i, group)| {
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap_1()
                .w(px(60.))
                .when(i > 0, |d| d.pt_2().border_t_1().border_color(t.border))
                .children(group.iter().map(|tool| tool_button(*tool)))
        }))
        .child(div().flex_1())
        // Foreground over background; click swaps.
        .child(
            div()
                .id("colors")
                .relative()
                .size(px(38.))
                .cursor_pointer()
                .tooltip(tooltip("Foreground / background (X swaps, D resets)"))
                .on_click(|_, _, _| command::trigger("color.swap", Args::new()))
                .child(div().absolute().right_0().bottom_0().child(swatch(bg)))
                .child(div().absolute().left_0().top_0().child(swatch(fg))),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .child(
                    icon_button("colors-swap", Icon::ArrowLeftRight, "Swap colours (X)", false)
                        .on_click(|_, _, _| command::trigger("color.swap", Args::new())),
                )
                .child(
                    icon_button("colors-reset", Icon::RotateCcw, "Default colours (D)", false)
                        .on_click(|_, _, _| command::trigger("color.reset", Args::new())),
                ),
        )
}

/// A strip of panel icons beside the docks: click one to show that panel.
fn rail(panels: Dock) -> impl IntoElement {
    let t = use_theme();
    let layout = panels.layout().get();
    let entries = [
        ("properties", Icon::SlidersHorizontal, "Properties"),
        ("adjustments", Icon::Contrast, "Adjustments"),
        ("color", Icon::Palette, "Color"),
        ("swatches", Icon::SwatchBook, "Swatches"),
        ("navigator", Icon::Compass, "Navigator"),
        ("histogram", Icon::ChartColumn, "Histogram"),
        ("layers", Icon::Layers, "Layers"),
        ("history", Icon::History, "History"),
    ];
    div()
        .w(px(36.))
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .py_2()
        .bg(t.surface)
        .border_r_1()
        .border_color(t.border)
        .children(entries.into_iter().enumerate().map(move |(i, (tab, ic, label))| {
            div().when(i == 2 || i == 6, |d| d.mt_1().pt_2().border_t_1().border_color(t.border)).child(
                icon_button(SharedString::from(format!("rail-{tab}")), ic, label, layout.is_front(tab))
                    .on_click(move |_, _, _| panels.show(tab)),
            )
        }))
}

fn document_tabs(ws: Workspace, safety: Safety) -> impl IntoElement {
    let t = use_theme();
    let tabs: Vec<(Option<u64>, String)> = ws
        .docs
        .get()
        .iter()
        .map(|d| {
            let layer = d.active_layer().map(|l| l.name).unwrap_or_default();
            let dirty = if d.dirty() { "*" } else { "" };
            (Some(d.id), format!("{} @ {:.0}% ({layer}, RGB/8){dirty}", d.name.get(), d.view.zoom() * 100.))
        })
        .collect();
    div().flex_none().bg(t.surface).child(
        tab_bar("docs", ws.current, tabs)
            .document()
            .on_close(move |id: Option<u64>| {
                if let Some(id) = id {
                    safety.close(id);
                }
            })
            .trailing(
                icon_button("docs-new", Icon::Plus, "New document", false)
                    .on_click(|_, _, _| command::trigger("document.new", Args::new())),
            ),
    )
}

fn welcome(ws: Workspace) -> impl IntoElement {
    let t = use_theme();
    let action = |id: &'static str, ic: Icon, label: &'static str, cmd: &'static str, keys: &'static str| {
        div()
            .id(id)
            .w(px(260.))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(t.surface))
            .on_click(move |_, _, _| command::trigger(cmd, Args::new()))
            .child(div().text_color(t.accent).child(icon(ic)))
            .child(div().flex_1().child(label))
            .child(div().text_xs().text_color(t.muted).child(command::format_keys(keys)))
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .bg(hsla(0., 0., 0.145, 1.))
        .child(div().text_color(t.muted).child(icon(Icon::Image).size(px(48.))))
        .child(div().text_lg().font_weight(FontWeight::MEDIUM).pb_2().child("No document open"))
        .child(action("welcome-new", Icon::Plus, "New document", "document.new", "mod-n"))
        .child(action("welcome-open", Icon::FolderOpen, "Open image…", "document.open", "mod-o"))
        .children(ws.recent.get().into_iter().enumerate().map(|(i, path)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            div()
                .id(("recent", i))
                .w(px(260.))
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .truncate()
                .text_color(t.muted)
                .hover(move |s| s.bg(t.surface).text_color(t.text))
                .on_click(move |_, _, _| commands::open_dropped(ws, std::slice::from_ref(&path)))
                .child(name)
        }))
}

/// What the panel of this name shows.
fn panel(ws: Workspace, name: &str) -> AnyElement {
    let body: AnyElement = match (name, ws.doc()) {
        ("color", _) => panels::color_panel(ws).into_any_element(),
        ("swatches", _) => panels::swatches(ws).into_any_element(),
        (_, None) => div().into_any_element(),
        // These scroll by themselves.
        ("adjustments", Some(doc)) => return panels::adjustments(doc).into_any_element(),
        ("history", Some(doc)) => return panels::history_panel(doc).into_any_element(),
        ("layers", Some(doc)) => return panels::layers_panel(ws, doc).into_any_element(),
        ("navigator", Some(doc)) => panels::navigator(doc).into_any_element(),
        ("histogram", Some(doc)) => panels::histogram_panel(doc).into_any_element(),
        (_, Some(doc)) => div()
            .child(properties::properties(doc))
            .when(matches!(ws.tool.get(), Tool::Brush | Tool::Eraser), |d| {
                d.child(
                    div()
                        .px_3()
                        .pb_3()
                        .child(properties::header(ws.tool.get().icon(), "Brush"))
                        .child(div().pt_2().child(inspector("brush", ws.brush))),
                )
            })
            .into_any_element(),
    };
    div()
        .id(SharedString::from(format!("{name}-scroll")))
        .size_full()
        .overflow_y_scroll()
        .child(body)
        .into_any_element()
}

fn status_bar(ws: Workspace) -> impl IntoElement {
    let t = use_theme();
    let item = move |text: String| div().pl_3().border_l_1().border_color(t.border).child(text);
    let mut items: Vec<Div> = Vec::new();
    let mut zoom = None;
    if let Some(doc) = ws.doc() {
        let (w, h) = doc.size.get();
        zoom = Some(
            div().w(px(72.)).child(
                number_field(
                    SharedString::from(format!("status-zoom-{}", doc.id)),
                    panels::zoom_percent(doc),
                )
                .range(1., 3200.)
                .suffix("%"),
            ),
        );
        items.push(item("RGB Color · 8 bit".into()));
        items.push(item(format!("{w} × {h} px")));
        let n = doc.layers.with(Vec::len);
        items.push(item(format!("{n} layer{}", if n == 1 { "" } else { "s" })));
        if let Some((x, y)) =
            doc.cursor.get().filter(|(x, y)| *x >= 0. && *y >= 0. && *x < w as f32 && *y < h as f32)
        {
            items.push(item(format!("X {:.0}  Y {:.0}", x.floor(), y.floor())));
        }
        if let Some((_, _, sw, sh)) = doc.selection_bounds.get() {
            items.push(item(format!("Selection {sw} × {sh}")));
        }
    }
    let (composited, cached) = ws.tile_stats.get();
    div()
        .h(t.scaled(34.))
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .bg(t.surface)
        .border_t_1()
        .border_color(t.border)
        .text_color(t.muted)
        .children(zoom)
        .children(items)
        .child(item(ws.message.get()).flex_1().truncate())
        .child(div().child(format!("tiles: {composited} drawn, {cached} cached")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doc::Doc;
    use ripplet::automation::handle_mcp;
    use ripplet::gpui;
    use ripplet::testing::{click, drag, mount_app, press, settle};
    use ripplet_prism::engine::Blend;
    use std::sync::Arc;

    fn painted(doc: Doc, id: u64) -> usize {
        let (w, h) = doc.dims();
        let (transparent, _, _) = doc.find(id).unwrap().raster.stats();
        (w * h) as usize - transparent
    }

    fn setup(
        cx: &mut gpui::TestAppContext,
        w: u32,
        h: u32,
    ) -> (Workspace, Doc, &mut gpui::VisualTestContext) {
        let ws = Workspace::new();
        let doc = ws.new_document(None, (w, h), false);
        let cx = mount_app(cx, move || app(ws));
        (ws, doc, cx)
    }

    #[gpui::test]
    fn panels_can_be_rearranged_and_reset(cx: &mut gpui::TestAppContext) {
        let (_, _, cx) = setup(cx, 200, 100);
        assert!(ripplet::testing::exists(cx, "panels-group-color"));
        // The strip of icons brings a panel to the front, wherever it is.
        ripplet::testing::click(cx, "rail-navigator");
        settle(cx);
        assert!(ripplet::testing::exists(cx, "panels-group-navigator"));
        // Layers, dropped at the bottom of Properties, gets a place there.
        let from = cx.debug_bounds("panels-tab-layers").unwrap().center();
        let to = cx.debug_bounds("panels-group-properties").unwrap();
        let to = to.origin + gpui::point(to.size.width / 2., to.size.height - px(4.));
        let none = gpui::Modifiers::none();
        cx.simulate_mouse_down(from, gpui::MouseButton::Left, none);
        for i in 1..=4 {
            cx.simulate_mouse_move(from + (to - from) * (i as f32 / 4.), gpui::MouseButton::Left, none);
            settle(cx);
        }
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, none);
        settle(cx);
        assert!(ripplet::testing::exists(cx, "panels-group-layers"));
        assert!(ripplet::testing::exists(cx, "panels-group-history"), "left behind, now in front");
        cx.update(|_, _| command::run("view.reset-panels", Args::new())).unwrap();
        settle(cx);
        assert!(!ripplet::testing::exists(cx, "panels-group-history"));
    }

    #[gpui::test]
    fn closing_a_document_frees_its_state(cx: &mut gpui::TestAppContext) {
        let (ws, _, cx) = setup(cx, 200, 100);
        let second = ws.new_document(None, (64, 64), false);
        settle(cx);
        let zoom = panels::zoom_percent(second);
        assert!(zoom.is_alive() && second.view.guides().is_alive());
        ws.close(second.id);
        settle(cx);
        assert!(!zoom.is_alive(), "the status bar's zoom signal went with the document");
        assert!(!second.view.guides().is_alive(), "the document's own state was freed");
        // A new document can't reuse a stale cache entry.
        let third = ws.new_document(None, (64, 64), false);
        assert!(panels::zoom_percent(third).is_alive());
    }

    #[gpui::test]
    fn brushing_paints_the_active_layer_and_undo_restores_it(cx: &mut gpui::TestAppContext) {
        let (ws, doc, cx) = setup(cx, 400, 300);
        let before = doc.find(2).unwrap().raster.clone();
        drag(cx, "canvas", (0.3, 0.4), (0.7, 0.6), 12);
        assert!(painted(doc, 2) > 500, "the stroke painted pixels");
        assert_eq!(painted(doc, 1), 400 * 300, "the background is untouched");
        assert_eq!(doc.history.steps(), ["Brush stroke"], "one undo step per stroke");
        doc.history.undo();
        assert!(Arc::ptr_eq(&doc.find(2).unwrap().raster, &before), "undo restores the same pixels");

        // Tools switch by key; the eraser is a separate undo step.
        drag(cx, "canvas", (0.3, 0.5), (0.7, 0.5), 8);
        let after_paint = painted(doc, 2);
        press(cx, "e");
        assert_eq!(ws.tool.get_untracked(), Tool::Eraser);
        drag(cx, "canvas", (0.3, 0.5), (0.7, 0.5), 8);
        assert!(painted(doc, 2) < after_paint);
        assert_eq!(doc.history.steps().len(), 2);
    }

    #[gpui::test]
    fn multi_segment_stroke_is_one_undo_step(cx: &mut gpui::TestAppContext) {
        let (_ws, doc, cx) = setup(cx, 400, 300);
        let before = doc.find(2).unwrap().raster.clone();
        drag(cx, "canvas", (0.2, 0.3), (0.8, 0.7), 30);
        assert_eq!(doc.history.steps(), ["Brush stroke"], "many segments, one undo step");
        let after = doc.find(2).unwrap().raster.clone();
        let painted_after = painted(doc, 2);
        assert!(painted_after > 500, "the multi-segment stroke painted pixels");
        assert!(doc.history.undo());
        assert!(Arc::ptr_eq(&doc.find(2).unwrap().raster, &before), "undo restores the before raster");
        assert_eq!(painted(doc, 2), 0, "the layer is transparent again");
        assert!(doc.history.redo());
        assert_eq!(painted(doc, 2), painted_after, "redo restores the painted pixels");
        assert_eq!(doc.find(2).unwrap().raster.data(), after.data());
        assert_eq!(doc.history.steps(), ["Brush stroke"]);
    }

    #[gpui::test]
    fn selections_confine_painting(cx: &mut gpui::TestAppContext) {
        let (ws, doc, cx) = setup(cx, 400, 300);
        press(cx, "m");
        assert_eq!(ws.tool.get_untracked(), Tool::Marquee);
        drag(cx, "canvas", (0.1, 0.1), (0.5, 0.5), 6);
        let (x, y, w, h) = doc.selection.get_untracked().expect("a selection").bounds().unwrap();
        assert!(w > 50 && h > 50, "selected {x},{y} {w}×{h}");
        command::run("edit.fill", Args::new().with("color", "#ff0000")).unwrap();
        let r = doc.find(2).unwrap().raster;
        assert_eq!(r.pixel(x + w / 2, y + h / 2)[0], 255, "inside is filled");
        assert_eq!(r.pixel(390, 290)[3], 0, "outside is untouched");
        press(cx, "secondary-d"); // Cmd on macOS, Ctrl elsewhere
        assert!(doc.selection.get_untracked().is_none());
        doc.history.undo();
        assert!(doc.selection.get_untracked().is_some(), "deselect is undoable");
    }

    #[gpui::test]
    fn locked_layers_refuse_paint_and_layers_reorder(cx: &mut gpui::TestAppContext) {
        let (_ws, doc, cx) = setup(cx, 300, 200);
        // New layer goes above the active one and becomes active.
        click(cx, "layer-add");
        assert_eq!(doc.active.get_untracked(), 3);
        doc.edit_layer(3, |l| l.locked = true);
        drag(cx, "canvas", (0.3, 0.4), (0.7, 0.6), 6);
        assert_eq!(painted(doc, 3), 0, "locked layers refuse paint");
        let order = || doc.layers.with_untracked(|ls| ls.iter().map(|l| l.id).collect::<Vec<_>>());
        assert_eq!(order(), [1, 2, 3]);
        command::run("layer.lower", Args::new()).unwrap();
        assert_eq!(order(), [1, 3, 2]);
        doc.history.undo();
        assert_eq!(order(), [1, 2, 3]);
    }

    #[gpui::test]
    fn documents_open_in_tabs_with_separate_histories(cx: &mut gpui::TestAppContext) {
        let (ws, first, _cx) = setup(cx, 200, 100);
        command::run("draw.rect", Args::new().with("x", 0).with("y", 0).with("w", 50).with("h", 50)).unwrap();
        let second = ws.new_document(Some("Second".into()), (64, 64), true);
        assert_eq!(ws.current.get_untracked(), Some(second.id));
        assert!(!second.history.can_undo());
        assert!(command::run("edit.undo", Args::new()).is_err(), "nothing to undo in the shown document");
        assert!(first.history.can_undo());
        command::run("document.close", Args::new()).unwrap();
        assert_eq!(ws.current.get_untracked(), Some(first.id));
    }

    #[gpui::test]
    fn adjustment_layers_change_the_image_without_touching_pixels(cx: &mut gpui::TestAppContext) {
        let (_ws, doc, _cx) = setup(cx, 64, 64);
        let reply = command::run(
            "layer.new-adjustment",
            Args::new().with("adjustment", command::json!({ "kind": "invert" })),
        )
        .unwrap();
        let id = reply["id"].as_u64().unwrap();
        assert!(doc.find(id).unwrap().is_adjustment());
        assert_eq!(doc.flattened().pixel(10, 10), [0, 0, 0, 255], "white background, inverted");
        assert_eq!(doc.find(1).unwrap().raster.pixel(10, 10), [255; 4], "pixels unchanged");
        // Painting an adjustment layer is refused.
        assert!(
            command::run("draw.rect", Args::new().with("x", 0).with("y", 0).with("w", 5).with("h", 5))
                .is_err()
        );
        doc.history.undo();
        assert_eq!(doc.flattened().pixel(10, 10), [255; 4]);
    }

    #[gpui::test]
    fn documents_save_and_load_with_layers(cx: &mut gpui::TestAppContext) {
        let (ws, doc, cx) = setup(cx, 80, 60);
        let ellipse =
            Args::new().with("cx", 40).with("cy", 30).with("rx", 10).with("ry", 10).with("color", "#00ff00");
        command::run("draw.ellipse", ellipse).unwrap();
        command::run("layer.set", Args::new().with("blend", "multiply").with("opacity", 0.5)).unwrap();
        let posterize = command::json!({ "kind": "posterize", "levels": 4 });
        command::run("layer.new-adjustment", Args::new().with("adjustment", posterize)).unwrap();
        let path = std::env::temp_dir().join(format!("prism-test-{}.prism", std::process::id()));
        command::run("document.save", Args::new().with("path", path.display().to_string())).unwrap();
        settle(cx);
        assert!(!untrack(|| doc.dirty()));
        let loaded = commands::open_path(ws, &path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(loaded.dims(), (80, 60));
        let (a, b) = (doc.layers.get_untracked(), loaded.layers.get_untracked());
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert_eq!(
                (a.name.as_str(), a.blend, a.opacity, a.is_adjustment()),
                (b.name.as_str(), b.blend, b.opacity, b.is_adjustment())
            );
            assert_eq!(a.raster.data(), b.raster.data(), "{}", a.name);
        }
        assert_eq!(doc.flattened().data(), loaded.flattened().data());
    }

    #[gpui::test]
    fn filter_dialogs_preview_then_apply(cx: &mut gpui::TestAppContext) {
        let (ws, doc, cx) = setup(cx, 120, 80);
        command::run("draw.rect", Args::new().with("x", 40).with("y", 20).with("w", 40).with("h", 40))
            .unwrap();
        let painted_before = doc.find(2).unwrap().raster.clone();
        // From a menu or the palette, a filter with settings opens its dialog
        // and previews on the layer without changing it.
        command::trigger("filter.gaussian-blur", Args::new());
        cx.run_until_parked();
        assert!(ripplet::testing::exists(cx, "filter-radius"), "the dialog shows its settings");
        let (id, preview) = doc.preview.get_untracked().expect("a live preview");
        assert_eq!(id, 2);
        assert_ne!(preview.data(), painted_before.data(), "the preview is blurred");
        assert!(
            Arc::ptr_eq(&doc.find(2).unwrap().raster, &painted_before),
            "the layer is untouched until Apply"
        );
        click(cx, "dialog-ok");
        assert!(doc.preview.get_untracked().is_none());
        assert_eq!(doc.history.steps().last().map(|s| s.to_string()).as_deref(), Some("Gaussian Blur"));
        assert_ne!(doc.find(2).unwrap().raster.data(), painted_before.data());

        // File › New opens a dialog; Create adds a document.
        command::trigger("document.new", Args::new());
        cx.run_until_parked();
        click(cx, "dialog-ok");
        assert_eq!(ws.docs.get_untracked().len(), 2);
    }

    #[test]
    fn file_arguments_skip_automation_flags() {
        let args =
            ["a.png", "--run", "layer.new", "{\"name\": \"x\"}", "--mcp", "b.prism", "--run", "view.fit"];
        assert_eq!(image_args(args.iter().map(|s| s.to_string())), ["a.png", "b.prism"]);
    }

    #[gpui::test]
    fn agents_edit_over_mcp(cx: &mut gpui::TestAppContext) {
        let (_ws, doc, _cx) = setup(cx, 200, 100);
        let call = |name: &str, args: command::Value| {
            let reply = handle_mcp(&command::json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }))
            .unwrap();
            let result = &reply["result"];
            assert_eq!(result["isError"], false, "{name}: {result}");
            result["content"][0]["text"].as_str().unwrap().to_owned()
        };
        let created = call("layer_new", command::json!({ "name": "Sun" }));
        assert_eq!(created, r#"{"id":3}"#);
        call("draw_ellipse", command::json!({ "cx": 100, "cy": 50, "rx": 20, "ry": 20, "color": "#ff0000" }));
        let stats = call("canvas_stats", command::json!({}));
        assert!(stats.contains("\"mean\":\"#ff0000"), "{stats}");
        call("layer_set", command::json!({ "blend": "multiply", "opacity": 0.5 }));
        let layer = doc.find(3).unwrap();
        assert_eq!((layer.blend, layer.opacity), (Blend::Multiply, 0.5));
        // Filters run directly for agents (no dialog), inside the selection.
        call("select_rect", command::json!({ "x": 0, "y": 0, "w": 100, "h": 100 }));
        call("filter_gaussian-blur", command::json!({ "radius": 3 }));
        assert_eq!(doc.history.steps().last().map(|s| s.to_string()).as_deref(), Some("Gaussian Blur"));
        // Bad input is a tool error the agent can read, not a crash.
        let reply = handle_mcp(&command::json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "layer_set", "arguments": { "blend": "sparkle" } }
        }))
        .unwrap();
        assert_eq!(reply["result"]["isError"], true);
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().contains("unknown blend mode"));
    }

    #[gpui::test]
    fn the_image_stays_fitted_as_the_window_changes_size(cx: &mut gpui::TestAppContext) {
        let (_ws, doc, cx) = setup(cx, 1600, 1000);
        for width in [1480., 1000., 1300.] {
            cx.simulate_resize(gpui::size(px(width), px(800.)));
            settle(cx);
            let map = doc.view.map();
            let (vw, vh) = map.view;
            let fitted = ((vw - 56.) / 1600.).min((vh - 56.) / 1000.);
            assert!((map.zoom - fitted).abs() < 1e-4, "window {width}: {vw} × {vh}");
        }
        // Zooming by hand ends that.
        command::trigger("view.actual", Args::new());
        cx.simulate_resize(gpui::size(px(1100.), px(800.)));
        settle(cx);
        assert_eq!(doc.view.zoom(), 1.);
    }

    /// A folder of its own for one test, removed afterwards.
    struct Folder(std::path::PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("prism-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn scribble() {
        command::run("draw.rect", Args::new().with("x", 10).with("y", 10).with("w", 20).with("h", 20))
            .unwrap();
    }

    #[gpui::test]
    fn closing_unsaved_work_asks_first(cx: &mut gpui::TestAppContext) {
        let folder = Folder::new("close");
        let (ws, doc, cx) = setup(cx, 100, 80);
        let other = ws.new_document(None, (50, 50), false);
        scribble();
        settle(cx);
        // Escape and Cancel keep it; nothing is lost.
        for leave in ["escape", "unsaved-cancel"] {
            press(cx, "ctrl-w");
            assert!(ripplet::testing::exists(cx, "unsaved-save"), "it asks");
            if leave == "escape" {
                press(cx, leave)
            } else {
                click(cx, "unsaved-cancel")
            }
            assert!(!ripplet::testing::exists(cx, "unsaved-save"));
            assert_eq!(ws.docs.get_untracked().len(), 2);
        }
        // Save asks where, saves, and closes.
        press(cx, "ctrl-w");
        click(cx, "unsaved-save");
        let path = folder.0.join("drawing.prism");
        let to = path.clone();
        cx.simulate_new_path_selection(move |_| Some(to));
        settle(cx);
        assert_eq!(ws.docs.get_untracked(), [doc], "saved and closed");
        assert!(ws.find(other.id).is_err());
        // An unchanged document closes at once; Don't save drops changes.
        let back = commands::open_path(ws, &path).unwrap();
        settle(cx);
        press(cx, "ctrl-w");
        assert!(ws.find(back.id).is_err());
        let last = commands::open_path(ws, &path).unwrap();
        scribble();
        settle(cx);
        press(cx, "ctrl-w");
        click(cx, "unsaved-discard");
        assert!(ws.find(last.id).is_err());
        // Agents can't lose work by accident either.
        let doc = ws.new_document(None, (50, 50), false);
        scribble();
        let close = |args: command::Value| {
            handle_mcp(&command::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "document_close", "arguments": args } }))
            .unwrap()["result"]["isError"]
                .clone()
        };
        assert_eq!(close(command::json!({})), true);
        assert!(ws.find(doc.id).is_ok());
        assert_eq!(close(command::json!({ "discard": true })), false);
        assert!(ws.find(doc.id).is_err());
    }

    #[gpui::test]
    fn quitting_asks_about_every_unsaved_document(cx: &mut gpui::TestAppContext) {
        let folder = Folder::new("quit");
        let (ws, first, cx) = setup(cx, 100, 80);
        scribble();
        let clean = ws.new_document(None, (50, 50), false);
        let second = ws.new_document(None, (50, 50), false);
        scribble();
        commands::save_to(ws, second, &folder.0.join("second.prism")).unwrap();
        scribble();
        settle(cx);
        assert!(!cx.simulate_close(), "the window stays open");
        settle(cx);
        assert_eq!(ws.current.get_untracked(), Some(first.id), "it shows what it asks about");
        click(cx, "unsaved-discard");
        settle(cx);
        assert_eq!(ws.current.get_untracked(), Some(second.id), "then asks about the next");
        assert!(ripplet::testing::exists(cx, "unsaved-save"));
        // Nothing is closed until the end: cancelling now keeps all three.
        click(cx, "unsaved-cancel");
        assert_eq!(ws.docs.get_untracked(), [first, clean, second]);
        press(cx, "ctrl-q");
        click(cx, "unsaved-discard");
        click(cx, "unsaved-save");
        settle(cx);
        assert!(untrack(|| !second.dirty()), "saved to its own file, without asking where");
        assert!(!ripplet::testing::exists(cx, "unsaved-save"), "no more questions");
    }

    #[gpui::test]
    fn copy_cut_and_paste(cx: &mut gpui::TestAppContext) {
        let (ws, doc, cx) = setup(cx, 100, 80);
        press(cx, "ctrl-c");
        assert!(cx.read_from_clipboard().is_none(), "an empty layer copies nothing");
        let red = Args::new().with("x", 0).with("y", 0).with("w", 60).with("h", 60).with("color", "#ff0000");
        command::run("draw.rect", red).unwrap();
        command::run("select.rect", Args::new().with("x", 50).with("y", 20).with("w", 30).with("h", 10))
            .unwrap();
        settle(cx);
        press(cx, "ctrl-c");
        press(cx, "ctrl-v");
        settle(cx);
        // Pasting lands where it was copied from, on a layer of its own.
        let pasted = doc.active_layer().unwrap();
        assert_eq!((pasted.id, painted(doc, pasted.id)), (3, 10 * 10));
        assert_eq!(pasted.raster.pixel(50, 20), [255, 0, 0, 255]);
        assert_eq!(pasted.raster.pixel(49, 20)[3], 0);
        press(cx, "ctrl-z");
        assert_eq!(doc.layers.get_untracked().len(), 2, "one undo step");

        // Cut takes it out of the layer; merged copies what you see.
        press(cx, "ctrl-x");
        settle(cx);
        assert_eq!(painted(doc, 2), 60 * 60 - 10 * 10);
        press(cx, "ctrl-shift-c");
        settle(cx);
        command::run("document.from-clipboard", Args::new()).unwrap();
        settle(cx);
        let new = ws.require().unwrap();
        assert_eq!(new.dims(), (30, 10));
        assert_eq!(new.find(1).unwrap().raster.pixel(0, 0), [255; 4], "the white background, too");

        // An image from another app is centred. Larger than the canvas, it
        // asks first.
        let image = ripplet_prism::engine::Raster::filled(40, 4, [0, 0, 255, 255]).to_png();
        let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, image);
        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
        press(cx, "ctrl-v");
        settle(cx);
        press(cx, "escape");
        assert!(!ripplet::testing::exists(cx, "paste-cut"));
        assert_eq!(new.layers.get_untracked().len(), 1, "Escape pastes nothing");
        press(cx, "ctrl-v");
        settle(cx);
        click(cx, "paste-enlarge");
        assert_eq!(new.dims(), (40, 10));
        assert_eq!(painted(new, new.active.get_untracked()), 40 * 4, "all of it");
        let old = new.find(1).unwrap().raster;
        assert_eq!((old.pixel(4, 0)[3], old.pixel(5, 0)[3]), (0, 255), "the image stays in the middle");
        press(cx, "ctrl-z");
        assert_eq!((new.dims(), new.layers.get_untracked().len()), ((30, 10), 1), "one undo step");
        press(cx, "ctrl-v");
        settle(cx);
        click(cx, "paste-cut");
        let layer = new.active_layer().unwrap();
        assert_eq!(new.dims(), (30, 10));
        assert_eq!(painted(new, layer.id), 30 * 4);
        assert_eq!((layer.raster.pixel(0, 3)[3], layer.raster.pixel(0, 2)[3]), (255, 0));
        // Text isn't an image: it says so instead of doing nothing.
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("words".into()));
        press(cx, "ctrl-v");
        settle(cx);
        assert_eq!(new.layers.get_untracked().len(), 2);
    }

    #[gpui::test]
    fn files_open_replace_the_blank_document_and_are_remembered(cx: &mut gpui::TestAppContext) {
        let folder = Folder::new("files");
        let (ws, blank, cx) = setup(cx, 100, 80);
        let png = folder.0.join("a.png");
        std::fs::write(&png, ripplet_prism::engine::Raster::filled(8, 6, [1, 2, 3, 255]).to_png()).unwrap();
        commands::open_dropped(ws, &[png.clone(), folder.0.join("missing.png")]);
        settle(cx);
        let doc = ws.require().unwrap();
        assert_eq!((doc.dims(), ws.docs.get_untracked().len()), ((8, 6), 1), "the unused blank made way");
        assert!(ws.find(blank.id).is_err());
        assert_eq!(ws.recent.get_untracked(), std::slice::from_ref(&png), "only what opened");
        // Saving replaces the file whole and leaves nothing else behind.
        let saved = commands::save_to(ws, doc, &folder.0.join("a.v2.prism")).unwrap();
        command::run("image.invert", Args::new()).unwrap();
        commands::save_to(ws, doc, &saved).unwrap();
        assert_eq!(ws.recent.get_untracked(), [saved.clone(), png]);
        let again = commands::open_path(ws, &saved).unwrap();
        assert_eq!(again.flattened().pixel(0, 0), [254, 253, 252, 255]);
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 2, "no leftovers");
        // A failed save keeps the document unsaved.
        command::run("image.invert", Args::new()).unwrap();
        assert!(commands::save_to(ws, again, &folder.0.join("no/such/folder.prism")).is_err());
        assert!(untrack(|| again.dirty()));
    }

    /// Saving works on a copy: what changes meanwhile is still unsaved, and
    /// quitting waits for the file.
    #[gpui::test]
    fn saving_in_the_background_loses_nothing(cx: &mut gpui::TestAppContext) {
        let folder = Folder::new("background");
        let (ws, doc, cx) = setup(cx, 100, 80);
        let path = folder.0.join("a.prism");
        scribble();
        let old = doc.find(2).unwrap().raster;
        let first = commands::save_later(ws, doc, &path);
        // Painted while the first save is still on its way.
        command::run("draw.rect", Args::new().with("x", 0).with("y", 0).with("w", 100).with("h", 80))
            .unwrap();
        cx.update(|_, _| spawn_local(async move { first.await.unwrap() }).detach());
        settle(cx);
        assert!(untrack(|| doc.dirty()), "the second change isn't saved");
        assert_eq!(doc.path.get_untracked(), Some(path.clone()));
        let on_disk = crate::format::decode(&std::fs::read(&path).unwrap()).unwrap();
        assert!(on_disk.layers[1].raster.data() == old.data(), "saved as it was when asked");

        // A slow older save finishing last changes nothing.
        let older = commands::save_later(ws, doc, &path);
        scribble();
        command::run("layer.new", Args::new()).unwrap();
        commands::save_to(ws, doc, &path).unwrap();
        assert!(!untrack(|| doc.dirty()));
        cx.update(|_, _| spawn_local(async move { older.await.unwrap() }).detach());
        settle(cx);
        assert!(!untrack(|| doc.dirty()));
        let on_disk = crate::format::decode(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(on_disk.layers.len(), 3, "the newer one is still there");

        // The window closes once the file is written, without a question.
        scribble();
        settle(cx);
        cx.update(|_, _| command::run("document.save", Args::new()).unwrap());
        assert_eq!(ws.writing.get_untracked(), 1, "on its way");
        cx.update(|_, _| command::run("document.close", Args::new()).unwrap());
        assert!(ws.find(doc.id).is_ok(), "waits");
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        settle(cx);
        assert!(!ripplet::testing::exists(cx, "unsaved-save"), "it was being saved");
        assert!(ws.find(doc.id).is_err(), "closed");
    }

    #[gpui::test]
    fn jpeg_export_puts_transparency_on_white(cx: &mut gpui::TestAppContext) {
        let folder = Folder::new("jpeg");
        let ws = Workspace::new();
        let doc = ws.new_document(None, (32, 32), true);
        mount_app(cx, move || app(ws));
        for name in ["out.jpg", "out.webp", "out.png"] {
            let path = commands::export_to(ws, doc, &folder.0.join(name)).unwrap();
            let back =
                ripplet_prism::engine::Raster::from_image_bytes(&std::fs::read(path).unwrap()).unwrap();
            let expected = if name == "out.jpg" { [255; 4] } else { [0; 4] };
            assert_eq!(back.pixel(16, 16), expected, "{name}");
        }
    }

    #[test]
    fn photos_open_the_right_way_up() {
        // A 2×1 JPEG whose EXIF says "turn a quarter clockwise".
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[255; 16 * 8 * 3], 16, 8, image::ExtendedColorType::Rgb8)
            .unwrap();
        let exif: &[u8] =
            b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        let raster = ripplet_prism::engine::Raster::from_image_bytes(&jpeg).unwrap();
        assert_eq!((raster.width(), raster.height()), (8, 16));
    }

    /// Measures the per-segment cost of a 300-segment brush stroke on a
    /// 4000×3000 layer through the same `Doc` stroke API the canvas uses.
    /// Run with: cargo test --release -- --ignored --nocapture brush_300_segments
    #[test]
    #[ignore]
    fn brush_300_segments_on_4000x3000_layer() {
        use std::time::Instant;
        let ws = Workspace::new();
        let doc = ws.new_document(None, (4000, 3000), true);
        let id = doc.active.get_untracked();
        let dab = ws.dab(false);
        let spacing = ws.brush.spacing.get_untracked();
        let segments = 300usize;
        let before = doc.begin_stroke(id).expect("begin stroke");
        let mut carry = 0.0;
        let mut first = std::time::Duration::ZERO;
        let start = Instant::now();
        for i in 0..segments {
            let x = 500.0 + i as f32 * 2.5;
            let y = 500.0 + (i as f32 * 0.17).sin() * 12.0;
            let nx = x + 2.5;
            let ny = 500.0 + ((i + 1) as f32 * 0.17).sin() * 12.0;
            let t = Instant::now();
            doc.paint_stroke_segment(id, (x, y), (nx, ny), &dab, spacing, &mut carry).expect("paint segment");
            if i == 0 {
                first = t.elapsed();
            }
        }
        let paint_elapsed = start.elapsed();
        doc.end_stroke(id, "Brush stroke", before);
        assert_eq!(doc.history.steps(), ["Brush stroke"]);
        assert!(painted(doc, id) > 1000, "the stroke painted pixels");
        let per_segment = paint_elapsed / segments as u32;
        let rest = (paint_elapsed.saturating_sub(first)) / (segments - 1) as u32;
        println!(
            "brush 300 segments on 4000x3000: total {:.2} ms, {:.3} ms/segment (first {:.3} ms, rest {:.3} ms/segment)",
            paint_elapsed.as_secs_f64() * 1000.,
            per_segment.as_secs_f64() * 1000.,
            first.as_secs_f64() * 1000.,
            rest.as_secs_f64() * 1000.,
        );
    }
}
