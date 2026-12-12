//! The native file and folder dialog, as the Tauri shell opens it for the web
//! client (`native.selectFile` and `native.selectDirectory`, `pick_path` in
//! `src-tauri/src/picked_paths.rs`).
//!
//! The Tauri shell also remembers what was picked and accepts only those paths
//! back from the page, because script in a web page could otherwise name any
//! program to start. The native client has no page: every path comes from its
//! own views, typed or picked by the player, so that check has nothing to guard.
//!
//! On Windows the dialog opens where the setting already points and offers
//! only the file types that fit, as the web client asks for; GPUI's own dialog
//! (used on the other platforms) can do neither.

use std::path::PathBuf;

use gpui_kit::*;

/// What to ask for.
pub struct Pick {
    /// A folder rather than a file.
    pub folder: bool,
    /// The dialog's title.
    #[cfg(windows)]
    pub title: String,
    /// Where it opens: a folder, or a file to preselect. Ignored when it no
    /// longer exists.
    pub start: Option<PathBuf>,
    /// The file types offered, as a name and its extensions; every file when
    /// empty.
    pub filters: Vec<(String, Vec<&'static str>)>,
}

impl Pick {
    pub fn file(title: impl Into<String>) -> Self {
        // GPUI's prompt is a button label, not a dialog title.
        #[cfg(not(windows))]
        let _ = title;
        Self {
            folder: false,
            #[cfg(windows)]
            title: title.into(),
            start: None,
            filters: Vec::new(),
        }
    }

    pub fn folder(title: impl Into<String>) -> Self {
        Self {
            folder: true,
            ..Self::file(title)
        }
    }

    /// Open at `path` when it is set.
    pub fn starting_at(mut self, path: &str) -> Self {
        let path = path.trim();
        if !path.is_empty() {
            self.start = Some(PathBuf::from(path));
        }
        self
    }

    pub fn filter(mut self, name: impl Into<String>, extensions: &[&'static str]) -> Self {
        self.filters.push((name.into(), extensions.to_vec()));
        self
    }
}

/// Ask for a path, and hand it to `then` on the view once picked. Nothing
/// happens when the player cancels.
pub fn pick<V: 'static>(
    pick: Pick,
    window: &mut Window,
    cx: &mut Context<V>,
    then: impl FnOnce(&mut V, PathBuf, &mut Window, &mut Context<V>) + 'static,
) {
    #[cfg(windows)]
    let picked = {
        let owner = imp::owner(window);
        let (sender, picked) = tokio::sync::oneshot::channel();
        // The dialog runs its own message loop, so it gets a thread of its own;
        // the owner window is disabled meanwhile, as for any modal dialog.
        std::thread::spawn(move || {
            let result = imp::show(&pick, owner);
            if let Err(reason) = &result {
                tracing::warn!(%reason, "the file dialog failed");
            }
            let _ = sender.send(result.ok().flatten());
        });
        async move { picked.await.ok().flatten() }
    };
    #[cfg(not(windows))]
    let picked = {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !pick.folder,
            directories: pick.folder,
            multiple: false,
            prompt: None,
        });
        async move {
            receiver
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut paths| paths.pop())
        }
    };
    cx.spawn_in(window, async move |view, cx| {
        if let Some(path) = picked.await {
            let _ = view.update_in(cx, |view, window, cx| then(view, path, window, cx));
        }
    })
    .detach();
}

/// The folder a dialog opens in for `start`, and the file it preselects there:
/// a folder opens as itself, a file opens in its folder with it selected.
#[cfg(any(windows, test))]
fn start_location(start: &std::path::Path) -> Option<(PathBuf, Option<String>)> {
    if start.is_dir() {
        return Some((start.to_path_buf(), None));
    }
    let folder = start.parent().filter(|folder| folder.is_dir())?;
    let name = start
        .is_file()
        .then(|| start.file_name())
        .flatten()
        .map(|name| name.to_string_lossy().into_owned());
    Some((folder.to_path_buf(), name))
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;

    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
        SIGDN_FILESYSPATH,
    };

    use super::{start_location, Pick};

    /// The window the dialog belongs to, as a plain number to cross threads.
    pub fn owner(window: &Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return None;
        };
        Some(handle.hwnd.get())
    }

    /// Show the dialog on this thread. `Ok(None)` when cancelled.
    pub fn show(pick: &Pick, owner: Option<isize>) -> Result<Option<PathBuf>, String> {
        // Safety: COM is set up for this thread and torn down when it is done.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(|error| error.to_string())?;
            let result = dialog(pick, owner);
            CoUninitialize();
            result.map_err(|error| error.to_string())
        }
    }

    unsafe fn dialog(pick: &Pick, owner: Option<isize>) -> windows::core::Result<Option<PathBuf>> {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
        options |= if pick.folder {
            FOS_PICKFOLDERS
        } else {
            FOS_FILEMUSTEXIST
        };
        dialog.SetOptions(options)?;
        if !pick.title.is_empty() {
            dialog.SetTitle(&HSTRING::from(pick.title.as_str()))?;
        }
        if !pick.folder && !pick.filters.is_empty() {
            // The strings stay alive until the call returns.
            let texts: Vec<(HSTRING, HSTRING)> = pick
                .filters
                .iter()
                .map(|(name, extensions)| {
                    let spec = extensions
                        .iter()
                        .map(|extension| format!("*.{extension}"))
                        .collect::<Vec<_>>()
                        .join(";");
                    (HSTRING::from(name.as_str()), HSTRING::from(spec))
                })
                .collect();
            let specs: Vec<COMDLG_FILTERSPEC> = texts
                .iter()
                .map(|(name, spec)| COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(spec.as_ptr()),
                })
                .collect();
            dialog.SetFileTypes(&specs)?;
        }
        if let Some((folder, file)) = pick.start.as_deref().and_then(start_location) {
            let folder = HSTRING::from(folder.as_os_str());
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&folder, None) {
                let _ = dialog.SetFolder(&item);
            }
            if let Some(file) = file {
                let _ = dialog.SetFileName(&HSTRING::from(file.as_str()));
            }
        }
        if let Err(error) = dialog.Show(owner.map(|hwnd| HWND(hwnd as _))) {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(error);
        }
        let item = dialog.GetResult()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as _));
        Ok(path.ok().map(PathBuf::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    #[test]
    fn a_folder_opens_as_itself_and_a_file_opens_beside_itself() {
        let folder = std::env::temp_dir().join(format!(
            "faf-picker-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&folder).expect("test folder");
        let file = folder.join("game.prefs");
        std::fs::write(&file, b"").expect("test file");

        assert_eq!(start_location(&folder), Some((folder.clone(), None)));
        assert_eq!(
            start_location(&file),
            Some((folder.clone(), Some("game.prefs".into())))
        );
        // A file that is gone still opens in its folder, with nothing selected.
        assert_eq!(
            start_location(&folder.join("missing.exe")),
            Some((folder.clone(), None))
        );
        assert_eq!(start_location(&folder.join("gone").join("x.exe")), None);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_blank_start_is_no_start() {
        assert!(Pick::folder("t").starting_at("  ").start.is_none());
        assert!(Pick::file("t").starting_at("C:/Games").start.is_some());
    }
}
