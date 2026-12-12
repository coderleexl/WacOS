//! Original Finder's per-window, bounded rename/Trash undo history
//! (apps/finder/src/vistas.rs:311–325,387–500). Trash records the original paths;
//! Undo resolves their latest deleted versions through the platform backend.
use crate::finder_model::{FileAction, OperationResult};
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Rename { current: String, previous: String },
    Trash(Vec<String>),
}
#[derive(Default)]
pub struct UndoHistory {
    entries: VecDeque<Step>,
}
impl UndoHistory {
    pub fn available(&self) -> bool {
        !self.entries.is_empty()
    }
    pub fn label(&self) -> &'static str {
        match self.entries.back() {
            Some(Step::Rename { .. }) => "撤销重命名",
            Some(Step::Trash(_)) => "撤销移到废纸篓",
            None => "撤销",
        }
    }
    pub fn unavailable_reason(&self) -> Option<&'static str> {
        match self.entries.back() {
            Some(_) => None,
            None => Some("没有可撤销的操作"),
        }
    }
    /// Records actual completed mutations only. Restoring a name never records
    /// a new inverse entry: the source has undo, not a rename undo/redo toggle.
    pub fn record(&mut self, action: &FileAction, result: &OperationResult) {
        let step = match action {
            FileAction::Rename { uri, .. } if result.error.is_none() => result
                .completed
                .first()
                .filter(|current| *current != uri)
                .map(|current| Step::Rename {
                    current: current.clone(),
                    previous: uri.clone(),
                }),
            FileAction::Trash { .. } if !result.completed.is_empty() => {
                Some(Step::Trash(result.completed.clone()))
            }
            _ => None,
        };
        if let Some(step) = step {
            self.entries.push_back(step);
            while self.entries.len() > 30 {
                self.entries.pop_front();
            }
        }
    }
    pub fn action(&self) -> Option<FileAction> {
        match self.entries.back()? {
            Step::Rename { current, previous } => Some(FileAction::RestoreName {
                uri: current.clone(),
                previous_uri: previous.clone(),
            }),
            Step::Trash(originals) => Some(FileAction::UndoTrash {
                originals: originals.clone(),
            }),
        }
    }
    /// Called only after the worker accepts the request. Like source undo(),
    /// an executed undo consumes its history entry even if a collision fails.
    pub fn submitted(&mut self) {
        self.entries.pop_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finder_model::{request_action, uri_for_path};
    use std::{
        os::unix::ffi::OsStringExt,
        time::{Duration, Instant},
    };
    fn perform(action: FileAction) -> OperationResult {
        let mut operation = request_action(action).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(result) = operation.poll() {
                return result;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn undo_restores_exact_names_and_never_overwrites_an_intervening_file() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir
            .path()
            .join(std::ffi::OsString::from_vec(b"old-\xff.txt".to_vec()));
        let renamed = dir.path().join("renamed.txt");
        std::fs::write(&original, "original payload").unwrap();
        let mut history = UndoHistory::default();
        let rename = FileAction::Rename {
            uri: uri_for_path(&original),
            name: "renamed.txt".into(),
        };
        let result = perform(rename.clone());
        assert!(result.error.is_none());
        history.record(&rename, &result);
        assert!(!original.exists());
        assert!(history.available());
        let undo = history.action().unwrap();
        let result = perform(undo.clone());
        history.submitted();
        history.record(&undo, &result);
        assert!(result.error.is_none());
        assert_eq!(
            std::fs::read_to_string(&original).unwrap(),
            "original payload"
        );
        assert!(!renamed.exists());
        assert!(!history.available());
        let result = perform(rename.clone());
        history.record(&rename, &result);
        std::fs::write(&original, "new unrelated file").unwrap();
        let result = perform(history.action().unwrap());
        history.submitted();
        assert!(result.error.is_some());
        assert_eq!(
            std::fs::read_to_string(&original).unwrap(),
            "new unrelated file"
        );
        assert_eq!(
            std::fs::read_to_string(&renamed).unwrap(),
            "original payload"
        );
        assert!(!history.available());
        let other = tempfile::tempdir().unwrap();
        let rejected = perform(FileAction::RestoreName {
            uri: uri_for_path(&renamed),
            previous_uri: uri_for_path(other.path().join("outside.txt")),
        });
        assert!(rejected.error.is_some());
        assert!(renamed.exists());
        assert!(!other.path().join("outside.txt").exists());
    }
    #[test]
    fn thirty_real_renames_are_retained_and_failed_mutations_do_not_enter_history() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("0"), "unchanged").unwrap();
        let mut history = UndoHistory::default();
        for index in 0..32 {
            let action = FileAction::Rename {
                uri: uri_for_path(dir.path().join(index.to_string())),
                name: (index + 1).to_string(),
            };
            let result = perform(action.clone());
            assert!(result.error.is_none());
            history.record(&action, &result);
        }
        let failed = FileAction::Rename {
            uri: uri_for_path(dir.path().join("absent")),
            name: "other".into(),
        };
        history.record(&failed, &perform(failed.clone()));
        for _ in 0..30 {
            let undo = history.action().unwrap();
            let result = perform(undo);
            history.submitted();
            assert!(result.error.is_none());
        }
        assert!(!history.available());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("2")).unwrap(),
            "unchanged"
        );
        assert!(!dir.path().join("0").exists());
    }
    #[test]
    fn trash_records_only_completed_items_and_consumes_the_attempt_before_older_history() {
        let mut history = UndoHistory::default();
        let rename = FileAction::Rename {
            uri: "file:///old".into(),
            name: "new".into(),
        };
        history.record(
            &rename,
            &OperationResult {
                completed: vec!["file:///new".into()],
                error: None,
            },
        );
        let trash = FileAction::Trash {
            uris: vec!["file:///new".into(), "file:///missing".into()],
        };
        history.record(
            &trash,
            &OperationResult {
                completed: vec![],
                error: Some("absent".into()),
            },
        );
        assert!(history.available());
        history.record(
            &trash,
            &OperationResult {
                completed: vec!["file:///new".into()],
                error: Some("second absent".into()),
            },
        );
        assert!(history.available());
        assert_eq!(history.label(), "撤销移到废纸篓");
        assert!(history.unavailable_reason().is_none());
        let undo = history.action().unwrap();
        assert!(
            matches!(&undo, FileAction::UndoTrash { originals } if originals == &["file:///new"])
        );
        history.submitted();
        history.record(
            &undo,
            &OperationResult {
                completed: vec![],
                error: Some("项目已不在废纸篓中".into()),
            },
        );
        assert_eq!(history.label(), "撤销重命名");
        assert!(matches!(
            history.action(),
            Some(FileAction::RestoreName { .. })
        ));
    }

    #[test]
    fn a_trash_batch_is_one_history_entry_with_the_same_thirty_operation_limit() {
        let mut history = UndoHistory::default();
        for index in 0..32 {
            let originals = vec![
                format!("file:///fixture/{index}/a"),
                format!("file:///fixture/{index}/b"),
            ];
            history.record(
                &FileAction::Trash {
                    uris: originals.clone(),
                },
                &OperationResult {
                    completed: originals,
                    error: None,
                },
            );
        }
        for index in (2..32).rev() {
            let Some(FileAction::UndoTrash { originals }) = history.action() else {
                panic!("the most recent batch must remain a single Undo action");
            };
            assert_eq!(
                originals,
                [
                    format!("file:///fixture/{index}/a"),
                    format!("file:///fixture/{index}/b"),
                ]
            );
            history.submitted();
        }
        assert!(history.action().is_none());
        assert!(!history.available());
        assert_eq!(history.unavailable_reason(), Some("没有可撤销的操作"));
    }
}
