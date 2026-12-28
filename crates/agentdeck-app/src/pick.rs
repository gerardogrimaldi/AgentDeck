//! File and folder dialogs. Windows and macOS: the system's own (through rfd). Linux: rfd asks
//! the desktop's portal (xdg-desktop-portal), which many desktops don't run (plain XFCE,
//! window managers): there nothing would open. So zenity (GTK desktops) or kdialog (KDE) when
//! installed, the portal otherwise.

use std::path::{Path, PathBuf};

/// A kind of file to offer: a name and its extensions ("Text", ["txt", "log"]).
pub type Filter<'a> = (&'a str, &'a [&'a str]);

/// Choose a folder, starting in `start`.
pub fn folder(start: Option<&Path>) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(answer) = linux::run(linux::Ask::Folder, start, None, None) {
        return answer;
    }
    let mut d = rfd::FileDialog::new();
    if let Some(s) = start.filter(|p| p.is_dir()) {
        d = d.set_directory(s);
    }
    d.pick_folder()
}

/// Choose a file, starting in the folder `start`.
pub fn file(start: Option<&Path>, filter: Option<Filter>) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(answer) = linux::run(linux::Ask::File, start, None, filter) {
        return answer;
    }
    let mut d = rfd::FileDialog::new();
    if let Some(s) = start.filter(|p| p.is_dir()) {
        d = d.set_directory(s);
    }
    if let Some((name, exts)) = filter {
        d = d.add_filter(name, exts);
    }
    d.pick_file()
}

/// Choose where to save, suggesting the name `name`.
pub fn save(title: &str, name: &str, filter: Option<Filter>) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(answer) = linux::run(linux::Ask::Save(title), None, Some(name), filter) {
        return answer;
    }
    let mut d = rfd::FileDialog::new().set_title(title).set_file_name(name);
    if let Some((n, exts)) = filter {
        d = d.add_filter(n, exts);
    }
    d.save_file()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Filter;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub enum Ask<'a> {
        Folder,
        File,
        Save(&'a str),
    }

    /// Some(the answer: a path, or None when cancelled) from zenity or kdialog; None when
    /// neither is installed (then the portal is tried).
    pub fn run(
        ask: Ask,
        start: Option<&Path>,
        name: Option<&str>,
        filter: Option<Filter>,
    ) -> Option<Option<PathBuf>> {
        let home = agentdeck_core::util::expand("~");
        let dir = start
            .filter(|p| p.is_dir())
            .map(|p| p.display().to_string())
            .unwrap_or(home);
        let globs = filter.map(|(n, exts)| {
            let g: Vec<String> = exts.iter().map(|e| format!("*.{e}")).collect();
            (n.to_string(), g.join(" "))
        });
        let mut c = if let Some(z) = agentdeck_core::launch::which("zenity", Path::new("/")) {
            let mut c = Command::new(z);
            c.arg("--file-selection");
            match ask {
                Ask::Folder => {
                    c.arg("--directory");
                }
                Ask::File => {}
                Ask::Save(title) => {
                    c.args(["--save", "--confirm-overwrite"])
                        .arg(format!("--title={title}"));
                }
            }
            let at = match name {
                Some(n) => format!("{dir}/{n}"),
                None => format!("{dir}/"),
            };
            c.arg(format!("--filename={at}"));
            if let Some((n, g)) = &globs {
                c.arg(format!("--file-filter={n} | {g}"));
            }
            c
        } else {
            // neither installed: the portal (None here)
            let k = agentdeck_core::launch::which("kdialog", Path::new("/"))?;
            let mut c = Command::new(k);
            let at = match name {
                Some(n) => format!("{dir}/{n}"),
                None => dir,
            };
            match ask {
                Ask::Folder => {
                    c.arg("--getexistingdirectory").arg(at);
                }
                Ask::File => {
                    c.arg("--getopenfilename").arg(at);
                }
                Ask::Save(title) => {
                    c.arg("--title").arg(title).arg("--getsavefilename").arg(at);
                }
            }
            if let (Some((n, g)), false) = (&globs, matches!(ask, Ask::Folder)) {
                c.arg(format!("{g}|{n}"));
            }
            c
        };
        let out = c.output().ok()?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        // a cancel is an answer too: no portal dialog after it
        Some((out.status.success() && !path.is_empty()).then(|| PathBuf::from(path)))
    }
}
