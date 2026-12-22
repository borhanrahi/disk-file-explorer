//! Tiny runtime wrapper around libmpv.
//!
//! The mpv DLL is compiled into the exe and written to the user data folder on
//! first use, so the app ships as one file and the user installs nothing else.
//! Every mpv function is looked up with GetProcAddress after loading the DLL;
//! there is no import library or C build step.

#[cfg(windows)]
mod imp {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{PCSTR, PCWSTR};

    const EMBEDDED_DLL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libmpv-2.dll.zst"));

    struct Api {
        create: unsafe extern "system" fn() -> *mut c_void,
        set_option_string:
            unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> i32,
        initialize: unsafe extern "system" fn(*mut c_void) -> i32,
        command:
            unsafe extern "system" fn(*mut c_void, *mut *const c_char) -> i32,
        set_property_string:
            unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> i32,
        get_property_string:
            unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_char,
        free: unsafe extern "system" fn(*mut c_void),
        terminate_destroy: unsafe extern "system" fn(*mut c_void),
        error_string: unsafe extern "system" fn(i32) -> *const c_char,
    }

    unsafe impl Send for Api {}
    unsafe impl Sync for Api {}

    /// Write the embedded DLL to the user data folder when it is missing or old.
    fn unpack() -> Result<PathBuf, String> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("TEMP").map(PathBuf::from))
            .ok_or_else(|| "No user data folder for the media engine".to_string())?;
        let dir = base.join("rustex");
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let path = dir.join("libmpv-2.dll");
        let wanted: u64 = env!("MPV_DLL_LEN").parse().unwrap_or(0);
        let current = std::fs::metadata(&path).map(|info| info.len()).ok();
        if wanted > 0 && current == Some(wanted) {
            return Ok(path);
        }
        let data = zstd::stream::decode_all(std::io::Cursor::new(EMBEDDED_DLL))
            .map_err(|error| format!("Could not unpack the media engine: {error}"))?;
        let temp = dir.join("libmpv-2.dll.tmp");
        std::fs::write(&temp, data)
            .map_err(|error| format!("Could not unpack the media engine: {error}"))?;
        let _ = std::fs::remove_file(&path);
        std::fs::rename(&temp, &path)
            .map_err(|error| format!("Could not unpack the media engine: {error}"))?;
        Ok(path)
    }

    fn api() -> Result<&'static Api, String> {
        static API: OnceLock<Result<Api, String>> = OnceLock::new();
        match API.get_or_init(|| unsafe {
            let path = unpack()?;
            let wide: Vec<u16> = path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let module = LoadLibraryW(PCWSTR(wide.as_ptr()))
                .map_err(|error| format!("Could not load the media engine: {error}"))?;
            let symbol = |name: &[u8]| -> Result<*const c_void, String> {
                GetProcAddress(module, PCSTR(name.as_ptr()))
                    .map(|ptr| ptr as *const c_void)
                    .ok_or_else(|| "The media engine is missing a function".to_string())
            };
            macro_rules! load {
                ($name:literal, $ty:ty) => {{
                    let ptr = symbol(concat!($name, "\0").as_bytes())?;
                    std::mem::transmute::<*const c_void, $ty>(ptr)
                }};
            }
            Ok(Api {
                create: load!("mpv_create", unsafe extern "system" fn() -> *mut c_void),
                set_option_string: load!(
                    "mpv_set_option_string",
                    unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> i32
                ),
                initialize: load!(
                    "mpv_initialize",
                    unsafe extern "system" fn(*mut c_void) -> i32
                ),
                command: load!(
                    "mpv_command",
                    unsafe extern "system" fn(*mut c_void, *mut *const c_char) -> i32
                ),
                set_property_string: load!(
                    "mpv_set_property_string",
                    unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> i32
                ),
                get_property_string: load!(
                    "mpv_get_property_string",
                    unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_char
                ),
                free: load!(
                    "mpv_free",
                    unsafe extern "system" fn(*mut c_void)
                ),
                terminate_destroy: load!(
                    "mpv_terminate_destroy",
                    unsafe extern "system" fn(*mut c_void)
                ),
                error_string: load!(
                    "mpv_error_string",
                    unsafe extern "system" fn(i32) -> *const c_char
                ),
            })
        }) {
            Ok(api) => Ok(api),
            Err(error) => Err(error.clone()),
        }
    }

    /// One running mpv instance.
    pub struct Mpv {
        ctx: *mut c_void,
        api: &'static Api,
    }

    unsafe impl Send for Mpv {}
    unsafe impl Sync for Mpv {}

    impl Drop for Mpv {
        fn drop(&mut self) {
            unsafe {
                (self.api.terminate_destroy)(self.ctx);
            }
        }
    }

    impl Mpv {
        /// Create mpv and apply `options` before it starts.
        pub fn new(options: &[(&str, &str)]) -> Result<Mpv, String> {
            let api = api()?;
            let ctx = unsafe { (api.create)() };
            if ctx.is_null() {
                return Err("The media engine could not start".to_string());
            }
            for (name, value) in options {
                let name = CString::new(*name).map_err(|error| error.to_string())?;
                let value = CString::new(*value).map_err(|error| error.to_string())?;
                let code = unsafe { (api.set_option_string)(ctx, name.as_ptr(), value.as_ptr()) };
                if code < 0 {
                    unsafe {
                        (api.terminate_destroy)(ctx);
                    }
                    return Err(format!("Media option {name:?} was rejected: {code}"));
                }
            }
            let result = unsafe { (api.initialize)(ctx) };
            if result < 0 {
                unsafe {
                    (api.terminate_destroy)(ctx);
                }
                return Err("The media engine could not start".to_string());
            }
            Ok(Mpv { ctx, api })
        }

        fn error_text(&self, code: i32) -> String {
            unsafe {
                let text = (self.api.error_string)(code);
                if text.is_null() {
                    format!("error {code}")
                } else {
                    CStr::from_ptr(text).to_string_lossy().to_string()
                }
            }
        }

        /// Send one command with an exact argument list (paths are not parsed).
        pub fn command(&self, args: &[&str]) -> Result<(), String> {
            let owned: Vec<CString> = args
                .iter()
                .map(|arg| CString::new(*arg).map_err(|error| error.to_string()))
                .collect::<Result<_, _>>()?;
            let mut pointers: Vec<*const c_char> = owned.iter().map(|arg| arg.as_ptr()).collect();
            pointers.push(std::ptr::null());
            let code = unsafe { (self.api.command)(self.ctx, pointers.as_mut_ptr()) };
            if code < 0 {
                Err(self.error_text(code))
            } else {
                Ok(())
            }
        }

        /// Set a property from a string value.
        pub fn set(&self, name: &str, value: &str) {
            let Ok(name) = CString::new(name) else {
                return;
            };
            let Ok(value) = CString::new(value) else {
                return;
            };
            unsafe {
                let _ = (self.api.set_property_string)(self.ctx, name.as_ptr(), value.as_ptr());
            }
        }

        /// Read a property as a string.
        pub fn get_string(&self, name: &str) -> Option<String> {
            let name = CString::new(name).ok()?;
            unsafe {
                let text = (self.api.get_property_string)(self.ctx, name.as_ptr());
                if text.is_null() {
                    return None;
                }
                let value = CStr::from_ptr(text).to_string_lossy().to_string();
                (self.api.free)(text as *mut c_void);
                Some(value)
            }
        }

        pub fn get_f64(&self, name: &str) -> Option<f64> {
            self.get_string(name)?.trim().parse().ok()
        }

        pub fn get_bool(&self, name: &str) -> Option<bool> {
            match self.get_string(name)?.trim() {
                "yes" | "true" | "1" => Some(true),
                "no" | "false" | "0" => Some(false),
                _ => None,
            }
        }
    }
}

#[cfg(windows)]
pub use imp::Mpv;

#[cfg(not(windows))]
pub struct Mpv;

#[cfg(not(windows))]
impl Mpv {
    pub fn new(_options: &[(&str, &str)]) -> Result<Mpv, String> {
        Err("Media playback is Windows-only".to_string())
    }
    pub fn command(&self, _args: &[&str]) -> Result<(), String> {
        Err("Media playback is Windows-only".to_string())
    }
    pub fn set(&self, _name: &str, _value: &str) {}
    pub fn get_string(&self, _name: &str) -> Option<String> {
        None
    }
    pub fn get_f64(&self, _name: &str) -> Option<f64> {
        None
    }
    pub fn get_bool(&self, _name: &str) -> Option<bool> {
        None
    }
}
