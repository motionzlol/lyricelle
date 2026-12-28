//! MediaRemote lookup, async query block, and snapshot querying.

use std::ffi::{c_int, c_void, CStr};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::ffi::{_NSConcreteStackBlock, dispatch_get_global_queue, dlopen, dlsym, Id, RTLD_NOW};
use crate::snapshot::{extract_snapshot, lock_or_recover, Snapshot};

const QUERY_TIMEOUT: Duration = Duration::from_secs(2);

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

/// Block ABI descriptor for a `void (^)(CFDictionaryRef)` block.
#[repr(C)]
struct QueryBlockDescriptor {
    reserved: u64,
    size: u64,
}

/// A stack block carrying the generation of the query that issued it. The
/// MediaRemote API copies the block before returning, and every copy keeps the
/// captured `generation`; the callback uses it to discard replies from
/// queries that already timed out.
#[repr(C)]
struct QueryBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*const QueryBlock, *const c_void),
    descriptor: *const QueryBlockDescriptor,
    generation: u64,
}

static QUERY_BLOCK_DESCRIPTOR: QueryBlockDescriptor = QueryBlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<QueryBlock>() as u64,
};

#[derive(Default)]
struct MailboxState {
    generation: u64,
    active: bool,
    result: Option<Snapshot>,
}

/// The shared mailbox for MediaRemote queries.
pub(crate) struct QueryInbox {
    state: Mutex<MailboxState>,
    changed: Condvar,
}

impl QueryInbox {
    fn create() -> Self {
        Self {
            state: Mutex::new(MailboxState::default()),
            changed: Condvar::new(),
        }
    }

    /// Starts a new query generation. Replies tagged with an older generation
    /// are dropped, so a slow callback cannot be mistaken for a fresh reply.
    fn begin(&self) -> u64 {
        let mut state = lock_or_recover(&self.state);
        state.generation = state.generation.wrapping_add(1);
        state.active = true;
        state.result = None;
        state.generation
    }

    fn deliver(&self, generation: u64, snapshot: Snapshot) {
        let mut state = lock_or_recover(&self.state);
        if !state.active || generation != state.generation {
            return;
        }
        state.active = false;
        state.result = Some(snapshot);
        self.changed.notify_all();
    }

    /// Waits for the reply matching the latest `begin()`; `None` on timeout.
    fn wait(&self, timeout: Duration) -> Option<Snapshot> {
        let deadline = Instant::now().checked_add(timeout)?;
        let mut state = lock_or_recover(&self.state);
        loop {
            if let Some(snapshot) = state.result.take() {
                return Some(snapshot);
            }
            if !state.active {
                return None;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                state.active = false;
                return None;
            };
            let (guard, wait) = self
                .changed
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
            if wait.timed_out() && state.result.is_none() {
                state.active = false;
                return None;
            }
        }
    }
}

static QUERY_INBOX: OnceLock<QueryInbox> = OnceLock::new();

pub(crate) fn query_inbox() -> &'static QueryInbox {
    QUERY_INBOX.get_or_init(QueryInbox::create)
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

unsafe fn deliver_reply(inbox: &QueryInbox, generation: u64, info: *const c_void) {
    let snapshot = if info.is_null() {
        Snapshot::default()
    } else {
        match media_remote() {
            Some(remote) => extract_snapshot(remote, info as Id),
            None => Snapshot::default(),
        }
    };
    inbox.deliver(generation, snapshot);
}

unsafe extern "C" fn query_callback(block: *const QueryBlock, info: *const c_void) {
    let generation = (*block).generation;
    deliver_reply(query_inbox(), generation, info);
}

/// Runs one synchronous query. Returns `None` when MediaRemote does not answer
/// within the timeout, so callers can keep their previous snapshot rather than
/// publishing an empty track. Replies to timed-out queries are discarded by
/// generation, so they can never resolve or corrupt a later query.
pub(crate) unsafe fn query_snapshot(inbox: &QueryInbox) -> Option<Snapshot> {
    let remote = media_remote()?;

    let generation = inbox.begin();
    let block = QueryBlock {
        isa: &_NSConcreteStackBlock as *const c_void,
        flags: 0,
        reserved: 0,
        invoke: query_callback,
        descriptor: &QUERY_BLOCK_DESCRIPTOR,
        generation,
    };
    let block_ptr = &block as *const QueryBlock as *const c_void;
    let queue = dispatch_get_global_queue(0, 0);
    (remote.get_now_playing_info)(queue, block_ptr);

    inbox.wait(QUERY_TIMEOUT)
}

#[cfg(test)]
mod tests {
    use super::{
        deliver_reply, query_callback, QueryBlock, QueryInbox, Snapshot, QUERY_BLOCK_DESCRIPTOR,
    };
    use crate::ffi::_NSConcreteStackBlock;
    use std::ptr;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    fn snapshot(title: &str) -> Snapshot {
        Snapshot {
            title: title.into(),
            ..Snapshot::default()
        }
    }

    fn block_for(generation: u64) -> QueryBlock {
        QueryBlock {
            isa: unsafe { &_NSConcreteStackBlock as *const _ },
            flags: 0,
            reserved: 0,
            invoke: query_callback,
            descriptor: &QUERY_BLOCK_DESCRIPTOR,
            generation,
        }
    }

    #[test]
    fn a_matching_reply_wakes_the_waiter() {
        let inbox = QueryInbox::create();
        let generation = inbox.begin();
        let (started_tx, started_rx) = mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(|| {
                started_tx.send(()).unwrap();
                inbox.deliver(generation, snapshot("current"));
            });
            started_rx.recv().unwrap();
            let result = inbox
                .wait(Duration::from_secs(5))
                .expect("current snapshot");
            assert_eq!(result.title, "current");
        });
    }

    #[test]
    fn replies_from_an_earlier_generation_are_dropped() {
        let inbox = QueryInbox::create();
        let first = inbox.begin();
        let second = inbox.begin();
        assert_ne!(first, second);

        // A reply tagged with the superseded generation must not resolve the
        // active query.
        inbox.deliver(first, snapshot("stale"));
        assert!(inbox.wait(Duration::from_millis(20)).is_none());

        let third = inbox.begin();
        inbox.deliver(third, snapshot("current"));
        let result = inbox
            .wait(Duration::from_secs(1))
            .expect("current snapshot");
        assert_eq!(result.title, "current");
    }

    #[test]
    fn a_reply_after_a_timeout_cannot_resolve_the_next_query() {
        let inbox = QueryInbox::create();
        let timed_out = inbox.begin();
        assert!(inbox.wait(Duration::from_millis(20)).is_none());

        inbox.begin();
        inbox.deliver(timed_out, snapshot("late"));
        assert!(inbox.wait(Duration::from_millis(20)).is_none());

        let third = inbox.begin();
        inbox.deliver(third, snapshot("current"));
        let result = inbox
            .wait(Duration::from_secs(1))
            .expect("current snapshot");
        assert_eq!(result.title, "current");
    }

    #[test]
    fn copied_blocks_keep_their_captured_generation() {
        extern "C" {
            fn _Block_copy(block: *const std::ffi::c_void) -> *mut std::ffi::c_void;
            fn _Block_release(block: *const std::ffi::c_void);
        }
        let block = block_for(42);
        unsafe {
            let copied = _Block_copy(&block as *const QueryBlock as *const _);
            assert!(!copied.is_null());
            assert_ne!(copied as *const QueryBlock, &block as *const QueryBlock);
            assert_eq!((*(copied as *const QueryBlock)).generation, 42);
            _Block_release(copied);
        }
    }

    #[test]
    fn callback_delivers_only_the_active_generation() {
        let inbox = super::query_inbox();
        let stale = inbox.begin();
        let current = inbox.begin();

        let stale_block = block_for(stale);
        let current_block = block_for(current);
        unsafe {
            query_callback(&stale_block, ptr::null());
            query_callback(&current_block, ptr::null());
        }
        let result = inbox
            .wait(Duration::from_secs(1))
            .expect("current snapshot");
        assert_eq!(result.title, "");

        // Direct helper check for the local inbox delivery path.
        let local = QueryInbox::create();
        let generation = local.begin();
        unsafe {
            deliver_reply(&local, generation, ptr::null());
        }
        assert!(local.wait(Duration::from_secs(1)).is_some());
    }
}
