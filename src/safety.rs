//! Unsaved changes: Ripplet's guard asks to save before a document closes or
//! Prism quits. This says what Prism's documents are.

use std::path::PathBuf;

use ripplet::gpui::Task;
use ripplet::prelude::*;
use ripplet::unsaved::{Documents, Guard, Saved};

use crate::commands::{pictures_dir, save_later, writing_done};
use crate::doc::Workspace;

pub type Safety = Guard<Workspace>;

impl Documents for Workspace {
    type Id = u64;

    fn open(&self) -> Vec<u64> {
        self.docs.with(|d| d.iter().map(|d| d.id).collect())
    }

    fn name(&self, id: &u64) -> String {
        self.find(*id).map(|d| d.name.get()).unwrap_or_default()
    }

    fn is_unsaved(&self, id: &u64) -> bool {
        self.find(*id).is_ok_and(|d| d.dirty())
    }

    fn save(&self, id: &u64) -> Task<Saved> {
        let ws = *self;
        let Ok(doc) = ws.find(*id) else { return Task::ready(Saved::Yes) };
        let (path, name) = (doc.path.get(), doc.file_name());
        spawn_local(async move {
            let path: PathBuf = match path {
                Some(path) => path,
                None => match ripplet::dialogs::save(pictures_dir(), Some(&name)).await {
                    Some(path) => path,
                    None => return Saved::Cancelled,
                },
            };
            match save_later(ws, doc, &path).await {
                Ok(_) => Saved::Yes,
                Err(e) => Saved::Failed(e),
            }
        })
    }

    fn close(&self, id: &u64) {
        Workspace::close(self, *id);
    }

    fn show(&self, id: &u64) {
        self.current.set(Some(*id));
    }

    /// Only once files are written is it known what is saved, and quitting
    /// would stop them.
    fn busy(&self) -> Option<Task<()>> {
        (self.writing.get() > 0).then(|| spawn_local(writing_done(*self)))
    }
}
