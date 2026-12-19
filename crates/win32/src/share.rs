//! Opening the Windows share sheet from a Win32 window.
//!
//! The `unsafe` COM calls live here so apps can offer the system's share targets (mail clients,
//! messaging apps) without allowing `unsafe` themselves.

use std::path::Path;

use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows::core::{AgileReference, HSTRING, Interface, factory};
use windows_collections::IIterable;

/// Opens the Windows share sheet for `path`, owned by the top-level window with the raw handle `raw`
/// (as from `HWND::ptr() as isize`). Returns once the sheet is shown; the person picks the target and
/// confirms the share there. The file is offered read-only.
pub fn share_file(raw: isize, path: &Path) -> Result<(), String> {
    if raw == 0 {
        return Err("The window handle is missing".into());
    }
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err(format!("The file {} does not exist", path.display()));
    }
    let name = path.file_name().and_then(|n| n.to_str()).map(str::to_owned).ok_or("The file name is not valid Unicode")?;
    let full = path.to_str().ok_or("The file path is not valid Unicode")?;
    let hwnd = HWND(raw as *mut core::ffi::c_void);

    let interop: IDataTransferManagerInterop = factory::<DataTransferManager, IDataTransferManagerInterop>().map_err(|e| e.to_string())?;
    // SAFETY: `hwnd` is the caller's top-level window handle; COM validates it and returns the
    // `DataTransferManager` bound to that window.
    let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd) }.map_err(|e| e.to_string())?;
    let file: StorageFile = StorageFile::GetFileFromPathAsync(&HSTRING::from(full)).and_then(|op| op.join()).map_err(|e| e.to_string())?;
    let item = file.cast::<IStorageItem>().map_err(|e| e.to_string())?;
    let item = AgileReference::new(&item).map_err(|e| e.to_string())?;
    let _token = manager
        .DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                let data = args.Request()?.Data()?;
                data.Properties()?.SetTitle(&HSTRING::from(&name))?;
                let items: IIterable<IStorageItem> = vec![Some(item.resolve()?)].into();
                data.SetStorageItemsReadOnly(&items)?;
            }
            Ok(())
        }))
        .map_err(|e| e.to_string())?;
    // SAFETY: `hwnd` is the same live top-level window handle, and `manager` was obtained for it;
    // the sheet keeps the manager and its `DataRequested` subscription alive until it closes.
    unsafe { interop.ShowShareUIForWindow(hwnd) }.map_err(|e| e.to_string())
}
