use std::ffi::CString;

type CGDirectDisplayID = u32;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetActiveDisplayList(
        max_displays: u32,
        active_displays: *mut CGDirectDisplayID,
        display_count: *mut u32,
    ) -> i32;
}

unsafe extern "C" {
    fn dlopen(filename: *const i8, flags: i32) -> *mut std::ffi::c_void;
    fn dlsym(handle: *mut std::ffi::c_void, symbol: *const i8) -> *mut std::ffi::c_void;
}

fn main() -> std::process::ExitCode {
    vito_bin::logging::run("max_brightness", execute)
}

fn execute() -> i32 {
    unsafe {
        let path = CString::new(
            "/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices",
        )
        .unwrap();
        let handle = dlopen(path.as_ptr(), 1);
        if handle.is_null() {
            eprintln!("failed to load DisplayServices");
            return 1;
        }

        let sym = CString::new("DisplayServicesSetBrightness").unwrap();
        let func_ptr = dlsym(handle, sym.as_ptr());
        if func_ptr.is_null() {
            eprintln!("symbol DisplayServicesSetBrightness not found");
            return 1;
        }

        let set_brightness: unsafe extern "C" fn(CGDirectDisplayID, f32) -> i32 =
            std::mem::transmute(func_ptr);

        let mut displays = [0u32; 8];
        let mut count = 0u32;
        CGGetActiveDisplayList(8, displays.as_mut_ptr(), &mut count);
        vito_bin::logging::info("brightness.displays", &format!("count={count}"));

        for i in 0..count {
            set_brightness(displays[i as usize], 1.0);
        }
    }
    vito_bin::logging::info("brightness.set", "success value=1.0");
    0
}
