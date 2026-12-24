//! A disk for tests whose power can be cut (#280): an SQLite VFS that keeps each file in memory and
//! puts on its "disk" only what SQLite syncs, so a test sees what a power cut would leave of the
//! store, and how many syncs a write cost.
//!
//! Each file has what was written to it and what was last synced of it. [`Disk::after_power_cut`]
//! is a new disk holding only the synced: a file never synced is gone, the others are as they were
//! synced, and the WAL index in shared memory is gone too, as after a restart. The connection on the
//! old disk is never closed cleanly first, so it can't checkpoint on its way out: it goes on
//! writing to the old disk alone.
//!
//! One connection at a time: locks always succeed.

use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use rusqlite::ffi;

/// A disk in memory with its own VFS, registered under a name of its own.
#[derive(Clone)]
pub struct Disk {
    inner: Arc<Mutex<Files>>,
    name: Arc<CString>,
}

#[derive(Default)]
struct Files {
    files: HashMap<String, File>,
    shm: HashMap<String, Vec<Box<[u8]>>>,
    syncs: usize,
    writes: usize,
}

#[derive(Default, Clone)]
struct File {
    written: Vec<u8>,
    /// What the last sync put on the disk; `None` until the file was first synced.
    synced: Option<Vec<u8>>,
}

impl Disk {
    /// An empty disk.
    pub fn new() -> Disk {
        Disk::with(Files::default())
    }

    fn with(files: Files) -> Disk {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = CString::new(format!("power-cut-{}", NEXT.fetch_add(1, Ordering::Relaxed))).unwrap();
        let disk = Disk { inner: Arc::new(Mutex::new(files)), name: Arc::new(name) };
        // SQLite keeps the VFS for good, and with it this disk's files: a test's worth.
        let app = Box::into_raw(Box::new(disk.clone())).cast::<c_void>();
        let vfs = Box::into_raw(Box::new(ffi::sqlite3_vfs {
            iVersion: 2,
            szOsFile: std::mem::size_of::<OpenFile>() as c_int,
            mxPathname: 512,
            pNext: std::ptr::null_mut(),
            zName: disk.name.as_ptr(),
            pAppData: app,
            xOpen: Some(open),
            xDelete: Some(delete),
            xAccess: Some(access),
            xFullPathname: Some(full_pathname),
            xDlOpen: None,
            xDlError: None,
            xDlSym: None,
            xDlClose: None,
            xRandomness: Some(randomness),
            xSleep: Some(sleep),
            xCurrentTime: Some(current_time),
            xGetLastError: Some(last_error),
            xCurrentTimeInt64: Some(current_time_int64),
            xSetSystemCall: None,
            xGetSystemCall: None,
            xNextSystemCall: None,
        }));
        // SAFETY: `vfs` and everything it points to live for the rest of the process.
        let registered = unsafe { ffi::sqlite3_vfs_register(vfs, 0) };
        assert_eq!(registered, ffi::SQLITE_OK, "the test disk's VFS registers");
        disk
    }

    /// The name of its VFS, to open a connection on it.
    pub fn vfs(&self) -> &str {
        self.name.to_str().unwrap()
    }

    /// How many syncs SQLite asked of it so far.
    pub fn syncs(&self) -> usize {
        self.inner.lock().unwrap().syncs
    }

    /// How many writes SQLite asked of it so far.
    pub fn writes(&self) -> usize {
        self.inner.lock().unwrap().writes
    }

    /// The disk as a power cut leaves it, now: a new disk with only what was synced. This one is as
    /// it was, and a connection open on it stays there.
    pub fn after_power_cut(&self) -> Disk {
        let files = self.inner.lock().unwrap();
        let files = files
            .files
            .iter()
            .filter_map(|(name, file)| {
                let synced = file.synced.clone()?;
                Some((name.clone(), File { written: synced.clone(), synced: Some(synced) }))
            })
            .collect();
        Disk::with(Files { files, ..Files::default() })
    }
}

/// An open file, as SQLite allocates it (`szOsFile`): the base it knows first.
#[repr(C)]
struct OpenFile {
    base: ffi::sqlite3_file,
    disk: *const Disk,
    name: *mut String,
    delete_on_close: bool,
}

static METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 2,
    xClose: Some(close),
    xRead: Some(read),
    xWrite: Some(write),
    xTruncate: Some(truncate),
    xSync: Some(sync),
    xFileSize: Some(file_size),
    xLock: Some(lock),
    xUnlock: Some(lock),
    xCheckReservedLock: Some(check_reserved_lock),
    xFileControl: Some(file_control),
    xSectorSize: Some(sector_size),
    xDeviceCharacteristics: Some(device_characteristics),
    xShmMap: Some(shm_map),
    xShmLock: Some(shm_lock),
    xShmBarrier: Some(shm_barrier),
    xShmUnmap: Some(shm_unmap),
    xFetch: None,
    xUnfetch: None,
};

unsafe fn disk_of<'a>(vfs: *mut ffi::sqlite3_vfs) -> &'a Disk {
    unsafe { &*(*vfs).pAppData.cast::<Disk>() }
}

unsafe fn opened<'a>(file: *mut ffi::sqlite3_file) -> (&'a Disk, &'a str, &'a OpenFile) {
    let file = unsafe { &*file.cast::<OpenFile>() };
    unsafe { (&*file.disk, (*file.name).as_str(), file) }
}

unsafe fn name_of(name: *const c_char) -> String {
    unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned()
}

unsafe extern "C" fn open(
    vfs: *mut ffi::sqlite3_vfs,
    name: ffi::sqlite3_filename,
    file: *mut ffi::sqlite3_file,
    flags: c_int,
    out_flags: *mut c_int,
) -> c_int {
    static TEMPORARY: AtomicUsize = AtomicUsize::new(0);
    let disk = unsafe { disk_of(vfs) };
    let name = match name.is_null() {
        true => format!("temporary-{}", TEMPORARY.fetch_add(1, Ordering::Relaxed)),
        false => unsafe { name_of(name) },
    };
    {
        let mut files = disk.inner.lock().unwrap();
        if !files.files.contains_key(&name) {
            if flags & ffi::SQLITE_OPEN_CREATE == 0 {
                unsafe { (*file).pMethods = std::ptr::null() };
                return ffi::SQLITE_CANTOPEN;
            }
            files.files.insert(name.clone(), File::default());
        }
    }
    let opened = OpenFile {
        base: ffi::sqlite3_file { pMethods: &METHODS },
        disk: disk as *const Disk,
        name: Box::into_raw(Box::new(name)),
        delete_on_close: flags & ffi::SQLITE_OPEN_DELETEONCLOSE != 0,
    };
    unsafe { std::ptr::write(file.cast::<OpenFile>(), opened) };
    if !out_flags.is_null() {
        unsafe { *out_flags = flags };
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn delete(vfs: *mut ffi::sqlite3_vfs, name: *const c_char, _sync_dir: c_int) -> c_int {
    let disk = unsafe { disk_of(vfs) };
    disk.inner.lock().unwrap().files.remove(&unsafe { name_of(name) });
    ffi::SQLITE_OK
}

unsafe extern "C" fn access(vfs: *mut ffi::sqlite3_vfs, name: *const c_char, _flags: c_int, out: *mut c_int) -> c_int {
    let disk = unsafe { disk_of(vfs) };
    let exists = disk.inner.lock().unwrap().files.contains_key(&unsafe { name_of(name) });
    unsafe { *out = c_int::from(exists) };
    ffi::SQLITE_OK
}

unsafe extern "C" fn full_pathname(
    _vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    size: c_int,
    out: *mut c_char,
) -> c_int {
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes_with_nul();
    if bytes.len() > size as usize {
        return ffi::SQLITE_CANTOPEN;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), out, bytes.len()) };
    ffi::SQLITE_OK
}

fn default_vfs() -> *mut ffi::sqlite3_vfs {
    unsafe { ffi::sqlite3_vfs_find(std::ptr::null()) }
}

unsafe extern "C" fn randomness(_vfs: *mut ffi::sqlite3_vfs, size: c_int, out: *mut c_char) -> c_int {
    let base = default_vfs();
    unsafe { ((*base).xRandomness.unwrap())(base, size, out) }
}

unsafe extern "C" fn sleep(_vfs: *mut ffi::sqlite3_vfs, microseconds: c_int) -> c_int {
    let base = default_vfs();
    unsafe { ((*base).xSleep.unwrap())(base, microseconds) }
}

unsafe extern "C" fn current_time(_vfs: *mut ffi::sqlite3_vfs, out: *mut f64) -> c_int {
    let base = default_vfs();
    unsafe { ((*base).xCurrentTime.unwrap())(base, out) }
}

unsafe extern "C" fn current_time_int64(_vfs: *mut ffi::sqlite3_vfs, out: *mut ffi::sqlite3_int64) -> c_int {
    let base = default_vfs();
    unsafe { ((*base).xCurrentTimeInt64.unwrap())(base, out) }
}

unsafe extern "C" fn last_error(_vfs: *mut ffi::sqlite3_vfs, _size: c_int, _out: *mut c_char) -> c_int {
    0
}

unsafe extern "C" fn close(file: *mut ffi::sqlite3_file) -> c_int {
    let (disk, name, opened) = unsafe { opened(file) };
    if opened.delete_on_close {
        disk.inner.lock().unwrap().files.remove(name);
    }
    drop(unsafe { Box::from_raw(opened.name) });
    ffi::SQLITE_OK
}

unsafe extern "C" fn read(file: *mut ffi::sqlite3_file, buffer: *mut c_void, amount: c_int, offset: i64) -> c_int {
    let (disk, name, _) = unsafe { opened(file) };
    let files = disk.inner.lock().unwrap();
    let written = files.files.get(name).map(|f| f.written.as_slice()).unwrap_or_default();
    let out = unsafe { std::slice::from_raw_parts_mut(buffer.cast::<u8>(), amount as usize) };
    let start = (offset as usize).min(written.len());
    let end = (offset as usize + out.len()).min(written.len());
    let have = end - start;
    out[..have].copy_from_slice(&written[start..end]);
    if have < out.len() {
        out[have..].fill(0);
        return ffi::SQLITE_IOERR_SHORT_READ;
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn write(file: *mut ffi::sqlite3_file, buffer: *const c_void, amount: c_int, offset: i64) -> c_int {
    let (disk, name, _) = unsafe { opened(file) };
    let mut files = disk.inner.lock().unwrap();
    files.writes += 1;
    let written = &mut files.files.entry(name.to_owned()).or_default().written;
    let data = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), amount as usize) };
    let end = offset as usize + data.len();
    if written.len() < end {
        written.resize(end, 0);
    }
    written[offset as usize..end].copy_from_slice(data);
    ffi::SQLITE_OK
}

unsafe extern "C" fn truncate(file: *mut ffi::sqlite3_file, size: i64) -> c_int {
    let (disk, name, _) = unsafe { opened(file) };
    let mut files = disk.inner.lock().unwrap();
    files.files.entry(name.to_owned()).or_default().written.resize(size as usize, 0);
    ffi::SQLITE_OK
}

unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, _flags: c_int) -> c_int {
    let (disk, name, _) = unsafe { opened(file) };
    let mut files = disk.inner.lock().unwrap();
    files.syncs += 1;
    let file = files.files.entry(name.to_owned()).or_default();
    file.synced = Some(file.written.clone());
    ffi::SQLITE_OK
}

unsafe extern "C" fn file_size(file: *mut ffi::sqlite3_file, size: *mut i64) -> c_int {
    let (disk, name, _) = unsafe { opened(file) };
    let files = disk.inner.lock().unwrap();
    unsafe { *size = files.files.get(name).map_or(0, |f| f.written.len() as i64) };
    ffi::SQLITE_OK
}

unsafe extern "C" fn lock(_file: *mut ffi::sqlite3_file, _level: c_int) -> c_int {
    ffi::SQLITE_OK
}

unsafe extern "C" fn check_reserved_lock(_file: *mut ffi::sqlite3_file, out: *mut c_int) -> c_int {
    unsafe { *out = 0 };
    ffi::SQLITE_OK
}

unsafe extern "C" fn file_control(_file: *mut ffi::sqlite3_file, _op: c_int, _arg: *mut c_void) -> c_int {
    ffi::SQLITE_NOTFOUND
}

unsafe extern "C" fn sector_size(_file: *mut ffi::sqlite3_file) -> c_int {
    512
}

unsafe extern "C" fn device_characteristics(_file: *mut ffi::sqlite3_file) -> c_int {
    0
}

unsafe extern "C" fn shm_map(
    file: *mut ffi::sqlite3_file,
    region: c_int,
    size: c_int,
    extend: c_int,
    out: *mut *mut c_void,
) -> c_int {
    let (disk, name, _) = unsafe { opened(file) };
    let mut files = disk.inner.lock().unwrap();
    let regions = files.shm.entry(name.to_owned()).or_default();
    let region = region as usize;
    if regions.len() <= region && extend != 0 {
        regions.resize_with(region + 1, || vec![0; size as usize].into_boxed_slice());
    }
    // A region's memory stays where it is: each is a box of its own.
    unsafe { *out = regions.get_mut(region).map_or(std::ptr::null_mut(), |r| r.as_mut_ptr().cast()) };
    ffi::SQLITE_OK
}

unsafe extern "C" fn shm_lock(_file: *mut ffi::sqlite3_file, _offset: c_int, _n: c_int, _flags: c_int) -> c_int {
    ffi::SQLITE_OK
}

unsafe extern "C" fn shm_barrier(_file: *mut ffi::sqlite3_file) {
    std::sync::atomic::fence(Ordering::SeqCst);
}

unsafe extern "C" fn shm_unmap(file: *mut ffi::sqlite3_file, delete: c_int) -> c_int {
    let (disk, name, _) = unsafe { opened(file) };
    if delete != 0 {
        disk.inner.lock().unwrap().shm.remove(name);
    }
    ffi::SQLITE_OK
}
