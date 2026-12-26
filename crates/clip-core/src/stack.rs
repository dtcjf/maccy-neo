use crate::model::ClipKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StackMode {
    /// First-In, First-Out (paste in the exact order copied — ideal for form filling).
    #[default]
    Fifo,
    /// Last-In, First-Out (classic stack order).
    Lifo,
}

impl StackMode {
    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::Fifo => "FIFO 顺序",
            Self::Lifo => "LIFO 逆序",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StackEntry {
    pub entry_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_text: Option<String>,
    pub preview: String,
    pub kind: ClipKind,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StackState {
    pub active: bool,
    pub mode: StackMode,
    pub items: Vec<StackEntry>,
}

#[derive(Debug, Default)]
pub struct PasteStackManager {
    state: StackState,
    next_entry_id: u64,
}

impl PasteStackManager {
    pub fn new() -> Self {
        Self {
            state: StackState::default(),
            next_entry_id: 1,
        }
    }

    pub fn snapshot(&self) -> StackState {
        self.state.clone()
    }

    pub fn is_active(&self) -> bool {
        self.state.active
    }

    pub fn set_active(&mut self, active: bool, mode: StackMode) -> StackState {
        self.state.active = active;
        self.state.mode = mode;
        self.snapshot()
    }

    pub fn push_clip(&mut self, clip_id: i64, preview: String, kind: ClipKind) -> StackState {
        let entry = StackEntry {
            entry_id: self.alloc_id(),
            clip_id: Some(clip_id),
            inline_text: None,
            preview,
            kind,
        };
        self.state.items.push(entry);
        self.snapshot()
    }

    /// Splits a multi-line text block into non-empty trimmed lines and enqueues each line.
    pub fn push_split_lines(&mut self, raw: &str) -> (usize, StackState) {
        let mut added = 0usize;
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let preview: String = trimmed.chars().take(120).collect();
            let entry_id = self.alloc_id();
            self.state.items.push(StackEntry {
                entry_id,
                clip_id: None,
                inline_text: Some(trimmed.to_string()),
                preview,
                kind: ClipKind::Text,
            });
            added += 1;
        }
        (added, self.snapshot())
    }

    pub fn pop_next(&mut self) -> (Option<StackEntry>, StackState) {
        if self.state.items.is_empty() {
            return (None, self.snapshot());
        }
        let item = match self.state.mode {
            StackMode::Fifo => Some(self.state.items.remove(0)),
            StackMode::Lifo => self.state.items.pop(),
        };
        (item, self.snapshot())
    }

    pub fn pop_at(&mut self, index: usize) -> (Option<StackEntry>, StackState) {
        if index >= self.state.items.len() {
            return (None, self.snapshot());
        }
        let item = Some(self.state.items.remove(index));
        (item, self.snapshot())
    }

    pub fn remove_at(&mut self, index: usize) -> StackState {
        if index < self.state.items.len() {
            self.state.items.remove(index);
        }
        self.snapshot()
    }

    pub fn clear(&mut self) -> StackState {
        self.state.items.clear();
        self.state.active = false;
        self.snapshot()
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_entry_id;
        self.next_entry_id = self.next_entry_id.wrapping_add(1).max(1);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_lifo_and_split_copy() {
        let mut mgr = PasteStackManager::new();
        mgr.set_active(true, StackMode::Fifo);
        mgr.push_clip(1, "first".into(), ClipKind::Text);
        mgr.push_clip(2, "second".into(), ClipKind::Text);
        let (a, _) = mgr.pop_next();
        assert_eq!(a.unwrap().clip_id, Some(1));

        mgr.set_active(true, StackMode::Lifo);
        let (added, st) = mgr.push_split_lines("line A\n\n  line B \nline C");
        assert_eq!(added, 3);
        assert_eq!(st.items.len(), 4);
        let (top, _) = mgr.pop_next();
        assert_eq!(top.unwrap().inline_text.as_deref(), Some("line C"));

        let (mid, st2) = mgr.pop_at(1);
        assert_eq!(mid.unwrap().inline_text.as_deref(), Some("line A"));
        assert_eq!(st2.items.len(), 2);
    }
}
