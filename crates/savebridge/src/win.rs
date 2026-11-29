//! The two Windows services SaveBridge calls directly: the system's
//! "Select folder" dialog (`IFileOpenDialog`) and DPAPI, which encrypts
//! remembered keys for the signed-in Windows user.
//!
//! They used to run through a hidden PowerShell with
//! `-ExecutionPolicy Bypass`, which endpoint-security tools rightly flag.
//! Calling the system DLLs needs `unsafe` code; it is all in this file,
//! limited to the documented signatures, and every pointer the system hands
//! back is released before the function returns. Nothing else in SaveBridge
//! uses `unsafe` outside the tests.

#![allow(unsafe_code, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

type HRESULT = i32;
type HWND = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct GUID {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

#[repr(C)]
struct DataBlob {
    len: u32,
    data: *mut u8,
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> HRESULT;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    fn CoTaskMemFree(p: *mut c_void);
}

#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, bind: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

#[link(name = "user32")]
extern "system" {
    fn GetForegroundWindow() -> HWND;
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(input: *const DataBlob, desc: *const u16, entropy: *const DataBlob, reserved: *mut c_void, prompt: *const c_void, flags: u32, out: *mut DataBlob) -> i32;
    fn CryptUnprotectData(input: *const DataBlob, desc: *mut *mut u16, entropy: *const DataBlob, reserved: *mut c_void, prompt: *const c_void, flags: u32, out: *mut DataBlob) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(p: *mut c_void) -> *mut c_void;
}

const COINIT_APARTMENTTHREADED: u32 = 0x2;
const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
const CLSCTX_INPROC_SERVER: u32 = 0x1;
const FOS_PICKFOLDERS: u32 = 0x20;
const FOS_FORCEFILESYSTEM: u32 = 0x40;
const FOS_PATHMUSTEXIST: u32 = 0x800;
const SIGDN_FILESYSPATH: u32 = 0x8005_8000;
/// HRESULT_FROM_WIN32(ERROR_CANCELLED): the user closed the dialog.
const CANCELLED: HRESULT = 0x8007_04C7_u32 as i32;
const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

const CLSID_FILE_OPEN_DIALOG: GUID = GUID { d1: 0xDC1C_5A9C, d2: 0xE88A, d3: 0x4DDE, d4: [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7] };
const IID_IFILE_OPEN_DIALOG: GUID = GUID { d1: 0xD57C_7288, d2: 0xD4AD, d3: 0x4768, d4: [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60] };
const IID_ISHELL_ITEM: GUID = GUID { d1: 0x43826D1E, d2: 0xE718, d3: 0x42EE, d4: [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE] };

// Slots in the interfaces' function tables (IUnknown 0-2, IModalWindow 3,
// IFileDialog 4-26, IShellItem 3-7), from the Windows SDK's shobjidl_core.h.
const RELEASE: usize = 2;
const SHOW: usize = 3;
const SET_OPTIONS: usize = 9;
const GET_OPTIONS: usize = 10;
const SET_TITLE: usize = 17;
const GET_RESULT: usize = 20;
const GET_DISPLAY_NAME: usize = 5;

/// A COM interface pointer, released when dropped.
struct Com(*mut c_void);

impl Com {
    /// The function in slot `n` of the object's table.
    unsafe fn slot(&self, n: usize) -> *const c_void {
        let table = *(self.0 as *const *const *const c_void);
        *table.add(n)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(self.slot(RELEASE));
                release(self.0);
            }
        }
    }
}

/// COM for the current thread, closed again when dropped.
struct Apartment(bool);

impl Apartment {
    fn enter() -> Apartment {
        // S_OK and S_FALSE both need a matching CoUninitialize.
        Apartment(unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) } >= 0)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hr(r: HRESULT, what: &str) -> Result<(), String> {
    if r < 0 {
        Err(format!("{what} failed (0x{:08X})", r as u32))
    } else {
        Ok(())
    }
}

unsafe fn new_dialog() -> Result<Com, String> {
    let mut p = null_mut();
    hr(CoCreateInstance(&CLSID_FILE_OPEN_DIALOG, null_mut(), CLSID_CTX, &IID_IFILE_OPEN_DIALOG, &mut p), "creating the folder dialog")?;
    Ok(Com(p))
}

const CLSID_CTX: u32 = CLSCTX_INPROC_SERVER;

unsafe fn set_options(d: &Com, opts: u32) -> Result<(), String> {
    let f: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = std::mem::transmute(d.slot(SET_OPTIONS));
    hr(f(d.0, opts), "SetOptions")
}

unsafe fn get_options(d: &Com) -> Result<u32, String> {
    let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT = std::mem::transmute(d.slot(GET_OPTIONS));
    let mut o = 0u32;
    hr(f(d.0, &mut o), "GetOptions")?;
    Ok(o)
}

unsafe fn set_title(d: &Com, title: &str) -> Result<(), String> {
    let f: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT = std::mem::transmute(d.slot(SET_TITLE));
    let t = wide(title);
    hr(f(d.0, t.as_ptr()), "SetTitle")
}

/// The file-system path of a shell item.
unsafe fn item_path(item: &Com) -> Result<PathBuf, String> {
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> HRESULT = std::mem::transmute(item.slot(GET_DISPLAY_NAME));
    let mut name: *mut u16 = null_mut();
    hr(f(item.0, SIGDN_FILESYSPATH, &mut name), "GetDisplayName")?;
    if name.is_null() {
        return Err("GetDisplayName gave no name".into());
    }
    let mut n = 0;
    while *name.add(n) != 0 {
        n += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(name, n));
    CoTaskMemFree(name as *mut c_void);
    Ok(PathBuf::from(s))
}

/// Shows "Select folder"; `Ok(None)` when the user cancels.
pub fn pick_folder(title: &str) -> Result<Option<PathBuf>, String> {
    let title = title.to_string();
    // The dialog needs a single-threaded apartment of its own.
    std::thread::spawn(move || unsafe {
        let _com = Apartment::enter();
        let d = new_dialog()?;
        let opts = get_options(&d)?;
        set_options(&d, opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
        set_title(&d, &title)?;
        // Owned by the window the user just clicked in, so the dialog opens
        // in front of it instead of behind.
        let owner = GetForegroundWindow();
        let show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT = std::mem::transmute(d.slot(SHOW));
        let r = show(d.0, owner);
        if r == CANCELLED {
            return Ok(None);
        }
        hr(r, "Show")?;
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = std::mem::transmute(d.slot(GET_RESULT));
        let mut item = null_mut();
        hr(get(d.0, &mut item), "GetResult")?;
        let item = Com(item);
        item_path(&item).map(Some)
    })
    .join()
    .map_err(|_| "the folder dialog stopped unexpectedly".to_string())?
}

/// Checks the dialog's plumbing without showing it: creates it, sets and
/// reads back its options and title, and turns a folder into a shell item
/// and back into its path. Run by `savebridge selftest` and the tests.
pub fn dialog_self_test() -> Result<(), String> {
    std::thread::spawn(|| unsafe {
        let _com = Apartment::enter();
        let d = new_dialog()?;
        let before = get_options(&d)?;
        set_options(&d, before | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        let after = get_options(&d)?;
        if after & (FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM) != FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM {
            return Err(format!("the dialog's options read back as 0x{after:X}"));
        }
        set_title(&d, "SaveBridge self-test")?;
        let dir = std::env::temp_dir();
        let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
        let shown = dir.display().to_string();
        let shown = shown.strip_prefix(r"\\?\").unwrap_or(&shown).to_string();
        let w = wide(&shown);
        let mut item = null_mut();
        hr(SHCreateItemFromParsingName(w.as_ptr(), null_mut(), &IID_ISHELL_ITEM, &mut item), "SHCreateItemFromParsingName")?;
        let item = Com(item);
        let back = item_path(&item)?;
        if !back.display().to_string().eq_ignore_ascii_case(shown.trim_end_matches('\\')) && !back.display().to_string().eq_ignore_ascii_case(&shown) {
            return Err(format!("the folder came back as {} instead of {shown}", back.display()));
        }
        Ok(())
    })
    .join()
    .map_err(|_| "the dialog self-test stopped unexpectedly".to_string())?
}

/// Encrypts bytes for the signed-in Windows user (DPAPI, no extra entropy,
/// as .NET's `ProtectedData` with `CurrentUser` did before).
pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = DataBlob { len: u32::try_from(plain.len()).ok()?, data: plain.as_ptr() as *mut u8 };
        let mut out = DataBlob { len: 0, data: null_mut() };
        let desc = wide("SaveBridge keys");
        if CryptProtectData(&input, desc.as_ptr(), null(), null_mut(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        Some(take_blob(out))
    }
}

/// Decrypts what [`protect`] (or the earlier PowerShell version) wrote.
pub fn unprotect(blob: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = DataBlob { len: u32::try_from(blob.len()).ok()?, data: blob.as_ptr() as *mut u8 };
        let mut out = DataBlob { len: 0, data: null_mut() };
        if CryptUnprotectData(&input, null_mut(), null(), null_mut(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        Some(take_blob(out))
    }
}

unsafe fn take_blob(b: DataBlob) -> Vec<u8> {
    let v = if b.data.is_null() { Vec::new() } else { std::slice::from_raw_parts(b.data, b.len as usize).to_vec() };
    if !b.data.is_null() {
        // Overwrite the plain copy before handing the memory back.
        std::ptr::write_bytes(b.data, 0, b.len as usize);
        LocalFree(b.data as *mut c_void);
    }
    v
}
