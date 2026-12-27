//! Unsaved changes: closing a document or quitting first asks to save.

use std::path::PathBuf;

use ripplet::gpui::{AsyncApp, FontWeight};
use ripplet::prelude::*;
use ripplet::ui::{Variant, button};

use crate::commands::{pictures_dir, save_later, writing_done};
use crate::doc::{Doc, Workspace};

/// The question on screen.
#[derive(Clone, PartialEq)]
struct Question {
    doc: Doc,
    /// Set when quitting: the documents already given up on.
    quitting: Option<Vec<u64>>,
}

/// Guards every way to lose work. `Copy`, like the workspace.
#[derive(Clone, Copy)]
pub struct Safety {
    ws: Workspace,
    open: Signal<bool>,
    question: Signal<Option<Question>>,
    app: Signal<AsyncApp>,
}

impl Safety {
    pub fn new(ws: Workspace, app: AsyncApp) -> Safety {
        Safety { ws, open: signal(false), question: signal(None), app: signal(app) }
    }

    fn ask(&self, question: Question) {
        batch(|| {
            // Show what the question is about.
            self.ws.current.set(Some(question.doc.id));
            self.question.set(Some(question));
            self.open.set(true);
        });
    }

    /// Closes a document, asking first if it has unsaved changes.
    pub fn close(&self, id: u64) {
        if self.after_writing(move |this| this.close(id)) {
            return;
        }
        match self.ws.find(id) {
            Ok(doc) if untrack(|| doc.dirty()) => self.ask(Question { doc, quitting: None }),
            _ => self.ws.close(id),
        }
    }

    /// The first unsaved document that isn't in `given_up`.
    fn unsaved(&self, given_up: &[u64]) -> Option<Doc> {
        let docs = self.ws.docs.get_untracked();
        docs.into_iter().find(|d| !given_up.contains(&d.id) && untrack(|| d.dirty()))
    }

    /// Whether the window may close now. If not, asks about the first
    /// unsaved document.
    pub fn allow_quit(&self) -> bool {
        self.allow_quit_except(Vec::new())
    }

    /// If files are being written, runs `f` once they are and returns true:
    /// only then is it known what is saved, and quitting would stop them.
    fn after_writing(&self, f: impl FnOnce(Safety) + 'static) -> bool {
        let this = *self;
        let busy = this.ws.writing.get_untracked() > 0;
        if busy {
            spawn_local(async move {
                writing_done(this.ws).await;
                f(this);
            })
            .detach();
        }
        busy
    }

    fn allow_quit_except(&self, given_up: Vec<u64>) -> bool {
        let except = given_up.clone();
        if self.after_writing(move |this| this.quit_except(except)) {
            return false;
        }
        match self.unsaved(&given_up) {
            Some(doc) => {
                self.ask(Question { doc, quitting: Some(given_up) });
                false
            }
            None => true,
        }
    }

    pub fn quit(&self) {
        self.quit_except(Vec::new());
    }

    fn quit_except(&self, given_up: Vec<u64>) {
        if self.allow_quit_except(given_up) {
            let app = self.app.get_untracked();
            // The app is busy running this handler: quit right after it.
            spawn_local(async move { app.update(|cx| cx.quit()) }).detach();
        }
    }

    /// Goes on with what was asked about, now that `q.doc` is dealt with.
    fn proceed(&self, q: Question) {
        self.open.set(false);
        match q.quitting {
            Some(mut given_up) => {
                given_up.push(q.doc.id);
                self.quit_except(given_up);
            }
            None => self.ws.close(q.doc.id),
        }
    }

    fn save(&self, q: Question) {
        let this = *self;
        let finish = move |path: PathBuf| {
            let (saved, q) = (save_later(this.ws, q.doc, &path), q.clone());
            spawn_local(async move {
                match saved.await {
                    // Unless it was cancelled meanwhile.
                    Ok(_) if this.open.get_untracked() => this.proceed(q),
                    Ok(_) => {}
                    Err(e) => _ = toast::error(e),
                }
            })
            .detach();
        };
        let doc = self.question.with_untracked(|q| q.as_ref().map(|q| q.doc));
        let Some(doc) = doc else { return };
        match doc.path.get_untracked() {
            Some(path) => finish(path),
            None => {
                let name = doc.file_name();
                // Cancelling the file dialog leaves the question up.
                spawn_local(async move {
                    if let Some(path) = ripplet::dialogs::save(pictures_dir(), Some(&name)).await {
                        finish(path);
                    }
                })
                .detach();
            }
        }
    }

    /// The dialog, mounted once at the root.
    pub fn dialog(&self) -> impl IntoElement {
        let this = *self;
        modal(self.open, "Unsaved changes", move || {
            let t = use_theme();
            let Some(q) = this.question.get() else { return div() };
            let what = if q.quitting.is_some() { "quit" } else { "close it" };
            let (save, discard) = (q.clone(), q.clone());
            div()
                .w(px(400.))
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("Save changes to “{}”?", q.doc.name.get())),
                )
                .child(
                    div()
                        .text_color(t.muted)
                        .child(format!("They will be lost if you {what} without saving.")),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .pt_2()
                        .child(
                            button("unsaved-discard", "Don't save", Variant::Danger)
                                .on_click(move |_, _, _| this.proceed(discard.clone())),
                        )
                        .child(
                            button("unsaved-cancel", "Cancel", Variant::Ghost)
                                .on_click(move |_, _, _| this.open.set(false)),
                        )
                        .child(
                            button("unsaved-save", "Save", Variant::Primary)
                                .on_click(move |_, _, _| this.save(save.clone())),
                        ),
                )
        })
    }
}
