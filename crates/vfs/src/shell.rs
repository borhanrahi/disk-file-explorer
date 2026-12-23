//! Opt-in shell integration: the "Open in RustEx" entries in the
//! folder, drive and background right-click menus.
//!
//! Everything lives under HKCU, so no administrator rights are needed and
//! turning it off removes exactly what it added. Windows does not let a third
//! party replace Explorer as the system file manager, so this is the supported
//! way to make the app the one you can reach from anywhere.

/// The registry key name of our entries.
const KEY: &str = "RustEx";

/// The shell roots we register under, in the order the placeholders below
/// match: item, background, drive.
const ROOTS: [&str; 3] = [
    r"Directory\shell",
    r"Directory\Background\shell",
    r"Drive\shell",
];

/// True when the context menu entries are registered.
#[cfg(windows)]
pub fn explorer_menu_registered() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let base = format!(r"Software\Classes\{}\{KEY}", ROOTS[0]);
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(base).is_ok()
}

/// Add or remove the context menu entries.
#[cfg(windows)]
pub fn set_explorer_menu(enabled: bool) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let root = RegKey::predef(HKEY_CURRENT_USER);
    for (index, shell) in ROOTS.iter().enumerate() {
        let base = format!(r"Software\Classes\{shell}\{KEY}");
        if !enabled {
            let _ = root.delete_subkey_all(&base);
            continue;
        }
        let exe = std::env::current_exe()
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .to_string();
        let (key, _) = root
            .create_subkey(&base)
            .map_err(|error| error.to_string())?;
        key.set_value("", &"Open in RustEx".to_string())
            .map_err(|error| error.to_string())?;
        key.set_value("Icon", &exe)
            .map_err(|error| error.to_string())?;
        let (command, _) = root
            .create_subkey(format!(r"{base}\command"))
            .map_err(|error| error.to_string())?;
        // %1 is the clicked item, %V the folder behind the background menu.
        let placeholder = if index == 1 { "%V" } else { "%1" };
        command
            .set_value("", &format!("\"{exe}\" \"{placeholder}\""))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn explorer_menu_registered() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_explorer_menu(_enabled: bool) -> Result<(), String> {
    Err("Explorer integration is Windows-only".to_string())
}

/// Show the real Explorer context menu for `paths` at the screen point
/// (`x`, `y`). Blocks until the menu closes. Returns true when a shell
/// command was invoked.
#[cfg(windows)]
pub fn show_shell_context_menu(hwnd: isize, x: i32, y: i32, paths: &[String]) -> bool {
    use std::ptr::null_mut;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        BHID_SFObject, CMF_NORMAL, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, Common,
        IContextMenu, IShellFolder, IShellItem, SHCreateItemFromIDList, SHParseDisplayName,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    };
    use windows::core::{PCSTR, PCWSTR};

    // From the shell docs; the windows crate does not carry this one.
    const CMIC_MASK_UNICODE: u32 = 0x0000_4000;

    if paths.is_empty() {
        return false;
    }
    let hwnd = HWND(hwnd as *mut _);

    unsafe {
        // The menu wants screen coordinates; the caller has window ones (or
        // (-1, -1) to mean "wherever the pointer is").
        let mut point = windows::Win32::Foundation::POINT { x, y };
        if x < 0 || y < 0 {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point);
        } else {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut point);
        }
        // Keep every absolute PIDL alive until the shell object is created.
        let mut absolute: Vec<*mut Common::ITEMIDLIST> = Vec::new();
        for path in paths {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let mut pidl = null_mut();
            if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok() {
                absolute.push(pidl);
            }
        }
        if absolute.is_empty() {
            return false;
        }
        let cleanup = || {
            for pidl in &absolute {
                CoTaskMemFree(Some(*pidl as *const core::ffi::c_void));
            }
        };
        let item: IShellItem = match SHCreateItemFromIDList(absolute[0]) {
            Ok(item) => item,
            Err(_) => {
                cleanup();
                return false;
            }
        };
        let (parent, folder) = match item.GetParent().and_then(|parent| {
            parent
                .BindToHandler(None, &BHID_SFObject)
                .map(|folder| (parent, folder))
        }) {
            Ok((parent, folder)) => (parent, folder),
            Err(_) => {
                cleanup();
                return false;
            }
        };
        let _ = parent;
        let folder: IShellFolder = folder;
        let relatives: Vec<*const Common::ITEMIDLIST> = absolute
            .iter()
            .map(|pidl| windows::Win32::UI::Shell::ILFindLastID(*pidl) as *const _)
            .collect();
        let context: IContextMenu = match folder.GetUIObjectOf(hwnd, &relatives, None) {
            Ok(context) => context,
            Err(_) => {
                cleanup();
                return false;
            }
        };
        let Ok(menu) = CreatePopupMenu() else {
            cleanup();
            return false;
        };
        let mut ran = false;
        if context
            .QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL)
            .is_ok()
        {
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                None,
                hwnd,
                None,
            );
            if command.0 != 0 {
                // QueryContextMenu numbers the items from idCmdFirst (1).
                let offset = command.0 - 1;
                let info = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: CMIC_MASK_UNICODE,
                    hwnd,
                    lpVerb: PCSTR(offset as *const u8),
                    lpVerbW: PCWSTR(offset as *const u16),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                ran = context
                    .InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO)
                    .is_ok();
            }
        }
        let _ = DestroyMenu(menu);
        cleanup();
        ran
    }
}

#[cfg(not(windows))]
pub fn show_shell_context_menu(_hwnd: isize, _x: i32, _y: i32, _paths: &[String]) -> bool {
    false
}

/// The per-user Run key entry that starts the app at sign-in.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "RustEx";

/// True when RustEx is registered to start with Windows.
#[cfg(windows)]
pub fn starts_with_windows() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .ok()
        .and_then(|key| key.get_value::<String, _>(RUN_VALUE).ok())
        .is_some()
}

/// Add or remove the start-with-Windows entry (no administrator needed).
#[cfg(windows)]
pub fn set_start_with_windows(enabled: bool) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};

    let root = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let (key, _) = root
            .create_subkey(RUN_KEY)
            .map_err(|error| error.to_string())?;
        key.set_value(RUN_VALUE, &format!("\"{}\"", exe.display()))
            .map_err(|error| error.to_string())
    } else {
        if let Ok(key) = root.open_subkey_with_flags(RUN_KEY, KEY_ALL_ACCESS) {
            let _ = key.delete_value(RUN_VALUE);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn starts_with_windows() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_start_with_windows(_enabled: bool) -> Result<(), String> {
    Err("Starting with the system is Windows-only".to_string())
}

/// Start a native file drag for `paths` from the window, so they can be
/// dropped on Explorer, the desktop or any other app. Blocks until the drag
/// ends. Returns true when the user dropped instead of cancelling.
#[cfg(windows)]
pub fn start_file_drag(hwnd: isize, paths: &[String]) -> bool {
    use std::ptr::null_mut;

    use windows::Win32::Foundation::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
    };
    use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
    use windows::Win32::System::Ole::{
        DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, DoDragDrop, IDropSource,
        IDropSource_Impl,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Shell::{
        Common, ILClone, ILFindLastID, ILRemoveLastID, SHCreateDataObject, SHParseDisplayName,
    };
    use windows::core::{BOOL, HRESULT, PCWSTR, implement};

    #[implement(IDropSource)]
    struct FileDropSource;

    impl IDropSource_Impl for FileDropSource_Impl {
        fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
            if escape.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            // MK_LBUTTON: the user let go of the button, so drop.
            if keys.0 & 0x0001 == 0 {
                return DRAGDROP_S_DROP;
            }
            HRESULT(0)
        }

        fn GiveFeedback(&self, _effect: windows::Win32::System::Ole::DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    let _ = hwnd;
    unsafe {
        // Keep every absolute PIDL alive until the data object is created.
        let mut absolute: Vec<*mut Common::ITEMIDLIST> = Vec::new();
        for path in paths {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let mut pidl = null_mut();
            if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok() {
                absolute.push(pidl);
            }
        }
        if absolute.is_empty() {
            return false;
        }
        let parent = ILClone(absolute[0]);
        let _ = ILRemoveLastID(Some(parent));
        let relatives: Vec<*const Common::ITEMIDLIST> = absolute
            .iter()
            .map(|pidl| ILFindLastID(*pidl) as *const _)
            .collect();
        let data: IDataObject =
            match SHCreateDataObject(Some(parent as *const _), Some(&relatives), None) {
                Ok(data) => data,
                Err(_) => {
                    for pidl in &absolute {
                        CoTaskMemFree(Some(*pidl as *const core::ffi::c_void));
                    }
                    CoTaskMemFree(Some(parent as *const core::ffi::c_void));
                    return false;
                }
            };
        let source: IDropSource = FileDropSource.into();
        // The window thread normally already runs OLE for drop targets; make
        // sure, because DoDragDrop fails without it.
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let mut effect = DROPEFFECT_NONE;
        let _ = DoDragDrop(
            &data,
            &source,
            DROPEFFECT_COPY | DROPEFFECT_MOVE,
            &mut effect,
        );
        for pidl in &absolute {
            CoTaskMemFree(Some(*pidl as *const core::ffi::c_void));
        }
        CoTaskMemFree(Some(parent as *const core::ffi::c_void));
        effect != DROPEFFECT_NONE
    }
}

#[cfg(not(windows))]
pub fn start_file_drag(_hwnd: isize, _paths: &[String]) -> bool {
    false
}
