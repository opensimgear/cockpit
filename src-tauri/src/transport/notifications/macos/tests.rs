use super::*;
use std::sync::atomic::AtomicUsize;

static CALLBACK_NEXT: AtomicUsize = AtomicUsize::new(0);
static CALLBACK_RELEASED: AtomicUsize = AtomicUsize::new(0);
static CALLBACK_STOPPED: AtomicUsize = AtomicUsize::new(0);
static CALLBACK_BAD_ARGUMENT: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn fixture_next(iterator: u32) -> u32 {
    if iterator != 7 { CALLBACK_BAD_ARGUMENT.store(true, Ordering::Relaxed); }
    if CALLBACK_NEXT.fetch_add(1, Ordering::Relaxed) == 0 { 19 } else { 0 }
}
unsafe extern "C" fn fixture_release(service: u32) -> i32 {
    if service != 19 { CALLBACK_BAD_ARGUMENT.store(true, Ordering::Relaxed); }
    CALLBACK_RELEASED.fetch_add(1, Ordering::Relaxed);
    0
}
unsafe extern "C" fn fixture_stop(run_loop: Pointer) {
    if run_loop.is_null() { CALLBACK_BAD_ARGUMENT.store(true, Ordering::Relaxed); }
    CALLBACK_STOPPED.fetch_add(1, Ordering::Relaxed);
}

fn context() -> Context {
    Context { wake: Arc::new(NativeWake::default()), closed: Arc::new(AtomicBool::new(false)),
        lost: AtomicBool::new(false), run_loop: 1usize as Pointer,
        next: fixture_next, release: fixture_release, stop: fixture_stop }
}

#[test]
fn matching_iterators_are_drained_and_every_observed_handle_is_released() {
    let context = context(); let mut remaining: u32 = 3; let mut released = vec![];
    assert!(context.drain(7, |iterator| {
        assert_eq!(iterator, 7);
        let next = remaining; remaining = remaining.saturating_sub(1); next
    }, |service| released.push(service)));
    assert_eq!(released, [3, 2, 1]);
    assert!(!context.lost.load(Ordering::Acquire));
    assert!(!context.drain(7, |_| 0, |_| panic!("Empty iterator cannot release a device")));
}

#[test]
fn iterator_overflow_is_bounded_and_withdraws_continuity() {
    let context = context(); let mut released = 0;
    assert!(context.drain(1, |_| 2, |_| released += 1));
    assert_eq!(released, MAX_MATCHES);
    assert!(context.lost.load(Ordering::Acquire));
}

#[test]
fn registered_callback_delivers_changes_and_stops_when_closed_or_continuity_is_lost() {
    CALLBACK_NEXT.store(0, Ordering::Relaxed);
    CALLBACK_RELEASED.store(0, Ordering::Relaxed);
    CALLBACK_STOPPED.store(0, Ordering::Relaxed);
    CALLBACK_BAD_ARGUMENT.store(false, Ordering::Relaxed);
    let mut context = context();
    let wake = context.wake.clone();
    let pointer = (&mut context as *mut Context).cast();

    matched(pointer, 7);
    assert_eq!(wake.observed(), 1);
    assert_eq!(CALLBACK_RELEASED.load(Ordering::Relaxed), 1);

    context.closed.store(true, Ordering::Release);
    CALLBACK_NEXT.store(0, Ordering::Relaxed);
    matched(pointer, 7);
    assert_eq!(wake.observed(), 1, "closed monitor callbacks must not wake the owner");
    cancel(pointer);
    assert_eq!(CALLBACK_STOPPED.load(Ordering::Relaxed), 1);

    context.closed.store(false, Ordering::Release);
    context.lost.store(true, Ordering::Release);
    CALLBACK_NEXT.store(0, Ordering::Relaxed);
    matched(pointer, 7);
    assert_eq!(wake.observed(), 2, "continuity loss must wake the owner to publish its error");
    assert_eq!(CALLBACK_STOPPED.load(Ordering::Relaxed), 2);
    assert!(!CALLBACK_BAD_ARGUMENT.load(Ordering::Relaxed));
}

#[test]
fn monitor_setup_failure_reports_the_iokit_stage_without_resources() {
    let error = Native::open_with_port(
        Arc::new(NativeWake::default()),
        Arc::new(AtomicBool::new(false)),
        std::ptr::null_mut(),
    )
    .err()
    .expect("null notification ports must fail startup");
    assert_eq!(error, "Cannot create the IOKit serial notification port.");
}

#[test]
fn serial_monitor_registers_without_hardware_and_shutdown_is_idempotent() {
    let wake = Arc::new(NativeWake::default());
    let mut serial = Serial::start(wake).expect("IOKit notifications do not require a connected serial device");
    assert!(serial.error().is_none());
    serial.shutdown().unwrap();
    serial.shutdown().unwrap();
    assert!(serial.error().is_none());
}
