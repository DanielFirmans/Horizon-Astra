//! Single-key thread-local storage pool for Android.
//!
//! Rust's `aarch64-linux-android` target currently uses emulated TLS where every
//! `std::thread_local!` backed by a destructor (and every `LazyKey`) consumes
//! one slot from Android Bionic's fixed 128-slot `pthread_key_t` table.
//! Across Horizon's crates (~200 production `thread_local!` blocks), entering a
//! world exhausts all 128 keys and triggers `std::process::abort()` inside
//! `LazyKey::lazy_init`.
//!
//! On Android, [`TlsSlot`] multiplexes arbitrarily many thread-local values
//! onto a single `std::thread_local!` `Vec`, keeping total Horizon TLS key
//! usage at **1** with zero `unsafe` code. On all other platforms,
//! [`horizon_tls!`] expands straight to `std::thread_local!`.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Error returned by [`TlsSlot::try_with`] during thread teardown when the
/// underlying single-key backing store is no longer accessible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlsAccessError;

impl fmt::Display for TlsAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cannot access thread-local storage during thread destruction")
    }
}

impl std::error::Error for TlsAccessError {}

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

std::thread_local! {
    static SLOTS: RefCell<Vec<Option<Rc<dyn Any>>>> = const { RefCell::new(Vec::new()) };
}

/// A thread-local slot backed by the single shared Android TLS vector.
///
/// Mirrors the subset of `std::thread::LocalKey` methods used across Horizon.
pub struct TlsSlot<T: 'static> {
    id: AtomicUsize,
    init: fn() -> T,
}

impl<T: 'static> TlsSlot<T> {
    /// Creates a new lazily-initialized slot.
    pub const fn new(init: fn() -> T) -> Self {
        Self {
            id: AtomicUsize::new(0),
            init,
        }
    }

    #[inline]
    fn slot_id(&self) -> usize {
        let id = self.id.load(Ordering::Relaxed);
        if id != 0 {
            return id;
        }
        let fresh = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        match self
            .id
            .compare_exchange(0, fresh, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => fresh,
            Err(existing) => existing,
        }
    }

    #[inline]
    fn get_or_init_rc(&self) -> Result<Rc<T>, TlsAccessError> {
        let id = self.slot_id();
        let existing = SLOTS
            .try_with(|cell| {
                let vec = cell.borrow();
                vec.get(id).and_then(|s| s.as_ref()).cloned()
            })
            .map_err(|_| TlsAccessError)?;
        if let Some(any) = existing {
            return Ok(any
                .downcast::<T>()
                .expect("horizon android_tls slot type mismatch"));
        }
        // Run `init` with no borrow held on `SLOTS` so re-entrant TLS access
        // during initialization can never panic.
        let value: Rc<T> = Rc::new((self.init)());
        let any: Rc<dyn Any> = value.clone();
        SLOTS
            .try_with(|cell| {
                let mut vec = cell.borrow_mut();
                if vec.len() <= id {
                    vec.resize_with(id + 1, || None);
                }
                if let Some(already) = vec[id].as_ref() {
                    already
                        .clone()
                        .downcast::<T>()
                        .expect("horizon android_tls slot type mismatch")
                } else {
                    vec[id] = Some(any);
                    value
                }
            })
            .map_err(|_| TlsAccessError)
    }

    /// Acquires a reference to the value in this thread's slot, initializing it
    /// on first access.
    #[inline]
    pub fn with<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
        let rc = self
            .get_or_init_rc()
            .expect("cannot access thread-local storage during thread destruction");
        f(&rc)
    }

    /// Fallible version of [`Self::with`] safe during thread teardown.
    #[inline]
    pub fn try_with<R>(&'static self, f: impl FnOnce(&T) -> R) -> Result<R, TlsAccessError> {
        let rc = self.get_or_init_rc()?;
        Ok(f(&rc))
    }
}

impl<T: 'static> TlsSlot<RefCell<T>> {
    #[inline]
    pub fn with_borrow<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
        self.with(|cell| f(&cell.borrow()))
    }

    #[inline]
    pub fn with_borrow_mut<R>(&'static self, f: impl FnOnce(&mut T) -> R) -> R {
        self.with(|cell| f(&mut cell.borrow_mut()))
    }

    #[inline]
    pub fn set(&'static self, value: T) {
        self.with(|cell| {
            *cell.borrow_mut() = value;
        });
    }

    #[inline]
    pub fn replace(&'static self, value: T) -> T {
        self.with(|cell| cell.replace(value))
    }

    #[inline]
    pub fn take(&'static self) -> T
    where
        T: Default,
    {
        self.with(RefCell::take)
    }
}

impl<T: 'static> TlsSlot<Cell<T>> {
    #[inline]
    pub fn get(&'static self) -> T
    where
        T: Copy,
    {
        self.with(Cell::get)
    }

    #[inline]
    pub fn set(&'static self, value: T) {
        self.with(|cell| cell.set(value));
    }

    #[inline]
    pub fn replace(&'static self, value: T) -> T {
        self.with(|cell| cell.replace(value))
    }

    #[inline]
    pub fn take(&'static self) -> T
    where
        T: Default,
    {
        self.with(Cell::take)
    }
}

/// Declares thread-local storage that expands to `std::thread_local!` on
/// desktop platforms and multiplexes onto the single shared [`TlsSlot`] pool
/// on Android so Horizon never exceeds Bionic's 128-key `pthread_key_t` limit.
#[macro_export]
macro_rules! horizon_tls {
    () => {};
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = const { $init:expr }; $($rest:tt)*) => {
        $crate::__horizon_tls_item!($(#[$attr])* $vis static $name: $ty = const { $init };);
        $crate::horizon_tls!($($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = const { $init:expr }) => {
        $crate::__horizon_tls_item!($(#[$attr])* $vis static $name: $ty = const { $init };);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = $init:expr; $($rest:tt)*) => {
        $crate::__horizon_tls_item!($(#[$attr])* $vis static $name: $ty = $init;);
        $crate::horizon_tls!($($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = $init:expr) => {
        $crate::__horizon_tls_item!($(#[$attr])* $vis static $name: $ty = $init;);
    };
}

#[doc(hidden)]
#[cfg(target_os = "android")]
#[macro_export]
macro_rules! __horizon_tls_item {
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = const { $init:expr };) => {
        $(#[$attr])*
        $vis static $name: $crate::android_tls::TlsSlot<$ty> =
            $crate::android_tls::TlsSlot::new(|| $init);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = $init:expr;) => {
        $(#[$attr])*
        $vis static $name: $crate::android_tls::TlsSlot<$ty> =
            $crate::android_tls::TlsSlot::new(|| $init);
    };
}

#[doc(hidden)]
#[cfg(not(target_os = "android"))]
#[macro_export]
macro_rules! __horizon_tls_item {
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = const { $init:expr };) => {
        std::thread_local! {
            $(#[$attr])*
            $vis static $name: $ty = const { $init };
        }
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = $init:expr;) => {
        std::thread_local! {
            $(#[$attr])*
            $vis static $name: $ty = $init;
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    horizon_tls! {
        static TEST_CELL: Cell<u32> = const { Cell::new(7) };
        static TEST_REF: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        static TEST_DEFAULT: RefCell<String> = RefCell::new(String::from("ok"));
    }

    #[test]
    fn tls_slot_isolates_threads_and_supports_borrow_helpers() {
        TEST_CELL.set(42);
        TEST_REF.with_borrow_mut(|v| v.push(1));
        assert_eq!(TEST_CELL.get(), 42);
        assert_eq!(TEST_REF.with_borrow(|v| v.clone()), vec![1]);
        assert_eq!(TEST_DEFAULT.with_borrow(|s| s.clone()), "ok");

        let spawned = std::thread::spawn(|| {
            assert_eq!(TEST_CELL.get(), 7);
            TEST_CELL.set(99);
            TEST_REF.with_borrow_mut(|v| v.push(2));
            (TEST_CELL.get(), TEST_REF.with_borrow(|v| v.clone()))
        })
        .join()
        .unwrap();

        assert_eq!(spawned, (99, vec![2]));
        assert_eq!(TEST_CELL.get(), 42);
        assert_eq!(TEST_REF.with_borrow(|v| v.clone()), vec![1]);
    }
}
