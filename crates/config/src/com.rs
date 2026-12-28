//! COM apartment handling shared by the TSF-touching modules.
//!
//! Every `CoInitializeEx` that SUCCEEDS must be balanced by exactly one
//! `CoUninitialize` on the same thread - including `S_FALSE` ("already
//! initialized"), which still increments the apartment reference count. A
//! FAILED call (`RPC_E_CHANGED_MODE`) owns no reference and must NOT be
//! balanced (that would decrement another owner's init).

use std::marker::PhantomData;

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

/// Balances exactly ONE successful `CoInitializeEx` on the thread that made
/// it. Not `Send` (the `PhantomData<*mut ()>`): `CoUninitialize` must run on
/// the initializing thread, so the guard lives and dies in one scope.
pub(crate) struct ComApartment(PhantomData<*mut ()>);

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: exactly one successful CoInitializeEx on this thread is
        // balanced by this single CoUninitialize; the !Send marker keeps the
        // pair on the same thread and Drop runs once.
        unsafe { CoUninitialize() }
    }
}

/// Initialize COM (apartment-threaded, matching the TSF objects this crate
/// creates) on the calling thread, returning a guard that uninitializes it on
/// drop. Callers hold the guard for the scope where the COM object is used.
///
/// `None` when the thread is already initialized with another apartment model
/// (`RPC_E_CHANGED_MODE`): that call FAILED, owns no reference, and must NOT
/// be balanced by `CoUninitialize`. COM is still usable then - the existing
/// apartment serves the call.
pub(crate) fn init_com() -> Option<ComApartment> {
    // SAFETY: apartment init on the calling thread; the returned guard owns
    // the matching CoUninitialize. S_FALSE (already STA-initialized) still
    // increments the reference count and is balanced too; only is_ok()
    // results get a guard.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // NOT `hr.is_ok().then_some(ComApartment(..))`: `then_some` takes its value
    // eagerly, so the guard - and its `CoUninitialize` on Drop - would run even
    // on a FAILED call, unbalancing another owner's init.
    if hr.is_ok() {
        Some(ComApartment(PhantomData))
    } else {
        None
    }
}

/// COM exposes no API to READ an apartment's reference count. The documented
/// observable proxy is `CoInitializeEx`'s return value: `S_OK` means the
/// calling thread's count was zero, `S_FALSE` means an earlier init is still
/// outstanding. This probes (init + immediate balance) and reports whether the
/// count was zero.
#[cfg(test)]
pub(crate) fn apartment_refcount_is_zero() -> bool {
    // SAFETY: probe on the calling thread; a successful init (S_OK or S_FALSE
    // - both increment the count) is balanced immediately.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_ok() {
            CoUninitialize();
        }
        hr == windows::Win32::Foundation::S_OK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_com_balances_on_a_clean_thread() {
        assert!(
            apartment_refcount_is_zero(),
            "test thread must start without a COM apartment initialization"
        );
        drop(init_com());
        assert!(apartment_refcount_is_zero());
    }

    /// Red-first against a guard paired only on `S_OK`: with the apartment
    /// already initialized by someone else, `CoInitializeEx` returns `S_FALSE`
    /// but still increments the count, so an unpaired guard leaves the count at
    /// 2 and the other owner's single `CoUninitialize` cannot bring it back to
    /// zero.
    #[test]
    fn init_com_balances_its_own_init_when_the_apartment_was_already_initialized() {
        // Simulate another owner on this thread.
        // SAFETY: balanced below by the single CoUninitialize.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        drop(init_com());
        // The other owner releases its own reference.
        // SAFETY: same thread, exactly one outstanding CoInitializeEx.
        unsafe { CoUninitialize() };
        assert!(
            apartment_refcount_is_zero(),
            "init_com must balance its own CoInitializeEx even when it returned S_FALSE"
        );
    }

    #[test]
    fn init_com_does_not_touch_a_thread_initialized_in_another_mode() {
        use windows::Win32::System::Com::COINIT_MULTITHREADED;

        // SAFETY: one apartment init here, balanced by the CoUninitialize calls
        // at the end of the block (the owner's plus the probe's).
        unsafe {
            // Another owner initializes this thread as MTA.
            assert!(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            assert!(
                init_com().is_none(),
                "an STA request on an MTA thread fails and owns no reference"
            );
            assert_eq!(
                CoInitializeEx(None, COINIT_MULTITHREADED),
                windows::Win32::Foundation::S_FALSE,
                "the other owner's reference must survive an init_com() that returned None"
            );
            CoUninitialize(); // the probe above (S_FALSE still took a reference)
            CoUninitialize(); // the owner
        }
    }
}
