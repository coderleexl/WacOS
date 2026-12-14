//! Linux metadata/browser model for apps/finder/src/{pasta,estado,busca}.rs.
//! Directory discovery never opens applications or reads file contents. A single
//! cancellable worker coalesces pending requests; bounded batches and generation
//! checks prevent rapid navigation/search from publishing stale results.
use gio::prelude::*;
use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Condvar, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

// Fast content type is filename/metadata based. The regular content-type/icon
// attributes may trigger content sniffing in GIO backends, so never request them
// while discovering a directory. Icons derive from the fast MIME description.
const ATTRIBUTES: &str = "standard::name,standard::display-name,standard::type,standard::is-symlink,standard::is-hidden,standard::size,standard::fast-content-type,time::modified";
const DIRECTORY_LIMIT: usize = 50_000;
const SEARCH_LIMIT: usize = 3_000; // busca.rs::SEARCH_MAX
const SCAN_LIMIT: usize = 100_000;
const BATCH_SIZE: usize = 200; // busca.rs search_thread

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub uri: String,
    pub path: Option<PathBuf>,
    pub name: String,
    pub display_name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<i64>,
    pub content_type: String,
    pub icon_names: Vec<String>,
    pub hidden: bool,
}
impl Entry {
    pub fn kind_label(&self) -> String {
        if self.is_dir {
            "文件夹".into()
        } else if self.content_type.is_empty() {
            "文件".into()
        } else {
            gio::content_type_get_description(&self.content_type).to_string()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Icons,
    List,
    Columns,
    Gallery,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Name,
    Modified,
    Size,
    Kind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Replace,
    Toggle,
    Extend,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub location: String,
    pub entries: Vec<Entry>,
    pub selected: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct History {
    locations: Vec<String>,
    index: usize,
}
impl History {
    pub fn new(location: String) -> Self {
        Self {
            locations: vec![location],
            index: 0,
        }
    }
    pub fn can_back(&self) -> bool {
        self.index > 0
    }
    pub fn can_forward(&self) -> bool {
        self.index + 1 < self.locations.len()
    }
    pub fn current(&self) -> &str {
        &self.locations[self.index]
    }
    fn push(&mut self, location: String) {
        if self.current() != location {
            self.locations.truncate(self.index + 1);
            self.locations.push(location);
            self.index += 1;
        }
    }
    fn step(&mut self, forward: bool) -> Option<String> {
        if forward && self.can_forward() {
            self.index += 1;
        } else if !forward && self.can_back() {
            self.index -= 1;
        } else {
            return None;
        }
        Some(self.current().to_owned())
    }
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: u64,
    pub location: String,
    pub entries: Vec<Entry>,
    pub loading: bool,
    pub error: Option<String>,
    pub warning: Option<String>,
    pub monitoring: bool,
    pub watch_error: Option<String>,
    pub query: String,
    pub view: ViewMode,
    pub sort: SortKey,
    pub ascending: bool,
    pub show_hidden: bool,
    pub selection: BTreeSet<String>,
    pub focus: Option<String>,
    pub history: History,
    pub columns: Vec<Column>,
    pub child: Option<Column>,
    pub scroll: f32,
    all: Vec<Entry>,
    refreshing: bool,
    anchor: Option<String>,
    generation: u64,
    child_generation: u64,
    search_due: Option<Instant>,
}
impl Tab {
    fn new(id: u64, location: String) -> Self {
        Self {
            id,
            history: History::new(location.clone()),
            location,
            entries: Vec::new(),
            loading: false,
            error: None,
            warning: None,
            monitoring: false,
            watch_error: None,
            query: String::new(),
            view: ViewMode::Icons,
            sort: SortKey::Name,
            ascending: true,
            show_hidden: false,
            selection: BTreeSet::new(),
            focus: None,
            columns: Vec::new(),
            child: None,
            scroll: 0.0,
            all: Vec::new(),
            refreshing: false,
            anchor: None,
            generation: 0,
            child_generation: 0,
            search_due: None,
        }
    }
    pub fn can_back(&self) -> bool {
        self.history.can_back()
    }
    pub fn can_forward(&self) -> bool {
        self.history.can_forward()
    }
    pub fn selected_entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| self.selection.contains(&entry.uri))
    }
    fn filter_sort(&mut self) {
        if self.loading && self.refreshing {
            self.entries.retain(|e| self.show_hidden || !e.hidden);
        } else {
            self.entries = self
                .all
                .iter()
                .filter(|e| self.show_hidden || !e.hidden)
                .cloned()
                .collect();
        }
        sort_entries(&mut self.entries, self.sort, self.ascending);
        let uris: BTreeSet<_> = self.entries.iter().map(|e| e.uri.as_str()).collect();
        if !self.loading {
            self.selection.retain(|uri| uris.contains(uri.as_str()));
            if self
                .focus
                .as_ref()
                .is_some_and(|uri| !uris.contains(uri.as_str()))
            {
                self.focus = None;
            }
        }
        if !self.loading
            && self.view == ViewMode::Gallery
            && self.selection.is_empty()
            && !self.entries.is_empty()
        {
            let uri = self.entries[0].uri.clone();
            self.selection.insert(uri.clone());
            self.focus = Some(uri.clone());
            self.anchor = Some(uri);
        }
    }
}

pub struct Browser {
    tabs: Vec<Tab>,
    current: usize,
    serial: u64,
    worker: Worker,
    watcher: Watcher,
    watch_due: Option<(WatchKey, Instant)>,
}
impl Browser {
    pub fn new(location: impl Into<String>) -> Self {
        let location = normalize_uri(&location.into());
        let mut this = Self {
            tabs: vec![Tab::new(1, location)],
            current: 0,
            serial: 1,
            worker: Worker::new(),
            watcher: Watcher::new(),
            watch_due: None,
        };
        this.reload();
        this
    }
    pub fn current(&self) -> &Tab {
        &self.tabs[self.current]
    }
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }
    pub fn active_tab(&self) -> usize {
        self.current
    }
    pub fn is_busy(&self) -> bool {
        self.current().loading
            || self.watch_due.is_some()
            || self.current().search_due.is_some()
            || self.current().child.as_ref().is_some_and(|c| c.loading)
    }
    pub fn set_scroll(&mut self, scroll: f32) {
        self.tabs[self.current].scroll = scroll.max(0.0);
    }
    /// Install the native viewport's repaint callback. Monitor notifications
    /// wake that viewport; no periodic repaint is needed while it is idle.
    pub fn set_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        *self.watcher.wake.lock().unwrap() = Some(Arc::new(wake));
    }
    fn sync_watch(&mut self) {
        let key = self.current().query.is_empty().then(|| WatchKey {
            tab: self.current().id,
            location: self.current().location.clone(),
        });
        if self.watcher.current != key {
            let tab = &mut self.tabs[self.current];
            tab.monitoring = false;
            tab.watch_error = None;
            self.watch_due = None;
            self.watcher.configure(key);
        }
    }
    fn next_generation(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }
    pub fn reload(&mut self) {
        let generation = self.next_generation();
        let tab = &mut self.tabs[self.current];
        tab.generation = generation;
        tab.loading = true;
        tab.error = None;
        tab.warning = None;
        tab.child = None;
        // pasta.rs::reload keeps the previous visible snapshot until the new
        // read completes, avoiding a blank/partial grid on monitor refresh.
        tab.refreshing = !tab.entries.is_empty();
        tab.all.clear();
        tab.search_due = None;
        self.worker.submit(Request {
            tab: tab.id,
            generation,
            kind: ReadKind::Main,
            location: tab.location.clone(),
            query: tab.query.clone(),
            show_hidden: tab.show_hidden,
            cancel: gio::Cancellable::new(),
        });
        self.sync_watch();
    }
    pub fn navigate(&mut self, location: &str) {
        self.navigate_inner(location, true, Vec::new());
    }
    fn navigate_inner(&mut self, location: &str, push: bool, columns: Vec<Column>) {
        let location = normalize_uri(location);
        let tab = &mut self.tabs[self.current];
        if push {
            tab.history.push(location.clone());
        }
        tab.location = location;
        tab.entries.clear();
        tab.all.clear();
        tab.query.clear();
        tab.selection.clear();
        tab.focus = None;
        tab.anchor = None;
        tab.scroll = 0.0;
        tab.columns = columns;
        self.reload();
    }
    pub fn back(&mut self) -> bool {
        if let Some(location) = self.tabs[self.current].history.step(false) {
            self.navigate_inner(&location, false, Vec::new());
            true
        } else {
            false
        }
    }
    pub fn forward(&mut self) -> bool {
        if let Some(location) = self.tabs[self.current].history.step(true) {
            self.navigate_inner(&location, false, Vec::new());
            true
        } else {
            false
        }
    }
    pub fn up(&mut self) -> bool {
        if let Some(parent) = gio::File::for_uri(&self.current().location).parent() {
            self.navigate(parent.uri().as_str());
            true
        } else {
            false
        }
    }
    pub fn new_tab(&mut self, location: &str) {
        let id = self.next_generation();
        let mut tab = Tab::new(id, normalize_uri(location));
        tab.view = self.current().view;
        tab.sort = self.current().sort;
        tab.ascending = self.current().ascending;
        tab.show_hidden = self.current().show_hidden;
        let index = self.current + 1;
        self.tabs.insert(index, tab);
        self.activate_tab(index);
    }
    pub fn activate_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        if index == self.current {
            return true;
        }
        self.worker.cancel();
        if self.tabs[self.current].loading {
            self.tabs[self.current].generation = 0;
        }
        self.current = index;
        if self
            .current()
            .child
            .as_ref()
            .is_some_and(|child| child.loading)
        {
            self.tabs[index].child = None;
        }
        // painel.rs::load_tab re-reads the directory and exits transient search.
        self.tabs[index].query.clear();
        self.reload();
        true
    }
    /// The last tab remains open; native window close is the shell's decision.
    pub fn close_tab(&mut self, index: usize) -> bool {
        if self.tabs.len() == 1 || index >= self.tabs.len() {
            return false;
        }
        let active = self.current;
        self.tabs.remove(index);
        self.current = if index < active {
            active - 1
        } else {
            active.min(self.tabs.len() - 1)
        };
        if index == active {
            self.tabs[self.current].query.clear();
            self.reload();
        }
        true
    }
    pub fn set_view(&mut self, view: ViewMode) {
        self.tabs[self.current].view = view;
        self.tabs[self.current].filter_sort();
        self.update_child();
    }
    pub fn set_sort(&mut self, key: SortKey, ascending: bool) {
        // Original sorting/hidden options belong to the window, unlike view.
        for tab in &mut self.tabs {
            tab.sort = key;
            tab.ascending = ascending;
            tab.filter_sort();
            for column in &mut tab.columns {
                sort_entries(&mut column.entries, key, ascending);
            }
            if let Some(child) = &mut tab.child {
                sort_entries(&mut child.entries, key, ascending);
            }
        }
    }
    pub fn set_show_hidden(&mut self, show: bool) {
        if self.current().show_hidden != show {
            for tab in &mut self.tabs {
                tab.show_hidden = show;
            }
            self.reload();
        }
    }
    /// Source debounce is 250 ms. Search is recursive by name under this folder;
    /// Linux system-wide index search is deliberately not represented as working.
    pub fn set_query(&mut self, query: &str) {
        if self.current().query == query {
            return;
        }
        self.worker.cancel();
        let generation = self.next_generation();
        let tab = &mut self.tabs[self.current];
        tab.query = query.to_owned();
        tab.columns.clear();
        tab.generation = generation;
        tab.child = None;
        tab.selection.clear();
        tab.focus = None;
        tab.anchor = None;
        tab.entries.clear();
        tab.all.clear();
        tab.scroll = 0.0;
        tab.error = None;
        tab.warning = None;
        tab.loading = !query.is_empty();
        tab.search_due = Some(Instant::now() + Duration::from_millis(250));
        if query.is_empty() {
            self.reload();
        }
        self.sync_watch();
    }
    pub fn clear_selection(&mut self) {
        let tab = &mut self.tabs[self.current];
        tab.selection.clear();
        tab.focus = None;
        tab.anchor = None;
        self.update_child();
    }
    pub fn select_all(&mut self) {
        let values = self
            .current()
            .entries
            .iter()
            .map(|e| e.uri.clone())
            .collect::<Vec<_>>();
        self.set_selection(values);
    }
    pub fn set_selection(&mut self, uris: impl IntoIterator<Item = String>) {
        let tab = &mut self.tabs[self.current];
        let valid: BTreeSet<_> = tab.entries.iter().map(|e| e.uri.as_str()).collect();
        tab.selection = uris
            .into_iter()
            .filter(|uri| valid.contains(uri.as_str()))
            .collect();
        tab.focus = tab
            .entries
            .iter()
            .find(|e| tab.selection.contains(&e.uri))
            .map(|e| e.uri.clone());
        tab.anchor = tab.focus.clone();
        self.update_child();
    }
    /// Context-clicking an already selected item preserves the selection and
    /// Shift anchor, while subsequent single-item actions use that item.
    pub fn focus_selected(&mut self, index: usize) -> bool {
        let tab = &mut self.tabs[self.current];
        let Some(entry) = tab.entries.get(index) else {
            return false;
        };
        if !tab.selection.contains(&entry.uri) {
            return false;
        }
        tab.focus = Some(entry.uri.clone());
        true
    }
    pub fn select(&mut self, index: usize, mode: SelectionMode) {
        let tab = &mut self.tabs[self.current];
        let Some(entry) = tab.entries.get(index) else {
            return;
        };
        let uri = entry.uri.clone();
        match mode {
            SelectionMode::Replace => {
                tab.selection.clear();
                tab.selection.insert(uri.clone());
                tab.anchor = Some(uri.clone());
            }
            SelectionMode::Toggle => {
                if !tab.selection.remove(&uri) {
                    tab.selection.insert(uri.clone());
                }
                tab.anchor = Some(uri.clone());
            }
            SelectionMode::Extend => {
                // pasta.rs::extend_click_selection: prefer selected anchor, then
                // selected focus, then first selected; otherwise this item.
                let anchor = tab
                    .anchor
                    .as_ref()
                    .filter(|a| tab.selection.contains(*a))
                    .or_else(|| tab.focus.as_ref().filter(|a| tab.selection.contains(*a)))
                    .cloned()
                    .or_else(|| {
                        tab.entries
                            .iter()
                            .find(|e| tab.selection.contains(&e.uri))
                            .map(|e| e.uri.clone())
                    })
                    .unwrap_or_else(|| uri.clone());
                let start = tab
                    .entries
                    .iter()
                    .position(|e| e.uri == anchor)
                    .unwrap_or(index);
                tab.selection = tab.entries[start.min(index)..=start.max(index)]
                    .iter()
                    .map(|e| e.uri.clone())
                    .collect();
                tab.anchor = Some(anchor);
            }
        }
        tab.focus = Some(uri);
        self.update_child();
    }
    pub fn move_focus(&mut self, delta: isize, extend: bool) {
        let tab = self.current();
        if tab.entries.is_empty() {
            return;
        }
        let index = tab
            .focus
            .as_ref()
            .and_then(|uri| tab.entries.iter().position(|e| &e.uri == uri));
        let index = index
            .map(|i| i.saturating_add_signed(delta).min(tab.entries.len() - 1))
            .unwrap_or(0);
        self.select(
            index,
            if extend {
                SelectionMode::Extend
            } else {
                SelectionMode::Replace
            },
        );
    }
    pub fn navigate_column(&mut self, column: usize, entry: usize) -> bool {
        let tab = self.current();
        let n = tab.columns.len();
        let (items, mut trail) = if column < n {
            (&tab.columns[column].entries, tab.columns[..column].to_vec())
        } else if column == n {
            (&tab.entries, tab.columns.clone())
        } else if column == n + 1 {
            let Some(child) = &tab.child else {
                return false;
            };
            let mut trail = tab.columns.clone();
            trail.push(tab.snapshot());
            (&child.entries, trail)
        } else {
            return false;
        };
        let Some(target) = items.get(entry).filter(|e| e.is_dir).cloned() else {
            return false;
        };
        let source = if column < n {
            tab.columns[column].clone()
        } else if column == n {
            tab.snapshot()
        } else {
            tab.child.clone().unwrap()
        };
        trail.push(Column {
            selected: Some(target.uri.clone()),
            ..source
        });
        self.navigate_inner(&target.uri, true, trail);
        true
    }
    /// Make an already displayed ancestor/child column active, without opening
    /// its selected entry. Single-clicking a file in the child uses this first.
    pub fn activate_column(&mut self, column: usize) -> bool {
        let tab = self.current();
        let n = tab.columns.len();
        if column == n {
            return true;
        }
        let (snapshot, columns) = if column < n {
            (tab.columns[column].clone(), tab.columns[..column].to_vec())
        } else if column == n + 1 {
            let Some(child) = tab.child.clone().filter(|child| !child.loading) else {
                return false;
            };
            let mut columns = tab.columns.clone();
            columns.push(tab.snapshot());
            (child, columns)
        } else {
            return false;
        };
        self.worker.cancel();
        let generation = self.next_generation();
        let tab = &mut self.tabs[self.current];
        tab.history.push(snapshot.location.clone());
        tab.location = snapshot.location;
        tab.generation = generation;
        tab.columns = columns;
        tab.child = None;
        tab.query.clear();
        tab.search_due = None;
        tab.loading = false;
        tab.error = snapshot.error;
        tab.warning = None;
        tab.all = snapshot.entries;
        tab.selection = snapshot.selected.clone().into_iter().collect();
        tab.focus = snapshot.selected.clone();
        tab.anchor = snapshot.selected;
        tab.scroll = 0.0;
        tab.filter_sort();
        self.sync_watch();
        self.update_child();
        true
    }
    pub fn select_column(&mut self, column: usize, entry: usize, mode: SelectionMode) -> bool {
        if !self.activate_column(column) {
            return false;
        }
        if entry >= self.current().entries.len() {
            return false;
        }
        self.select(entry, mode);
        true
    }
    fn update_child(&mut self) {
        if self.current().loading {
            return;
        }
        if self.current().view != ViewMode::Columns {
            if self.tabs[self.current].child.take().is_some() {
                self.worker.cancel();
            }
            return;
        }
        let selected = if self.current().selection.len() == 1 {
            self.current()
                .selected_entries()
                .find(|e| e.is_dir)
                .map(|e| e.uri.clone())
        } else {
            None
        };
        if self.current().child.as_ref().map(|c| &c.location) == selected.as_ref() {
            return;
        }
        let generation = self.next_generation();
        let tab = &mut self.tabs[self.current];
        tab.child_generation = generation;
        tab.child = selected.as_ref().map(|location| Column {
            location: location.clone(),
            entries: Vec::new(),
            selected: None,
            loading: true,
            error: None,
        });
        if let Some(location) = selected {
            self.worker.submit(Request {
                tab: tab.id,
                generation,
                kind: ReadKind::Child,
                location,
                query: String::new(),
                show_hidden: tab.show_hidden,
                cancel: gio::Cancellable::new(),
            });
        } else {
            self.worker.cancel();
        }
    }
    pub fn poll(&mut self) -> bool {
        if self
            .current()
            .search_due
            .is_some_and(|due| Instant::now() >= due)
        {
            self.reload();
        }
        let mut changed = false;
        while let Ok(event) = self.watcher.receiver.try_recv() {
            if self.watcher.current.as_ref() != Some(&event.key) {
                continue;
            }
            let tab = &mut self.tabs[self.current];
            match event.kind {
                WatchEventKind::Ready => {
                    tab.monitoring = true;
                    tab.watch_error = None;
                }
                WatchEventKind::Changed => {
                    // finder/main.rs WM_APP_CHANGE batches filesystem bursts
                    // through T_RELOAD at 150 ms; search separately uses 250 ms.
                    self.watch_due = Some((event.key, Instant::now() + Duration::from_millis(150)));
                }
                WatchEventKind::Error(error) => {
                    tab.monitoring = false;
                    tab.watch_error = Some(error);
                }
            }
            changed = true;
        }
        if self
            .watch_due
            .as_ref()
            .is_some_and(|(_, due)| Instant::now() >= *due)
        {
            let (key, _) = self.watch_due.take().unwrap();
            if self.watcher.current.as_ref() == Some(&key) {
                self.reload();
                changed = true;
            }
        }
        let mut finished = false;
        while let Ok(batch) = self.worker.receiver.try_recv() {
            let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == batch.tab) else {
                continue;
            };
            match batch.kind {
                ReadKind::Main if batch.generation == tab.generation => {
                    tab.all.extend(batch.entries);
                    tab.loading = !batch.done;
                    if batch.done {
                        tab.refreshing = false;
                    }
                    if batch.error.is_some() {
                        tab.error = batch.error;
                    }
                    if batch.warning.is_some() {
                        tab.warning = batch.warning;
                    }
                    tab.filter_sort();
                    changed = true;
                    finished |= batch.done;
                }
                ReadKind::Child if batch.generation == tab.child_generation => {
                    if let Some(child) = &mut tab.child {
                        child.entries.extend(
                            batch
                                .entries
                                .into_iter()
                                .filter(|e| tab.show_hidden || !e.hidden),
                        );
                        sort_entries(&mut child.entries, tab.sort, tab.ascending);
                        child.loading = !batch.done;
                        child.error = batch.error;
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        if finished {
            self.update_child();
        }
        changed
    }
}
impl Tab {
    fn snapshot(&self) -> Column {
        Column {
            location: self.location.clone(),
            entries: self.entries.clone(),
            selected: self.focus.clone(),
            loading: false,
            error: self.error.clone(),
        }
    }
}

pub fn uri_for_path(path: impl AsRef<Path>) -> String {
    gio::File::for_path(path).uri().to_string()
}
pub fn normalize_uri(value: &str) -> String {
    gio::File::for_commandline_arg(value).uri().to_string()
}

/// Source Name always keeps directories first; Size reverses its directory
/// grouping with descending order. Date/Kind do not force directories first.
pub fn sort_entries(entries: &mut [Entry], key: SortKey, ascending: bool) {
    let names: HashMap<_, _> = entries
        .iter()
        .map(|e| {
            (
                e.uri.clone(),
                gio::glib::FilenameCollationKey::from(e.display_name.to_lowercase()),
            )
        })
        .collect();
    let kinds: HashMap<_, _> = if key == SortKey::Kind {
        entries
            .iter()
            .map(|e| (e.uri.clone(), e.kind_label().to_lowercase()))
            .collect()
    } else {
        HashMap::new()
    };
    entries.sort_by(|a, b| {
        if key == SortKey::Name && a.is_dir != b.is_dir {
            return b.is_dir.cmp(&a.is_dir);
        }
        let order = match key {
            SortKey::Name => Ordering::Equal,
            SortKey::Modified => a.modified.cmp(&b.modified),
            SortKey::Size => b.is_dir.cmp(&a.is_dir).then_with(|| a.size.cmp(&b.size)),
            SortKey::Kind => kinds[&a.uri].cmp(&kinds[&b.uri]),
        };
        let order = order
            .then_with(|| names[&a.uri].cmp(&names[&b.uri]))
            .then_with(|| a.uri.cmp(&b.uri));
        if ascending {
            order
        } else {
            order.reverse()
        }
    });
}

#[derive(Clone, Copy, Debug)]
enum ReadKind {
    Main,
    Child,
}
struct Request {
    tab: u64,
    generation: u64,
    kind: ReadKind,
    location: String,
    query: String,
    show_hidden: bool,
    cancel: gio::Cancellable,
}
struct Batch {
    tab: u64,
    generation: u64,
    kind: ReadKind,
    entries: Vec<Entry>,
    done: bool,
    error: Option<String>,
    warning: Option<String>,
}
struct WorkState {
    next: Option<Request>,
    active: Option<gio::Cancellable>,
    stopped: bool,
}
struct Worker {
    state: Arc<(Mutex<WorkState>, Condvar)>,
    receiver: mpsc::Receiver<Batch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WatchKey {
    tab: u64,
    location: String,
}
enum WatchEventKind {
    Ready,
    Changed,
    Error(String),
}
struct WatchEvent {
    key: WatchKey,
    kind: WatchEventKind,
}
type Wake = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;
struct WatchState {
    request: Option<Option<WatchKey>>,
    cancel: gio::Cancellable,
    stopped: bool,
}
struct Watcher {
    state: Arc<(Mutex<WatchState>, Condvar)>,
    receiver: mpsc::Receiver<WatchEvent>,
    current: Option<WatchKey>,
    wake: Wake,
}
impl Watcher {
    fn new() -> Self {
        let state = Arc::new((
            Mutex::new(WatchState {
                request: None,
                cancel: gio::Cancellable::new(),
                stopped: false,
            }),
            Condvar::new(),
        ));
        let wake: Wake = Arc::new(Mutex::new(None));
        let (sender, receiver) = mpsc::sync_channel(8);
        let shared = state.clone();
        let wake_worker = wake.clone();
        thread::spawn(move || {
            let context = gio::glib::MainContext::new();
            // This context belongs to this worker, so acquisition cannot race
            // a UI context. GIO monitor signals are dispatched here exclusively.
            let _ = context.with_thread_default(|| {
                let mut monitor: Option<gio::FileMonitor> = None;
                loop {
                    let (request, cancel, stopped) = {
                        let mut state = shared.0.lock().unwrap();
                        (state.request.take(), state.cancel.clone(), state.stopped)
                    };
                    if stopped {
                        if let Some(monitor) = monitor {
                            monitor.cancel();
                        }
                        return;
                    }
                    if let Some(request) = request {
                        if let Some(old) = monitor.take() {
                            old.cancel();
                        }
                        if let Some(key) = request {
                            match gio::File::for_uri(&key.location).monitor_directory(
                                gio::FileMonitorFlags::WATCH_MOVES,
                                Some(&cancel),
                            ) {
                                Ok(value) => {
                                    let send_change = sender.clone();
                                    let change_key = key.clone();
                                    let wake_change = wake_worker.clone();
                                    value.connect_changed(move |_, _, _, _| {
                                        notify_watch(
                                            &send_change,
                                            &wake_change,
                                            WatchEvent {
                                                key: change_key.clone(),
                                                kind: WatchEventKind::Changed,
                                            },
                                        );
                                    });
                                    monitor = Some(value);
                                    notify_watch(
                                        &sender,
                                        &wake_worker,
                                        WatchEvent {
                                            key,
                                            kind: WatchEventKind::Ready,
                                        },
                                    );
                                }
                                Err(error) => {
                                    if !cancel.is_cancelled() {
                                        notify_watch(
                                            &sender,
                                            &wake_worker,
                                            WatchEvent {
                                                key,
                                                kind: WatchEventKind::Error(error.to_string()),
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    }
                    for _ in 0..64 {
                        if !context.pending() {
                            break;
                        }
                        context.iteration(false);
                    }
                    let guard = shared.0.lock().unwrap();
                    if guard.request.is_none() && !guard.stopped {
                        drop(
                            shared
                                .1
                                .wait_timeout(guard, Duration::from_millis(50))
                                .unwrap(),
                        );
                    }
                }
            });
        });
        Self {
            state,
            receiver,
            current: None,
            wake,
        }
    }
    fn configure(&mut self, key: Option<WatchKey>) {
        let mut state = self.state.0.lock().unwrap();
        state.cancel.cancel();
        state.cancel = gio::Cancellable::new();
        state.request = Some(key.clone());
        self.current = key;
        self.state.1.notify_one();
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        let mut state = self.state.0.lock().unwrap();
        state.cancel.cancel();
        state.stopped = true;
        self.state.1.notify_one();
    }
}
fn notify_watch(sender: &mpsc::SyncSender<WatchEvent>, wake: &Wake, event: WatchEvent) {
    let _ = sender.try_send(event);
    let callback = wake.lock().unwrap().clone();
    if let Some(callback) = callback {
        callback();
    }
}
impl Worker {
    fn new() -> Self {
        let state = Arc::new((
            Mutex::new(WorkState {
                next: None,
                active: None,
                stopped: false,
            }),
            Condvar::new(),
        ));
        let (sender, receiver) = mpsc::sync_channel(4);
        let shared = state.clone();
        thread::spawn(move || loop {
            let request = {
                let mut guard = shared.0.lock().unwrap();
                while guard.next.is_none() && !guard.stopped {
                    guard = shared.1.wait(guard).unwrap();
                }
                if guard.stopped {
                    return;
                }
                let request = guard.next.take().unwrap();
                guard.active = Some(request.cancel.clone());
                request
            };
            enumerate(&request, &sender);
        });
        Self { state, receiver }
    }
    fn cancel(&self) {
        let mut state = self.state.0.lock().unwrap();
        if let Some(cancel) = &state.active {
            cancel.cancel();
        }
        if let Some(request) = state.next.take() {
            request.cancel.cancel();
        }
    }
    fn submit(&self, request: Request) {
        let mut state = self.state.0.lock().unwrap();
        if let Some(cancel) = &state.active {
            cancel.cancel();
        }
        state.next = Some(request);
        self.state.1.notify_one();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        self.state.0.lock().unwrap().stopped = true;
        self.state.1.notify_one();
    }
}
fn publish(request: &Request, sender: &mpsc::SyncSender<Batch>, mut batch: Batch) -> bool {
    loop {
        if request.cancel.is_cancelled() {
            return false;
        }
        match sender.try_send(batch) {
            Ok(()) => return true,
            Err(mpsc::TrySendError::Disconnected(_)) => return false,
            Err(mpsc::TrySendError::Full(value)) => {
                batch = value;
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
fn enumerate(request: &Request, sender: &mpsc::SyncSender<Batch>) {
    let mut queue = VecDeque::from([request.location.clone()]);
    let mut entries = Vec::new();
    let mut found = 0;
    let mut scanned = 0;
    let query = request.query.to_lowercase();
    let search = !query.is_empty();
    let limit = if search {
        SEARCH_LIMIT
    } else {
        DIRECTORY_LIMIT
    };
    let mut error = None;
    let mut warning = None;
    'scan: while let Some(location) = queue.pop_front() {
        if request.cancel.is_cancelled() {
            return;
        }
        let directory = gio::File::for_uri(&location);
        let enumerator = match directory.enumerate_children(
            ATTRIBUTES,
            gio::FileQueryInfoFlags::NONE,
            Some(&request.cancel),
        ) {
            Ok(value) => value,
            Err(e) => {
                if request.cancel.is_cancelled() {
                    return;
                }
                if location == request.location {
                    error = Some(e.to_string());
                    break;
                }
                warning = Some(format!("部分目录无法读取：{e}"));
                continue;
            }
        };
        loop {
            if request.cancel.is_cancelled() {
                return;
            }
            let info = match enumerator.next_file(Some(&request.cancel)) {
                Ok(Some(info)) => info,
                Ok(None) => break,
                Err(e) => {
                    if request.cancel.is_cancelled() {
                        return;
                    }
                    error = Some(e.to_string());
                    break 'scan;
                }
            };
            scanned += 1;
            let child = enumerator.child(&info);
            let entry = entry_info(&child, &info);
            if search && entry.is_dir && !entry.is_symlink && (request.show_hidden || !entry.hidden)
            {
                if queue.len() < 4096 {
                    queue.push_back(entry.uri.clone());
                } else {
                    warning = Some("搜索目录数量达到上限，结果可能不完整".into());
                }
            }
            if !search
                || ((request.show_hidden || !entry.hidden)
                    && entry.display_name.to_lowercase().contains(&query))
            {
                entries.push(entry);
                found += 1;
            }
            if entries.len() >= BATCH_SIZE {
                let batch = Batch {
                    tab: request.tab,
                    generation: request.generation,
                    kind: request.kind,
                    entries: std::mem::take(&mut entries),
                    done: false,
                    error: None,
                    warning: None,
                };
                if !publish(request, sender, batch) {
                    return;
                }
            }
            if found >= limit || scanned >= SCAN_LIMIT {
                warning = Some(format!("已达到读取上限（{found} 项），结果可能不完整"));
                break 'scan;
            }
        }
    }
    let _ = publish(
        request,
        sender,
        Batch {
            tab: request.tab,
            generation: request.generation,
            kind: request.kind,
            entries,
            done: true,
            error,
            warning,
        },
    );
}
fn entry_info(file: &gio::File, info: &gio::FileInfo) -> Entry {
    let name = info.name().to_string_lossy().to_string();
    let content_type = if info.file_type() == gio::FileType::Directory {
        "inode/directory".into()
    } else {
        info.attribute_string("standard::fast-content-type")
            .map(|value| value.to_string())
            .unwrap_or_else(|| {
                gio::content_type_guess(Some(info.name()), None::<&[u8]>)
                    .0
                    .to_string()
            })
    };
    let icon_names = gio::content_type_get_icon(&content_type)
        .downcast::<gio::ThemedIcon>()
        .ok()
        .map(|icon| {
            icon.names()
                .into_iter()
                .map(|name| name.to_string())
                .collect()
        })
        .unwrap_or_default();
    Entry {
        uri: file.uri().to_string(),
        path: file.path(),
        display_name: info.display_name().to_string(),
        hidden: info.is_hidden() || name.starts_with('.'),
        name,
        is_dir: info.file_type() == gio::FileType::Directory,
        is_symlink: info.is_symlink(),
        size: info.size().max(0) as u64,
        modified: info
            .has_attribute("time::modified")
            .then(|| info.attribute_uint64("time::modified").min(i64::MAX as u64) as i64),
        content_type,
        icon_names,
    }
}

/// Only explicit user actions enter this queue. Browsing never invokes these.
#[derive(Clone, Debug)]
pub enum FileAction {
    CreateDirectory {
        parent_uri: String,
        name: String,
    },
    /// Source new_folder: base, base 2, base 3…; each attempt is an exclusive
    /// mkdir, so concurrent creators and existing files/links never collide.
    CreateUniqueDirectory {
        parent_uri: String,
        base_name: String,
    },
    Rename {
        uri: String,
        name: String,
    },
    /// Restore a previously recorded exact name, including non-UTF8 bytes.
    /// Both URIs must share the same parent; this never overwrites a target.
    RestoreName {
        uri: String,
        previous_uri: String,
    },
    /// Ordinary files only; destination must be a native local directory.
    /// Directory/link copy is unsupported and rejected before changing files.
    Copy {
        sources: Vec<String>,
        destination: String,
    },
    /// GIO native move only. No copy/delete fallback across filesystems.
    Move {
        sources: Vec<String>,
        destination: String,
    },
    Trash {
        uris: Vec<String>,
    },
    /// Restore real top-level GIO trash entries to their byte-exact local
    /// trash::orig-path. Never infer a destination from a displayed filename.
    RestoreFromTrash {
        uris: Vec<String>,
    },
    /// Source vistas.rs::undo: choose the newest real Trash entry for each
    /// original local path. Equal deletion dates preserve enumeration order.
    UndoTrash {
        originals: Vec<String>,
    },
}

#[derive(Clone, Debug)]
pub struct OperationResult {
    /// Destination URIs, or original URIs for successful trash actions.
    pub completed: Vec<String>,
    /// Some means failure or accurately reported partial completion.
    pub error: Option<String>,
}
pub struct Operation {
    receiver: mpsc::Receiver<OperationResult>,
    finished: bool,
}
impl Operation {
    pub fn poll(&mut self) -> Option<OperationResult> {
        if self.finished {
            return None;
        }
        match self.receiver.try_recv() {
            Ok(result) => {
                self.finished = true;
                Some(result)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.finished = true;
                Some(OperationResult {
                    completed: Vec::new(),
                    error: Some("文件操作后台意外退出".into()),
                })
            }
        }
    }
    pub fn is_finished(&self) -> bool {
        self.finished
    }
}
type ActionJob = (FileAction, mpsc::SyncSender<OperationResult>);
static ACTIONS: OnceLock<mpsc::SyncSender<ActionJob>> = OnceLock::new();

/// Serializes mutations across Finder windows, with four pending requests max.
/// Dropping the receiver does not abandon a file halfway through an operation.
pub fn request_action(action: FileAction) -> Result<Operation, String> {
    let worker = ACTIONS.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel::<ActionJob>(4);
        thread::spawn(move || {
            while let Ok((action, result)) = receiver.recv() {
                let _ = result.send(execute_action(action));
            }
        });
        sender
    });
    let (sender, receiver) = mpsc::sync_channel(1);
    worker
        .try_send((action, sender))
        .map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "文件操作队列已满，请等待当前操作完成".to_owned(),
            mpsc::TrySendError::Disconnected(_) => "文件操作后台不可用".to_owned(),
        })?;
    Ok(Operation {
        receiver,
        finished: false,
    })
}

fn valid_name(name: &str) -> Result<(), String> {
    if name.is_empty() || matches!(name, "." | "..") || name.contains('/') || name.contains('\0') {
        Err("名称必须是非空的单个文件名，不能包含 / 或空字符".into())
    } else {
        Ok(())
    }
}
fn native_move(source: &gio::File, target: &gio::File) -> Result<(), String> {
    source
        .move_(
            target,
            gio::FileCopyFlags::NOFOLLOW_SYMLINKS | gio::FileCopyFlags::NO_FALLBACK_FOR_MOVE,
            None::<&gio::Cancellable>,
            None,
        )
        .map_err(|e| e.to_string())
}

/// gio 0.21's byte-string getter returns GString and assumes UTF-8. GLib's
/// attribute_as_string instead losslessly escapes BYTE_STRING bytes outside
/// printable ASCII (and backslash) as \\xHH: gio/gfileattribute.c,
/// escape_byte_string. Decode that representation without creating invalid str.
fn trash_original_path(info: &gio::FileInfo) -> Result<PathBuf, String> {
    use std::os::unix::ffi::OsStringExt;
    const ATTRIBUTE: &str = "trash::orig-path";
    if info.attribute_type(ATTRIBUTE) != gio::FileAttributeType::ByteString {
        return Err("废纸篓项目缺少有效的原始位置，未恢复".into());
    }
    let escaped = info
        .attribute_as_string(ATTRIBUTE)
        .ok_or("无法读取废纸篓项目的原始位置")?;
    let mut bytes = Vec::with_capacity(escaped.len());
    let mut input = escaped.as_bytes().iter().copied();
    while let Some(byte) = input.next() {
        if byte == b'\\' {
            let hex = |b: u8| (b as char).to_digit(16).map(|n| n as u8);
            if input.next() != Some(b'x') {
                return Err("废纸篓原始位置的字节格式无效".into());
            }
            let high = input.next().and_then(hex);
            let low = input.next().and_then(hex);
            let (Some(high), Some(low)) = (high, low) else {
                return Err("废纸篓原始位置的字节格式无效".into());
            };
            bytes.push(high * 16 + low);
        } else if (32..=126).contains(&byte) {
            bytes.push(byte);
        } else {
            return Err("废纸篓原始位置的字节格式无效".into());
        }
    }
    if bytes.contains(&0) {
        return Err("废纸篓原始位置包含空字符".into());
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));
    if !path.is_absolute() || path.file_name().is_none() {
        return Err("废纸篓项目的原始位置不是有效的本地绝对路径，未恢复".into());
    }
    Ok(path)
}

fn plan_trash_restore(uris: &[String]) -> Result<Vec<(gio::File, gio::File)>, String> {
    if uris.is_empty() {
        return Err("没有选择废纸篓项目".into());
    }
    let root = gio::File::for_uri("trash:///");
    let mut sources = BTreeSet::new();
    let mut entries = Vec::with_capacity(uris.len());
    // Validate every identity before querying any backend or mutating anything.
    for uri in uris {
        if uri.contains('\0') {
            return Err("废纸篓项目地址包含空字符".into());
        }
        let file = gio::File::for_uri(uri);
        if !file.has_uri_scheme("trash") || !file.parent().is_some_and(|parent| parent.equal(&root))
        {
            return Err("只能恢复废纸篓中的顶层项目".into());
        }
        if !sources.insert(file.uri().to_string()) {
            return Err("重复选择了同一个废纸篓项目，未执行恢复".into());
        }
        entries.push(file);
    }
    let mut destinations = BTreeSet::new();
    let mut plan = Vec::with_capacity(entries.len());
    for source in entries {
        let info = source
            .query_info(
                "standard::type,trash::orig-path",
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                None::<&gio::Cancellable>,
            )
            .map_err(|error| format!("无法读取废纸篓项目：{error}"))?;
        let target = gio::File::for_path(trash_original_path(&info)?);
        if !destinations.insert(target.uri().to_string()) {
            return Err("所选废纸篓项目具有相同的原始位置，未执行恢复".into());
        }
        let parent = target.parent().ok_or("原始位置缺少父文件夹")?;
        let parent_info = parent
            .query_info(
                "standard::type",
                gio::FileQueryInfoFlags::NONE,
                None::<&gio::Cancellable>,
            )
            .map_err(|error| format!("原始父文件夹不可用，未恢复：{error}"))?;
        if parent_info.file_type() != gio::FileType::Directory {
            return Err("原始位置的父路径不是文件夹，未恢复".into());
        }
        // NOFOLLOW also catches an existing dangling symlink. The actual GIO
        // move independently enforces no-overwrite against concurrent writes.
        match target.query_info(
            "standard::type",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            None::<&gio::Cancellable>,
        ) {
            Ok(_) => return Err(format!("原始位置已存在，未覆盖：{}", target.uri())),
            Err(error) if error.matches(gio::IOErrorEnum::NotFound) => {}
            Err(error) => return Err(format!("无法检查原始位置：{error}")),
        }
        plan.push((source, target));
    }
    Ok(plan)
}

fn restore_trash_plan(
    plan: Vec<(gio::File, gio::File)>,
    completed: &mut Vec<String>,
) -> Result<(), String> {
    for (source, target) in plan {
        native_move(&source, &target)?;
        completed.push(target.uri().to_string());
    }
    Ok(())
}

fn latest_trash_entries(
    originals: &[PathBuf],
    candidates: impl IntoIterator<Item = (PathBuf, String, i64)>,
) -> Vec<(String, PathBuf)> {
    let wanted: BTreeSet<_> = originals.iter().collect();
    let mut best = HashMap::<PathBuf, (i64, String)>::new();
    for (original, uri, deleted) in candidates {
        if wanted.contains(&original) && best.get(&original).is_none_or(|(time, _)| deleted > *time)
        {
            best.insert(original, (deleted, uri));
        }
    }
    originals
        .iter()
        .filter_map(|original| {
            best.remove(original)
                .map(|(_, uri)| (uri, original.clone()))
        })
        .collect()
}

fn select_undo_trash(originals: &[String]) -> Result<Vec<(String, PathBuf)>, String> {
    let mut paths = Vec::with_capacity(originals.len());
    let mut seen = BTreeSet::new();
    for original in originals {
        if original.contains('\0') {
            return Err("原始位置包含空字符".into());
        }
        let file = gio::File::for_uri(original);
        let path = file
            .path()
            .filter(|path| {
                file.has_uri_scheme("file") && path.is_absolute() && path.file_name().is_some()
            })
            .ok_or("只能撤销具有本地绝对原始路径的移入废纸篓操作")?;
        if !seen.insert(path.clone()) {
            return Err("重复的原始位置，未执行撤销".into());
        }
        paths.push(path);
    }
    if paths.is_empty() {
        return Err("项目已不在废纸篓中".into());
    }
    let trash = gio::File::for_uri("trash:///");
    let entries = trash
        .enumerate_children(
            "standard::name,trash::orig-path,trash::deletion-date",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            None::<&gio::Cancellable>,
        )
        .map_err(|error| format!("无法读取废纸篓：{error}"))?;
    let mut candidates = Vec::new();
    while let Some(info) = entries
        .next_file(None::<&gio::Cancellable>)
        .map_err(|error| format!("无法读取废纸篓：{error}"))?
    {
        let Ok(original) = trash_original_path(&info) else {
            continue;
        };
        if !seen.contains(&original) {
            continue;
        }
        // GVfs stores a local ISO timestamp to second precision. GLib parses
        // it in the local timezone. Missing/invalid dates retain source's zero.
        let deleted =
            if info.attribute_type("trash::deletion-date") == gio::FileAttributeType::String {
                info.deletion_date().map_or(0, |date| date.to_unix().max(0))
            } else {
                0
            };
        candidates.push((
            original,
            trash.child(info.name()).uri().to_string(),
            deleted,
        ));
    }
    let selected = latest_trash_entries(&paths, candidates);
    if selected.is_empty() {
        return Err("项目已不在废纸篓中".into());
    }
    Ok(selected)
}

fn plan_selected_trash_restore(
    selected: &[(String, PathBuf)],
) -> Result<Vec<(gio::File, gio::File)>, String> {
    let uris: Vec<_> = selected.iter().map(|(uri, _)| uri.clone()).collect();
    let plan = plan_trash_restore(&uris)?;
    // An entry may disappear and its Trash URI may be reused between listing
    // and query_info. Recheck each URI against its own original path, not just
    // membership in the requested set; do not move any item on mismatch.
    if plan
        .iter()
        .zip(selected)
        .any(|((source, target), (uri, expected))| {
            source.uri().as_str() != uri || target.path().as_ref() != Some(expected)
        })
    {
        return Err("废纸篓项目的原始位置已变化，未执行撤销".into());
    }
    Ok(plan)
}

fn plan_undo_trash(originals: &[String]) -> Result<Vec<(gio::File, gio::File)>, String> {
    plan_selected_trash_restore(&select_undo_trash(originals)?)
}

fn plan_transfer(
    sources: &[String],
    destination: &str,
    copy: bool,
) -> Result<Vec<(gio::File, gio::File)>, String> {
    if sources.is_empty() {
        return Err("没有选择文件".into());
    }
    let destination = gio::File::for_uri(&normalize_uri(destination));
    let info = destination
        .query_info(
            "standard::type",
            gio::FileQueryInfoFlags::NONE,
            None::<&gio::Cancellable>,
        )
        .map_err(|e| e.to_string())?;
    if info.file_type() != gio::FileType::Directory {
        return Err("目标不是文件夹".into());
    }
    if copy && destination.path().is_none() {
        return Err("当前复制仅支持本地目标文件夹".into());
    }
    let mut names = BTreeSet::new();
    let mut plan = Vec::new();
    for uri in sources {
        let source = gio::File::for_uri(&normalize_uri(uri));
        let info = source
            .query_info(
                "standard::name,standard::type",
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                None::<&gio::Cancellable>,
            )
            .map_err(|e| e.to_string())?;
        if copy && info.file_type() != gio::FileType::Regular {
            return Err("当前仅复制普通文件；文件夹和符号链接复制尚未实现".into());
        }
        if source.equal(&destination) || destination.has_prefix(&source) {
            return Err("不能将文件夹移动或复制到自身内部".into());
        }
        let name = info.name();
        if !names.insert(name.clone()) {
            return Err("所选文件含同名目标，未执行操作".into());
        }
        let target = destination.child(&name);
        // This preflight improves all-or-nothing rejection. The operation below
        // independently enforces no-overwrite against concurrent outside writes.
        if target.query_exists(None::<&gio::Cancellable>) {
            return Err(format!("目标已存在，未覆盖：{}", target.uri()));
        }
        plan.push((source, target));
    }
    Ok(plan)
}
fn safe_copy(source: &gio::File, target: &gio::File) -> Result<(), String> {
    let target_path = target.path().ok_or("当前复制仅支持本地目标文件夹")?;
    let parent = target_path.parent().ok_or("目标缺少父文件夹")?;
    let staging = tempfile::Builder::new()
        .prefix(".wacos-copy-")
        .tempfile_in(parent)
        .map_err(|e| e.to_string())?;
    // OVERWRITE applies exclusively to our private staging file, never to the
    // requested destination. A failed copy drops only that owned partial file.
    source
        .copy(
            &gio::File::for_path(staging.path()),
            gio::FileCopyFlags::OVERWRITE | gio::FileCopyFlags::ALL_METADATA,
            None::<&gio::Cancellable>,
            None,
        )
        .map_err(|e| e.to_string())?;
    staging.as_file().sync_all().map_err(|e| e.to_string())?;
    staging
        .persist_noclobber(&target_path)
        .map_err(|e| e.error.to_string())?;
    Ok(())
}
fn execute_action(action: FileAction) -> OperationResult {
    let mut completed = Vec::new();
    let result: Result<(), String> = (|| {
        match action {
            FileAction::CreateDirectory { parent_uri, name } => {
                valid_name(&name)?;
                let target = gio::File::for_uri(&normalize_uri(&parent_uri)).child(name);
                target
                    .make_directory(None::<&gio::Cancellable>)
                    .map_err(|e| e.to_string())?;
                completed.push(target.uri().to_string());
            }
            FileAction::CreateUniqueDirectory {
                parent_uri,
                base_name,
            } => {
                valid_name(&base_name)?;
                let parent = gio::File::for_uri(&normalize_uri(&parent_uri));
                let mut suffix = 1_u64;
                loop {
                    let name = if suffix == 1 {
                        base_name.clone()
                    } else {
                        format!("{base_name} {suffix}")
                    };
                    let target = parent.child(name);
                    match target.make_directory(None::<&gio::Cancellable>) {
                        Ok(()) => {
                            completed.push(target.uri().to_string());
                            break;
                        }
                        Err(error) if error.matches(gio::IOErrorEnum::Exists) => {
                            suffix = suffix.checked_add(1).ok_or("新文件夹编号已达到上限")?;
                        }
                        Err(error) => return Err(error.to_string()),
                    }
                }
            }
            FileAction::Rename { uri, name } => {
                valid_name(&name)?;
                let source = gio::File::for_uri(&normalize_uri(&uri));
                source
                    .query_info(
                        "standard::type",
                        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                        None::<&gio::Cancellable>,
                    )
                    .map_err(|e| e.to_string())?;
                let parent = source.parent().ok_or("不能重命名文件系统根目录")?;
                let target = parent.child(name);
                if !source.equal(&target) {
                    native_move(&source, &target)?;
                }
                completed.push(target.uri().to_string());
            }
            FileAction::RestoreName { uri, previous_uri } => {
                let source = gio::File::for_uri(&normalize_uri(&uri));
                let target = gio::File::for_uri(&normalize_uri(&previous_uri));
                let parent = source.parent().ok_or("不能恢复文件系统根目录的名称")?;
                if !target.parent().is_some_and(|other| parent.equal(&other)) {
                    return Err("撤销重命名不能更改文件所在目录".into());
                }
                source
                    .query_info(
                        "standard::type",
                        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                        None::<&gio::Cancellable>,
                    )
                    .map_err(|error| error.to_string())?;
                if !source.equal(&target) {
                    native_move(&source, &target)?;
                }
                completed.push(target.uri().to_string());
            }
            FileAction::Copy {
                sources,
                destination,
            } => {
                let plan = plan_transfer(&sources, &destination, true)?;
                for (source, target) in plan {
                    safe_copy(&source, &target)?;
                    completed.push(target.uri().to_string());
                }
            }
            FileAction::Move {
                sources,
                destination,
            } => {
                let plan = plan_transfer(&sources, &destination, false)?;
                for (source, target) in plan {
                    native_move(&source, &target)?;
                    completed.push(target.uri().to_string());
                }
            }
            FileAction::Trash { uris } => {
                if uris.is_empty() {
                    return Err("没有选择文件".into());
                }
                // Real GIO trash support only, never a permanent-delete fallback.
                for uri in uris {
                    let file = gio::File::for_uri(&normalize_uri(&uri));
                    file.trash(None::<&gio::Cancellable>)
                        .map_err(|e| e.to_string())?;
                    completed.push(file.uri().to_string());
                }
            }
            FileAction::RestoreFromTrash { uris } => {
                let plan = plan_trash_restore(&uris)?;
                restore_trash_plan(plan, &mut completed)?;
            }
            FileAction::UndoTrash { originals } => {
                let plan = plan_undo_trash(&originals)?;
                restore_trash_plan(plan, &mut completed)?;
            }
        }
        Ok(())
    })();
    let error = result.err().map(|error| {
        if completed.is_empty() {
            error
        } else {
            format!("已完成 {} 项；其余操作失败：{error}", completed.len())
        }
    });
    OperationResult { completed, error }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_original_path_preserves_every_filename_byte() {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let bytes: Vec<u8> = b"/original/".iter().copied().chain(1..=255).collect();
        let value = CString::new(bytes.clone()).unwrap();
        let info = gio::FileInfo::new();
        info.set_attribute("trash::orig-path", value.as_c_str());
        assert_eq!(
            trash_original_path(&info).unwrap().as_os_str().as_bytes(),
            bytes
        );
        for bytes in [b"relative".as_slice(), b"/", b""] {
            info.set_attribute("trash::orig-path", CString::new(bytes).unwrap().as_c_str());
            assert!(trash_original_path(&info).is_err());
        }
        let info = gio::FileInfo::new();
        assert!(trash_original_path(&info).is_err());
        info.set_attribute_string("trash::orig-path", "/not-a-byte-string");
        assert!(trash_original_path(&info).is_err());
    }

    #[test]
    fn trash_restore_rejects_invalid_identities_before_backend_access() {
        for uris in [
            vec![],
            vec!["file:///tmp/not-trash".into()],
            vec!["trash:///".into()],
            vec!["trash:///parent/child".into()],
            vec!["trash:///one\0two".into()],
            vec!["trash:///same".into(), "trash:///same".into()],
        ] {
            let result = execute_action(FileAction::RestoreFromTrash { uris });
            assert!(result.completed.is_empty());
            assert!(result.error.is_some());
        }
    }

    #[test]
    fn trash_undo_newest_date_and_equal_date_keep_enumeration_order() {
        let original = PathBuf::from("/fixture/Exact");
        let candidates = vec![
            (original.clone(), "trash:///name.99".into(), 0),
            (original.clone(), "trash:///name.2".into(), 20),
            (original.clone(), "trash:///name".into(), 20),
            (original.clone(), "trash:///name.999".into(), 10),
            (
                PathBuf::from("/fixture/exact"),
                "trash:///wrong-case".into(),
                30,
            ),
        ];
        assert_eq!(
            latest_trash_entries(std::slice::from_ref(&original), candidates.clone()),
            [("trash:///name.2".into(), original.clone())]
        );
        let mut reversed = candidates;
        reversed.reverse();
        assert_eq!(
            latest_trash_entries(std::slice::from_ref(&original), reversed),
            [("trash:///name".into(), original.clone())]
        );
        assert_eq!(
            latest_trash_entries(
                std::slice::from_ref(&original),
                [
                    (original.clone(), "trash:///missing-date-first".into(), 0),
                    (original.clone(), "trash:///missing-date-second".into(), 0),
                ]
            ),
            [("trash:///missing-date-first".into(), original)]
        );
    }

    #[test]
    fn trash_undo_invalid_originals_do_not_query_the_backend() {
        for originals in [
            vec![],
            vec!["trash:///one".into()],
            vec!["file:///".into()],
            vec!["file:///one\0two".into()],
            vec!["file:///same".into(), "file:///same".into()],
        ] {
            let result = execute_action(FileAction::UndoTrash { originals });
            assert!(result.completed.is_empty());
            assert!(result.error.is_some());
        }
    }

    /// This test is run only by tests/finder_trash_restore.py inside bwrap.
    /// Changing HOME alone would still expose mounted-volume Trash to GVfs.
    #[test]
    #[ignore = "requires the private filesystem and D-Bus fixture"]
    fn private_gio_trash_restore() {
        use std::{
            ffi::OsString,
            os::unix::{
                ffi::OsStringExt,
                fs::{symlink, MetadataExt},
            },
        };
        assert_eq!(
            std::env::var("WACOS_TRASH_TEST_ROOT").as_deref(),
            Ok("/fixture")
        );
        assert_eq!(std::env::var("HOME").as_deref(), Ok("/fixture/home"));
        assert_eq!(
            std::env::var("XDG_DATA_HOME").as_deref(),
            Ok("/fixture/data")
        );
        assert_eq!(std::env::var("GIO_USE_VFS").as_deref(), Ok("gvfs"));
        assert!(
            !Path::new(env!("CARGO_MANIFEST_DIR")).exists(),
            "host repository must not be mounted"
        );
        let directory = Path::new("/fixture/originals");
        std::fs::create_dir_all(directory).unwrap();
        let trash = gio::File::for_uri("trash:///");
        let list = || {
            let enumerator = trash
                .enumerate_children(
                    "standard::name,standard::type,trash::orig-path",
                    gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                    None::<&gio::Cancellable>,
                )
                .unwrap();
            let mut result = Vec::new();
            while let Some(info) = enumerator.next_file(None::<&gio::Cancellable>).unwrap() {
                assert_eq!(
                    info.attribute_type("trash::orig-path"),
                    gio::FileAttributeType::ByteString
                );
                result.push((
                    trash.child(info.name()).uri().to_string(),
                    trash_original_path(&info).unwrap(),
                ));
            }
            result
        };
        assert!(
            list().is_empty(),
            "fixture must start with an empty isolated Trash"
        );
        let put = |path: &Path| {
            let before: BTreeSet<_> = list().into_iter().map(|(uri, _)| uri).collect();
            gio::File::for_path(path)
                .trash(None::<&gio::Cancellable>)
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                let matches: Vec<_> = list()
                    .into_iter()
                    .filter(|(uri, original)| !before.contains(uri) && original == path)
                    .collect();
                if !matches.is_empty() {
                    assert_eq!(matches.len(), 1);
                    return matches[0].0.clone();
                }
                assert!(Instant::now() < deadline, "new GIO Trash identity missing");
                thread::sleep(Duration::from_millis(10));
            }
        };
        let restore = |uris| action(FileAction::RestoreFromTrash { uris });
        let mut checks = Vec::<String>::new();

        let regular = directory.join("中文 空格%$\\.txt");
        let raw = directory.join(OsString::from_vec(b"raw-\xff-\xfe".to_vec()));
        let folder = directory.join("folder");
        let link = directory.join("link");
        let dangling = directory.join("dangling");
        std::fs::write(&regular, b"original regular payload").unwrap();
        std::fs::write(&raw, b"non-UTF8 filename payload").unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("child"), b"nested payload").unwrap();
        symlink("中文 空格%$\\.txt", &link).unwrap();
        symlink("absent-target", &dangling).unwrap();
        let paths = [&regular, &raw, &folder, &link, &dangling];
        let inodes: Vec<_> = paths
            .iter()
            .map(|path| std::fs::symlink_metadata(path).unwrap().ino())
            .collect();
        let uris: Vec<_> = paths.iter().map(|path| put(path)).collect();
        let restored = restore(uris.clone());
        assert!(restored.error.is_none(), "{restored:?}");
        assert_eq!(
            restored.completed,
            paths.iter().map(uri_for_path).collect::<Vec<_>>()
        );
        for (path, inode) in paths.iter().zip(inodes) {
            assert_eq!(std::fs::symlink_metadata(path).unwrap().ino(), inode);
        }
        assert_eq!(
            std::fs::read(&regular).unwrap(),
            b"original regular payload"
        );
        assert_eq!(std::fs::read(&raw).unwrap(), b"non-UTF8 filename payload");
        assert_eq!(
            std::fs::read(folder.join("child")).unwrap(),
            b"nested payload"
        );
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            Path::new("中文 空格%$\\.txt")
        );
        assert_eq!(
            std::fs::read_link(&dangling).unwrap(),
            Path::new("absent-target")
        );
        assert!(list().is_empty());
        checks.extend(
            [
                "regular_unicode_bytes",
                "non_utf8_bytes",
                "directory_tree",
                "symlink",
                "dangling_symlink",
                "native_inode_and_trash_removal",
            ]
            .map(str::to_owned),
        );

        let conflict = directory.join("conflict");
        std::fs::write(&conflict, b"trashed-original").unwrap();
        let conflict_uri = put(&conflict);
        std::fs::write(&conflict, b"keep-existing").unwrap();
        let result = restore(vec![conflict_uri.clone()]);
        assert!(result.error.unwrap().contains("原始位置已存在，未覆盖"));
        assert!(result.completed.is_empty());
        assert_eq!(std::fs::read(&conflict).unwrap(), b"keep-existing");
        let (bytes, _) = gio::File::for_uri(&conflict_uri)
            .load_contents(None::<&gio::Cancellable>)
            .unwrap();
        assert_eq!(&*bytes, b"trashed-original");
        checks.push("existing_target_preserves_both".into());
        std::fs::remove_file(&conflict).unwrap();
        symlink("missing", &conflict).unwrap();
        assert!(restore(vec![conflict_uri.clone()])
            .error
            .unwrap()
            .contains("未覆盖"));
        assert_eq!(std::fs::read_link(&conflict).unwrap(), Path::new("missing"));
        checks.push("dangling_target_conflict".into());
        std::fs::remove_file(&conflict).unwrap();
        assert!(restore(vec![conflict_uri.clone(), conflict_uri.clone()])
            .error
            .unwrap()
            .contains("重复"));
        assert!(!conflict.exists());
        checks.push("duplicate_selection_preflight".into());

        let same = directory.join("same-original");
        std::fs::write(&same, b"version1").unwrap();
        let first = put(&same);
        std::fs::write(&same, b"version2").unwrap();
        let second = put(&same);
        assert_ne!(first, second);
        assert!(restore(vec![first.clone(), second.clone()])
            .error
            .unwrap()
            .contains("相同的原始位置"));
        assert!(!same.exists());
        assert!(list().iter().any(|(uri, _)| uri == &first));
        assert!(list().iter().any(|(uri, _)| uri == &second));
        checks.push("duplicate_destination_preflight".into());

        let parent = directory.join("removed-parent");
        std::fs::create_dir(&parent).unwrap();
        let missing = parent.join("entry");
        std::fs::write(&missing, b"retain-trash").unwrap();
        let missing_uri = put(&missing);
        std::fs::remove_dir(&parent).unwrap();
        assert!(restore(vec![missing_uri.clone()])
            .error
            .unwrap()
            .contains("原始父文件夹不可用"));
        assert!(!parent.exists());
        assert!(list().iter().any(|(uri, _)| uri == &missing_uri));
        checks.push("missing_parent_no_creation".into());

        // Predictable later failure must not restore an earlier valid entry.
        assert!(restore(vec![conflict_uri.clone(), missing_uri])
            .error
            .is_some());
        assert!(!conflict.exists());
        checks.push("all_preflight_before_mutation".into());

        // Simulate a concurrent destination creation after successful preflight.
        let race = directory.join("late-conflict");
        std::fs::write(&race, b"race-original").unwrap();
        let race_uri = put(&race);
        let plan = plan_trash_restore(&[conflict_uri, race_uri.clone()]).unwrap();
        std::fs::write(&race, b"created-after-preflight").unwrap();
        let mut completed = Vec::new();
        assert!(restore_trash_plan(plan, &mut completed).is_err());
        assert_eq!(completed, vec![uri_for_path(&conflict)]);
        assert_eq!(std::fs::read(&conflict).unwrap(), b"trashed-original");
        assert_eq!(std::fs::read(&race).unwrap(), b"created-after-preflight");
        let (bytes, _) = gio::File::for_uri(&race_uri)
            .load_contents(None::<&gio::Cancellable>)
            .unwrap();
        assert_eq!(&*bytes, b"race-original");
        checks.push("late_conflict_partial_completion".into());

        // The source Undo algorithm chooses the greatest deletion date, not
        // the first entry returned and not a guessed filename suffix.
        thread::sleep(Duration::from_millis(1100));
        std::fs::write(&same, b"newest-version3").unwrap();
        let newest = put(&same);
        let undone = action(FileAction::UndoTrash {
            originals: vec![uri_for_path(&same)],
        });
        assert!(undone.error.is_none(), "{undone:?}");
        assert_eq!(undone.completed, vec![uri_for_path(&same)]);
        assert_eq!(std::fs::read(&same).unwrap(), b"newest-version3");
        let remaining = list();
        assert!(remaining.iter().any(|(uri, _)| uri == &first));
        assert!(remaining.iter().any(|(uri, _)| uri == &second));
        assert!(!remaining.iter().any(|(uri, _)| uri == &newest));
        checks.push("undo_latest_version".into());

        let regular_again = put(&regular);
        let expired = uri_for_path(directory.join("expired-not-in-trash"));
        let undone = action(FileAction::UndoTrash {
            originals: vec![expired.clone(), uri_for_path(&regular)],
        });
        assert!(undone.error.is_none(), "{undone:?}");
        assert_eq!(undone.completed, vec![uri_for_path(&regular)]);
        assert_eq!(
            std::fs::read(&regular).unwrap(),
            b"original regular payload"
        );
        assert!(!list().iter().any(|(uri, _)| uri == &regular_again));
        checks.push("undo_partial_expired".into());
        let undone = action(FileAction::UndoTrash {
            originals: vec![expired, uri_for_path(&regular)],
        });
        assert!(undone.completed.is_empty());
        assert_eq!(undone.error.as_deref(), Some("项目已不在废纸篓中"));
        checks.push("undo_all_expired".into());

        let undone = action(FileAction::UndoTrash {
            originals: vec![uri_for_path(&race)],
        });
        assert!(undone.completed.is_empty());
        assert!(undone.error.unwrap().contains("原始位置已存在，未覆盖"));
        assert_eq!(std::fs::read(&race).unwrap(), b"created-after-preflight");
        let (bytes, _) = gio::File::for_uri(&race_uri)
            .load_contents(None::<&gio::Cancellable>)
            .unwrap();
        assert_eq!(&*bytes, b"race-original");
        checks.push("undo_collision_preserves_both".into());

        let exact_paths = [
            directory.join("Case"),
            directory.join("case"),
            directory.join(OsString::from_vec(b"byte-\xfe".to_vec())),
            directory.join(OsString::from_vec(b"byte-\xff".to_vec())),
        ];
        let mut exact_trash = Vec::new();
        for (index, path) in exact_paths.iter().enumerate() {
            std::fs::write(path, [index as u8]).unwrap();
            exact_trash.push(put(path));
        }
        let originals = [0, 2]
            .map(|index| uri_for_path(&exact_paths[index]))
            .to_vec();
        let undone = action(FileAction::UndoTrash {
            originals: originals.clone(),
        });
        assert!(undone.error.is_none(), "{undone:?}");
        assert_eq!(undone.completed, originals);
        for index in [0, 2] {
            assert_eq!(std::fs::read(&exact_paths[index]).unwrap(), [index as u8]);
            assert!(!list().iter().any(|(uri, _)| uri == &exact_trash[index]));
        }
        for index in [1, 3] {
            assert!(!exact_paths[index].exists());
            assert!(list().iter().any(|(uri, _)| uri == &exact_trash[index]));
        }
        checks.push("undo_exact_case_and_non_utf8_originals".into());

        let expected_parent = directory.join("identity-expected");
        let other_parent = directory.join("identity-unrelated");
        std::fs::create_dir(&expected_parent).unwrap();
        std::fs::create_dir(&other_parent).unwrap();
        let expected = expected_parent.join("identity-reused.txt");
        let unrelated = other_parent.join("identity-reused.txt");
        std::fs::write(&expected, b"expected original").unwrap();
        let selected_uri = put(&expected);
        let selected = select_undo_trash(&[uri_for_path(&expected)]).unwrap();
        assert_eq!(selected, vec![(selected_uri.clone(), expected.clone())]);
        // Legitimately remove the selected entry, then let GVfs allocate that
        // exact URI to a same-basename object from a different original path.
        assert!(restore(vec![selected_uri.clone()]).error.is_none());
        std::fs::write(&unrelated, b"unrelated payload must remain in Trash").unwrap();
        let reused_uri = put(&unrelated);
        assert_eq!(
            reused_uri, selected_uri,
            "fixture must actually reuse the same Trash URI"
        );
        let error = plan_selected_trash_restore(&selected).unwrap_err();
        assert!(error.contains("原始位置已变化"), "{error}");
        assert!(!unrelated.exists());
        assert_eq!(std::fs::read(&expected).unwrap(), b"expected original");
        let (bytes, _) = gio::File::for_uri(&reused_uri)
            .load_contents(None::<&gio::Cancellable>)
            .unwrap();
        assert_eq!(&*bytes, b"unrelated payload must remain in Trash");
        checks.push("undo_reused_uri_original_path_guard".into());

        let evidence = serde_json::json!({
            "passed": true, "checks": checks,
            "attribute_type": "G_FILE_ATTRIBUTE_TYPE_BYTE_STRING",
            "isolated_root": "/fixture", "initial_empty_trash": true,
            "restored_uris": restored.completed,
            "partial_completed": completed,
        });
        std::fs::write(
            "/fixture/cases.json",
            serde_json::to_vec_pretty(&evidence).unwrap(),
        )
        .unwrap();
    }

    fn entry(name: &str, dir: bool, size: u64) -> Entry {
        Entry {
            uri: format!("file:///fixture/{name}"),
            path: None,
            name: name.into(),
            display_name: name.into(),
            is_dir: dir,
            is_symlink: false,
            size,
            modified: Some(123),
            content_type: if dir { "inode/directory" } else { "text/plain" }.into(),
            icon_names: Vec::new(),
            hidden: name.starts_with('.'),
        }
    }
    fn pure(entries: Vec<Entry>) -> Browser {
        let mut tab = Tab::new(1, "file:///fixture".into());
        tab.all = entries;
        tab.filter_sort();
        Browser {
            tabs: vec![tab],
            current: 0,
            serial: 1,
            worker: Worker::new(),
            watcher: Watcher::new(),
            watch_due: None,
        }
    }
    fn wait(browser: &mut Browser) {
        let deadline = Instant::now() + Duration::from_secs(6);
        while browser.is_busy() {
            browser.poll();
            assert!(Instant::now() < deadline, "Finder read timed out");
            thread::sleep(Duration::from_millis(5));
        }
        browser.poll();
    }
    fn action(action: FileAction) -> OperationResult {
        let mut operation = request_action(action).unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(result) = operation.poll() {
                return result;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn logical_sort_and_source_directory_rules() {
        let mut entries = vec![
            entry("file10", false, 10),
            entry("folder", true, 99),
            entry("file2", false, 10),
        ];
        sort_entries(&mut entries, SortKey::Name, true);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["folder", "file2", "file10"]
        );
        sort_entries(&mut entries, SortKey::Name, false);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["folder", "file10", "file2"]
        );
        sort_entries(&mut entries, SortKey::Size, false);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["file10", "file2", "folder"]
        );
    }
    #[test]
    fn history_branches_and_boundary_buttons() {
        let mut history = History::new("a".into());
        history.push("b".into());
        history.push("c".into());
        assert_eq!(history.step(false).as_deref(), Some("b"));
        history.push("d".into());
        assert!(!history.can_forward());
        assert_eq!(history.step(false).as_deref(), Some("b"));
        assert_eq!(history.step(false).as_deref(), Some("a"));
        assert!(!history.can_back());
    }
    #[test]
    fn selection_shift_uses_selected_anchor_and_preserves_uris_when_sorted() {
        let mut browser = pure(
            (0..6)
                .map(|i| entry(&format!("file{i}"), false, i))
                .collect(),
        );
        browser.select(1, SelectionMode::Replace);
        browser.select(3, SelectionMode::Extend);
        assert_eq!(browser.current().selection.len(), 3);
        browser.select(1, SelectionMode::Toggle);
        browser.select(5, SelectionMode::Extend);
        assert_eq!(
            browser
                .current()
                .selected_entries()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["file2", "file3", "file4", "file5"]
        );
        let selected = browser.current().selection.clone();
        browser.set_sort(SortKey::Name, false);
        assert_eq!(selected, browser.current().selection);
        browser.clear_selection();
        browser.set_view(ViewMode::Gallery);
        assert_eq!(
            browser.current().focus.as_deref(),
            Some("file:///fixture/file5")
        );
    }
    #[test]
    fn gio_metadata_hidden_symlink_and_missing_uri_errors_are_real() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("folder")).unwrap();
        std::fs::write(temp.path().join("file2.txt"), b"hello").unwrap();
        std::fs::write(temp.path().join(".hidden"), b"hidden").unwrap();
        std::os::unix::fs::symlink(temp.path().join("folder"), temp.path().join("link")).unwrap();
        let mut browser = Browser::new(uri_for_path(temp.path()));
        wait(&mut browser);
        assert!(browser.current().error.is_none());
        assert_eq!(browser.current().entries.len(), 3);
        let file = browser
            .current()
            .entries
            .iter()
            .find(|e| e.name == "file2.txt")
            .unwrap();
        assert_eq!(file.size, 5);
        assert!(file.modified.is_some());
        assert_eq!(
            file.path.as_deref(),
            Some(temp.path().join("file2.txt").as_path())
        );
        assert!(!file.icon_names.is_empty());
        let link = browser
            .current()
            .entries
            .iter()
            .find(|e| e.name == "link")
            .unwrap();
        assert!(link.is_dir && link.is_symlink);
        browser.set_show_hidden(true);
        wait(&mut browser);
        assert_eq!(browser.current().entries.len(), 4);
        browser.navigate(&uri_for_path(temp.path().join("missing")));
        wait(&mut browser);
        assert!(browser.current().error.is_some());
        assert!(browser.current().entries.is_empty());
        browser.navigate("wacos-invalid-scheme:///no-service");
        wait(&mut browser);
        assert!(browser.current().error.is_some());
    }
    #[test]
    fn tabs_and_recursive_search_restore_location_without_symlink_loops() {
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("child");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("Needle 2.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(temp.path(), child.join("loop")).unwrap();
        let root = uri_for_path(temp.path());
        let mut browser = Browser::new(root.clone());
        wait(&mut browser);
        browser.set_view(ViewMode::List);
        browser.set_scroll(42.0);
        browser.select(0, SelectionMode::Replace);
        browser.new_tab(&uri_for_path(&child));
        wait(&mut browser);
        assert_eq!(browser.active_tab(), 1);
        browser.activate_tab(0);
        assert_eq!(browser.current().view, ViewMode::List);
        assert_eq!(browser.current().scroll, 42.0);
        assert_eq!(browser.current().selection.len(), 1);
        browser.set_query("needle");
        wait(&mut browser);
        assert_eq!(browser.current().entries.len(), 1);
        assert_eq!(browser.current().entries[0].name, "Needle 2.txt");
        assert_eq!(browser.current().location, root);
        browser.set_query("");
        wait(&mut browser);
        assert_eq!(browser.current().entries[0].name, "child");
        assert!(browser.close_tab(1));
        assert!(!browser.close_tab(0));
    }
    #[test]
    fn stale_batches_do_not_overwrite_new_navigation_or_reload_selection() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        for n in 0..850 {
            std::fs::write(a.join(format!("old{n}")), b"").unwrap();
        }
        std::fs::write(b.join("new"), b"x").unwrap();
        let mut browser = Browser::new(uri_for_path(&a));
        thread::sleep(Duration::from_millis(25));
        browser.navigate(&uri_for_path(&b));
        wait(&mut browser);
        assert_eq!(browser.current().entries.len(), 1);
        assert_eq!(browser.current().entries[0].name, "new");
        browser.select(0, SelectionMode::Replace);
        let selection = browser.current().selection.clone();
        browser.reload();
        assert_eq!(
            browser.current().entries[0].name,
            "new",
            "refresh must not flash an empty grid"
        );
        wait(&mut browser);
        assert_eq!(browser.current().selection, selection);
    }
    #[test]
    fn columns_single_selection_prefetches_without_navigating() {
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("child");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("inside"), b"x").unwrap();
        let root = uri_for_path(temp.path());
        let mut browser = Browser::new(root.clone());
        wait(&mut browser);
        browser.set_view(ViewMode::Columns);
        browser.select(0, SelectionMode::Replace);
        wait(&mut browser);
        assert_eq!(browser.current().location, root);
        assert_eq!(
            browser.current().child.as_ref().unwrap().entries[0].name,
            "inside"
        );
        assert!(browser.select_column(1, 0, SelectionMode::Replace));
        assert_eq!(browser.current().location, uri_for_path(&child));
        assert_eq!(browser.current().columns.len(), 1);
        assert_eq!(
            browser.current().selected_entries().next().unwrap().name,
            "inside"
        );
        assert!(browser.activate_column(0));
        wait(&mut browser);
        assert_eq!(browser.current().location, root);
        assert!(browser.navigate_column(0, 0));
        wait(&mut browser);
        assert_eq!(browser.current().columns.len(), 1);
    }
    #[test]
    fn recursive_search_is_bounded_and_reports_truncation() {
        let temp = tempfile::tempdir().unwrap();
        for n in 0..SEARCH_LIMIT + 4 {
            std::fs::write(temp.path().join(format!("match{n}")), b"").unwrap();
        }
        let mut browser = Browser::new(uri_for_path(temp.path()));
        browser.set_query("match");
        wait(&mut browser);
        assert_eq!(browser.current().entries.len(), SEARCH_LIMIT);
        assert!(browser.current().warning.as_ref().unwrap().contains("上限"));
        assert!(browser.current().error.is_none());
    }
    #[test]
    fn directory_monitor_wakes_and_refreshes_without_manual_reload() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("keep"), b"x").unwrap();
        let mut browser = Browser::new(uri_for_path(temp.path()));
        let wakes = Arc::new(AtomicUsize::new(0));
        let signal = wakes.clone();
        browser.set_waker(move || {
            signal.fetch_add(1, AtomicOrdering::Relaxed);
        });
        let until = |browser: &mut Browser, predicate: &dyn Fn(&Tab) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(6);
            loop {
                browser.poll();
                if predicate(browser.current()) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "watch: {:?}",
                    browser.current().watch_error
                );
                thread::sleep(Duration::from_millis(10));
            }
        };
        until(&mut browser, &|tab| tab.monitoring && !tab.loading);
        browser.select(0, SelectionMode::Replace);
        let keep = browser.current().selection.clone();
        std::fs::write(temp.path().join("new"), b"new").unwrap();
        until(&mut browser, &|tab| {
            !tab.loading && tab.entries.iter().any(|e| e.name == "new")
        });
        assert_eq!(browser.current().selection, keep);
        std::fs::rename(temp.path().join("new"), temp.path().join("renamed")).unwrap();
        until(&mut browser, &|tab| {
            !tab.loading
                && tab.entries.iter().any(|e| e.name == "renamed")
                && !tab.entries.iter().any(|e| e.name == "new")
        });
        std::fs::remove_file(temp.path().join("renamed")).unwrap();
        until(&mut browser, &|tab| !tab.loading && tab.entries.len() == 1);
        assert!(wakes.load(AtomicOrdering::Relaxed) >= 3);
        browser.set_query("keep");
        assert!(!browser.current().monitoring);
        wait(&mut browser);
        assert_eq!(browser.current().entries.len(), 1);
    }
    #[test]
    fn unique_new_folder_is_atomic_across_files_links_and_concurrent_creators() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let base = "新建 文件夹";
        std::fs::write(temp.path().join(base), b"existing file").unwrap();
        std::fs::create_dir(temp.path().join(format!("{base} 2"))).unwrap();
        symlink("missing-target", temp.path().join(format!("{base} 3"))).unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(12));
        let jobs: Vec<_> = (0..12)
            .map(|_| {
                let parent_uri = uri_for_path(temp.path());
                let barrier = barrier.clone();
                thread::spawn(move || {
                    barrier.wait();
                    // Deliberately bypass the serialized action queue here so
                    // mkdir itself must resolve actual concurrent collisions.
                    execute_action(FileAction::CreateUniqueDirectory {
                        parent_uri,
                        base_name: base.into(),
                    })
                })
            })
            .collect();
        let mut created = BTreeSet::new();
        for job in jobs {
            let result = job.join().unwrap();
            assert!(result.error.is_none(), "{:?}", result.error);
            assert_eq!(result.completed.len(), 1);
            assert!(created.insert(result.completed[0].clone()));
        }
        for suffix in 4..=15 {
            assert!(temp.path().join(format!("{base} {suffix}")).is_dir());
        }
        assert_eq!(
            std::fs::read(temp.path().join(base)).unwrap(),
            b"existing file"
        );
        assert!(
            std::fs::symlink_metadata(temp.path().join(format!("{base} 3")))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let queued = action(FileAction::CreateUniqueDirectory {
            parent_uri: uri_for_path(temp.path()),
            base_name: base.into(),
        });
        assert_eq!(
            queued.completed,
            vec![uri_for_path(temp.path().join(format!("{base} 16")))]
        );
        assert!(queued.error.is_none());
        for (parent_uri, base_name) in [
            (
                uri_for_path(temp.path().join("absent")),
                "folder".to_owned(),
            ),
            (uri_for_path(temp.path()), "bad/name".to_owned()),
            (uri_for_path(temp.path()), "x".repeat(300)),
        ] {
            let failed = action(FileAction::CreateUniqueDirectory {
                parent_uri,
                base_name,
            });
            assert!(failed.completed.is_empty());
            assert!(failed.error.is_some());
        }
        assert!(!temp.path().join("absent").exists());
    }
    #[test]
    fn explicit_file_actions_publish_safely_and_never_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let root = uri_for_path(temp.path());
        assert!(action(FileAction::CreateDirectory {
            parent_uri: root.clone(),
            name: "copies".into()
        })
        .error
        .is_none());
        assert!(action(FileAction::CreateDirectory {
            parent_uri: root.clone(),
            name: "../escape".into()
        })
        .error
        .is_some());
        let source = temp.path().join("source");
        std::fs::write(&source, b"payload").unwrap();
        let copied = action(FileAction::Copy {
            sources: vec![uri_for_path(&source)],
            destination: uri_for_path(temp.path().join("copies")),
        });
        assert!(copied.error.is_none(), "{copied:?}");
        assert_eq!(copied.completed.len(), 1);
        assert_eq!(
            std::fs::read(temp.path().join("copies/source")).unwrap(),
            b"payload"
        );
        let duplicate = action(FileAction::Copy {
            sources: vec![uri_for_path(&source)],
            destination: uri_for_path(temp.path().join("copies")),
        });
        assert!(duplicate.error.is_some());
        assert!(duplicate.completed.is_empty());
        assert_eq!(
            std::fs::read(temp.path().join("copies/source")).unwrap(),
            b"payload"
        );
        let duplicate = action(FileAction::Move {
            sources: vec![uri_for_path(&source)],
            destination: uri_for_path(temp.path().join("copies")),
        });
        assert!(duplicate.error.is_some());
        assert!(source.exists());
        assert!(action(FileAction::Rename {
            uri: uri_for_path(&source),
            name: "renamed".into()
        })
        .error
        .is_none());
        std::fs::write(&source, b"keep").unwrap();
        let failure = action(FileAction::Rename {
            uri: uri_for_path(temp.path().join("renamed")),
            name: "source".into(),
        });
        assert!(failure.error.is_some());
        assert_eq!(std::fs::read(&source).unwrap(), b"keep");
        let failure = action(FileAction::Copy {
            sources: vec![uri_for_path(temp.path().join("copies"))],
            destination: root.clone(),
        });
        assert!(failure.error.unwrap().contains("文件夹"));
        assert!(action(FileAction::Move {
            sources: vec![uri_for_path(temp.path().join("renamed"))],
            destination: uri_for_path(temp.path().join("copies"))
        })
        .error
        .is_none());
        assert!(!temp.path().join("renamed").exists());
        assert!(temp.path().join("copies/renamed").exists());
        assert!(!std::fs::read_dir(temp.path().join("copies"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".wacos-copy-")));
        let absent = action(FileAction::Rename {
            uri: uri_for_path(temp.path().join("absent")),
            name: "absent".into(),
        });
        assert!(absent.error.is_some());
        assert!(absent.completed.is_empty());
        let unavailable_trash = action(FileAction::Trash {
            uris: vec!["wacos-invalid-scheme:///no-service".into()],
        });
        assert!(unavailable_trash.error.is_some());
        assert!(unavailable_trash.completed.is_empty());
    }
}
