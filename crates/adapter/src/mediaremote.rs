//! MediaRemote lookup, async query block, and snapshot querying.

use std::ffi::{c_int, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::ffi::{
    _NSConcreteGlobalBlock, dispatch_get_global_queue, dispatch_semaphore_create,
    dispatch_semaphore_signal, dispatch_semaphore_wait, dispatch_time, dlopen, dlsym, Id, RTLD_NOW,
};
use crate::snapshot::{extract_snapshot, lock_or_recover, Snapshot};

const QUERY_TIMEOUT_NS: i64 = 2_000_000_000;

const MEDIA_REMOTE_PATH: &CStr =
    c"/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote";

pub(super) type GetNowPlayingInfoFn = unsafe extern "C" fn(*mut c_void, *const c_void);
pub(super) type SendCommandFn = unsafe extern "C" fn(c_int, *mut c_void) -> bool;

pub(super) struct MediaRemote {
    pub(super) get_now_playing_info: GetNowPlayingInfoFn,
    pub(super) send_command: Option<SendCommandFn>,
    pub(super) title_key: Id,
    pub(super) artist_key: Id,
    pub(super) album_key: Id,
    pub(super) artwork_key: Id,
    pub(super) elapsed_key: Option<Id>,
    pub(super) duration_key: Option<Id>,
    pub(super) playback_rate_key: Option<Id>,
    pub(super) timestamp_key: Option<Id>,
}

// The dictionary keys are immutable NSString constants owned by MediaRemote.
unsafe impl Send for MediaRemote {}
unsafe impl Sync for MediaRemote {}

static MEDIA_REMOTE: OnceLock<Option<MediaRemote>> = OnceLock::new();

/// Block ABI for the global `void (^)(CFDictionaryRef)` callback.
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

#[repr(C)]
struct BlockDescriptor {
    reserved: u64,
    size: u64,
}

#[repr(C)]
struct GetInfoBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*const GetInfoBlock, *const c_void),
    descriptor: *const BlockDescriptor,
}

// The block is immutable and lives for the whole process.
unsafe impl Send for GetInfoBlock {}
unsafe impl Sync for GetInfoBlock {}

static GET_INFO_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<GetInfoBlock>() as u64,
};

static GET_INFO_BLOCK: OnceLock<GetInfoBlock> = OnceLock::new();

fn get_info_block() -> &'static GetInfoBlock {
    GET_INFO_BLOCK.get_or_init(|| GetInfoBlock {
        isa: unsafe { &_NSConcreteGlobalBlock as *const c_void },
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke: get_info_callback,
        descriptor: &GET_INFO_DESCRIPTOR,
    })
}

static QUERY_SEMAPHORE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static QUERY_RESULT: Mutex<Option<Snapshot>> = Mutex::new(None);

pub(super) fn media_remote() -> Option<&'static MediaRemote> {
    MEDIA_REMOTE
        .get_or_init(|| unsafe {
            let framework = dlopen(MEDIA_REMOTE_PATH.as_ptr(), RTLD_NOW);
            if framework.is_null() {
                return None;
            }

            let get_info_ptr = dlsym(framework, c"MRMediaRemoteGetNowPlayingInfo".as_ptr());
            if get_info_ptr.is_null() {
                return None;
            }
            let send_command_ptr = dlsym(framework, c"MRMediaRemoteSendCommand".as_ptr());

            Some(MediaRemote {
                get_now_playing_info: std::mem::transmute::<*mut c_void, GetNowPlayingInfoFn>(
                    get_info_ptr,
                ),
                send_command: (!send_command_ptr.is_null())
                    .then(|| std::mem::transmute::<*mut c_void, SendCommandFn>(send_command_ptr)),
                title_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoTitle")?,
                artist_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoArtist")?,
                album_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoAlbum")?,
                artwork_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoArtworkData")?,
                elapsed_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoElapsedTime"),
                duration_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoDuration"),
                playback_rate_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoPlaybackRate"),
                timestamp_key: load_key(framework, c"kMRMediaRemoteNowPlayingInfoTimestamp"),
            })
        })
        .as_ref()
}

/// Loads a MediaRemote key constant (a pointer to an `NSString *` variable).
unsafe fn load_key(framework: *mut c_void, name: &CStr) -> Option<Id> {
    let symbol = dlsym(framework, name.as_ptr());
    if symbol.is_null() {
        return None;
    }
    let key = *(symbol as *const Id);
    (!key.is_null()).then_some(key)
}

unsafe extern "C" fn get_info_callback(_block: *const GetInfoBlock, info: *const c_void) {
    let snapshot = match media_remote() {
        Some(remote) if !info.is_null() => extract_snapshot(remote, info as Id),
        _ => Snapshot::default(),
    };

    *lock_or_recover(&QUERY_RESULT) = Some(snapshot);

    let semaphore = QUERY_SEMAPHORE.load(Ordering::Acquire);
    if !semaphore.is_null() {
        dispatch_semaphore_signal(semaphore);
    }
}

pub(super) unsafe fn query_snapshot(semaphore: *mut c_void) -> Snapshot {
    let Some(remote) = media_remote() else {
        return Snapshot::default();
    };

    *lock_or_recover(&QUERY_RESULT) = None;

    let block = get_info_block() as *const GetInfoBlock as *const c_void;
    let queue = dispatch_get_global_queue(0, 0);
    (remote.get_now_playing_info)(queue, block);

    let timeout = dispatch_time(0, QUERY_TIMEOUT_NS);
    let _ = dispatch_semaphore_wait(semaphore, timeout);

    lock_or_recover(&QUERY_RESULT).take().unwrap_or_default()
}

pub(super) fn create_semaphore() -> Option<*mut c_void> {
    let semaphore = unsafe { dispatch_semaphore_create(0) };
    if semaphore.is_null() {
        return None;
    }
    QUERY_SEMAPHORE.store(semaphore, Ordering::Release);
    Some(semaphore)
}
