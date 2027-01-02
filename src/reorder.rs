//! Changing the order of desktops. The winvd library cannot do it, so the method is called
//! directly on the same internal object of Windows (build 26100 and newer).
use std::ffi::c_void;
use std::ptr::null_mut;
use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::System::Com::{CoCreateInstance, IServiceProvider, CLSCTX_LOCAL_SERVER};

const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
const MANAGER_SERVICE: GUID = GUID::from_u128(0xC5E0CDCA_7B6E_41B2_9FC4_D93975CC467B);
const MANAGER: GUID = GUID::from_u128(0x53F5CA0B_158F_4124_900C_057158060B27);

// method numbers in the table of IVirtualDesktopManagerInternal
const MOVE_DESKTOP: usize = 12;
const FIND_DESKTOP: usize = 14;

type Object = *mut c_void;

/// A COM object that releases itself
struct Owned(Object);

impl Owned {
    unsafe fn method(&self, index: usize) -> *const c_void {
        *(*(self.0 as *const *const *const c_void)).add(index)
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            drop(unsafe { windows::core::IUnknown::from_raw(self.0) });
        }
    }
}

/// Put the desktop in place `index`, the others shift
pub fn move_desktop(desktop: GUID, index: u32) -> bool {
    unsafe {
        let Ok(shell) =
            CoCreateInstance::<_, IServiceProvider>(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)
        else {
            return false;
        };
        let mut manager = Owned(null_mut());
        let found = (shell.vtable().QueryService)(shell.as_raw(), &MANAGER_SERVICE, &MANAGER, &mut manager.0);
        if found.is_err() || manager.0.is_null() {
            return false;
        }
        type Find = unsafe extern "system" fn(Object, *const GUID, *mut Object) -> HRESULT;
        type Move = unsafe extern "system" fn(Object, Object, u32) -> HRESULT;
        let find: Find = std::mem::transmute(manager.method(FIND_DESKTOP));
        let set_place: Move = std::mem::transmute(manager.method(MOVE_DESKTOP));
        let mut target = Owned(null_mut());
        find(manager.0, &desktop, &mut target.0).is_ok()
            && !target.0.is_null()
            && set_place(manager.0, target.0, index).is_ok()
    }
}
