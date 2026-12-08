//! M12.54: the few functions of NVIDIA's CUDA Driver API that the GPU transcode ([`crate::nvdec`]) needs from the
//! driver's `nvcuda.dll`, as the CUDA Driver API reference documents them: starting CUDA and making a context on the
//! first device (`cuInit`, `cuDeviceGet`, `cuCtxCreate_v2`, `cuCtxDestroy_v2`), making it current on a thread and
//! taking it off again (`cuCtxPushCurrent_v2`, `cuCtxPopCurrent_v2`), device memory (`cuMemAlloc_v2`, `cuMemFree_v2`)
//! and copies within it (`cuMemcpyDtoD_v2`), filling a rectangle of it with a byte (`cuMemsetD2D8_v2`, M12.56: the
//! black bands beside or above and below a picture), and waiting for the work given (`cuCtxSynchronize`). M12.57: a
//! module of DiscCraft's own kernels, written in PTX (NVIDIA's virtual instruction set, as its PTX ISA reference
//! describes it), which the driver compiles for the card when it is loaded (`cuModuleLoadData`, `cuModuleGetFunction`,
//! `cuModuleUnload`), and running them (`cuLaunchKernel`); M12.58: copying a table into device memory
//! (`cuMemcpyHtoD_v2`). Every function is a plain call of integers and pointers; no
//! structure is passed.

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) mod imp {
    use std::ffi::c_void;

    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW, GetProcAddress,
        LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{PCSTR, PCWSTR, s, w};

    type Init = unsafe extern "system" fn(u32) -> i32;
    type DeviceGet = unsafe extern "system" fn(*mut i32, i32) -> i32;
    type CtxCreate = unsafe extern "system" fn(*mut *mut c_void, u32, i32) -> i32;
    type CtxOne = unsafe extern "system" fn(*mut c_void) -> i32;
    type CtxPop = unsafe extern "system" fn(*mut *mut c_void) -> i32;
    type MemAlloc = unsafe extern "system" fn(*mut u64, usize) -> i32;
    type MemFree = unsafe extern "system" fn(u64) -> i32;
    type CopyDtoD = unsafe extern "system" fn(u64, u64, usize) -> i32;
    type CopyHtoD = unsafe extern "system" fn(u64, *const c_void, usize) -> i32;
    type Memset2D = unsafe extern "system" fn(u64, usize, u8, usize, usize) -> i32;
    type ModuleLoad = unsafe extern "system" fn(*mut *mut c_void, *const c_void) -> i32;
    type ModuleFunction =
        unsafe extern "system" fn(*mut *mut c_void, *mut c_void, *const std::ffi::c_char) -> i32;
    type Launch = unsafe extern "system" fn(
        *mut c_void,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> i32;
    type Synchronize = unsafe extern "system" fn() -> i32;

    /// A library of NVIDIA's driver loaded from the system folder; its handle let go when dropped, the library itself
    /// kept loaded until the process ends ([`keep_loaded`]).
    pub(crate) struct Library(HMODULE);

    impl Library {
        /// Loads `name` from the system folder only (M6.578: never from the program's folder, the current folder or
        /// PATH, where another file of the same name could be planted), and keeps it loaded (M6.674).
        pub(crate) fn load(name: PCWSTR, shown: &str) -> Result<Self, String> {
            // SAFETY: `name` is a NUL-terminated wide string literal and there is no file handle (it must be null);
            // loading a system library runs its own start-up.
            let library = unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map(Self)
                .map_err(|error| format!("{shown} is not there ({error})"))?;
            keep_loaded(name);
            Ok(library)
        }

        /// The address of the export `name` (NUL-terminated), or an error naming it.
        pub(crate) fn address(&self, name: PCSTR, shown: &str) -> Result<usize, String> {
            // SAFETY: the module is loaded for as long as `self` lives, and `name` is a NUL-terminated literal.
            let found = unsafe { GetProcAddress(self.0, name) };
            found
                .map(|function| function as usize)
                .ok_or_else(|| format!("the NVIDIA driver has no {shown}"))
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: the module was loaded by `load` and nothing from it is called through this handle after this; it
            // stays mapped (pinned by `keep_loaded`).
            let _ = unsafe { FreeLibrary(self.0) };
        }
    }

    /// M6.674: keeps the loaded library `name` (one of NVIDIA's driver: `nvcuda.dll`, `nvcuvid.dll`,
    /// `nvEncodeAPI64.dll`) mapped until the process ends, whatever handles are let go. A transcode on the card loads
    /// them and lets them go when it ends, and Blu-ray builds run several at once (one a worker): before, the last one
    /// to end unloaded the driver's libraries and the next loaded and started them again, while threads the driver
    /// starts for its own work may still run in code being unmapped (the quality gate's 0xc0000005 in
    /// `gpu_transcode` and `disccraft_platform`, M6.638, came only with several card users in the process). Kept
    /// loaded, they start once a process, as for an application linked to them.
    pub(crate) fn keep_loaded(name: PCWSTR) {
        let mut module = HMODULE::default();
        // SAFETY: `name` is a NUL-terminated wide string literal naming a module this process has just loaded; the
        // out-pointer is valid. Pinning only stops the module from being unloaded.
        let _ = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, name, &raw mut module) };
    }

    /// A function pointer of type `F` at `address` (nonzero, from the driver).
    ///
    /// # Safety
    ///
    /// `address` must be a function of exactly the signature `F`.
    pub(crate) unsafe fn function<F: Copy>(address: usize) -> F {
        // SAFETY: the caller vouches that the address is a function of signature `F`, a function pointer the size of a
        // `usize`.
        unsafe { std::mem::transmute_copy::<usize, F>(&address) }
    }

    /// The CUDA driver's functions used here.
    struct Functions {
        destroy: CtxOne,
        push: CtxOne,
        pop: CtxPop,
        alloc: MemAlloc,
        free: MemFree,
        copy: CopyDtoD,
        upload: CopyHtoD,
        fill: Memset2D,
        synchronize: Synchronize,
        load: ModuleLoad,
        unload: CtxOne,
        get_function: ModuleFunction,
        launch: Launch,
    }

    /// A CUDA context on the first CUDA device (the NVIDIA card), destroyed when dropped.
    pub(crate) struct Context {
        raw: *mut c_void,
        functions: Functions,
        // Dropped last: the functions live in it.
        _library: Library,
    }

    impl Context {
        /// Starts CUDA and makes a context on the first device; it is current on this thread until [`Context::pop`].
        pub(crate) fn create() -> Result<Self, String> {
            let library = Library::load(w!("nvcuda.dll"), "nvcuda.dll (an NVIDIA driver)")?;
            let get = |name: PCSTR, shown: &str| library.address(name, shown);
            // SAFETY: (for each `function` below) the exports have the CUDA Driver API's signatures named by their types:
            // `CUresult cuInit(unsigned int)`, `cuDeviceGet(CUdevice*, int)`, `cuCtxCreate_v2(CUcontext*, unsigned
            // int, CUdevice)`, `cuCtxDestroy_v2(CUcontext)`, `cuCtxPushCurrent_v2(CUcontext)`,
            // `cuCtxPopCurrent_v2(CUcontext*)`, `cuMemAlloc_v2(CUdeviceptr*, size_t)`, `cuMemFree_v2(CUdeviceptr)`,
            // `cuMemcpyDtoD_v2(CUdeviceptr, CUdeviceptr, size_t)`, `cuMemsetD2D8_v2(CUdeviceptr, size_t, unsigned
            // char, size_t, size_t)`, `cuCtxSynchronize(void)`, `cuModuleLoadData(CUmodule*, const void*)`,
            // `cuModuleUnload(CUmodule)`, `cuMemcpyHtoD_v2(CUdeviceptr, const void*, size_t)`,
            // `cuModuleGetFunction(CUfunction*, CUmodule, const char*)` and
            // `cuLaunchKernel(CUfunction, unsigned int x 7, CUstream, void**, void**)`, with `CUdevice` an int,
            // `CUcontext`, `CUmodule`, `CUfunction` and `CUstream` pointers and `CUdeviceptr` 64 bits.
            let init: Init = unsafe { function(get(s!("cuInit"), "cuInit")?) };
            // SAFETY: as above.
            let device_get: DeviceGet = unsafe { function(get(s!("cuDeviceGet"), "cuDeviceGet")?) };
            // SAFETY: as above.
            let create: CtxCreate =
                unsafe { function(get(s!("cuCtxCreate_v2"), "cuCtxCreate_v2")?) };
            // SAFETY: as above.
            let functions = unsafe {
                Functions {
                    destroy: function(get(s!("cuCtxDestroy_v2"), "cuCtxDestroy_v2")?),
                    push: function(get(s!("cuCtxPushCurrent_v2"), "cuCtxPushCurrent_v2")?),
                    pop: function(get(s!("cuCtxPopCurrent_v2"), "cuCtxPopCurrent_v2")?),
                    alloc: function(get(s!("cuMemAlloc_v2"), "cuMemAlloc_v2")?),
                    free: function(get(s!("cuMemFree_v2"), "cuMemFree_v2")?),
                    copy: function(get(s!("cuMemcpyDtoD_v2"), "cuMemcpyDtoD_v2")?),
                    upload: function(get(s!("cuMemcpyHtoD_v2"), "cuMemcpyHtoD_v2")?),
                    fill: function(get(s!("cuMemsetD2D8_v2"), "cuMemsetD2D8_v2")?),
                    synchronize: function(get(s!("cuCtxSynchronize"), "cuCtxSynchronize")?),
                    load: function(get(s!("cuModuleLoadData"), "cuModuleLoadData")?),
                    unload: function(get(s!("cuModuleUnload"), "cuModuleUnload")?),
                    get_function: function(get(s!("cuModuleGetFunction"), "cuModuleGetFunction")?),
                    launch: function(get(s!("cuLaunchKernel"), "cuLaunchKernel")?),
                }
            };
            // SAFETY: cuInit takes flags 0.
            let status = unsafe { init(0) };
            if status != 0 {
                return Err(format!("CUDA did not start (error {status})"));
            }
            let mut device = 0i32;
            // SAFETY: a valid out-pointer and the first device.
            let status = unsafe { device_get(&raw mut device, 0) };
            if status != 0 {
                return Err(format!("no CUDA device (error {status})"));
            }
            let mut raw = std::ptr::null_mut();
            // SAFETY: a valid out-pointer, no flags, the device found above.
            let status = unsafe { create(&raw mut raw, 0, device) };
            if status != 0 || raw.is_null() {
                return Err(format!("no CUDA context (error {status})"));
            }
            Ok(Self {
                raw,
                functions,
                _library: library,
            })
        }

        /// The context's handle (for the decoder and the encoder, which work in it).
        pub(crate) fn raw(&self) -> *mut c_void {
            self.raw
        }

        /// Makes the context current on this thread (until [`Context::pop`]).
        pub(crate) fn push(&self) -> Result<(), String> {
            // SAFETY: the context lives as long as `self`.
            match unsafe { (self.functions.push)(self.raw) } {
                0 => Ok(()),
                status => Err(format!(
                    "the CUDA context could not be made current (error {status})"
                )),
            }
        }

        /// Takes the current context off this thread again.
        pub(crate) fn pop(&self) {
            let mut popped = std::ptr::null_mut();
            // SAFETY: a valid out-pointer.
            let _ = unsafe { (self.functions.pop)(&raw mut popped) };
        }

        /// `bytes` of device memory, or an error.
        pub(crate) fn alloc(&self, bytes: usize) -> Result<u64, String> {
            let mut address = 0u64;
            // SAFETY: a valid out-pointer; the context is current (the callers push it).
            match unsafe { (self.functions.alloc)(&raw mut address, bytes) } {
                0 if address != 0 => Ok(address),
                status => Err(format!("no GPU memory for a picture (error {status})")),
            }
        }

        /// Frees device memory from [`Context::alloc`].
        pub(crate) fn free(&self, address: u64) {
            // SAFETY: memory this context allocated, freed once.
            let _ = unsafe { (self.functions.free)(address) };
        }

        /// Copies `bytes` within device memory.
        pub(crate) fn copy(&self, to: u64, from: u64, bytes: usize) -> Result<(), String> {
            // SAFETY: the callers pass ranges of device memory they hold (a mapped decoded picture, their own buffer)
            // at least `bytes` long.
            match unsafe { (self.functions.copy)(to, from, bytes) } {
                0 => Ok(()),
                status => Err(format!("a GPU copy failed (error {status})")),
            }
        }

        /// M12.58: copies `bytes` from the processor's memory into device memory at `to` (at least as long).
        pub(crate) fn upload(&self, to: u64, bytes: &[u8]) -> Result<(), String> {
            // SAFETY: `bytes` is readable for its length during the call; the callers pass device memory they
            // allocated at least that long; the context is current.
            match unsafe { (self.functions.upload)(to, bytes.as_ptr().cast(), bytes.len()) } {
                0 => Ok(()),
                status => Err(format!("a copy to the GPU failed (error {status})")),
            }
        }

        /// Sets `width` bytes of each of `height` rows of device memory, `pitch` bytes apart from `to`, to `value`
        /// (nothing when either is 0).
        pub(crate) fn fill(
            &self,
            to: u64,
            pitch: usize,
            value: u8,
            (width, height): (usize, usize),
        ) -> Result<(), String> {
            if width == 0 || height == 0 {
                return Ok(());
            }
            // SAFETY: the callers pass a rectangle of a device buffer they hold (`height` rows of `pitch` bytes from
            // `to`, `width <= pitch`).
            match unsafe { (self.functions.fill)(to, pitch, value, width, height) } {
                0 => Ok(()),
                status => Err(format!("a GPU fill failed (error {status})")),
            }
        }

        /// M12.57: loads `ptx` (PTX text, NUL-terminated) as a module of the context, compiled by the driver for the
        /// card; it lives as long as the context (unloaded with [`Context::unload`]).
        pub(crate) fn load(&self, ptx: &std::ffi::CStr) -> Result<*mut c_void, String> {
            let mut module = std::ptr::null_mut();
            // SAFETY: a valid out-pointer and a NUL-terminated PTX text, read during the call; the context is current
            // (the callers push it).
            match unsafe { (self.functions.load)(&raw mut module, ptx.as_ptr().cast()) } {
                0 if !module.is_null() => Ok(module),
                status => Err(format!(
                    "the card's driver did not take DiscCraft's kernels (error {status})"
                )),
            }
        }

        /// Unloads a module of [`Context::load`].
        pub(crate) fn unload(&self, module: *mut c_void) {
            // SAFETY: a module this context loaded, unloaded once, after its last kernel ran.
            let _ = unsafe { (self.functions.unload)(module) };
        }

        /// The kernel `name` of `module`.
        pub(crate) fn function(
            &self,
            module: *mut c_void,
            name: &std::ffi::CStr,
        ) -> Result<*mut c_void, String> {
            let mut kernel = std::ptr::null_mut();
            // SAFETY: a valid out-pointer, a loaded module and a NUL-terminated name.
            match unsafe { (self.functions.get_function)(&raw mut kernel, module, name.as_ptr()) } {
                0 if !kernel.is_null() => Ok(kernel),
                status => Err(format!("no kernel {name:?} (error {status})")),
            }
        }

        /// Runs `kernel` over `blocks` blocks of `threads` threads (x and y) on the context's own stream, with
        /// `arguments`: a pointer to each of its parameters' values, in order.
        ///
        /// # Safety
        ///
        /// `arguments` must point at values of exactly the kernel's parameters' types, in order, and the memory they
        /// name must be what the kernel reads and writes for that many threads.
        pub(crate) unsafe fn launch(
            &self,
            kernel: *mut c_void,
            (blocks, threads): ((u32, u32), (u32, u32)),
            arguments: &mut [*mut c_void],
        ) -> Result<(), String> {
            // SAFETY: as the caller vouches; one z layer, no shared memory, the null (default) stream, no `extra`.
            let status = unsafe {
                (self.functions.launch)(
                    kernel,
                    blocks.0,
                    blocks.1,
                    1,
                    threads.0,
                    threads.1,
                    1,
                    0,
                    std::ptr::null_mut(),
                    arguments.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            };
            match status {
                0 => Ok(()),
                status => Err(format!("a kernel did not run (error {status})")),
            }
        }

        /// Waits until the work given to the context is done.
        pub(crate) fn synchronize(&self) -> Result<(), String> {
            // SAFETY: no arguments; the context is current.
            match unsafe { (self.functions.synchronize)() } {
                0 => Ok(()),
                status => Err(format!("the GPU stopped (error {status})")),
            }
        }
    }

    impl Drop for Context {
        fn drop(&mut self) {
            if !self.raw.is_null() {
                // SAFETY: the context `create` made, destroyed once, after everything that used it.
                let _ = unsafe { (self.functions.destroy)(self.raw) };
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::Library;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::core::w;

        /// M6.674: a library loaded through [`Library`] stays mapped after its handle goes (the NVIDIA driver's
        /// libraries are not unloaded and started again for each transcode). A small system library no test loads
        /// otherwise stands in for the driver's, which a machine without an NVIDIA card has not.
        #[test]
        fn a_library_stays_loaded_after_its_handle_goes() {
            // SAFETY: a NUL-terminated name; only asks whether the module is mapped.
            let before = unsafe { GetModuleHandleW(w!("msimg32.dll")) }.is_ok();
            let library = Library::load(w!("msimg32.dll"), "msimg32.dll");
            assert!(library.is_ok(), "the system's msimg32.dll loads");
            drop(library);
            // SAFETY: as above.
            let after = unsafe { GetModuleHandleW(w!("msimg32.dll")) }.is_ok();
            assert!(
                after,
                "the library stays mapped after its handle goes (mapped before: {before})"
            );
        }
    }
}
