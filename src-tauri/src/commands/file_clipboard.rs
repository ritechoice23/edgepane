use super::{Res, Serialize};
use std::path::Path;

#[derive(Default, Serialize)]
pub struct FileClipboard {
    revision: Option<u32>,
    paths: Vec<String>,
}

#[tauri::command]
pub async fn clipboard_files(include_paths: bool) -> Res<FileClipboard> {
    #[cfg(windows)]
    return tokio::task::spawn_blocking(move || windows::read(include_paths))
        .await
        .map_err(|error| error.to_string())?;
    #[cfg(not(windows))]
    {
        let _ = include_paths;
        Ok(FileClipboard::default())
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum UploadItem {
    Ready {
        path: String,
        name: String,
        directory: bool,
        size: u64,
    },
    Failed {
        path: String,
        error: String,
    },
}

fn inspect_upload(path: &str) -> Res<(&str, bool, u64)> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err("Choose an absolute local path".into());
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Choose a file or folder with a name")?;
    let metadata = path.symlink_metadata().map_err(|error| error.to_string())?;
    if !metadata.is_dir() && !metadata.is_file() {
        return Err("Choose a regular file or folder".into());
    }
    Ok((
        name,
        metadata.is_dir(),
        if metadata.is_dir() { 0 } else { metadata.len() },
    ))
}

#[tauri::command]
pub async fn local_upload_items(paths: Vec<String>) -> Res<Vec<UploadItem>> {
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| match inspect_upload(&path) {
                Ok((name, directory, size)) => UploadItem::Ready {
                    name: name.to_owned(),
                    path,
                    directory,
                    size,
                },
                Err(error) => UploadItem::Failed { path, error },
            })
            .collect()
    })
    .await
    .map_err(|error| error.to_string())
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{ptr::null_mut, thread, time::Duration};
    use windows_sys::Win32::{
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, GetClipboardSequenceNumber,
                IsClipboardFormatAvailable, OpenClipboard,
            },
            Ole::CF_HDROP,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    };

    struct OpenClipboardGuard;

    impl OpenClipboardGuard {
        fn acquire() -> Res<Self> {
            for _ in 0..5 {
                // A reader can open the clipboard without an owner window.
                if unsafe { OpenClipboard(null_mut()) } != 0 {
                    return Ok(Self);
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err("The Windows clipboard is busy. Try pasting again.".into())
        }
    }

    impl Drop for OpenClipboardGuard {
        fn drop(&mut self) {
            // Close on the same thread that opened it.
            unsafe { CloseClipboard() };
        }
    }

    pub fn read(include_paths: bool) -> Res<FileClipboard> {
        let _guard = OpenClipboardGuard::acquire()?;
        let mut paths = Vec::new();
        let format = u32::from(CF_HDROP);
        if unsafe { IsClipboardFormatAvailable(format) } != 0 {
            // Explorer can render the drop list lazily. Obtain the handle before getting the revision.
            let drop = unsafe { GetClipboardData(format) };
            if drop.is_null() {
                return Err("Windows could not read the copied files".into());
            }
            if include_paths {
                // The clipboard owns this handle and keeps it valid until the guard closes it.
                paths = unsafe { drop_paths(drop) }?;
            }
        }
        let revision = unsafe { GetClipboardSequenceNumber() };
        Ok(FileClipboard {
            revision: (revision != 0).then_some(revision),
            paths,
        })
    }

    // The caller must keep the HDROP handle valid for every query.
    unsafe fn drop_paths(drop: HDROP) -> Res<Vec<String>> {
        let count = unsafe { DragQueryFileW(drop, u32::MAX, null_mut(), 0) };
        (0..count)
            .map(|index| {
                let size = unsafe { DragQueryFileW(drop, index, null_mut(), 0) };
                if size == 0 {
                    return Err("Windows did not return a copied file path".into());
                }
                let mut path = vec![0; size as usize + 1];
                let copied = unsafe { DragQueryFileW(drop, index, path.as_mut_ptr(), size + 1) };
                if copied != size {
                    return Err("Windows returned an incomplete copied file path".into());
                }
                String::from_utf16(&path[..copied as usize])
                    .map_err(|_| "A copied file path could not be read".into())
            })
            .collect()
    }

    #[test]
    fn reads_multiple_windows_file_paths_with_unicode() {
        use windows_sys::Win32::{
            Foundation::GlobalFree,
            System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            UI::Shell::DROPFILES,
        };

        let expected = [r"C:\Test files\résumé.txt", r"C:\Test files\Photos"];
        let filenames: Vec<u16> = expected
            .iter()
            .flat_map(|name| name.encode_utf16().chain([0]))
            .chain([0])
            .collect();
        let header_size = size_of::<DROPFILES>();
        // Build the same Unicode drop list Explorer provides without replacing the user's clipboard.
        let handle = unsafe {
            GlobalAlloc(
                GMEM_MOVEABLE,
                header_size + size_of_val(filenames.as_slice()),
            )
        };
        assert!(!handle.is_null());
        let result = unsafe {
            let buffer = GlobalLock(handle).cast::<u8>();
            assert!(!buffer.is_null());
            buffer.cast::<DROPFILES>().write(DROPFILES {
                pFiles: header_size as u32,
                fWide: 1,
                ..Default::default()
            });
            buffer
                .add(header_size)
                .cast::<u16>()
                .copy_from_nonoverlapping(filenames.as_ptr(), filenames.len());
            GlobalUnlock(handle);
            let result = drop_paths(handle);
            GlobalFree(handle);
            result
        };
        assert_eq!(result.unwrap(), expected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn classifies_a_mixed_batch_without_listing_parent_folders() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder with spaces");
        std::fs::create_dir(&folder).unwrap();
        let file = root.path().join("résumé.txt");
        std::fs::write(&file, b"sample").unwrap();
        let missing = root.path().join("missing");
        let paths =
            [file, folder, missing].map(|path| path.into_os_string().into_string().unwrap());
        let items = local_upload_items(paths.to_vec()).await.unwrap();
        assert!(
            matches!(&items[0], UploadItem::Ready { name, directory: false, size: 6, .. } if name == "résumé.txt")
        );
        assert!(
            matches!(&items[1], UploadItem::Ready { name, directory: true, size: 0, .. } if name == "folder with spaces")
        );
        assert!(matches!(&items[2], UploadItem::Failed { path, .. } if path == &paths[2]));
    }
}
