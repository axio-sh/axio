// The rows are from Axio's own unified diff. A hunk header resets both
// counters. A line of content always carries its own leading marker.
pub struct Row<'a> {
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: &'a str,
}

pub fn numbered(patch: &str) -> impl Iterator<Item = Row<'_>> {
    let (mut old, mut new) = (0, 0);
    let take = |counter: &mut usize| {
        let value = *counter;
        *counter += 1;
        (value != 0).then_some(value)
    };
    patch.lines().map(move |text| {
        let (left, right) = match text.as_bytes().first() {
            Some(b'@') => {
                let start = |part: &str| part.get(1..)?.split_once(',')?.0.parse::<usize>().ok();
                let mut fields = text.split_ascii_whitespace().skip(1);
                old = fields.next().and_then(start).unwrap_or(0);
                new = fields.next().and_then(start).unwrap_or(0);
                (None, None)
            }
            Some(b'+') => (None, take(&mut new)),
            Some(b'-') => (take(&mut old), None),
            Some(b' ') => (take(&mut old), take(&mut new)),
            _ => (None, None),
        };
        Row {
            old: left,
            new: right,
            text,
        }
    })
}

#[derive(Clone)]
pub struct Location {
    pub path: String,
    pub stamp: String,
    pub line: usize,
}

impl super::Change {
    pub fn location(&self, line: usize) -> Option<Location> {
        Some(Location {
            path: self.path.clone(),
            stamp: self.stamp.clone()?,
            line,
        })
    }
}

impl crate::Project {
    pub fn open_change(&mut self, at: &Location) -> std::io::Result<usize> {
        use crate::project;
        if self
            .buffers
            .get(&at.path)
            .is_some_and(project::Buffer::dirty)
        {
            return Err(std::io::Error::other(
                "This file has unsaved edits. Open the working copy to review them.",
            ));
        }
        let text = project::read_text(&project::regular(&self.root, &at.path)?)?;
        if crate::drafts::fingerprint(text.as_bytes()) != at.stamp {
            return Err(std::io::Error::other(
                "The working copy differs from this patch. Refresh Changes or open the working copy.",
            ));
        }
        // Git counts LF. Both editor backends also count bare CR and
        // Unicode line separators, with a CRLF pair counted once.
        let (mut git, mut editor) = (1, 1);
        let mut chars = text.chars().peekable();
        while git < at.line {
            let Some(c) = chars.next() else {
                return Err(std::io::Error::other("This line is no longer available."));
            };
            match c {
                '\n' => {
                    git += 1;
                    editor += 1;
                }
                '\r' if chars.peek() != Some(&'\n') => editor += 1,
                '\u{85}' | '\u{2028}' | '\u{2029}' => editor += 1,
                _ => {}
            }
        }
        // Install exactly the bytes checked above. A second read could
        // land on a replacement file between verification and display.
        self.install_text(&at.path, text);
        self.activate_file(&at.path);
        self.dock = Some(project::Dock::Editor);
        self.review = false;
        self.work.expanded = false;
        Ok(editor)
    }
}

pub const PREVIEW_LINES: usize = 400;
pub const PREVIEW_WIDTH: usize = 1000;

#[derive(Clone, PartialEq, Eq)]
pub struct PatchTarget {
    owner: usize,
    chat: usize,
    scope: super::Scope,
    path: String,
    digest: String,
}

impl crate::Project {
    fn expanded_patch(&self) -> Option<&super::Change> {
        if self.dock != Some(crate::project::Dock::Changes) || self.comparing || self.stale {
            return None;
        }
        self.snapshot
            .as_ref()?
            .as_ref()
            .ok()?
            .files
            .get(self.patch?)
    }

    pub fn patch_target(&self, owner: usize) -> Option<PatchTarget> {
        let file = self.expanded_patch()?;
        if !file.patch.starts_with("@@ ")
            || file.patch.len() > 65536
            || file
                .patch
                .lines()
                .enumerate()
                .any(|(n, l)| n >= PREVIEW_LINES || l.len() > PREVIEW_WIDTH)
        {
            return None;
        }
        Some(PatchTarget {
            owner,
            chat: self.selected,
            scope: self.change_scope,
            path: file.path.clone(),
            digest: crate::drafts::fingerprint(file.patch.as_bytes()),
        })
    }

    pub fn patch_context(
        &self,
        owner: usize,
        target: &PatchTarget,
    ) -> Result<String, &'static str> {
        let changed = "The chat or patch changed. Check the comparison again.";
        if self.patch_target(owner).as_ref() != Some(target) {
            return Err(changed);
        }
        let file = self.expanded_patch().ok_or(changed)?;
        let label = match self.change_scope {
            super::Scope::Tracked => "Tracked",
            super::Scope::Staged => "Staged",
            super::Scope::Unstaged => "Unstaged",
            super::Scope::Untracked => "Untracked",
        };
        crate::work::context_block(
            &file.path,
            &file.patch,
            &format!(" · {label} patch (snapshot)"),
            "diff",
            self.chat().note.len(),
        )
    }
}
