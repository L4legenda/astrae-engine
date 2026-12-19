//! Isolated rich text edits. Selection and search offsets are UTF-8 byte ranges,
//! matching the spans stored in .dialog. Only Apply changes the parent document.
use astrae_dialogue::{DialogueNode, TextFormat, text as rich};
use std::ops::Range;

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Draft {
    pub text: String,
    pub format: TextFormat,
    pub spans: Vec<rich::TextSpan>,
    pub selection: Range<usize>,
}
impl Draft {
    pub(crate) fn paint(&mut self, change: impl FnMut(&mut TextFormat)) {
        if self.selection.is_empty() {
            return;
        }
        self.spans = rich::apply(
            &self.text,
            &self.format,
            &self.spans,
            self.selection.clone(),
            change,
        );
    }
    pub(crate) fn selected_format(&self) -> TextFormat {
        rich::runs(&self.text, &self.format, &self.spans)
            .into_iter()
            .find(|s| s.start <= self.selection.start && self.selection.start < s.end)
            .map_or_else(|| self.format.character(), |s| s.format)
    }
    pub(crate) fn all_selected(&self, test: impl Fn(&TextFormat) -> bool) -> bool {
        !self.selection.is_empty()
            && rich::runs(&self.text, &self.format, &self.spans)
                .iter()
                .filter(|s| s.start < self.selection.end && s.end > self.selection.start)
                .all(|s| test(&s.format))
    }
    pub(crate) fn replace(&mut self, range: Range<usize>, value: &str) {
        rich::replace(&mut self.text, &self.format, &mut self.spans, range, value);
    }
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        self.text == other.text && self.format == other.format && self.spans == other.spans
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Input {
    Body,
    Size,
}

pub(crate) struct Session {
    pub node: u32,
    original: Draft,
    pub draft: Draft,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
    group: Option<(Input, f64)>,
    pub search: String,
    pub replacement: String,
    pub match_case: bool,
    pub find_open: bool,
    pub preview: bool,
    pub confirm: bool,
    pub exiting: bool,
    pub rewrite_fields: bool,
    pub size_text: String,
    pub swatches: Vec<[u8; 3]>,
    pub color: Option<[u8; 3]>,
}
impl Session {
    pub fn new(node: &DialogueNode) -> Self {
        let draft = Draft {
            text: node.text.clone(),
            format: node.text_format.normalized(),
            spans: rich::compact(&node.text, &node.text_format, &node.text_spans),
            selection: node.text.len()..node.text.len(),
        };
        Self {
            node: node.id,
            original: draft.clone(),
            draft,
            undo: vec![],
            redo: vec![],
            group: None,
            search: String::new(),
            replacement: String::new(),
            match_case: false,
            find_open: false,
            preview: false,
            confirm: false,
            exiting: false,
            rewrite_fields: true,
            size_text: String::new(),
            swatches: Vec::new(),
            color: None,
        }
    }
    pub fn replace_matches(&mut self, all: bool, now: f64) {
        let ranges = matches(&self.draft.text, &self.search, self.match_case);
        let Some(first) = ranges.first() else { return };
        let mut next = self.draft.clone();
        let at = if all {
            for range in ranges.iter().rev() {
                next.replace(range.clone(), &self.replacement);
            }
            first.start
        } else {
            let range = ranges
                .iter()
                .find(|r| r.start >= next.selection.start)
                .unwrap_or(first);
            next.replace(range.clone(), &self.replacement);
            range.start
        };
        next.selection = at..at + self.replacement.len();
        self.edit(next, None, now);
        self.rewrite_fields = true;
    }
    pub fn find(&mut self, previous: bool) {
        let ranges = matches(&self.draft.text, &self.search, self.match_case);
        let hit = if previous {
            ranges
                .iter()
                .rev()
                .find(|r| r.end <= self.draft.selection.start)
                .or_else(|| ranges.last())
        } else {
            ranges
                .iter()
                .find(|r| r.start >= self.draft.selection.end)
                .or_else(|| ranges.first())
        };
        if let Some(hit) = hit {
            self.draft.selection = hit.clone();
            self.rewrite_fields = true;
        }
    }
    pub fn dirty(&self) -> bool {
        !self.draft.same_content(&self.original)
    }

    pub fn edit(&mut self, next: Draft, group: Option<Input>, now: f64) {
        if next.same_content(&self.draft) {
            self.draft.selection = next.selection;
            return;
        }
        let coalesce = group.is_some_and(|kind| {
            self.group
                .is_some_and(|(previous, at)| previous == kind && now - at < 1.0)
        });
        if !coalesce {
            if self.undo.len() == 128 {
                self.undo.remove(0);
            }
            self.undo.push(self.draft.clone());
        }
        self.redo.clear();
        self.group = group.map(|kind| (kind, now));
        self.draft = next;
    }

    pub fn has_history(&self, redo: bool) -> bool {
        if redo {
            !self.redo.is_empty()
        } else {
            !self.undo.is_empty()
        }
    }

    pub fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(previous) = from.pop() {
            to.push(std::mem::replace(&mut self.draft, previous));
            self.group = None;
            self.rewrite_fields = true;
        }
    }
}

pub(crate) fn matches(text: &str, query: &str, case: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if case {
        return text
            .match_indices(query)
            .map(|(at, value)| at..at + value.len())
            .collect();
    }
    let mut folded = String::new();
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for (at, ch) in text.char_indices() {
        let lower: String = ch.to_lowercase().collect();
        starts.extend(std::iter::repeat_n(at, lower.len()));
        ends.extend(std::iter::repeat_n(at + ch.len_utf8(), lower.len()));
        folded.push_str(&lower);
    }
    let query = query.to_lowercase();
    let mut result = Vec::new();
    for (at, value) in folded.match_indices(&query) {
        let range = starts[at]..ends[at + value.len() - 1];
        if result.last().is_none_or(|previous| previous != &range) {
            result.push(range);
        }
    }
    result
}

pub(crate) fn toggle_list(draft: &Draft, numbered: bool) -> Draft {
    let start = draft.text[..draft.selection.start]
        .rfind('\n')
        .map_or(0, |at| at + 1);
    let mut end = draft.selection.end;
    if end > draft.selection.start && draft.text[..end].ends_with('\n') {
        end -= 1;
    }
    end += draft.text[end..]
        .find('\n')
        .unwrap_or(draft.text.len() - end);
    let strip = |line: &str| -> String {
        if let Some(rest) = line.strip_prefix("• ") {
            return rest.into();
        }
        if let Some((prefix, rest)) = line.split_once(". ")
            && !prefix.is_empty()
            && prefix.bytes().all(|b| b.is_ascii_digit())
        {
            return rest.into();
        }
        line.into()
    };
    let lines: Vec<_> = draft.text[start..end].split('\n').collect();
    let remove = lines.iter().all(|line| {
        if numbered {
            line.split_once(". ").is_some_and(|(prefix, _)| {
                !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit())
            })
        } else {
            line.starts_with("• ")
        }
    });
    let replacement = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let line = strip(line);
            if remove {
                line
            } else if numbered {
                format!("{}. {line}", i + 1)
            } else {
                format!("• {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut next = draft.clone();
    let mut at = start;
    let mut edits = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let clean = strip(line);
        let prefix_len = line.len() - clean.len();
        let prefix = if remove {
            String::new()
        } else if numbered {
            format!("{}. ", i + 1)
        } else {
            "• ".into()
        };
        edits.push((at..at + prefix_len, prefix));
        at += line.len() + 1;
    }
    for (range, value) in edits.into_iter().rev() {
        next.replace(range, &value);
    }
    next.selection = start..start + replacement.len();
    next
}

#[cfg(test)]
#[path = "../../../../../ai-tests/editor/dialogue_text.rs"]
mod tests;
