//! The thread pool of the process that built it. A forked child builds its own. WebAssembly has none.

#[cfg(not(target_family = "wasm"))]
use rayon::prelude::*;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicPtr, Ordering};

#[cfg(not(target_family = "wasm"))]
pub(crate) type Pool = rayon::ThreadPool;

/// WebAssembly has no threads, so it has no pool: Pool has no value, and pool is always None.
#[cfg(target_family = "wasm")]
pub(crate) enum Pool {}

#[cfg(target_family = "wasm")]
impl Pool {
    pub(crate) fn current_num_threads(&self) -> usize {
        match *self {}
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn pool() -> Option<&'static Pool> {
    None
}

/// f of each item of xs, in order, on pool if given.
pub(crate) fn map<T: Sync, R: Send>(pool: Option<&Pool>, xs: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    match pool {
        #[cfg(not(target_family = "wasm"))]
        Some(pool) => pool.install(|| xs.par_iter().map(f).collect()),
        #[cfg(target_family = "wasm")]
        Some(pool) => match *pool {},
        None => xs.iter().map(f).collect(),
    }
}

/// The rayon pool of this process and the process id that built it. It is leaked, so a pointer stays valid. No lock
/// guards it, because a lock held by another thread at a fork would stay locked in the child.
#[cfg(not(target_family = "wasm"))]
static POOL: AtomicPtr<(u32, rayon::ThreadPool)> = AtomicPtr::new(std::ptr::null_mut());

/// The thread pool of this process, built on first use, or None if it cannot be built. A forked child builds its own.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn pool() -> Option<&'static rayon::ThreadPool> {
    let pid = std::process::id();
    let old = POOL.load(Ordering::Acquire);
    if let Some((owner, x)) = unsafe { old.as_ref() }
        && *owner == pid
    {
        return Some(x);
    }
    // The inherited pool is replaced, not dropped. Its drop locks a mutex of each worker, which stays locked in the
    // child if a worker held it at the fork.
    let new = Box::into_raw(Box::new((pid, rayon::ThreadPoolBuilder::new().build().ok()?)));
    match POOL.compare_exchange(old, new, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => unsafe { new.as_ref() }.map(|(_, x)| x),
        Err(won) => {
            drop(unsafe { Box::from_raw(new) });
            unsafe { won.as_ref() }.map(|(_, x)| x)
        }
    }
}
