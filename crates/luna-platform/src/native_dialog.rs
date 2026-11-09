//! The OS's file dialog (through rfd) for `Services::show_file_dialog`.

use crate::{FileDialogRequest, Services};

/// Runs the dialog on a thread of its own and answers `services` when it closes.
// shortcut: macOS wants its dialogs on the main thread; run them from the event loop there when
// luna targets macOS.
pub(crate) fn show(services: Services, r: FileDialogRequest) {
    std::thread::spawn(move || {
        let mut d = rfd::FileDialog::new().set_title(&r.title);
        if !r.dir.is_empty() {
            d = d.set_directory(&r.dir);
        }
        if !r.file.is_empty() {
            d = d.set_file_name(&r.file);
        }
        for (name, exts) in &r.filters {
            d = d.add_filter(name, exts);
        }
        let one = |p: Option<std::path::PathBuf>| p.map(|p| vec![p]);
        // rfd has no "file or folder" picker; that mode picks a file.
        let picked = match r.mode {
            1 => d.pick_files(),
            2 => one(d.pick_folder()),
            4 => one(d.save_file()),
            _ => one(d.pick_file()),
        };
        let paths = picked.map(|ps| {
            ps.iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        });
        services.answer_file_dialog(paths);
    });
}
