//! Independent input-handshake and regional Composite workers. Unlike desktop
//! glass, sampling includes our normal app windows and excludes only the menu
//! being painted. A slow capture never serializes a new menu input handshake.
use eframe::egui;
use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use wacos_linux_preview::backdrop_x11::{CaptureConfig, X11Source};

pub(super) const BLUR_MARGIN: i32 = 72;
pub(super) const MAIN_TITLE: &str = "WacOS Layout Menu";
pub(super) const SUB_TITLE: &str = "WacOS Layout Fullscreen";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub key: u8,
    pub region: [i32; 4],
    pub inset: i32,
}
pub(super) struct InputAck {
    pub request: Request,
    pub result: Result<(), String>,
}
pub(super) struct Frame {
    pub request: Request,
    pub result: Result<image::RgbaImage, String>,
    pub sampled: u128,
    /// The initial X11 provider could not connect. A transient capture/stack
    /// race is false and must not authorize a first-frame solid fallback.
    pub unavailable: bool,
}
#[derive(Default)]
struct State {
    stopped: bool,
    desired: Vec<Request>,
    input: Vec<InputAck>,
    // Used only by the input worker to avoid repeating a completed handshake.
    // Capture is independent, including its initial X11 connection.
    revision: u64,
    capture_versions: std::collections::BTreeMap<u8, u64>,
    input_ready: Option<u64>,
    latest: Option<Vec<Frame>>,
    alt: Option<(bool, Instant)>,
}
impl State {
    fn publish_input(&mut self, ack: InputAck) -> bool {
        if self.stopped || !self.desired.contains(&ack.request) {
            return false;
        }
        // One latest acknowledgement per live panel. A slow image capture can
        // neither delay this queue nor overwrite it with an older input result.
        self.input.retain(|old| old.request.key != ack.request.key);
        self.input.push(ack);
        true
    }

    fn capture_ticket(&self, request: &Request) -> Option<CaptureTicket> {
        (!self.stopped && self.desired.contains(request)).then(|| CaptureTicket {
            request: request.clone(),
            version: *self.capture_versions.get(&request.key).unwrap_or(&0),
        })
    }

    fn publish_frame(&mut self, ticket: &CaptureTicket, frame: Frame) -> bool {
        if frame.request != ticket.request
            || self.capture_ticket(&frame.request).as_ref() != Some(ticket)
        {
            return false;
        }
        let frames = self.latest.get_or_insert_with(Vec::new);
        frames.retain(|old| old.request.key != frame.request.key);
        frames.push(frame);
        true
    }
}
type Shared = Arc<(Mutex<State>, Condvar)>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct CaptureTicket {
    request: Request,
    version: u64,
}

fn worker_trace(key: u8, phase: &str, detail: impl FnOnce() -> serde_json::Value) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ENABLED.get_or_init(|| std::env::var("WACOS_LAYOUT_TRACE").is_ok_and(|v| v == "1")) {
        let mut value = detail();
        value["key"] = key.into();
        value["phase"] = phase.into();
        value["utc_us"] = serde_json::json!(utc_us());
        eprintln!("LAYOUT_WORKER {value}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preparation {
    Ready,
    Changed,
    Stopped,
}

fn current(shared: &Shared, desired: &[Request]) -> Preparation {
    let Ok(state) = shared.0.lock() else {
        return Preparation::Stopped;
    };
    if state.stopped {
        Preparation::Stopped
    } else if state.desired != desired {
        Preparation::Changed
    } else {
        Preparation::Ready
    }
}

/// Input handshakes publish independently of backdrop capture. The closures
/// also permit deterministic CPU ordering/interleaving tests.
fn prepare_inputs(
    shared: &Shared,
    desired: &[Request],
    prepared: &mut Vec<Request>,
    mut ensure: impl FnMut(&Request) -> Result<(), String>,
    mut wake: impl FnMut(),
) -> Preparation {
    let mut order: Vec<_> = desired.iter().collect();
    // An added submenu precedes a main-panel retry; already prepared requests
    // need no X11 mutation at all (especially after fade enables passthrough).
    order.sort_by_key(|request| (prepared.contains(request), request.key == 0));
    for request in order {
        match current(shared, desired) {
            Preparation::Ready => {}
            other => return other,
        }
        let cached = prepared.contains(request);
        let started = Instant::now();
        worker_trace(
            request.key,
            "input_begin",
            || serde_json::json!({"region": request.region, "cached": cached}),
        );
        let result = if cached { Ok(()) } else { ensure(request) };
        worker_trace(request.key, "input_worker_done", || {
            serde_json::json!({"region":request.region, "cached":cached,
                "ok":result.is_ok(), "cpu_side_us":started.elapsed().as_micros()})
        });
        if result.is_ok() && !prepared.contains(request) {
            prepared.push(request.clone());
        }
        let publish = {
            let Ok(mut state) = shared.0.lock() else {
                return Preparation::Stopped;
            };
            state.publish_input(InputAck {
                request: request.clone(),
                result,
            })
        };
        worker_trace(
            request.key,
            "input_published",
            || serde_json::json!({"region":request.region, "accepted":publish}),
        );
        if publish {
            // Never take an egui context lock while holding the shared UI mutex.
            wake();
        }
    }
    // An input error is an ACK with an error, not a reason to suppress fallback
    // background capture. Only shutdown or a changed request cancels this batch.
    current(shared, desired)
}

fn stop_workers(shared: &Shared) {
    if let Ok(mut state) = shared.0.lock() {
        state.stopped = true;
    }
    shared.1.notify_all();
}

/// Detach on success, but signal already-started workers on either spawn error.
/// In particular, never join a potentially blocked X11 operation on the UI.
fn start_workers(
    shared: &Shared,
    start_input: impl FnOnce() -> std::io::Result<()>,
    start_capture: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    if let Err(error) = start_input().and_then(|()| start_capture()) {
        stop_workers(shared);
        return Err(error);
    }
    Ok(())
}

fn input_loop(
    shared: Shared,
    mut ensure: impl FnMut(&Request) -> Result<(), String>,
    mut wake: impl FnMut(),
) {
    let mut prepared = Vec::new();
    loop {
        let (desired, revision, batch_ready) = {
            let Ok(state) = shared.0.lock() else { return };
            if state.stopped {
                return;
            }
            (
                state.desired.clone(),
                state.revision,
                state.input_ready == Some(state.revision),
            )
        };
        // A stable successful batch is idle: do not reshape a fading window or
        // keep waking the root merely to re-publish an already delivered ACK.
        if !batch_ready || desired.iter().any(|r| !prepared.contains(r)) {
            match prepare_inputs(&shared, &desired, &mut prepared, &mut ensure, &mut wake) {
                Preparation::Ready => {}
                Preparation::Changed => continue,
                Preparation::Stopped => return,
            }
            {
                let Ok(mut state) = shared.0.lock() else {
                    return;
                };
                if state.stopped {
                    return;
                }
                if state.desired != desired || state.revision != revision {
                    continue;
                }
                state.input_ready = Some(revision);
            }
            shared.1.notify_all();
        }
        let Ok(state) = shared.0.lock() else { return };
        if state.stopped {
            return;
        }
        if state.desired != desired || state.revision != revision {
            continue;
        }
        let Ok((state, _)) = shared.1.wait_timeout(state, Duration::from_millis(50)) else {
            return;
        };
        if state.stopped {
            return;
        }
    }
}

fn capture_request_batch(shared: &Shared) -> Option<Vec<Request>> {
    let mut state = shared.0.lock().ok()?;
    loop {
        if state.stopped {
            return None;
        }
        if !state.desired.is_empty() {
            return Some(state.desired.clone());
        }
        state = shared.1.wait(state).ok()?;
    }
}

const CAPTURE_INTERVAL: Duration = Duration::from_millis(67);

/// A new panel gets its first attempt before an existing panel's refresh.
/// Afterwards the least recently completed attempt wins. Failed reads count
/// as attempts too, so a failing submenu cannot starve the main panel.
fn next_capture(
    desired: &[Request],
    attempted: &[(Request, Instant)],
    now: Instant,
) -> Option<Request> {
    desired
        .iter()
        .filter_map(|request| {
            let last = attempted
                .iter()
                .find(|(old, _)| old == request)
                .map(|(_, at)| *at);
            (last.is_none_or(|at| now.saturating_duration_since(at) >= CAPTURE_INTERVAL))
                .then_some((request, last))
        })
        .min_by_key(|(request, last)| (*last, request.key == 0))
        .map(|(request, _)| request.clone())
}

fn publish_capture(
    shared: &Shared,
    ticket: &CaptureTicket,
    frame: Frame,
    wake: impl FnOnce(),
) -> bool {
    let sampled = frame.sampled;
    let published = shared
        .0
        .lock()
        .is_ok_and(|mut state| state.publish_frame(ticket, frame));
    worker_trace(ticket.request.key, "capture_published", || {
        serde_json::json!({"region":ticket.request.region,"accepted":published,
            "sampled_utc_us":sampled})
    });
    if published {
        // UI calls can immediately take the completed panel, even if another
        // panel's next capture blocks. Never wake with the shared mutex held.
        wake();
    }
    published
}

fn capture_loop(worker: Shared, ctx: egui::Context) {
    let trace = std::env::var("WACOS_LAYOUT_TRACE").is_ok_and(|value| value == "1");
    let mut previous_pixels =
        std::collections::HashMap::<u8, (CaptureTicket, image::RgbaImage, u32)>::new();
    let mut source = None;
    let mut attempted: Vec<(Request, Instant)> = Vec::new();
    loop {
        let Some(desired) = capture_request_batch(&worker) else {
            return;
        };
        attempted.retain(|(request, _)| desired.contains(request));
        previous_pixels.retain(|_, (ticket, _, _)| desired.contains(&ticket.request));
        // No input-ACK dependency: setup and the first capture run while the
        // independent input worker discovers/prepares the hidden native menu.
        let source = source.get_or_insert_with(|| {
            worker_trace(0, "capture_connect_begin", || serde_json::json!({}));
            let result = X11Source::connect(CaptureConfig {
                own_pid: 0,
                ..Default::default()
            });
            worker_trace(
                0,
                "capture_connect_end",
                || serde_json::json!({"ok":result.is_ok()}),
            );
            result
        });
        // Connection setup can outlive a newly requested submenu. Reconsider
        // priority before entering a native read, never after a stale batch.
        match current(&worker, &desired) {
            Preparation::Ready => {}
            Preparation::Changed => continue,
            Preparation::Stopped => return,
        }
        let alt = source
            .as_ref()
            .ok()
            .and_then(|s| s.alt_pressed().ok())
            .map(|pressed| (pressed, Instant::now()));
        let alt_changed = {
            let Ok(mut state) = worker.0.lock() else {
                return;
            };
            if state.stopped {
                return;
            }
            let changed = state.alt.map(|(value, _)| value) != alt.map(|(value, _)| value);
            state.alt = alt;
            changed
        };
        if alt_changed {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        if let Some(request) = next_capture(&desired, &attempted, Instant::now()) {
            let ticket = {
                let Ok(state) = worker.0.lock() else { return };
                let Some(ticket) = state.capture_ticket(&request) else {
                    continue;
                };
                ticket
            };
            let titles: &[&str] = if request.key == 0 {
                &[MAIN_TITLE, SUB_TITLE]
            } else {
                &[SUB_TITLE]
            };
            let started = Instant::now();
            worker_trace(
                request.key,
                "capture_begin",
                || serde_json::json!({"region":request.region}),
            );
            let result = (|| {
                let source = source.as_mut().map_err(|e| e.to_string())?;
                let before = source
                    .menu_exclusions(std::process::id(), titles)
                    .map_err(|e| e.to_string())?;
                let frame = source
                    .capture_region(&before, request.region)
                    .map_err(|e| e.to_string())?;
                let after = source
                    .menu_exclusions(std::process::id(), titles)
                    .map_err(|e| e.to_string())?;
                if before != after {
                    return Err("菜单窗口在背景采样期间发生变化".into());
                }
                Ok(frame)
            })();
            let sampled = utc_us();
            worker_trace(request.key, "capture_end", || {
                serde_json::json!({"region":request.region, "ok":result.is_ok(),
                    "sampled_utc_us":sampled,"cpu_side_us":started.elapsed().as_micros()})
            });
            let trace_pixels = if trace {
                result.as_ref().ok().map(|frame| frame.rgba.clone())
            } else {
                None
            };
            let stable = trace_pixels.as_ref().map(|pixels| {
                previous_pixels
                    .get(&request.key)
                    .filter(|(old, previous, _)| old == &ticket && previous == pixels)
                    .map_or(0, |(_, _, count)| count.saturating_add(1))
            });
            let trace_record = trace.then(|| match &result {
                Ok(frame) => serde_json::json!({
                    "key":request.key,"ok":true,"utc_us":sampled,"stable_count":stable,
                    "origin":frame.origin,"size":[frame.rgba.width(),frame.rgba.height()],
                    "captured_windows":frame.captured_windows,"excluded_windows":frame.excluded_windows,
                }),
                Err(error) => serde_json::json!({
                    "key":request.key,"ok":false,"utc_us":sampled,"error":error,
                }),
            });
            let ok = result.is_ok();
            let frame = Frame {
                request: request.clone(),
                result: result.map(|frame| frame.rgba),
                sampled: if ok { sampled } else { 0 },
                unavailable: source.is_err(),
            };
            let published = publish_capture(&worker, &ticket, frame, || {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            });
            if published {
                if let Some(pixels) = trace_pixels {
                    previous_pixels.insert(request.key, (ticket, pixels, stable.unwrap()));
                } else {
                    previous_pixels.remove(&request.key);
                }
                if let Some(record) = trace_record {
                    eprintln!("LAYOUT_BACKDROP {record}");
                }
            }
            attempted.retain(|(old, _)| old != &request);
            attempted.push((request, Instant::now()));
            // Publish immediately, then pick from the CURRENT requests. New
            // submenu work takes priority and a remaining main refresh need
            // not wait for an extra 50ms sleep between completed captures.
            continue;
        }
        let Ok(state) = worker.0.lock() else { return };
        if state.stopped {
            return;
        }
        if desired != state.desired {
            continue;
        }
        let Ok((state, _)) = worker.1.wait_timeout(state, Duration::from_millis(50)) else {
            return;
        };
        if state.stopped {
            return;
        }
    }
}

pub(super) struct Backdrop {
    shared: Shared,
}
impl Backdrop {
    pub fn spawn(ctx: egui::Context, requests: Vec<Request>) -> std::io::Result<Self> {
        let shared = Arc::new((
            Mutex::new(State {
                desired: requests,
                ..Default::default()
            }),
            Condvar::new(),
        ));
        let input_worker = Arc::clone(&shared);
        let input_ctx = ctx.clone();
        let worker = Arc::clone(&shared);
        start_workers(
            &shared,
            move || {
                thread::Builder::new()
                    .name("wacos-layout-input".into())
                    .spawn(move || {
                        let mut input = super::green_menu_x11::Adapter::new();
                        input_loop(
                            input_worker,
                            |request| {
                                input.ensure_input_region(
                                    std::process::id(),
                                    if request.key == 0 {
                                        MAIN_TITLE
                                    } else {
                                        SUB_TITLE
                                    },
                                    request.inset,
                                    [
                                        (request.region[2] - 2 * BLUR_MARGIN) as u32,
                                        (request.region[3] - 2 * BLUR_MARGIN) as u32,
                                    ],
                                )
                            },
                            || input_ctx.request_repaint_of(egui::ViewportId::ROOT),
                        );
                    })
                    .map(|_| ())
            },
            move || {
                thread::Builder::new()
                    .name("wacos-layout-backdrop".into())
                    .spawn(move || capture_loop(worker, ctx))
                    .map(|_| ())
            },
        )?;
        Ok(Self { shared })
    }
    pub fn request(&self, requests: Vec<Request>) {
        if let Ok(mut state) = self.shared.0.lock() {
            if requests != state.desired {
                state.input.retain(|ack| requests.contains(&ack.request));
                state.revision = state.revision.wrapping_add(1);
                for request in &requests {
                    if !state.desired.contains(request) {
                        let revision = state.revision;
                        state.capture_versions.insert(request.key, revision);
                    }
                }
                state.input_ready = None;
                if let Some(frames) = &mut state.latest {
                    frames.retain(|frame| requests.contains(&frame.request));
                    if frames.is_empty() {
                        state.latest = None;
                    }
                }
                state.desired = requests;
                self.shared.1.notify_all();
            }
        }
    }
    pub fn take_input(&self) -> Vec<InputAck> {
        self.shared
            .0
            .lock()
            .map(|mut state| std::mem::take(&mut state.input))
            .unwrap_or_default()
    }
    pub fn take(&self) -> Option<Vec<Frame>> {
        self.shared.0.lock().ok()?.latest.take()
    }
    pub fn alt(&self) -> Option<(bool, Instant)> {
        self.shared.0.lock().ok()?.alt
    }
}
pub(super) fn utc_us() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros()
}
impl Drop for Backdrop {
    fn drop(&mut self) {
        stop_workers(&self.shared);
        // An X server may stop replying. Never join either worker on the UI thread.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn frame(request: Request, sampled: u128) -> Frame {
        Frame {
            request,
            result: Ok(image::RgbaImage::from_pixel(
                2,
                2,
                image::Rgba([11, 22, 33, 255]),
            )),
            sampled,
            unavailable: false,
        }
    }

    #[test]
    fn first_capture_starts_while_the_input_call_is_still_blocked() {
        let state = shared(vec![request(0)]);
        let input_state = Arc::clone(&state);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let input = thread::spawn(move || {
            input_loop(
                input_state,
                |_| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
                    Ok(())
                },
                || {},
            );
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let capture_state = Arc::clone(&state);
        let (captured_tx, captured_rx) = mpsc::channel();
        let capture = thread::spawn(move || {
            captured_tx
                .send(capture_request_batch(&capture_state))
                .unwrap();
        });
        // The original input_ready dependency times out here. Cleanup always
        // releases both threads before asserting the observation.
        let batch = captured_rx.recv_timeout(Duration::from_millis(500));
        assert!(state.0.lock().unwrap().input_ready.is_none());
        stop_workers(&state);
        release_tx.send(()).unwrap();
        input.join().unwrap();
        capture.join().unwrap();
        assert_eq!(batch.unwrap(), Some(vec![request(0)]));
    }

    #[test]
    fn completed_sub_frame_is_consumable_while_main_capture_is_blocked() {
        let state = shared(vec![request(0), request(1)]);
        let worker = Arc::clone(&state);
        let control = Backdrop {
            shared: Arc::clone(&state),
        };
        let (wake_tx, wake_rx) = mpsc::channel();
        let (main_started_tx, main_started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let sub = worker
                .0
                .lock()
                .unwrap()
                .capture_ticket(&request(1))
                .unwrap();
            assert!(publish_capture(
                &worker,
                &sub,
                frame(request(1), 101),
                || wake_tx.send(()).unwrap()
            ));
            main_started_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
            let main = worker
                .0
                .lock()
                .unwrap()
                .capture_ticket(&request(0))
                .unwrap();
            publish_capture(&worker, &main, frame(request(0), 102), || {})
        });
        wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        main_started_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        let available = control.take().unwrap();
        let one_sub =
            available.len() == 1 && available[0].request.key == 1 && available[0].sampled == 101;
        let main_pending = control.take().is_none();
        release_tx.send(()).unwrap();
        assert!(handle.join().unwrap());
        assert!(one_sub && main_pending);
        assert_eq!(control.take().unwrap()[0].request.key, 0);
    }

    #[test]
    fn first_panel_priority_and_oldest_attempt_preserve_main_refresh() {
        let at = Instant::now();
        let main = request(0);
        let sub = request(1);
        let desired = vec![main.clone(), sub.clone()];
        assert_eq!(next_capture(&desired, &[], at), Some(sub.clone()));
        let main_done = vec![(main.clone(), at)];
        assert_eq!(
            next_capture(&desired, &main_done, at + Duration::from_millis(100)),
            Some(sub.clone())
        );
        // A failed first submenu attempt also records completion. Even when it
        // is due again, the older main attempt wins rather than starving.
        let both_done = vec![
            (main.clone(), at),
            (sub.clone(), at + Duration::from_millis(100)),
        ];
        assert_eq!(
            next_capture(&desired, &both_done, at + Duration::from_millis(180)),
            Some(main.clone())
        );
        assert!(next_capture(&[main], &main_done, at + Duration::from_millis(66)).is_none());
    }

    #[test]
    fn publication_merges_keys_and_retains_valid_main_during_sub_addition() {
        let state = shared(vec![request(0)]);
        let control = Backdrop {
            shared: Arc::clone(&state),
        };
        let main = state.0.lock().unwrap().capture_ticket(&request(0)).unwrap();
        control.request(vec![request(0), request(1)]);
        let sub = state.0.lock().unwrap().capture_ticket(&request(1)).unwrap();
        assert!(publish_capture(&state, &main, frame(request(0), 1), || {}));
        assert!(publish_capture(&state, &sub, frame(request(1), 2), || {}));
        assert!(publish_capture(&state, &main, frame(request(0), 3), || {}));
        let frames = control.take().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames.iter().find(|f| f.request.key == 0).unwrap().sampled,
            3
        );
        assert_eq!(
            frames.iter().find(|f| f.request.key == 1).unwrap().sampled,
            2
        );
    }

    #[test]
    fn changed_removed_and_aba_requests_discard_old_capture_and_never_wake() {
        let state = shared(vec![request(0), request(1)]);
        let control = Backdrop {
            shared: Arc::clone(&state),
        };
        let main = state.0.lock().unwrap().capture_ticket(&request(0)).unwrap();
        let old = state.0.lock().unwrap().capture_ticket(&request(1)).unwrap();
        assert!(publish_capture(&state, &main, frame(request(0), 1), || {}));
        let mut changed = request(1);
        changed.region[0] += 1;
        control.request(vec![request(0), changed]);
        assert!(!publish_capture(
            &state,
            &old,
            frame(request(1), 2),
            || panic!("stale wake")
        ));
        control.request(vec![request(0)]);
        assert!(!publish_capture(
            &state,
            &old,
            frame(request(1), 3),
            || panic!("removed wake")
        ));
        control.request(vec![request(0), request(1)]);
        assert!(!publish_capture(
            &state,
            &old,
            frame(request(1), 4),
            || panic!("ABA wake")
        ));
        let kept = control.take().unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].sampled, 1);
        stop_workers(&state);
        assert!(!publish_capture(
            &state,
            &main,
            frame(request(0), 5),
            || panic!("stopped wake")
        ));
    }

    #[test]
    fn in_flight_capture_does_not_block_a_new_submenu_input_ack() {
        let main = request(0);
        let sub = request(1);
        let shared = shared(vec![main.clone()]);
        let input_shared = Arc::clone(&shared);
        let capture_shared = Arc::clone(&shared);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let input_calls = Arc::clone(&calls);
        let (wake_tx, wake_rx) = mpsc::channel();
        let (capturing_tx, capturing_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let input_worker = thread::spawn(move || {
            input_loop(
                input_shared,
                |r| {
                    input_calls.lock().unwrap().push(r.key);
                    Ok(())
                },
                || {
                    let _ = wake_tx.send(());
                },
            );
        });
        let capture_worker = thread::spawn(move || {
            let batch = capture_request_batch(&capture_shared);
            capturing_tx.send(batch).unwrap();
            // Stand in for an already entered, synchronous X11 capture call.
            release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        });
        let initial_batch = capturing_rx.recv_timeout(Duration::from_secs(2));
        // Capture now starts independently, so receiving its batch no longer
        // implies that the first input acknowledgement has already happened.
        let initial_ack = wake_rx.recv_timeout(Duration::from_secs(2));
        let control = Backdrop {
            shared: Arc::clone(&shared),
        };
        let _ = control.take_input();
        control.request(vec![main.clone(), sub.clone()]);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut acknowledged_before_release = false;
        while Instant::now() < deadline {
            if control
                .take_input()
                .iter()
                .any(|ack| ack.request == sub && ack.result.is_ok())
            {
                acknowledged_before_release = true;
                break;
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        let no_image_result = control.take().is_none();
        drop(control);
        release_tx.send(()).unwrap();
        capture_worker.join().unwrap();
        input_worker.join().unwrap();
        assert_eq!(initial_batch.unwrap(), Some(vec![main]));
        assert!(initial_ack.is_ok());
        assert!(acknowledged_before_release);
        assert!(no_image_result);
        assert_eq!(*calls.lock().unwrap(), vec![0, 1]);
    }

    #[test]
    fn either_spawn_failure_stops_and_wakes_the_already_started_worker() {
        let first = shared(vec![request(0)]);
        let capture_started = std::cell::Cell::new(false);
        let failure = start_workers(
            &first,
            || Err(std::io::Error::other("input spawn failure")),
            || {
                capture_started.set(true);
                Ok(())
            },
        );
        assert!(failure.is_err());
        assert!(!capture_started.get());
        assert!(first.0.lock().unwrap().stopped);

        let second = shared(vec![request(0)]);
        let worker = Arc::clone(&second);
        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let failure = start_workers(
            &second,
            || {
                thread::Builder::new()
                    .spawn(move || {
                        let mut state = worker.0.lock().unwrap();
                        started_tx.send(()).unwrap();
                        while !state.stopped {
                            state = worker.1.wait(state).unwrap();
                        }
                        done_tx.send(()).unwrap();
                    })
                    .map(|_| ())
            },
            || {
                started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
                Err(std::io::Error::other("capture spawn failure"))
            },
        );
        assert!(failure.is_err());
        assert!(done_rx.recv_timeout(Duration::from_secs(2)).is_ok());
        assert!(second.0.lock().unwrap().stopped);
    }

    fn request(key: u8) -> Request {
        Request {
            key,
            region: [10, 20, 456, 410],
            inset: 24,
        }
    }
    fn shared(desired: Vec<Request>) -> Shared {
        Arc::new((
            Mutex::new(State {
                desired,
                ..Default::default()
            }),
            Condvar::new(),
        ))
    }

    #[test]
    fn new_submenu_ack_is_available_while_next_input_prepare_is_blocked() {
        let main = request(0);
        let sub = request(1);
        let shared = shared(vec![main.clone(), sub.clone()]);
        let worker = Arc::clone(&shared);
        let (wake_tx, wake_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let desired = vec![main, sub];
            let mut order = Vec::new();
            let ready = prepare_inputs(
                &worker,
                &desired,
                &mut Vec::new(),
                |r| {
                    order.push(r.key);
                    if r.key == 0 {
                        release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
                    }
                    Ok(())
                },
                || wake_tx.send(()).unwrap(),
            );
            (ready, order)
        });
        let woke = wake_rx.recv_timeout(Duration::from_secs(2)).is_ok();
        let (keys, no_frame) = {
            let state = shared.0.lock().unwrap();
            (
                state
                    .input
                    .iter()
                    .map(|ack| ack.request.key)
                    .collect::<Vec<_>>(),
                state.latest.is_none(),
            )
        };
        release_tx.send(()).unwrap();
        let (ready, order) = handle.join().unwrap();
        assert!(woke);
        assert_eq!(keys, vec![1]);
        assert!(no_frame);
        assert_eq!(ready, Preparation::Ready);
        assert_eq!(order, vec![1, 0]);
    }

    #[test]
    fn changed_request_discards_stale_ack_and_skips_old_batch_capture() {
        let old = request(1);
        let mut next = old.clone();
        next.region[0] += 1;
        let shared = shared(vec![old.clone()]);
        let changed = Arc::clone(&shared);
        let mut wakes = 0;
        let ready = prepare_inputs(
            &shared,
            &[old],
            &mut Vec::new(),
            |_| {
                changed.0.lock().unwrap().desired = vec![next.clone()];
                Ok(())
            },
            || wakes += 1,
        );
        assert_eq!(ready, Preparation::Changed);
        assert!(shared.0.lock().unwrap().input.is_empty());
        assert_eq!(wakes, 0);
    }

    #[test]
    fn input_failure_keeps_capture_ready_and_cached_success_never_reshapes() {
        let main = request(0);
        let sub = request(1);
        let desired = vec![main.clone(), sub.clone()];
        let shared = shared(desired.clone());
        let mut prepared = Vec::new();
        assert_eq!(
            prepare_inputs(
                &shared,
                &desired,
                &mut prepared,
                |r| {
                    if r.key == 1 {
                        Err("not created yet".into())
                    } else {
                        Ok(())
                    }
                },
                || {}
            ),
            Preparation::Ready
        );
        assert_eq!(prepared, vec![main]);
        {
            let state = shared.0.lock().unwrap();
            assert!(state
                .input
                .iter()
                .find(|ack| ack.request.key == 1)
                .unwrap()
                .result
                .is_err());
        }
        let mut actual_calls = Vec::new();
        assert_eq!(
            prepare_inputs(
                &shared,
                &desired,
                &mut prepared,
                |r| {
                    actual_calls.push(r.key);
                    Ok(())
                },
                || {}
            ),
            Preparation::Ready
        );
        assert_eq!(actual_calls, vec![1]);
        assert_eq!(shared.0.lock().unwrap().input.len(), 2);
        assert!(shared
            .0
            .lock()
            .unwrap()
            .input
            .iter()
            .all(|ack| ack.result.is_ok()));
    }
}
