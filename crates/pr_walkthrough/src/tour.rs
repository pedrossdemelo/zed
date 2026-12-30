//! The walkthrough on disk: `walkthrough.json`, its pieces, and the lines they link to.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use fs::Fs;
use serde::{Deserialize, Serialize};

pub const MANIFEST: &str = "walkthrough.json";

/// Real lines (1-based, inclusive) that a pseudo line stands for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Ref {
    pub file: String,
    pub first: u32,
    pub last: u32,
}

/// Keyed by the 0-based row of the piece.
type Refs = BTreeMap<u32, Ref>;

/// Which version of a file a line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Now,
    /// Before the pull request.
    Base,
}

/// Rows of a piece, 0-based and inclusive.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Block {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Piece {
    pub n: u32,
    pub title: String,
    pub file: String,
    /// The file whose diff is shown beside the piece.
    pub diff: Option<String>,
    pub focus: Option<Ref>,
    #[serde(default)]
    refs: Refs,
    #[serde(default)]
    base_refs: Refs,
    #[serde(default)]
    pub sections: Vec<Block>,
    pub question: Option<Block>,
    #[serde(default)]
    pub why: String,
}

/// The real lines that some rows of a piece stand for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub file: String,
    pub side: Side,
    pub lines: Vec<(u32, u32)>,
}

impl Piece {
    pub fn label(&self) -> String {
        match self.n {
            0 => self.title.clone(),
            n => format!("Piece {n}: {}", self.title),
        }
    }

    fn refs(&self, side: Side) -> &Refs {
        match side {
            Side::Now => &self.refs,
            Side::Base => &self.base_refs,
        }
    }

    /// What the given rows stand for. They can span files: the first one wins, because only one
    /// file is on screen beside the piece.
    pub fn target(&self, rows: &[u32]) -> Option<Target> {
        [Side::Now, Side::Base].into_iter().find_map(|side| {
            let refs = rows.iter().filter_map(|row| self.refs(side).get(row));
            let refs = refs.collect::<Vec<_>>();
            let file = refs.first()?.file.clone();
            let lines = refs.iter().filter(|r| r.file == file);
            let lines = lines.map(|r| (r.first, r.last)).collect();
            Some(Target { file, side, lines })
        })
    }

    /// The rows that explain a real line, and the real lines each one covers. Of several
    /// overlapping links, the most specific ones win.
    pub fn explaining(&self, file: &str, side: Side, line: u32) -> Vec<(u32, (u32, u32))> {
        let covers = |r: &Ref| r.file == file && r.first <= line && line <= r.last;
        let hits = self.refs(side).iter().filter(|(_, r)| covers(r));
        let hits = hits.map(|(row, r)| (*row, (r.first, r.last)));
        let hits = hits.collect::<Vec<_>>();
        let span = |(first, last): (u32, u32)| last - first;
        let tightest = hits.iter().map(|(_, lines)| span(*lines)).min();
        let mut hits = hits;
        hits.retain(|(_, lines)| Some(span(*lines)) == tightest);
        hits
    }
}

#[derive(Debug, Deserialize)]
pub struct FileInfo {
    /// The copy from before the pull request, relative to the manifest.
    base: String,
    short: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    title: String,
    /// Absolute, or relative to the manifest.
    repo_root: PathBuf,
    files: BTreeMap<String, FileInfo>,
    pieces: Vec<Piece>,
}

/// What a file on disk is to the walkthrough.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    Piece(usize),
    Code { file: String, side: Side },
}

/// Which kind of line a label in front of a row points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    ThisFile,
    OtherFile,
    Base,
}

#[derive(Debug)]
pub struct Tour {
    pub manifest: PathBuf,
    pub dir: PathBuf,
    pub repo_root: PathBuf,
    pub title: String,
    pub files: BTreeMap<String, FileInfo>,
    pub pieces: Vec<Piece>,
    roles: BTreeMap<PathBuf, Role>,
}

impl Tour {
    pub async fn load(fs: &dyn Fs, manifest: &Path) -> Result<Self> {
        let context = || format!("reading {}", manifest.display());
        let text = fs.load(manifest).await.with_context(context)?;
        let Manifest {
            title,
            repo_root,
            files,
            pieces,
        } = serde_json::from_str(&text).with_context(context)?;
        anyhow::ensure!(!pieces.is_empty(), "{} has no pieces", manifest.display());
        let dir = manifest.parent().context("the manifest has no folder")?;
        let dir = real(fs, dir).await;
        let repo_root = real(fs, &dir.join(repo_root)).await;

        let mut roles = BTreeMap::new();
        for (file, info) in &files {
            for (side, path) in [
                (Side::Now, repo_root.join(file)),
                (Side::Base, dir.join(&info.base)),
            ] {
                let file = file.clone();
                roles.insert(real(fs, &path).await, Role::Code { file, side });
            }
        }
        for (index, piece) in pieces.iter().enumerate() {
            roles.insert(real(fs, &dir.join(&piece.file)).await, Role::Piece(index));
        }
        Ok(Self {
            manifest: dir.join(MANIFEST),
            dir,
            repo_root,
            title,
            files,
            pieces,
            roles,
        })
    }

    pub fn role(&self, path: &Path) -> Option<&Role> {
        self.roles.get(path)
    }

    pub fn piece_path(&self, index: usize) -> PathBuf {
        self.dir.join(&self.pieces[index].file)
    }

    pub fn code_path(&self, file: &str, side: Side) -> Option<PathBuf> {
        let info = self.files.get(file)?;
        Some(match side {
            Side::Now => self.repo_root.join(file),
            Side::Base => self.dir.join(&info.base),
        })
    }

    pub fn last_n(&self) -> u32 {
        self.pieces.last().map_or(0, |piece| piece.n)
    }

    /// The label in front of each linked row: `L240`, `other:L12-14`, or `old L69`.
    pub fn labels(&self, index: usize) -> BTreeMap<u32, (LabelKind, String)> {
        let piece = &self.pieces[index];
        let lines = |r: &Ref| match r.first == r.last {
            true => format!("L{}", r.first),
            false => format!("L{}-{}", r.first, r.last),
        };
        let now = piece.refs.iter().map(|(row, r)| {
            let short = self.files.get(&r.file).map(|info| &info.short);
            let label = match short {
                Some(short) if piece.diff.as_ref() != Some(&r.file) => {
                    (LabelKind::OtherFile, format!("{short}:{}", lines(r)))
                }
                _ => (LabelKind::ThisFile, lines(r)),
            };
            (*row, label)
        });
        let base = piece.base_refs.iter();
        let base = base.map(|(row, r)| (*row, (LabelKind::Base, format!("old {}", lines(r)))));
        now.chain(base).collect()
    }
}

/// Paths are compared after resolving links, because `/tmp` and a repository can be reached
/// through more than one.
pub async fn real(fs: &dyn Fs, path: &Path) -> PathBuf {
    fs.canonicalize(path)
        .await
        .unwrap_or_else(|_| util::paths::normalize_lexically(path).unwrap_or_else(|_| path.into()))
}
