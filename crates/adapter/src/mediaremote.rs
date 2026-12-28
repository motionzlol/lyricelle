//! MediaRemote lookup, async query block, and snapshot querying.

use std::ffi::{c_int, c_void, CStr};
use std::sync::{Mutex, OnceLock};

use crate::ffi::{
    _NSConcreteGlobalBlock, dispatch_get_global_queue, dispatch_semaphore_create,
    dispatch_semaphore_signal, dispatch_semaphore_wait, dispatch_time, dlopen, dlsym, Id, RTLD_NOW,
};
use crate::snapshot::{extract_snapshot, lock_or_recover, Snapshot};

const QUERY_TIMEOUT_NS: i64 = 2_000_000_000;
const DISPATCH_TIME_NOW: u64 = 0;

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

/// The shared callback mailbox for MediaRemote queries.
pub(crate) struct QueryInbox {
    semaphore: *mut c_void,
    result: Mutex<Option<Snapshot>>,
}

// The semaphore handle is owned by the process-wide inbox.
unsafe impl Send for QueryInbox {}
unsafe impl Sync for QueryInbox {}

impl QueryInbox {
    fn create() -> Option<Self> {
        let semaphore = unsafe { dispatch_semaphore_create(0) };
        if semaphore.is_null() {
            return None;
        }
        Some(Self {
            semaphore,
            result: Mutex::new(None),
        })
    }

    /// Drains any signal left by a callback that arrived after an earlier
    /// query timed out, then clears the stored result.
    fn begin(&self) {
        loop {
            let signalled = unsafe { dispatch_semaphore_wait(self.semaphore, DISPATCH_TIME_NOW) };
            if signalled != 0 {
                break;
            }
        }
        *lock_or_recover(&self.result) = None;
    }

    fn deliver(&self, snapshot: Snapshot) {
        *lock_or_recover(&self.result) = Some(snapshot);
        unsafe {
            dispatch_semaphore_signal(self.semaphore);
        }
    }

    /// Waits for the callback up to `timeout_ns`; `None` means it timed out.
    fn wait(&self, timeout_ns: i64) -> Option<Snapshot> {
        let timeout = unsafe { dispatch_time(0, timeout_ns) };
        let signalled = unsafe { dispatch_semaphore_wait(self.semaphore, timeout) };
        if signalled != 0 {
            return None;
        }
        lock_or_recover(&self.result).take()
    }
}

static QUERY_INBOX: OnceLock<Option<QueryInbox>> = OnceLock::new();

pub(crate) fn query_inbox() -> Option<&'static QueryInbox> {
    QUERY_INBOX.get_or_init(QueryInbox::create).as_ref()
}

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

    if let Some(inbox) = query_inbox() {
        inbox.deliver(snapshot);
    }
}

/// Runs one synchronous query. Returns `None` when MediaRemote does not answer
/// within the timeout, so callers can keep their previous snapshot rather than
/// publishing an empty track.
pub(crate) unsafe fn query_snapshot(inbox: &QueryInbox) -> Option<Snapshot> {
    let remote = media_remote()?;

    inbox.begin();
    let block = get_info_block() as *const GetInfoBlock as *const c_void;
    let queue = dispatch_get_global_queue(0, 0);
    (remote.get_now_playing_info)(queue, block);

    inbox.wait(QUERY_TIMEOUT_NS)
}

#[cfg(test)]
mod tests {
    use super::{QueryInbox, Snapshot};
    use std::time::Duration;

    fn snapshot(title: &str) -> Snapshot {
        Snapshot {
            title: title.into(),
            ..Snapshot::default()
        }
    }

    #[test]
    fn a_late_callback_does_not_desynchronize_the_next_query() {
        let inbox = QueryInbox::create().expect("semaphore");
        std::thread::scope(|scope| {
            // Query 1 times out; its callback only arrives afterwards.
            inbox.begin();
            let late = scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(40));
                inbox.deliver(snapshot("stale"));
            });
            assert!(inbox.wait(10_000_000).is_none());
            late.join().unwrap();

            // Without draining the stale signal, query 2 would wake
            // immediately and return `None`; its own callback must win.
            inbox.begin();
            let current = scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(20));
                inbox.deliver(snapshot("current"));
            });
            let result = inbox.wait(1_000_000_000).expect("current snapshot");
            assert_eq!(result.title, "current");
            current.join().unwrap();
        });
    }

    #[test]
    fn a_callback_that_lands_after_the_next_begin_still_returns_data() {
        let inbox = QueryInbox::create().expect("semaphore");
        std::thread::scope(|scope| {
            inbox.begin();
            let delayed = scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                inbox.deliver(snapshot("delayed"));
            });
            std::thread::sleep(Duration::from_millis(5));
            inbox.begin();
            let result = inbox.wait(1_000_000_000).expect("delayed snapshot");
            assert_eq!(result.title, "delayed");
            delayed.join().unwrap();
        });
    }

    #[test]
    fn begin_clears_a_result_that_was_never_waited_for() {
        let inbox = QueryInbox::create().expect("semaphore");
        inbox.deliver(snapshot("orphan"));
        inbox.begin();
        assert!(inbox.wait(10_000_000).is_none());
    }
}
