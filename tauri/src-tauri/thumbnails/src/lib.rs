//! Explorer thumbnail handler: PDF first page and EPUB cover.
//!
//! Explorer loads this DLL in its isolated `dllhost.exe` and hands it a file
//! stream (never a path). Registration lives in `windows/installer-hooks.nsh`;
//! the CLSID there must match `CLSID_THUMBS`.
#![cfg(windows)]

mod epub;
mod render;

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_POINTER,
    E_UNEXPECTED, S_FALSE, S_OK,
};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl, IStream};
use windows::Win32::UI::Shell::PropertiesSystem::{
    IInitializeWithStream, IInitializeWithStream_Impl,
};
use windows::Win32::UI::Shell::{
    IThumbnailProvider, IThumbnailProvider_Impl, WTSAT_ARGB, WTS_ALPHATYPE,
};
use windows_core::{implement, Interface, Ref, Result, BOOL, GUID, HRESULT, IUnknown};

pub const CLSID_THUMBS: GUID = GUID::from_u128(0xE780F019_DC3F_4E34_8199_CF70F55558D9);

/// Larger files keep their ordinary icon instead of being read into memory.
const MAX_FILE: usize = 512 * 1024 * 1024;

/// Live COM objects, so Windows knows when the DLL can be unloaded (and replaced).
static OBJECTS: AtomicUsize = AtomicUsize::new(0);

struct Alive;
impl Alive {
    fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        Alive
    }
}
impl Drop for Alive {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

#[implement(IThumbnailProvider, IInitializeWithStream)]
struct Thumbs {
    stream: RefCell<Option<IStream>>,
    _alive: Alive,
}

impl IInitializeWithStream_Impl for Thumbs_Impl {
    fn Initialize(&self, stream: Ref<'_, IStream>, _mode: u32) -> Result<()> {
        *self.stream.borrow_mut() = Some(stream.ok()?.clone());
        Ok(())
    }
}

impl IThumbnailProvider_Impl for Thumbs_Impl {
    fn GetThumbnail(&self, cx: u32, out: *mut HBITMAP, alpha: *mut WTS_ALPHATYPE) -> Result<()> {
        if out.is_null() || alpha.is_null() {
            return Err(E_POINTER.into());
        }
        if cx == 0 {
            return Err(E_INVALIDARG.into());
        }
        let stream = self.stream.borrow_mut().take().ok_or(E_UNEXPECTED)?;
        let bytes = read_all(&stream)?;
        // Own thread: WinRT PDF calls block, which is not safe on Explorer's
        // single-threaded apartment. A panic on a bad file becomes E_FAIL.
        let image = std::thread::spawn(move || render::thumbnail(bytes, cx.min(2560)))
            .join()
            .map_err(|_| E_FAIL)??;
        unsafe {
            *out = image.into_hbitmap()?;
            *alpha = WTSAT_ARGB;
        }
        Ok(())
    }
}

fn read_all(stream: &IStream) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let mut got = 0u32;
        unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut got)) }.ok()?;
        if got == 0 {
            return Ok(data);
        }
        if data.len() + got as usize > MAX_FILE {
            return Err(E_FAIL.into());
        }
        data.extend_from_slice(&buf[..got as usize]);
    }
}

#[implement(IClassFactory)]
struct Factory {
    _alive: Alive,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if out.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *out = std::ptr::null_mut() };
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let object: IUnknown = Thumbs {
            stream: RefCell::new(None),
            _alive: Alive::new(),
        }
        .into();
        unsafe { object.query(iid, out) }.ok()
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            OBJECTS.fetch_add(1, Ordering::SeqCst);
        } else {
            OBJECTS.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if clsid.is_null() || iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = std::ptr::null_mut();
    if *clsid != CLSID_THUMBS {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IUnknown = Factory {
        _alive: Alive::new(),
    }
    .into();
    factory.query(iid, out)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}
