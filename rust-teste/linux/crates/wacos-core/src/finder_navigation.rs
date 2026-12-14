//! Async Go to Folder metadata, from apps/finder/src/painel.rs:285–435.
//!
//! Suggestions preserve enumeration order and exact URI identity, while the
//! source's prefix comparison is case-insensitive. Linux paths/environment
//! replace Windows slash conversion; expansion never invokes a shell.
use gio::prelude::*;
use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread,
};

const SUGGESTION_LIMIT: usize = 6;
const ATTRIBUTES: &str = "standard::name,standard::type,standard::is-hidden";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathSuggestion {
    pub uri: String,
    /// Full path, as in the source suggestion rows; may be a remote URI.
    pub label: String,
    /// Text to insert for Tab completion, including the trailing slash.
    pub completion: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationTarget {
    pub directory_uri: String,
    /// A file target navigates to its parent and selects this exact URI.
    pub select_uri: Option<String>,
}

pub struct PathNavigator {
    current_uri: String,
    text: String,
    suggestions: Vec<PathSuggestion>,
    busy: bool,
    error: Option<String>,
    accepted: Option<NavigationTarget>,
    generation: u64,
    worker: Worker,
}
impl PathNavigator {
    /// Opening a fresh source GoTo sheet always starts with empty text.
    pub fn new(current_uri: impl Into<String>) -> Self {
        Self::with_environment(current_uri.into(), Environment::snapshot())
    }
    fn with_environment(current_uri: String, environment: Environment) -> Self {
        Self {
            current_uri: crate::finder_model::normalize_uri(&current_uri),
            text: String::new(),
            suggestions: Vec::new(),
            busy: false,
            error: None,
            accepted: None,
            generation: 0,
            worker: Worker::new(environment),
        }
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn suggestions(&self) -> &[PathSuggestion] {
        &self.suggestions
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn set_waker(&mut self, callback: impl Fn() + Send + Sync + 'static) {
        *self.worker.wake.lock().unwrap() = Some(Arc::new(callback));
    }
    /// Immediately invalidates old suggestions/results before scheduling I/O.
    pub fn set_text(&mut self, text: &str) {
        if self.text == text {
            return;
        }
        self.text = text.to_owned();
        self.suggestions.clear();
        self.invalidate();
        if !text.is_empty() {
            self.submit(RequestKind::Suggest(text.to_owned()));
        }
    }
    /// Some(index) accepts that current suggestion; None validates typed text.
    /// Success here means queued, not that the destination already exists.
    pub fn accept(&mut self, selected: Option<usize>) -> bool {
        let target = match selected {
            Some(index) => match self.suggestions.get(index) {
                Some(suggestion) => suggestion.uri.clone(),
                None => {
                    self.invalidate();
                    self.error = Some("路径建议已改变，请重新选择".into());
                    return false;
                }
            },
            None => self.text.clone(),
        };
        self.invalidate();
        if target.trim().is_empty() {
            self.error = Some("请输入文件夹或文件路径".into());
            return false;
        }
        self.submit(RequestKind::Accept {
            text: target,
            literal_uri: selected.is_some(),
        });
        true
    }
    pub fn take_accepted(&mut self) -> Option<NavigationTarget> {
        self.accepted.take()
    }
    /// Apply only the latest request. Errors keep the sheet/location unchanged.
    pub fn poll(&mut self) -> bool {
        let Some(response) = self.worker.state.0.lock().unwrap().result.take() else {
            return false;
        };
        if response.generation != self.generation {
            return false;
        }
        self.busy = false;
        match response.result {
            Ok(ResultKind::Suggestions(suggestions)) => self.suggestions = suggestions,
            Ok(ResultKind::Accepted(target)) => self.accepted = Some(target),
            Err(error) => self.error = Some(error),
        }
        true
    }
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.error = None;
        self.accepted = None;
        self.busy = false;
        let mut state = self.worker.state.0.lock().unwrap();
        state.generation = self.generation;
        state.next = None;
        state.result = None;
        if let Some(cancel) = &state.active {
            cancel.cancel();
        }
    }
    fn submit(&mut self, kind: RequestKind) {
        self.busy = true;
        self.worker.state.0.lock().unwrap().next = Some(Request {
            generation: self.generation,
            current_uri: self.current_uri.clone(),
            kind,
            cancel: gio::Cancellable::new(),
        });
        self.worker.state.1.notify_one();
    }
}

#[derive(Clone)]
struct Environment {
    home: PathBuf,
    variables: HashMap<String, OsString>,
}
impl Environment {
    fn snapshot() -> Self {
        Self {
            home: gio::glib::home_dir(),
            variables: std::env::vars_os()
                .filter_map(|(name, value)| name.into_string().ok().map(|name| (name, value)))
                .collect(),
        }
    }
    fn expand(&self, input: &str) -> Result<String, String> {
        if input.trim().is_empty() {
            return Err("请输入文件夹或文件路径".into());
        }
        if input.contains('\0') {
            return Err("路径不能包含空字符".into());
        }
        let input = if input == "~" || input.starts_with("~/") {
            format!(
                "{}{}",
                self.home.to_str().ok_or("主目录路径不能表示为文本")?,
                &input[1..]
            )
        } else {
            input.to_owned()
        };
        let mut output = String::new();
        let mut chars = input.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '$' {
                output.push(ch);
                continue;
            }
            let braced = chars.peek() == Some(&'{');
            let name = if braced {
                chars.next();
                let mut name = String::new();
                let mut closed = false;
                for ch in chars.by_ref() {
                    if ch == '}' {
                        closed = true;
                        break;
                    }
                    name.push(ch);
                }
                if !closed || !valid_variable(&name) {
                    return Err("环境变量必须使用 $NAME 或 ${NAME}".into());
                }
                name
            } else {
                let mut name = String::new();
                while chars
                    .peek()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                {
                    name.push(chars.next().unwrap());
                }
                if name.is_empty() || !valid_variable(&name) {
                    output.push('$');
                    output.push_str(&name);
                    continue;
                }
                name
            };
            let value = self
                .variables
                .get(&name)
                .ok_or_else(|| format!("环境变量未定义：{name}"))?
                .to_str()
                .ok_or_else(|| format!("环境变量不能表示为文本：{name}"))?;
            // Deliberately one pass: values containing $(), backticks or more
            // variables remain literal path text and are never interpreted.
            output.push_str(value);
        }
        if output.is_empty() || output.contains('\0') {
            return Err("展开后的路径为空或包含空字符".into());
        }
        Ok(output)
    }
}
fn valid_variable(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn resolve(current_uri: &str, expanded: &str) -> Result<gio::File, String> {
    let uri_prefix = expanded.split_once("://").is_some_and(|(scheme, _)| {
        let mut chars = scheme.chars();
        chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
            && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
    });
    if uri_prefix || expanded.starts_with("file:") {
        let (scheme, _) = expanded.split_once(':').ok_or("路径 URI 无效")?;
        let mut chars = scheme.chars();
        if !chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
            || !chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
        {
            return Err("路径 URI 的协议无效".into());
        }
        let bytes = expanded.as_bytes();
        for (index, byte) in bytes.iter().enumerate() {
            if byte.is_ascii_control()
                || (*byte == b'%'
                    && !bytes
                        .get(index + 1..index + 3)
                        .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit)))
            {
                return Err("路径 URI 的字符编码无效".into());
            }
        }
        Ok(gio::File::for_uri(expanded))
    } else if Path::new(expanded).is_absolute() {
        Ok(gio::File::for_path(expanded))
    } else {
        Ok(gio::File::for_uri(current_uri).resolve_relative_path(expanded))
    }
}
fn path_text(file: &gio::File) -> String {
    file.path()
        .and_then(|path| path.to_str().map(str::to_owned))
        .unwrap_or_else(|| file.uri().to_string())
}
fn suggest(
    request: &Request,
    environment: &Environment,
    text: &str,
) -> Result<Vec<PathSuggestion>, String> {
    let expanded = environment.expand(text)?;
    let file = resolve(&request.current_uri, &expanded)?;
    let (directory, prefix) = if expanded.ends_with('/') || matches!(expanded.as_str(), "." | "..")
    {
        (file, String::new())
    } else if let Some(parent) = file.parent() {
        let prefix = file
            .basename()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        (parent, prefix)
    } else {
        (file, String::new())
    };
    let enumeration = directory
        .enumerate_children(
            ATTRIBUTES,
            gio::FileQueryInfoFlags::NONE,
            Some(&request.cancel),
        )
        .map_err(|error| error.to_string())?;
    let mut suggestions = Vec::new();
    while !request.cancel.is_cancelled() && suggestions.len() < SUGGESTION_LIMIT {
        let Some(info) = enumeration
            .next_file(Some(&request.cancel))
            .map_err(|error| error.to_string())?
        else {
            break;
        };
        let name = info.name();
        let name_text = name.to_string_lossy();
        if info.is_hidden()
            || name_text.starts_with('.')
            || !name_text.to_lowercase().starts_with(&prefix)
        {
            continue;
        }
        let child = directory.child(&name);
        // GIO follows directory symlinks with NONE; a broken symlink is neither
        // a usable suggestion nor an accepted directory.
        if info.file_type() != gio::FileType::Directory {
            continue;
        }
        let label = path_text(&child);
        // Tab inserts text that will be expanded again. Escape literal dollars
        // in a URI instead of accidentally treating a real name as $VARIABLE.
        let completion_base = if label.contains('$') {
            child.uri().replace('$', "%24")
        } else {
            label.clone()
        };
        let completion = format!("{}/", completion_base.trim_end_matches('/'));
        suggestions.push(PathSuggestion {
            uri: child.uri().to_string(),
            label,
            completion,
        });
    }
    let _ = enumeration.close(Some(&request.cancel));
    Ok(suggestions)
}
fn validate(
    request: &Request,
    environment: &Environment,
    text: &str,
    literal_uri: bool,
) -> Result<NavigationTarget, String> {
    let file = if literal_uri {
        // A suggestion is already an exact GIO URI. Re-expanding it would
        // corrupt real names containing $ and could navigate somewhere else.
        gio::File::for_uri(text)
    } else {
        resolve(&request.current_uri, &environment.expand(text)?)?
    };
    let info = file
        .query_info(
            "standard::type",
            gio::FileQueryInfoFlags::NONE,
            Some(&request.cancel),
        )
        .map_err(|error| error.to_string())?;
    if info.file_type() == gio::FileType::Directory {
        Ok(NavigationTarget {
            directory_uri: file.uri().to_string(),
            select_uri: None,
        })
    } else if info.file_type() == gio::FileType::SymbolicLink {
        Err("符号链接的目标不存在或无法访问".into())
    } else {
        let parent = file.parent().ok_or("文件路径缺少父目录")?;
        Ok(NavigationTarget {
            directory_uri: parent.uri().to_string(),
            select_uri: Some(file.uri().to_string()),
        })
    }
}

enum RequestKind {
    Suggest(String),
    Accept { text: String, literal_uri: bool },
}
struct Request {
    generation: u64,
    current_uri: String,
    kind: RequestKind,
    cancel: gio::Cancellable,
}
enum ResultKind {
    Suggestions(Vec<PathSuggestion>),
    Accepted(NavigationTarget),
}
struct Response {
    generation: u64,
    result: Result<ResultKind, String>,
}
struct WorkState {
    next: Option<Request>,
    active: Option<gio::Cancellable>,
    result: Option<Response>,
    generation: u64,
    stopped: bool,
}
type Wake = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;
struct Worker {
    state: Arc<(Mutex<WorkState>, Condvar)>,
    wake: Wake,
}
impl Worker {
    fn new(environment: Environment) -> Self {
        let state = Arc::new((
            Mutex::new(WorkState {
                next: None,
                active: None,
                result: None,
                generation: 0,
                stopped: false,
            }),
            Condvar::new(),
        ));
        let shared = state.clone();
        let wake: Wake = Arc::new(Mutex::new(None));
        let wake_worker = wake.clone();
        thread::spawn(move || loop {
            let request = {
                let mut state = shared.0.lock().unwrap();
                while state.next.is_none() && !state.stopped {
                    state = shared.1.wait(state).unwrap();
                }
                if state.stopped {
                    return;
                }
                let request = state.next.take().unwrap();
                state.active = Some(request.cancel.clone());
                request
            };
            let result = match &request.kind {
                RequestKind::Suggest(text) => {
                    suggest(&request, &environment, text).map(ResultKind::Suggestions)
                }
                RequestKind::Accept { text, literal_uri } => {
                    validate(&request, &environment, text, *literal_uri).map(ResultKind::Accepted)
                }
            };
            let published = {
                let mut state = shared.0.lock().unwrap();
                state.active = None;
                if state.stopped {
                    return;
                }
                if state.generation == request.generation && !request.cancel.is_cancelled() {
                    state.result = Some(Response {
                        generation: request.generation,
                        result,
                    });
                    true
                } else {
                    false
                }
            };
            if published {
                let callback = wake_worker.lock().unwrap().clone();
                if let Some(callback) = callback {
                    callback();
                }
            }
        });
        Self { state, wake }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let mut state = self.state.0.lock().unwrap();
        state.stopped = true;
        state.next = None;
        if let Some(cancel) = &state.active {
            cancel.cancel();
        }
        self.state.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finder_model::uri_for_path;
    use std::{
        os::unix::{ffi::OsStringExt, fs::symlink},
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };

    fn navigator(root: &Path) -> PathNavigator {
        PathNavigator::with_environment(
            uri_for_path(root),
            Environment {
                home: root.to_owned(),
                variables: HashMap::from([
                    ("FIXTURE".into(), root.as_os_str().to_owned()),
                    ("LITERAL".into(), OsString::from("$(touch sentinel)")),
                    ("NESTED".into(), OsString::from("$UNKNOWN")),
                ]),
            },
        )
    }
    fn wait(navigator: &mut PathNavigator) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while navigator.busy() {
            navigator.poll();
            assert!(Instant::now() < deadline, "navigation timed out");
            thread::sleep(Duration::from_millis(2));
        }
        navigator.poll();
    }
    fn accepted(navigator: &mut PathNavigator, text: &str) -> NavigationTarget {
        navigator.set_text(text);
        assert!(navigator.accept(None));
        wait(navigator);
        assert!(navigator.error().is_none(), "{:?}", navigator.error());
        navigator.take_accepted().expect("accepted metadata target")
    }

    #[test]
    fn suggestions_preserve_case_sensitive_identity_and_only_offer_six_visible_directories() {
        let root = tempfile::tempdir().unwrap();
        for name in ["Alpha", "alpha", "alpha file"] {
            if name.ends_with("file") {
                std::fs::write(root.path().join(name), b"metadata only").unwrap();
            } else {
                std::fs::create_dir(root.path().join(name)).unwrap();
            }
        }
        std::fs::create_dir(root.path().join(".alpha hidden")).unwrap();
        symlink("Alpha", root.path().join("ALPHA link")).unwrap();
        symlink("missing", root.path().join("alpha broken")).unwrap();
        let mut nav = navigator(root.path());
        assert_eq!(nav.text(), "");
        assert!(!nav.busy());
        assert!(nav.suggestions().is_empty());
        nav.set_text("al");
        wait(&mut nav);
        assert!(nav.error().is_none(), "{:?}", nav.error());
        let actual: std::collections::BTreeSet<_> = nav
            .suggestions()
            .iter()
            .map(|item| item.uri.clone())
            .collect();
        let expected: std::collections::BTreeSet<_> = ["Alpha", "alpha", "ALPHA link"]
            .map(|name| uri_for_path(root.path().join(name)))
            .into();
        assert_eq!(actual, expected);
        for index in 0..12 {
            std::fs::create_dir(root.path().join(format!("visible {index}"))).unwrap();
        }
        nav.set_text("./");
        wait(&mut nav);
        assert_eq!(nav.suggestions().len(), 6);
        assert!(nav
            .suggestions()
            .iter()
            .all(|item| !item.label.contains(".alpha hidden")
                && !item.label.contains("alpha file")
                && !item.label.contains("alpha broken")));
    }

    #[test]
    fn typed_metadata_supports_relative_absolute_uri_home_variables_and_file_selection() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("目录 with space");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("note %#.txt");
        std::fs::write(&file, b"never read during navigation").unwrap();
        symlink("目录 with space", root.path().join("folder link")).unwrap();
        symlink("目录 with space/note %#.txt", root.path().join("file link")).unwrap();
        symlink("missing", root.path().join("broken")).unwrap();
        let mut nav = navigator(root.path());
        for text in [
            "目录 with space".to_owned(),
            folder.to_str().unwrap().to_owned(),
            uri_for_path(&folder),
            "~/目录 with space".into(),
            "$FIXTURE/目录 with space".into(),
            "${FIXTURE}/目录 with space".into(),
        ] {
            assert_eq!(
                accepted(&mut nav, &text),
                NavigationTarget {
                    directory_uri: uri_for_path(&folder),
                    select_uri: None
                }
            );
        }
        assert_eq!(
            accepted(&mut nav, &uri_for_path(&file)),
            NavigationTarget {
                directory_uri: uri_for_path(&folder),
                select_uri: Some(uri_for_path(&file)),
            }
        );
        assert_eq!(
            accepted(&mut nav, "file link"),
            NavigationTarget {
                directory_uri: uri_for_path(root.path()),
                select_uri: Some(uri_for_path(root.path().join("file link"))),
            }
        );
        assert_eq!(
            accepted(&mut nav, "folder link").directory_uri,
            uri_for_path(root.path().join("folder link"))
        );
        for text in [
            "missing",
            "broken",
            "file:///bad%ZZ",
            "bad\0path",
            "$UNKNOWN/path",
            "${FIXTURE",
        ] {
            nav.set_text(text);
            assert!(nav.accept(None));
            wait(&mut nav);
            assert!(nav.error().is_some(), "accepted invalid {text:?}");
            assert!(nav.take_accepted().is_none());
        }
        nav.set_text("");
        assert!(!nav.accept(None));
        assert!(nav.error().is_some());
        assert_eq!(nav.current_uri, uri_for_path(root.path()));
    }

    #[test]
    fn expansion_is_one_pass_literal_and_never_executes_commands() {
        let root = tempfile::tempdir().unwrap();
        for name in ["$(touch sentinel)", "`touch sentinel`", "$UNKNOWN"] {
            std::fs::create_dir(root.path().join(name)).unwrap();
        }
        let mut nav = navigator(root.path());
        for text in ["$(touch sentinel)", "$LITERAL", "`touch sentinel`"] {
            let target = accepted(&mut nav, text);
            assert!(target.select_uri.is_none());
        }
        assert_eq!(
            accepted(&mut nav, "$NESTED").directory_uri,
            uri_for_path(root.path().join("$UNKNOWN"))
        );
        assert!(!root.path().join("sentinel").exists());
        // The production environment is snapshotted, never modified by tests.
        assert!(nav.worker.state.0.lock().unwrap().next.is_none());
    }

    #[test]
    fn chosen_suggestions_and_tab_completions_keep_literal_and_non_utf8_names() {
        let root = tempfile::tempdir().unwrap();
        let names = [
            OsString::from("$UNKNOWN space %#目录"),
            OsString::from("percent %20 #hash"),
            OsString::from_vec(b"non-utf8-\xff".to_vec()),
        ];
        for name in &names {
            std::fs::create_dir(root.path().join(name)).unwrap();
        }
        let mut nav = navigator(root.path());
        for name in names {
            nav.set_text("./");
            wait(&mut nav);
            let uri = uri_for_path(root.path().join(name));
            let index = nav
                .suggestions()
                .iter()
                .position(|item| item.uri == uri)
                .unwrap();
            let completion = nav.suggestions()[index].completion.clone();
            assert!(nav.accept(Some(index)));
            wait(&mut nav);
            assert!(nav.error().is_none(), "{:?}", nav.error());
            assert_eq!(nav.take_accepted().unwrap().directory_uri, uri);
            assert_eq!(accepted(&mut nav, &completion).directory_uri, uri);
        }
    }

    #[test]
    fn newer_queries_cancel_old_suggestions_and_pending_acceptance_and_wake_ui() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old");
        let latest = root.path().join("latest");
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(&latest).unwrap();
        for index in 0..100 {
            std::fs::create_dir(old.join(format!("child {index}"))).unwrap();
        }
        let mut nav = navigator(root.path());
        let wakes = Arc::new(AtomicUsize::new(0));
        let worker_wakes = wakes.clone();
        nav.set_waker(move || {
            worker_wakes.fetch_add(1, Ordering::Relaxed);
        });
        nav.set_text("old/");
        assert!(nav.accept(None));
        for _ in 0..20 {
            nav.set_text("old/");
            nav.set_text("la");
        }
        wait(&mut nav);
        assert!(nav.take_accepted().is_none());
        assert_eq!(
            nav.suggestions()
                .iter()
                .map(|item| item.uri.clone())
                .collect::<Vec<_>>(),
            vec![uri_for_path(&latest)]
        );
        assert!(wakes.load(Ordering::Relaxed) > 0);
        assert!(nav.accept(Some(0)));
        nav.set_text("");
        thread::sleep(Duration::from_millis(20));
        nav.poll();
        assert!(!nav.busy());
        assert!(nav.suggestions().is_empty());
        assert!(nav.take_accepted().is_none());
        assert!(nav.error().is_none());
    }
}
