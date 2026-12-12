//! Opt-in X11 Composite backdrop capture. Never reads the root window image.
//!
//! Each frame names current top-level window pixmaps, composes them bottom to
//! top, and excludes configured process/window hierarchies. Connecting
//! requests AUTOMATIC redirection, never takes the compositor selection, and
//! never requests the compositor's overlay window. The worker owns its X11
//! connection; closing it releases redirection and any outstanding resources.
//! Native Wayland windows are deliberately unsupported, including on XWayland.

use image::{Rgba, RgbaImage};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{
        composite::{ConnectionExt as _, Redirect},
        render::{ConnectionExt as _, Directformat, PictType},
        shape::{ConnectionExt as _, SK},
        xproto::{
            Atom, AtomEnum, ConnectionExt as _, Format, ImageFormat, ImageOrder, MapState,
            Rectangle, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
};

const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_WINDOWS: usize = 512;
const MAX_DESCENDANTS: usize = 4096;

#[derive(Clone, Debug)]
pub struct CaptureConfig {
    pub display: Option<String>,
    /// Every frame excludes any hierarchy containing this _NET_WM_PID.
    /// Zero disables process-wide exclusion, for a menu over our other windows.
    pub own_pid: u32,
    /// Additional native surface IDs, useful before their PID property exists.
    pub excluded_windows: Vec<Window>,
    /// Optional known wallpaper, center-cover fitted to the X11 root size.
    /// Its use is explicitly reported; it never masks a client-capture error.
    pub wallpaper: Option<RgbaImage>,
    /// Worker caps this at 15 frames/s, and sleeps between captures.
    pub interval: Duration,
}
impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            display: None,
            own_pid: std::process::id(),
            excluded_windows: Vec::new(),
            wallpaper: None,
            interval: Duration::from_millis(67),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackgroundSource {
    /// Reads only the wallpaper pixmap advertised by the root property.
    RootWallpaperPixmap,
    ProvidedWallpaper,
    /// No desktop wallpaper was available. The image has an opaque gray base.
    SolidFallback,
}

#[derive(Clone, Debug)]
pub struct BackdropFrame {
    /// Root-screen physical origin of this image; full-screen capture is [0,0].
    pub origin: [i32; 2],
    pub rgba: RgbaImage,
    /// Captured top-level hierarchy IDs, in bottom-to-top order.
    pub captured_windows: Vec<Window>,
    pub excluded_windows: Vec<Window>,
    pub background: BackgroundSource,
    /// Explicitly distinguishes an empty desktop from captured client content.
    pub has_client_content: bool,
    pub captured_at: Instant,
}

#[derive(Clone, Debug)]
pub enum CaptureError {
    Unavailable(String),
    Protocol(String),
    /// Entire frame is discarded instead of substituting wallpaper for a client.
    Incomplete {
        window: Window,
        reason: String,
    },
    Limit(String),
}
impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(s) | Self::Protocol(s) | Self::Limit(s) => f.write_str(s),
            Self::Incomplete { window, reason } => {
                write!(
                    f,
                    "X11 backdrop frame incomplete at window {window:#x}: {reason}"
                )
            }
        }
    }
}
impl std::error::Error for CaptureError {}
type Result<T> = std::result::Result<T, CaptureError>;
fn protocol(error: impl fmt::Display) -> CaptureError {
    CaptureError::Protocol(error.to_string())
}

struct WorkerState {
    stopped: bool,
    excluded: Vec<Window>,
    latest: Option<Result<BackdropFrame>>,
}
/// Nonblocking UI-facing worker. Construction is opt-in; no capture happens on import.
pub struct X11Backdrop {
    shared: Arc<(Mutex<WorkerState>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}
impl X11Backdrop {
    /// Connection/version failures are delivered through take_latest().
    pub fn spawn(mut config: CaptureConfig) -> std::io::Result<Self> {
        let shared = Arc::new((
            Mutex::new(WorkerState {
                stopped: false,
                excluded: config.excluded_windows.clone(),
                latest: None,
            }),
            Condvar::new(),
        ));
        // Worker exclusions are replaceable; don't retain a second immutable
        // copy that could exclude an unrelated window after XID reuse.
        config.excluded_windows.clear();
        let state = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("wacos-x11-backdrop".into())
            .spawn(move || {
                let mut source = match X11Source::connect(config.clone()) {
                    Ok(source) => source,
                    Err(error) => {
                        if let Ok(mut state) = state.0.lock() {
                            state.latest = Some(Err(error));
                        }
                        return;
                    }
                };
                let interval = config.interval.max(Duration::from_millis(67));
                loop {
                    let excluded = {
                        let Ok(state) = state.0.lock() else { return };
                        if state.stopped {
                            return;
                        }
                        state.excluded.clone()
                    };
                    let frame = source.capture(&excluded);
                    let Ok(mut locked) = state.0.lock() else {
                        return;
                    };
                    if locked.stopped {
                        return;
                    }
                    // If exclusions changed mid-capture, never publish the stale frame.
                    if locked.excluded == excluded {
                        locked.latest = Some(frame);
                    }
                    let Ok((locked, _)) = state.1.wait_timeout(locked, interval) else {
                        return;
                    };
                    if locked.stopped {
                        return;
                    }
                }
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }
    pub fn take_latest(&self) -> Option<Result<BackdropFrame>> {
        self.shared.0.lock().ok()?.latest.take()
    }
    /// Register surfaces before exposing them. PID-based exclusion always applies.
    pub fn set_excluded_windows(&self, windows: Vec<Window>) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.excluded = windows;
            state.latest = None;
            self.shared.1.notify_one();
        }
    }
}
impl Drop for X11Backdrop {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.stopped = true;
            self.shared.1.notify_one();
        }
        // Never block the UI waiting for an unresponsive X server. The worker
        // owns its connection and will release it after an in-flight reply.
        if let Some(worker) = self.worker.take() {
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

struct Atoms {
    pid: Atom,
    opacity: Atom,
    name: Atom,
    utf8_string: Atom,
    wallpaper: [Atom; 2],
}
/// Synchronous adapter for a dedicated capture thread and isolated integration tests.
pub struct X11Source {
    connection: RustConnection,
    root: Window,
    root_visual: u32,
    config: CaptureConfig,
    atoms: Atoms,
    visuals: HashMap<u32, Directformat>,
    base_cache: Option<([u32; 2], RgbaImage)>,
}
impl X11Source {
    pub fn connect(config: CaptureConfig) -> Result<Self> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s == "wayland")
        {
            return Err(CaptureError::Unavailable(
                "Native Wayland backdrop capture is unavailable; XWayland cannot expose native Wayland surfaces".into(),
            ));
        }
        let (connection, screen) = x11rb::connect(config.display.as_deref()).map_err(protocol)?;
        let root = connection.setup().roots[screen].root;
        let root_visual = connection.setup().roots[screen].root_visual;
        let version = connection
            .composite_query_version(0, 4)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        if version.major_version == 0 && version.minor_version < 2 {
            return Err(CaptureError::Unavailable(
                "X11 Composite 0.2 or newer is required".into(),
            ));
        }
        connection
            .render_query_version(0, 11)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        connection
            .shape_query_version()
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        let formats = connection
            .render_query_pict_formats()
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        let mut visuals = HashMap::new();
        for depth in &formats.screens[screen].depths {
            for visual in &depth.visuals {
                if let Some(format) = formats
                    .formats
                    .iter()
                    .find(|f| f.id == visual.format && f.type_ == PictType::DIRECT)
                {
                    visuals.insert(visual.visual, format.direct);
                }
            }
        }
        let atom = |name: &[u8]| -> Result<Atom> {
            Ok(connection
                .intern_atom(false, name)
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?
                .atom)
        };
        let atoms = Atoms {
            pid: atom(b"_NET_WM_PID")?,
            opacity: atom(b"_NET_WM_WINDOW_OPACITY")?,
            name: atom(b"_NET_WM_NAME")?,
            utf8_string: atom(b"UTF8_STRING")?,
            wallpaper: [atom(b"_XROOTPMAP_ID")?, atom(b"ESETROOT_PMAP_ID")?],
        };
        // Automatic redirection coexists with the real compositor's manual
        // redirection. We never claim the compositor selection or overlay.
        connection
            .composite_redirect_subwindows(root, Redirect::AUTOMATIC)
            .map_err(protocol)?
            .check()
            .map_err(protocol)?;
        connection.flush().map_err(protocol)?;
        Ok(Self {
            connection,
            root,
            root_visual,
            config,
            atoms,
            visuals,
            base_cache: None,
        })
    }

    pub fn capture(&mut self, excluded: &[Window]) -> Result<BackdropFrame> {
        self.capture_impl(excluded, None)
    }

    /// Capture a physical root-screen region [left, top, width, height].
    /// Pixels outside the root use edge extension of the known base; no native
    /// client content is invented outside the screen. Never reads root pixels.
    pub fn capture_region(
        &mut self,
        excluded: &[Window],
        region: [i32; 4],
    ) -> Result<BackdropFrame> {
        validate_region(region)?;
        self.capture_impl(excluded, Some(region))
    }

    /// Find only our named menu surfaces and their WM ancestors, including
    /// unmapped and override-redirect windows omitted from EWMH client lists.
    /// Settings/Root/Finder sharing the PID remain eligible for capture.
    /// The caller compares sorted results before/after capture to reject races.
    pub fn menu_exclusions(&self, pid: u32, titles: &[&str]) -> Result<Vec<Window>> {
        if pid == 0 {
            return Err(CaptureError::Unavailable(
                "Menu exclusion requires an actual process ID".into(),
            ));
        }
        let roots = self
            .connection
            .query_tree(self.root)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?
            .children;
        if roots.len() > MAX_WINDOWS {
            return Err(CaptureError::Limit(
                "Too many X11 top-level windows for menu discovery".into(),
            ));
        }
        let mut pending: Vec<_> = roots.into_iter().map(|id| (id, self.root)).collect();
        let mut parents = HashMap::new();
        let mut matched = Vec::new();
        while let Some((id, parent)) = pending.pop() {
            if parents.insert(id, parent).is_some() {
                return Err(CaptureError::Protocol(
                    "X11 hierarchy changed during menu discovery".into(),
                ));
            }
            if parents.len() > MAX_DESCENDANTS {
                return Err(CaptureError::Limit(
                    "X11 menu discovery traversal limit reached".into(),
                ));
            }
            if self.cardinal(id, self.atoms.pid)? == Some(pid)
                && menu_title_matches(self.window_title(id)?.as_deref(), titles)
            {
                matched.push(id);
            }
            let tree = self
                .connection
                .query_tree(id)
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?;
            if tree.parent != parent {
                return Err(CaptureError::Protocol(
                    "X11 window reparented during menu discovery".into(),
                ));
            }
            if parents.len() + pending.len() + tree.children.len() > MAX_DESCENDANTS {
                return Err(CaptureError::Limit(
                    "X11 menu discovery traversal limit reached".into(),
                ));
            }
            pending.extend(tree.children.into_iter().map(|child| (child, id)));
        }
        menu_ancestors(self.root, &parents, &matched)
    }

    /// Read actual server keyboard state, including while another native
    /// viewport owns focus. Refresh the mapping each time so a layout change
    /// cannot leave a cached Alt keycode stale. No synthetic input is sent.
    pub fn alt_pressed(&self) -> Result<bool> {
        let setup = self.connection.setup();
        let first = setup.min_keycode;
        let count = u16::from(setup.max_keycode)
            .checked_sub(u16::from(first))
            .and_then(|difference| u8::try_from(difference + 1).ok())
            .ok_or_else(|| CaptureError::Protocol("Invalid X11 keyboard keycode range".into()))?;
        let mapping = self
            .connection
            .get_keyboard_mapping(first, count)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        let keys = self
            .connection
            .query_keymap()
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?
            .keys;
        alt_from_mapping(
            first,
            count,
            mapping.keysyms_per_keycode,
            &mapping.keysyms,
            &keys,
        )
    }

    fn window_title(&self, window: Window) -> Result<Option<String>> {
        for (name, kind) in [
            (self.atoms.name, self.atoms.utf8_string),
            (AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()),
        ] {
            let reply = self
                .connection
                .get_property(false, window, name, kind, 0, 256)
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?;
            if reply.type_ != 0 {
                // Exact bounded title identity, never prefix/substring match.
                if reply.format != 8 || reply.bytes_after != 0 {
                    return Ok(None);
                }
                return Ok(String::from_utf8(reply.value).ok());
            }
        }
        Ok(None)
    }

    fn capture_impl(
        &mut self,
        excluded: &[Window],
        region: Option<[i32; 4]>,
    ) -> Result<BackdropFrame> {
        let geometry = self
            .connection
            .get_geometry(self.root)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        let size = [u32::from(geometry.width), u32::from(geometry.height)];
        check_size(size[0], size[1])?;
        let region = region.unwrap_or([0, 0, size[0] as i32, size[1] as i32]);
        let frame_size = validate_region(region)?;
        let children = self
            .connection
            .query_tree(self.root)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?
            .children;
        if children.len() > MAX_WINDOWS {
            return Err(CaptureError::Limit(
                "Too many X11 top-level windows for bounded backdrop capture".into(),
            ));
        }
        let origin = [region[0], region[1]];
        let (rgba, background) = self.base_region(size, origin, frame_size)?;
        let mut frame = BackdropFrame {
            origin,
            rgba,
            captured_windows: Vec::new(),
            excluded_windows: Vec::new(),
            background,
            has_client_content: false,
            captured_at: Instant::now(),
        };
        let excluded: HashSet<Window> = excluded
            .iter()
            .chain(&self.config.excluded_windows)
            .copied()
            .collect();
        // QueryTree's child list is in bottom-to-top stacking order. It includes
        // frame decorations and override-redirect menus that EWMH lists omit.
        for &window in &children {
            let result = self.compose_window(window, &excluded, size, &mut frame);
            if let Err(error) = result {
                return Err(CaptureError::Incomplete {
                    window,
                    reason: error.to_string(),
                });
            }
        }
        if self
            .connection
            .query_tree(self.root)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?
            .children
            != children
        {
            return Err(CaptureError::Protocol(
                "X11 stacking changed during capture; retry next frame".into(),
            ));
        }
        frame.has_client_content = !frame.captured_windows.is_empty();
        frame.captured_at = Instant::now();
        Ok(frame)
    }

    fn cardinal(&self, window: Window, atom: Atom) -> Result<Option<u32>> {
        let reply = self
            .connection
            .get_property(false, window, atom, AtomEnum::CARDINAL, 0, 1)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        Ok(reply.value32().and_then(|mut values| values.next()))
    }
    fn hierarchy(&self, window: Window, excluded: &HashSet<Window>) -> Result<(bool, u32)> {
        let mut pending = vec![window];
        let mut visited = 0;
        let mut opacity = None;
        while let Some(id) = pending.pop() {
            visited += 1;
            if visited > MAX_DESCENDANTS {
                return Err(CaptureError::Limit(
                    "X11 hierarchy traversal limit reached".into(),
                ));
            }
            if excluded.contains(&id)
                || (self.config.own_pid != 0
                    && self.cardinal(id, self.atoms.pid)? == Some(self.config.own_pid))
            {
                return Ok((true, u32::MAX));
            }
            if opacity.is_none() {
                opacity = self.cardinal(id, self.atoms.opacity)?;
            }
            pending.extend(
                self.connection
                    .query_tree(id)
                    .map_err(protocol)?
                    .reply()
                    .map_err(protocol)?
                    .children,
            );
        }
        Ok((false, opacity.unwrap_or(u32::MAX)))
    }

    fn compose_window(
        &self,
        window: Window,
        excluded: &HashSet<Window>,
        root_size: [u32; 2],
        frame: &mut BackdropFrame,
    ) -> Result<()> {
        let attributes = self
            .connection
            .get_window_attributes(window)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        if attributes.class == WindowClass::INPUT_ONLY || attributes.map_state != MapState::VIEWABLE
        {
            return Ok(());
        }
        let (own, opacity) = self.hierarchy(window, excluded)?;
        if own {
            frame.excluded_windows.push(window);
            return Ok(());
        }
        if opacity == 0 {
            return Ok(());
        }
        let format = self.visuals.get(&attributes.visual).ok_or_else(|| {
            CaptureError::Unavailable(format!("Unsupported X11 visual {:#x}", attributes.visual))
        })?;
        let geometry = self
            .connection
            .get_geometry(window)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        let translated = self
            .connection
            .translate_coordinates(window, self.root, 0, 0)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        let border = i32::from(geometry.border_width);
        let origin = [
            i32::from(translated.dst_x) - border,
            i32::from(translated.dst_y) - border,
        ];
        // Naming anew on every sample is essential: resize/remap replaces the
        // backing pixmap. Every successful NameWindowPixmap is paired with FreePixmap.
        let pixmap = self.connection.generate_id().map_err(protocol)?;
        self.connection
            .composite_name_window_pixmap(window, pixmap)
            .map_err(protocol)?
            .check()
            .map_err(protocol)?;
        let result = (|| {
            let pix = self
                .connection
                .get_geometry(pixmap)
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?;
            let Some(crop) = window_crop(
                origin,
                [u32::from(pix.width), u32::from(pix.height)],
                frame.origin,
                [frame.rgba.width(), frame.rgba.height()],
                root_size,
            )?
            else {
                return Ok(());
            };
            let [width, height] = crop.size;
            let [source_x, source_y] = crop.source;
            let image = self
                .connection
                .get_image(
                    ImageFormat::Z_PIXMAP,
                    pixmap,
                    source_x,
                    source_y,
                    width,
                    height,
                    u32::MAX,
                )
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?;
            let pixels = self.decode(&image.data, image.depth, width, height, format)?;
            let after = self
                .connection
                .get_geometry(window)
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?;
            if (
                after.x,
                after.y,
                after.width,
                after.height,
                after.border_width,
            ) != (
                geometry.x,
                geometry.y,
                geometry.width,
                geometry.height,
                geometry.border_width,
            ) {
                return Err(CaptureError::Protocol(
                    "Window moved or resized during capture; retry next frame".into(),
                ));
            }
            let shape = self
                .connection
                .shape_get_rectangles(window, SK::BOUNDING)
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?
                .rectangles;
            if shape.len() > 16_384 {
                return Err(CaptureError::Limit(
                    "X11 bounding shape is too complex".into(),
                ));
            }
            let opacity =
                ((u64::from(opacity) * 255 + u64::from(u32::MAX) / 2) / u64::from(u32::MAX)) as u8;
            composite_region(&mut frame.rgba, &pixels, crop, border, &shape, opacity);
            frame.captured_windows.push(window);
            Ok(())
        })();
        let cleanup = self
            .connection
            .free_pixmap(pixmap)
            .map_err(protocol)?
            .check()
            .map_err(protocol);
        result.and(cleanup)
    }

    fn base_region(
        &mut self,
        root_size: [u32; 2],
        origin: [i32; 2],
        size: [u32; 2],
    ) -> Result<(RgbaImage, BackgroundSource)> {
        for atom in self.atoms.wallpaper {
            let reply = self
                .connection
                .get_property(false, self.root, atom, AtomEnum::PIXMAP, 0, 1)
                .map_err(protocol)?
                .reply()
                .map_err(protocol)?;
            if let Some(pixmap) = reply
                .value32()
                .and_then(|mut values| values.next())
                .filter(|p| *p != 0 && *p != self.root)
            {
                // Root wallpaper properties can be stale. Failure falls back only
                // for the base, never for a window whose capture failed.
                if let Ok(image) = self.wallpaper_pixmap(pixmap, root_size, origin, size) {
                    return Ok((image, BackgroundSource::RootWallpaperPixmap));
                }
            }
        }
        if let Some(wallpaper) = &self.config.wallpaper {
            return Ok((
                provided_base_region(wallpaper, &mut self.base_cache, root_size, origin, size)?,
                BackgroundSource::ProvidedWallpaper,
            ));
        }
        Ok((solid_base_region(size), BackgroundSource::SolidFallback))
    }
    fn wallpaper_pixmap(
        &self,
        pixmap: u32,
        root_size: [u32; 2],
        origin: [i32; 2],
        size: [u32; 2],
    ) -> Result<RgbaImage> {
        // A malformed/stale root property must never turn this path into a
        // screenshot of a window (especially our own surface). X11 attributes
        // exist only for windows; genuine pixmap IDs return BadWindow here.
        if self
            .connection
            .get_window_attributes(pixmap)
            .map_err(protocol)?
            .reply()
            .is_ok()
        {
            return Err(CaptureError::Unavailable(
                "Wallpaper property names a window, not a pixmap".into(),
            ));
        }
        let geometry = self
            .connection
            .get_geometry(pixmap)
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        check_size(u32::from(geometry.width), u32::from(geometry.height))?;
        let format = self
            .visuals
            .get(&self.root_visual)
            .ok_or_else(|| CaptureError::Unavailable("Root visual format unavailable".into()))?;
        let image = self
            .connection
            .get_image(
                ImageFormat::Z_PIXMAP,
                pixmap,
                0,
                0,
                geometry.width,
                geometry.height,
                u32::MAX,
            )
            .map_err(protocol)?
            .reply()
            .map_err(protocol)?;
        let tile = self.decode(
            &image.data,
            image.depth,
            geometry.width,
            geometry.height,
            format,
        )?;
        Ok(tiled_base_region(&tile, root_size, origin, size))
    }
    fn decode(
        &self,
        bytes: &[u8],
        depth: u8,
        width: u16,
        height: u16,
        format: &Directformat,
    ) -> Result<RgbaImage> {
        let setup = self.connection.setup();
        let storage = setup
            .pixmap_formats
            .iter()
            .find(|f| f.depth == depth)
            .ok_or_else(|| {
                CaptureError::Unavailable(format!("Unsupported X11 image depth {depth}"))
            })?;
        decode_image(
            bytes,
            width,
            height,
            storage,
            setup.image_byte_order,
            format,
        )
    }
}

/// Decode the exact GetImage crop. Only byte-aligned LSB32 BGRA/BGRX uses the
/// row fast path; all other supported formats retain the generic decoder.
fn decode_image(
    bytes: &[u8],
    width: u16,
    height: u16,
    storage: &Format,
    byte_order: ImageOrder,
    format: &Directformat,
) -> Result<RgbaImage> {
    let bpp = usize::from(storage.bits_per_pixel);
    if ![16, 24, 32].contains(&bpp) {
        return Err(CaptureError::Unavailable(format!(
            "Unsupported X11 storage width {bpp}"
        )));
    }
    let pad = usize::from(storage.scanline_pad);
    let stride = (usize::from(width) * bpp).div_ceil(pad) * pad / 8;
    if bytes.len() < stride * usize::from(height) {
        return Err(CaptureError::Protocol(
            "Truncated X11 GetImage payload".into(),
        ));
    }
    if width != 0
        && height != 0
        && bpp == 32
        && byte_order == ImageOrder::LSB_FIRST
        && format.red_shift == 16
        && format.green_shift == 8
        && format.blue_shift == 0
        && format.red_mask == 255
        && format.green_mask == 255
        && format.blue_mask == 255
        && (format.alpha_mask == 0 || (format.alpha_mask == 255 && format.alpha_shift == 24))
    {
        // Common XRender BGRA/BGRX: the exact 8-bit channels need no
        // per-pixel byte-order assembly, masking or integer normalization.
        let has_alpha = format.alpha_mask != 0;
        let mut out = RgbaImage::new(u32::from(width), u32::from(height));
        let row_bytes = usize::from(width) * 4;
        for (destination, source) in out
            .as_mut()
            .chunks_exact_mut(row_bytes)
            .zip(bytes.chunks_exact(stride))
        {
            for (destination, source) in destination
                .chunks_exact_mut(4)
                .zip(source[..row_bytes].chunks_exact(4))
            {
                destination.copy_from_slice(&[
                    source[2],
                    source[1],
                    source[0],
                    if has_alpha { source[3] } else { 255 },
                ]);
            }
        }
        return Ok(out);
    }
    let mut out = RgbaImage::new(u32::from(width), u32::from(height));
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let at = y as usize * stride + x as usize * (bpp / 8);
        let raw = &bytes[at..at + bpp / 8];
        let mut value = 0u32;
        if byte_order == ImageOrder::LSB_FIRST {
            for (i, byte) in raw.iter().enumerate() {
                value |= u32::from(*byte) << (8 * i);
            }
        } else {
            for byte in raw {
                value = (value << 8) | u32::from(*byte);
            }
        }
        let component = |shift: u16, mask: u16| {
            if mask == 0 {
                0
            } else {
                (((value >> shift) & u32::from(mask)) * 255 / u32::from(mask)) as u8
            }
        };
        *pixel = Rgba([
            component(format.red_shift, format.red_mask),
            component(format.green_shift, format.green_mask),
            component(format.blue_shift, format.blue_mask),
            if format.alpha_mask == 0 {
                255
            } else {
                component(format.alpha_shift, format.alpha_mask)
            },
        ]);
    }
    Ok(out)
}

/// Composite each covered pixel once. Sorting/merging the shape's horizontal
/// intersections is equivalent to inside_shape's union test, including holes
/// and overlapping rectangles, without searching the union for every pixel.
fn composite_region(
    target: &mut RgbaImage,
    pixels: &RgbaImage,
    crop: WindowCrop,
    border: i32,
    shape: &[Rectangle],
    opacity: u8,
) {
    let width = usize::from(crop.size[0]);
    let height = usize::from(crop.size[1]);
    let source_stride = width * 4;
    let target_stride = target.width() as usize * 4;
    let local_left = i32::from(crop.source[0]) - border;
    let mut spans = Vec::new();
    for y in 0..height {
        let local_y = i32::from(crop.source[1]) + y as i32 - border;
        spans.clear();
        for rectangle in shape {
            let top = i32::from(rectangle.y);
            if local_y >= top && local_y < top + i32::from(rectangle.height) {
                let left = i32::from(rectangle.x) - local_left;
                let right = left + i32::from(rectangle.width);
                let left = left.clamp(0, width as i32) as usize;
                let right = right.clamp(0, width as i32) as usize;
                if left < right {
                    spans.push((left, right));
                }
            }
        }
        spans.sort_unstable();
        let source = &pixels.as_raw()[y * source_stride..(y + 1) * source_stride];
        let target_start =
            (crop.destination[1] as usize + y) * target_stride + crop.destination[0] as usize * 4;
        let destination = &mut target.as_mut()[target_start..target_start + source_stride];
        let mut covered_until = 0;
        for &(left, right) in &spans {
            let left = left.max(covered_until);
            if left >= right {
                continue;
            }
            for (destination, source) in destination[left * 4..right * 4]
                .chunks_exact_mut(4)
                .zip(source[left * 4..right * 4].chunks_exact(4))
            {
                if opacity == 255 && source[3] == 255 {
                    destination.copy_from_slice(source);
                } else {
                    over(destination, source, opacity);
                }
            }
            covered_until = right;
        }
    }
}

fn menu_title_matches(title: Option<&str>, titles: &[&str]) -> bool {
    title.is_some_and(|title| titles.contains(&title))
}

fn alt_from_mapping(
    first: u8,
    count: u8,
    keysyms_per_keycode: u8,
    keysyms: &[u32],
    keys: &[u8; 32],
) -> Result<bool> {
    let columns = usize::from(keysyms_per_keycode);
    if columns == 0
        || count == 0
        || usize::from(first) + usize::from(count) > 256
        || keysyms.len() != usize::from(count) * columns
    {
        return Err(CaptureError::Protocol(
            "Incomplete X11 keyboard mapping".into(),
        ));
    }
    Ok(keysyms
        .chunks_exact(columns)
        .enumerate()
        .any(|(index, symbols)| {
            let keycode = usize::from(first) + index;
            symbols
                .iter()
                .any(|symbol| matches!(symbol, 0xffe9 | 0xffea))
                && keys[keycode / 8] & (1 << (keycode % 8)) != 0
        }))
}

fn menu_ancestors(
    root: Window,
    parents: &HashMap<Window, Window>,
    matches: &[Window],
) -> Result<Vec<Window>> {
    let mut excluded = HashSet::new();
    for &window in matches {
        let mut current = window;
        let mut path = HashSet::new();
        while current != root {
            if !path.insert(current) || path.len() > MAX_DESCENDANTS {
                return Err(CaptureError::Protocol(
                    "Invalid X11 menu ancestor chain".into(),
                ));
            }
            excluded.insert(current);
            current = *parents.get(&current).ok_or_else(|| {
                CaptureError::Protocol("Incomplete X11 menu ancestor chain".into())
            })?;
        }
    }
    let mut excluded: Vec<_> = excluded.into_iter().collect();
    excluded.sort_unstable();
    Ok(excluded)
}

fn validate_region(region: [i32; 4]) -> Result<[u32; 2]> {
    let [left, top, width, height] = region;
    let invalid = || CaptureError::Limit("Invalid physical backdrop region".into());
    let width = u32::try_from(width).map_err(|_| invalid())?;
    let height = u32::try_from(height).map_err(|_| invalid())?;
    check_size(width, height)?;
    if left.checked_add(width as i32).is_none() || top.checked_add(height as i32).is_none() {
        return Err(invalid());
    }
    Ok([width, height])
}

/// Preserve the original full-root center-cover fit and straight-alpha
/// flattening. Only the requested pixels are copied out of the cached base.
fn provided_base_region(
    wallpaper: &RgbaImage,
    cache: &mut Option<([u32; 2], RgbaImage)>,
    root_size: [u32; 2],
    origin: [i32; 2],
    size: [u32; 2],
) -> Result<RgbaImage> {
    if wallpaper.width() == 0 || wallpaper.height() == 0 {
        return Err(CaptureError::Unavailable(
            "Provided backdrop wallpaper is empty".into(),
        ));
    }
    if cache
        .as_ref()
        .is_none_or(|(cached, _)| *cached != root_size)
    {
        let scale = (root_size[0] as f64 / wallpaper.width() as f64)
            .max(root_size[1] as f64 / wallpaper.height() as f64);
        let scaled_width = (wallpaper.width() as f64 * scale).ceil() as u32;
        let scaled_height = (wallpaper.height() as f64 * scale).ceil() as u32;
        check_size(scaled_width, scaled_height)?;
        let image = image::imageops::resize(
            wallpaper,
            scaled_width,
            scaled_height,
            image::imageops::FilterType::Triangle,
        );
        let mut image = image::imageops::crop_imm(
            &image,
            (image.width() - root_size[0]) / 2,
            (image.height() - root_size[1]) / 2,
            root_size[0],
            root_size[1],
        )
        .to_image();
        // Image inputs use straight alpha; the composed output is opaque.
        for pixel in image.pixels_mut() {
            let alpha = u32::from(pixel[3]);
            for channel in 0..3 {
                pixel[channel] =
                    ((u32::from(pixel[channel]) * alpha + 24 * (255 - alpha) + 127) / 255) as u8;
            }
            pixel[3] = 255;
        }
        *cache = Some((root_size, image));
    }
    Ok(crop_base(&cache.as_ref().unwrap().1, origin, size))
}

/// Clamp to the real root before tiling, exactly as the former full-root
/// wallpaper followed by crop_base did. Off-screen pixels repeat the root's
/// edge, not a different tile position.
fn tiled_base_region(
    tile: &RgbaImage,
    root_size: [u32; 2],
    origin: [i32; 2],
    size: [u32; 2],
) -> RgbaImage {
    RgbaImage::from_fn(size[0], size[1], |x, y| {
        let sx = (i64::from(origin[0]) + i64::from(x)).clamp(0, i64::from(root_size[0]) - 1) as u32;
        let sy = (i64::from(origin[1]) + i64::from(y)).clamp(0, i64::from(root_size[1]) - 1) as u32;
        *tile.get_pixel(sx % tile.width(), sy % tile.height())
    })
}

fn solid_base_region(size: [u32; 2]) -> RgbaImage {
    RgbaImage::from_pixel(size[0], size[1], Rgba([24, 24, 24, 255]))
}

/// Base fitting remains relative to the full root, never to the menu region.
/// Extend its edge for requested off-screen pixels without negative indexing.
fn crop_base(base: &RgbaImage, origin: [i32; 2], size: [u32; 2]) -> RgbaImage {
    if origin == [0, 0] && size == [base.width(), base.height()] {
        return base.clone();
    }
    RgbaImage::from_fn(size[0], size[1], |x, y| {
        let sx = (i64::from(origin[0]) + i64::from(x)).clamp(0, i64::from(base.width()) - 1) as u32;
        let sy =
            (i64::from(origin[1]) + i64::from(y)).clamp(0, i64::from(base.height()) - 1) as u32;
        *base.get_pixel(sx, sy)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WindowCrop {
    source: [i16; 2],
    destination: [u32; 2],
    size: [u16; 2],
}

/// Intersect window pixels, requested region and real root in physical space;
/// convert to source and destination offsets only after that intersection.
fn window_crop(
    window_origin: [i32; 2],
    window_size: [u32; 2],
    frame_origin: [i32; 2],
    frame_size: [u32; 2],
    root_size: [u32; 2],
) -> Result<Option<WindowCrop>> {
    let mut source = [0; 2];
    let mut destination = [0; 2];
    let mut size = [0; 2];
    for axis in 0..2 {
        let window = i64::from(window_origin[axis]);
        let frame = i64::from(frame_origin[axis]);
        let begin = window.max(frame).max(0);
        let end = (window + i64::from(window_size[axis]))
            .min(frame + i64::from(frame_size[axis]))
            .min(i64::from(root_size[axis]));
        if end <= begin {
            return Ok(None);
        }
        source[axis] = i16::try_from(begin - window)
            .map_err(|_| CaptureError::Limit("X11 image offset exceeds protocol range".into()))?;
        destination[axis] = u32::try_from(begin - frame)
            .map_err(|_| CaptureError::Limit("Invalid backdrop destination offset".into()))?;
        size[axis] = u16::try_from(end - begin)
            .map_err(|_| CaptureError::Limit("X11 image extent exceeds protocol range".into()))?;
    }
    Ok(Some(WindowCrop {
        source,
        destination,
        size,
    }))
}

fn check_size(width: u32, height: u32) -> Result<()> {
    if width == 0
        || height == 0
        || width > i16::MAX as u32
        || height > i16::MAX as u32
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(CaptureError::Limit(format!(
            "Unsupported backdrop dimensions {width}×{height}"
        )));
    }
    Ok(())
}
#[cfg(test)]
fn inside_shape(x: i32, y: i32, rectangles: &[Rectangle]) -> bool {
    rectangles.iter().any(|r| {
        x >= i32::from(r.x)
            && y >= i32::from(r.y)
            && x < i32::from(r.x) + i32::from(r.width)
            && y < i32::from(r.y) + i32::from(r.height)
    })
}
/// XRender ARGB window storage is premultiplied. Keep the output opaque because
/// every accepted base layer is opaque; this matches GlassRenderer's image API.
fn over(target: &mut [u8], source: &[u8], opacity: u8) {
    let alpha = (u32::from(source[3]) * u32::from(opacity) + 127) / 255;
    for channel in 0..3 {
        let color = (u32::from(source[channel]) * u32::from(opacity) + 127) / 255;
        target[channel] =
            (color + (u32::from(target[channel]) * (255 - alpha) + 127) / 255).min(255) as u8;
    }
    target[3] = 255;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_decode(
        bytes: &[u8],
        width: u16,
        height: u16,
        storage: &Format,
        byte_order: ImageOrder,
        format: &Directformat,
    ) -> RgbaImage {
        let bpp = usize::from(storage.bits_per_pixel);
        let pad = usize::from(storage.scanline_pad);
        let stride = (usize::from(width) * bpp).div_ceil(pad) * pad / 8;
        let mut out = RgbaImage::new(u32::from(width), u32::from(height));
        for (x, y, pixel) in out.enumerate_pixels_mut() {
            let at = y as usize * stride + x as usize * (bpp / 8);
            let raw = &bytes[at..at + bpp / 8];
            let mut value = 0u32;
            if byte_order == ImageOrder::LSB_FIRST {
                for (i, byte) in raw.iter().enumerate() {
                    value |= u32::from(*byte) << (8 * i);
                }
            } else {
                for byte in raw {
                    value = (value << 8) | u32::from(*byte);
                }
            }
            let component = |shift: u16, mask: u16| {
                if mask == 0 {
                    0
                } else {
                    (((value >> shift) & u32::from(mask)) * 255 / u32::from(mask)) as u8
                }
            };
            *pixel = Rgba([
                component(format.red_shift, format.red_mask),
                component(format.green_shift, format.green_mask),
                component(format.blue_shift, format.blue_mask),
                if format.alpha_mask == 0 {
                    255
                } else {
                    component(format.alpha_shift, format.alpha_mask)
                },
            ]);
        }
        out
    }

    fn legacy_composite(
        target: &mut RgbaImage,
        pixels: &RgbaImage,
        crop: WindowCrop,
        border: i32,
        shape: &[Rectangle],
        opacity: u8,
    ) {
        for y in 0..u32::from(crop.size[1]) {
            for x in 0..u32::from(crop.size[0]) {
                let local_x = i32::from(crop.source[0]) + x as i32 - border;
                let local_y = i32::from(crop.source[1]) + y as i32 - border;
                if !inside_shape(local_x, local_y, shape) {
                    continue;
                }
                let source = pixels.get_pixel(x, y).0;
                let target = &mut target
                    .get_pixel_mut(crop.destination[0] + x, crop.destination[1] + y)
                    .0;
                // Frozen legacy source-over, including saturation and rounding.
                let alpha = (u32::from(source[3]) * u32::from(opacity) + 127) / 255;
                for channel in 0..3 {
                    let color = (u32::from(source[channel]) * u32::from(opacity) + 127) / 255;
                    target[channel] = (color
                        + (u32::from(target[channel]) * (255 - alpha) + 127) / 255)
                        .min(255) as u8;
                }
                target[3] = 255;
            }
        }
    }

    fn bgra_format(alpha: bool) -> Directformat {
        Directformat {
            red_shift: 16,
            red_mask: 255,
            green_shift: 8,
            green_mask: 255,
            blue_shift: 0,
            blue_mask: 255,
            alpha_shift: 24,
            alpha_mask: if alpha { 255 } else { 0 },
        }
    }

    fn pixel_bytes(width: u16, height: u16, storage: &Format) -> Vec<u8> {
        let pad = usize::from(storage.scanline_pad);
        let stride =
            (usize::from(width) * usize::from(storage.bits_per_pixel)).div_ceil(pad) * pad / 8;
        (0..stride * usize::from(height))
            .map(|i| ((i * 73 + i / 7 * 19) % 256) as u8)
            .collect()
    }

    #[test]
    fn bgra_row_decode_matches_legacy_including_stride_alpha_and_generic_formats() {
        let formats = [
            (32, 32, bgra_format(true)),
            (32, 32, bgra_format(false)),
            (32, 64, bgra_format(true)), // Explicit row padding, odd width.
            (24, 32, bgra_format(false)),
            (
                16,
                32,
                Directformat {
                    red_shift: 11,
                    red_mask: 31,
                    green_shift: 5,
                    green_mask: 63,
                    blue_mask: 31,
                    ..Default::default()
                },
            ),
            (
                32,
                32,
                Directformat {
                    red_shift: 0,
                    blue_shift: 16,
                    ..bgra_format(true)
                },
            ),
            (
                32,
                32,
                Directformat {
                    alpha_shift: 28,
                    alpha_mask: 15,
                    ..bgra_format(true)
                },
            ),
        ];
        for (bits_per_pixel, scanline_pad, format) in formats {
            let storage = Format {
                depth: bits_per_pixel,
                bits_per_pixel,
                scanline_pad,
            };
            for order in [ImageOrder::LSB_FIRST, ImageOrder::MSB_FIRST] {
                for (width, height) in [(0, 2), (3, 0), (1, 1), (3, 5), (37, 7)] {
                    let bytes = pixel_bytes(width, height, &storage);
                    let expected = legacy_decode(&bytes, width, height, &storage, order, &format);
                    assert_eq!(
                        decode_image(&bytes, width, height, &storage, order, &format).unwrap(),
                        expected
                    );
                    if !bytes.is_empty() {
                        assert!(decode_image(
                            &bytes[..bytes.len() - 1],
                            width,
                            height,
                            &storage,
                            order,
                            &format
                        )
                        .is_err());
                    }
                }
            }
        }
        let invalid = Format {
            depth: 8,
            bits_per_pixel: 8,
            scanline_pad: 8,
        };
        assert!(decode_image(
            &[0],
            1,
            1,
            &invalid,
            ImageOrder::LSB_FIRST,
            &bgra_format(false)
        )
        .is_err());
    }

    #[test]
    fn row_shape_union_matches_legacy_alpha_opacity_holes_and_border_offsets() {
        let rectangle = |x, y, width, height| Rectangle {
            x,
            y,
            width,
            height,
        };
        let shapes = [
            vec![],
            vec![rectangle(-100, -100, 1000, 1000)],
            vec![
                rectangle(-3, -2, 10, 8),
                rectangle(3, 1, 12, 10),
                rectangle(-3, -2, 10, 8),
            ],
            vec![rectangle(0, 0, 3, 20), rectangle(7, 0, 4, 20)],
            vec![rectangle(1, 1, 0, 10), rectangle(1, 1, 10, 0)],
        ];
        for (window, frame) in [([-5, -4], [-2, -1]), ([3, 2], [0, 0]), ([0, 0], [7, 5])] {
            let frame_size = [17, 13];
            let crop = window_crop(window, [19, 15], frame, frame_size, [31, 23])
                .unwrap()
                .unwrap();
            for opaque in [false, true] {
                let mut source = patterned_base([u32::from(crop.size[0]), u32::from(crop.size[1])]);
                if opaque {
                    for pixel in source.pixels_mut() {
                        pixel[3] = 255;
                    }
                }
                for border in [0, 2, 17, 65535] {
                    for shape in &shapes {
                        for opacity in [0, 1, 63, 127, 128, 254, 255] {
                            let mut expected = patterned_base(frame_size);
                            let mut actual = expected.clone();
                            legacy_composite(&mut expected, &source, crop, border, shape, opacity);
                            composite_region(&mut actual, &source, crop, border, shape, opacity);
                            assert_eq!(actual, expected, "window={window:?}, frame={frame:?}, border={border}, opacity={opacity}, opaque={opaque}, shape={shape:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "bounded CPU-only timing; run explicitly with --ignored --nocapture"]
    fn capture_pixel_cpu_timing() {
        use std::hint::black_box;
        let width = 456;
        let height = 410;
        let crop = WindowCrop {
            source: [0, 0],
            destination: [0, 0],
            size: [width, height],
        };
        let shape = [Rectangle {
            x: 0,
            y: 0,
            width,
            height,
        }];
        let storage = Format {
            depth: 32,
            bits_per_pixel: 32,
            scanline_pad: 32,
        };
        let bytes = pixel_bytes(width, height, &storage);
        for alpha in [false, true] {
            let format = bgra_format(alpha);
            let mut rows = Vec::new();
            for iteration in 0..5 {
                let mut legacy_target = patterned_base([u32::from(width), u32::from(height)]);
                let mut target = legacy_target.clone();
                let start = Instant::now();
                let legacy = black_box(legacy_decode(
                    black_box(&bytes),
                    width,
                    height,
                    &storage,
                    ImageOrder::LSB_FIRST,
                    &format,
                ));
                let legacy_decode_us = start.elapsed().as_micros();
                let start = Instant::now();
                let actual = black_box(
                    decode_image(
                        black_box(&bytes),
                        width,
                        height,
                        &storage,
                        ImageOrder::LSB_FIRST,
                        &format,
                    )
                    .unwrap(),
                );
                let decode_us = start.elapsed().as_micros();
                assert_eq!(actual, legacy);
                let start = Instant::now();
                legacy_composite(
                    black_box(&mut legacy_target),
                    black_box(&legacy),
                    crop,
                    0,
                    &shape,
                    255,
                );
                let legacy_compose_us = start.elapsed().as_micros();
                let start = Instant::now();
                composite_region(
                    black_box(&mut target),
                    black_box(&actual),
                    crop,
                    0,
                    &shape,
                    255,
                );
                let compose_us = start.elapsed().as_micros();
                assert_eq!(target, legacy_target);
                rows.push(serde_json::json!({"iteration":iteration,"legacy_decode_us":legacy_decode_us,"decode_us":decode_us,"legacy_compose_us":legacy_compose_us,"compose_us":compose_us}));
            }
            println!(
                "BACKDROP_CPU {}",
                serde_json::json!({"size":[width,height],"alpha":alpha,"iterations":rows,"note":"Debug CPU decode+compose only; no X11 requests or native frame timing"})
            );
        }
    }

    #[test]
    fn region_reads_window_offsets_and_writes_relative_to_capture_origin() {
        let crop = window_crop([100, 80], [400, 300], [160, 110], [200, 100], [1000, 800])
            .unwrap()
            .unwrap();
        assert_eq!(
            crop,
            WindowCrop {
                source: [60, 30],
                destination: [0, 0],
                size: [200, 100],
            }
        );
        let source = RgbaImage::from_fn(400, 300, |x, y| Rgba([x as u8, y as u8, 90, 255]));
        let mut output = RgbaImage::from_pixel(200, 100, Rgba([0, 0, 0, 255]));
        for y in 0..u32::from(crop.size[1]) {
            for x in 0..u32::from(crop.size[0]) {
                let pixel = source.get_pixel(crop.source[0] as u32 + x, crop.source[1] as u32 + y);
                over(
                    &mut output
                        .get_pixel_mut(crop.destination[0] + x, crop.destination[1] + y)
                        .0,
                    &pixel.0,
                    255,
                );
            }
        }
        assert_eq!(output.get_pixel(0, 0), source.get_pixel(60, 30));
        assert_eq!(output.get_pixel(199, 99), source.get_pixel(259, 129));
    }

    #[test]
    fn negative_region_and_window_clip_to_real_screen_without_wrapping() {
        let crop = window_crop([-20, -10], [100, 80], [-50, -30], [120, 90], [1920, 1080])
            .unwrap()
            .unwrap();
        assert_eq!(crop.source, [20, 10]);
        assert_eq!(crop.destination, [50, 30]);
        assert_eq!(crop.size, [70, 60]);
        assert!(
            window_crop([0, 0], [100, 100], [-200, -200], [50, 50], [1920, 1080])
                .unwrap()
                .is_none()
        );
        assert!(
            window_crop([0, 0], [100, 100], [i32::MAX, 0], [10, 10], [1920, 1080])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn full_screen_crop_retains_previous_visible_source_and_target_offsets() {
        let screen = [800, 600];
        for (origin, size) in [
            ([-12, -17], [100, 80]),
            ([20, 30], [300, 200]),
            ([760, 550], [100, 80]),
        ] {
            let crop = window_crop(origin, size, [0, 0], screen, screen)
                .unwrap()
                .unwrap();
            let x0 = origin[0].max(0);
            let y0 = origin[1].max(0);
            let x1 = (origin[0] + size[0] as i32).min(screen[0] as i32);
            let y1 = (origin[1] + size[1] as i32).min(screen[1] as i32);
            assert_eq!(crop.destination, [x0 as u32, y0 as u32]);
            assert_eq!(
                crop.source,
                [(x0 - origin[0]) as i16, (y0 - origin[1]) as i16]
            );
            assert_eq!(crop.size, [(x1 - x0) as u16, (y1 - y0) as u16]);
        }
    }

    #[test]
    fn wallpaper_region_uses_root_mapping_and_explicit_edge_extension() {
        let base = RgbaImage::from_fn(4, 3, |x, y| Rgba([x as u8 * 20, y as u8 * 30, 9, 255]));
        assert_eq!(crop_base(&base, [0, 0], [4, 3]), base);
        let crop = crop_base(&base, [-1, 1], [6, 4]);
        assert_eq!(*crop.get_pixel(0, 0), Rgba([0, 30, 9, 255]));
        assert_eq!(*crop.get_pixel(1, 0), Rgba([0, 30, 9, 255]));
        assert_eq!(*crop.get_pixel(3, 0), Rgba([40, 30, 9, 255]));
        assert_eq!(*crop.get_pixel(5, 3), Rgba([60, 60, 9, 255]));
        assert!(crop.pixels().all(|p| p[3] == 255));
    }

    fn patterned_base(size: [u32; 2]) -> RgbaImage {
        RgbaImage::from_fn(size[0], size[1], |x, y| {
            Rgba([
                ((x * 53 + y * 29) % 256) as u8,
                ((x * 11 + y * 71) % 256) as u8,
                ((x * 97 + y * 13) % 256) as u8,
                [0, 1, 63, 127, 128, 254, 255][(x + y * 3) as usize % 7],
            ])
        })
    }

    // Frozen legacy algorithm: materialize the whole root before cropping.
    // It deliberately does not call either optimized region generator.
    fn legacy_provided_base(wallpaper: &RgbaImage, root: [u32; 2]) -> RgbaImage {
        let scale = (root[0] as f64 / wallpaper.width() as f64)
            .max(root[1] as f64 / wallpaper.height() as f64);
        let scaled = image::imageops::resize(
            wallpaper,
            (wallpaper.width() as f64 * scale).ceil() as u32,
            (wallpaper.height() as f64 * scale).ceil() as u32,
            image::imageops::FilterType::Triangle,
        );
        let mut base = image::imageops::crop_imm(
            &scaled,
            (scaled.width() - root[0]) / 2,
            (scaled.height() - root[1]) / 2,
            root[0],
            root[1],
        )
        .to_image();
        for pixel in base.pixels_mut() {
            let alpha = u32::from(pixel[3]);
            for channel in 0..3 {
                pixel[channel] =
                    ((u32::from(pixel[channel]) * alpha + 24 * (255 - alpha) + 127) / 255) as u8;
            }
            pixel[3] = 255;
        }
        base
    }

    fn legacy_base_crop(base: &RgbaImage, origin: [i32; 2], size: [u32; 2]) -> RgbaImage {
        let mut result = RgbaImage::new(size[0], size[1]);
        for (x, y, pixel) in result.enumerate_pixels_mut() {
            let sx = (i64::from(origin[0]) + i64::from(x))
                .max(0)
                .min(i64::from(base.width()) - 1) as u32;
            let sy = (i64::from(origin[1]) + i64::from(y))
                .max(0)
                .min(i64::from(base.height()) - 1) as u32;
            *pixel = *base.get_pixel(sx, sy);
        }
        result
    }

    fn region_cases(root: [u32; 2]) -> [([i32; 2], [u32; 2]); 7] {
        [
            ([0, 0], root),
            ([1, 2], [3, 2]),
            ([-3, -2], [root[0] + 7, root[1] + 5]),
            ([root[0] as i32 - 1, root[1] as i32 - 1], [5, 4]),
            ([-20, -30], [3, 2]),
            ([root[0] as i32 + 20, root[1] as i32 + 30], [3, 2]),
            ([i32::MIN, i32::MAX - 4], [3, 4]),
        ]
    }

    #[test]
    fn tiled_region_matches_legacy_full_root_with_edge_extension_and_alpha() {
        for tile_size in [[1, 1], [3, 2], [7, 5], [14, 13]] {
            let tile = patterned_base(tile_size);
            for root in [[1, 1], [4, 3], [11, 7], [7, 11]] {
                let mut legacy = RgbaImage::new(root[0], root[1]);
                for (x, y, pixel) in legacy.enumerate_pixels_mut() {
                    *pixel = *tile.get_pixel(x % tile.width(), y % tile.height());
                }
                for (origin, size) in region_cases(root) {
                    assert_eq!(
                        tiled_base_region(&tile, root, origin, size),
                        legacy_base_crop(&legacy, origin, size),
                        "tile={tile_size:?}, root={root:?}, origin={origin:?}, size={size:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn provided_region_matches_legacy_cover_alpha_and_cache_after_root_resize() {
        for source_size in [[1, 1], [3, 7], [7, 3], [8, 8]] {
            let wallpaper = patterned_base(source_size);
            let mut cache = None;
            for root in [[13, 7], [7, 13], [13, 7], [1, 1]] {
                let legacy = legacy_provided_base(&wallpaper, root);
                let mut allocation = None;
                for (origin, size) in region_cases(root) {
                    let actual =
                        provided_base_region(&wallpaper, &mut cache, root, origin, size).unwrap();
                    assert_eq!(actual, legacy_base_crop(&legacy, origin, size));
                    assert!(actual.pixels().all(|pixel| pixel[3] == 255));
                    let (cached_root, cached_base) = cache.as_ref().unwrap();
                    assert_eq!(*cached_root, root);
                    assert_eq!(*cached_base, legacy);
                    let pointer = cached_base.as_raw().as_ptr();
                    if let Some(previous) = allocation {
                        assert_eq!(pointer, previous, "same-root regions must reuse the fit");
                    }
                    allocation = Some(pointer);
                }
            }
        }
        let mut cache = None;
        assert!(
            provided_base_region(&RgbaImage::new(0, 1), &mut cache, [4, 3], [0, 0], [2, 2])
                .is_err()
        );
        assert!(cache.is_none());
    }

    #[test]
    fn solid_region_matches_legacy_full_root_for_inside_and_outside_requests() {
        for root in [[1, 1], [4, 3], [11, 7], [7, 11]] {
            let legacy = RgbaImage::from_pixel(root[0], root[1], Rgba([24, 24, 24, 255]));
            for (origin, size) in region_cases(root) {
                assert_eq!(
                    solid_base_region(size),
                    legacy_base_crop(&legacy, origin, size)
                );
            }
        }
    }

    #[test]
    fn region_and_protocol_limits_reject_invalid_or_excessive_reads() {
        for region in [
            [0, 0, 0, 2],
            [0, 0, -1, 2],
            [0, 0, 32768, 1],
            [0, 0, 8192, 8192],
            [i32::MAX, 0, 2, 2],
        ] {
            assert!(validate_region(region).is_err(), "{region:?}");
        }
        assert_eq!(validate_region([-200, -100, 264, 218]).unwrap(), [264, 218]);
        assert!(window_crop([-40000, 0], [50000, 10], [0, 0], [10, 10], [800, 600]).is_err());
    }

    #[test]
    fn exclusions_include_menu_ancestors_but_never_sibling_apps_or_root() {
        let parents = HashMap::from([(2, 1), (3, 2), (4, 3), (5, 1), (6, 5), (7, 1)]);
        // Root1: Settings hierarchy2/3/4 and separate menu frame5/client6.
        assert_eq!(menu_ancestors(1, &parents, &[6, 7, 6]).unwrap(), [5, 6, 7]);
        assert!(!menu_title_matches(Some("WacOS Layout Menu"), &[]));
        assert!(!menu_title_matches(Some("WacOS Layout Fullscreen"), &[]));
        assert!(!menu_title_matches(Some("系统设置"), &[]));
        assert!(!menu_title_matches(Some("WacOS Layout Menu extra"), &[]));
        assert!(menu_title_matches(
            Some("Owned test menu"),
            &["Owned test menu"]
        ));
        assert!(!menu_title_matches(None, &["Owned test menu"]));
    }

    #[test]
    fn submenu_capture_keeps_main_menu_but_excludes_its_own_hierarchy() {
        let main = "WacOS Layout Menu";
        let sub = "WacOS Layout Fullscreen";
        // Settings 2/3, main-menu frame 4/client 5, submenu frame 6/client 7.
        let parents = HashMap::from([(2, 1), (3, 2), (4, 1), (5, 4), (6, 1), (7, 6)]);
        let clients = [(3, "系统设置"), (5, main), (7, sub)];
        let excluded = |titles: &[&str]| {
            let matched: Vec<_> = clients
                .iter()
                .filter_map(|&(id, title)| menu_title_matches(Some(title), titles).then_some(id))
                .collect();
            menu_ancestors(1, &parents, &matched).unwrap()
        };
        assert_eq!(excluded(&[main, sub]), [4, 5, 6, 7]);
        assert_eq!(excluded(&[sub]), [6, 7]);
        assert!(excluded(&["WacOS Layout Fullscreen extra"]).is_empty());
    }

    #[test]
    fn inconsistent_or_cyclic_menu_hierarchy_fails_instead_of_ignoring_popup() {
        assert!(menu_ancestors(1, &HashMap::from([(5, 6), (6, 5)]), &[6]).is_err());
        assert!(menu_ancestors(1, &HashMap::from([(6, 5)]), &[6]).is_err());
    }

    #[test]
    fn alt_uses_actual_pressed_keycodes_and_all_mapping_columns_without_stale_cache() {
        let mut pressed = [0u8; 32];
        let mapping = [0x61, 0x41, 0xffe9, 0, 0, 0xffea];
        assert!(!alt_from_mapping(8, 3, 2, &mapping, &pressed).unwrap());
        pressed[1] = 1; // 'a', not Alt.
        assert!(!alt_from_mapping(8, 3, 2, &mapping, &pressed).unwrap());
        pressed[1] = 1 << 1; // Alt_L keycode9.
        assert!(alt_from_mapping(8, 3, 2, &mapping, &pressed).unwrap());
        pressed[1] = 1 << 2; // Alt_R keycode10, second mapping column.
        assert!(alt_from_mapping(8, 3, 2, &mapping, &pressed).unwrap());
        let remapped = [0xffe9, 0, 0x61, 0x41, 0x62, 0x42];
        assert!(!alt_from_mapping(8, 3, 2, &remapped, &pressed).unwrap());
        pressed[31] = 1 << 7;
        assert!(alt_from_mapping(255, 1, 1, &[0xffea], &pressed).unwrap());
    }

    #[test]
    fn malformed_keyboard_mapping_is_unavailable_not_false() {
        let pressed = [0u8; 32];
        assert!(alt_from_mapping(8, 2, 2, &[0xffe9], &pressed).is_err());
        assert!(alt_from_mapping(8, 2, 0, &[], &pressed).is_err());
        assert!(alt_from_mapping(255, 2, 1, &[0xffe9, 0xffea], &pressed).is_err());
    }
}
