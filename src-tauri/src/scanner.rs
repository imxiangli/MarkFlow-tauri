use crate::textfile::{decode_text, looks_binary};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    ".svn",
    ".hg",
    "__pycache__",
    ".DS_Store",
    ".Trash",
    "$RECYCLE.BIN",
    // Build output. Watching or returning these (this repo's `target/` is thousands of
    // directories) overflows the webview and the window stays blank, including on next launch.
    "target",
    "dist",
];

const MARKDOWN_EXTENSIONS: &[&str] = &[
    "md", "markdown", "mdown", "mkd", "mkdn", "mdwn", "mdtxt", "mdtext", "mdx", "rmd", "qmd",
];

const BINARY_EXTENSIONS: &[&str] = &[
    "zip", "gz", "pdf", "exe", "dll", "so", "dylib", "mp3", "mp4", "png", "jpg", "jpeg", "gif",
    "webp", "ico", "dmg", "sqlite",
];

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico"];

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ScanOptions {
    #[serde(rename = "showAllFiles")]
    pub show_all_files: bool,
    #[serde(rename = "showHiddenFiles")]
    pub show_hidden_files: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TreeNode {
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<TreeNode>>,
}

fn ext_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
}

pub fn is_markdown_file(name: &str) -> bool {
    MARKDOWN_EXTENSIONS.contains(&ext_of(name).as_str())
}

pub fn is_binary_file(name: &str) -> bool {
    BINARY_EXTENSIONS.contains(&ext_of(name).as_str())
}

pub fn is_image_file(name: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&ext_of(name).as_str())
}

pub fn is_ignored_name(name: &str, options: &ScanOptions) -> bool {
    if IGNORED_DIRS.contains(&name) || crate::disk::is_save_temp(name) {
        return true;
    }
    !options.show_hidden_files && name.starts_with('.')
}

fn sort_nodes(mut nodes: Vec<TreeNode>) -> Vec<TreeNode> {
    nodes.sort_by(|a, b| match (a.kind.as_str(), b.kind.as_str()) {
        ("dir", "file") => std::cmp::Ordering::Less,
        ("file", "dir") => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });
    for n in &mut nodes {
        if let Some(c) = &mut n.children {
            *c = sort_nodes(std::mem::take(c));
        }
    }
    nodes
}

const MAX_ENTRIES: usize = 30_000;
const MAX_DEPTH: usize = 32;

pub fn scan_folder(root: &str, options: &ScanOptions) -> Result<TreeNode, String> {
    let root_path = PathBuf::from(root);
    let mut count = 0usize;
    let mut visited = HashSet::new();

    fn walk(
        dir: &Path,
        depth: usize,
        options: &ScanOptions,
        count: &mut usize,
        visited: &mut HashSet<PathBuf>,
    ) -> Result<Vec<TreeNode>, String> {
        if depth > MAX_DEPTH || *count > MAX_ENTRIES {
            return Ok(vec![]);
        }
        let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if visited.contains(&real) {
            return Ok(vec![]);
        }
        visited.insert(real);

        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return Ok(vec![]),
        };

        let mut nodes = Vec::new();
        for entry in entries.flatten() {
            if *count > MAX_ENTRIES {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if is_ignored_name(&name, options) {
                continue;
            }
            let full = entry.path();
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.is_dir() {
                let children = walk(&full, depth + 1, options, count, visited)?;
                // Same rule as the Electron app: keep a directory when it has something to
                // show, or when it is genuinely empty. A folder full of non-markdown files
                // (build output) is not empty and must not be returned.
                let mut keep = options.show_all_files || !children.is_empty();
                if !keep {
                    keep = match fs::read_dir(&full) {
                        Ok(entries) => entries.flatten().all(|entry| {
                            is_ignored_name(&entry.file_name().to_string_lossy(), options)
                        }),
                        Err(_) => false,
                    };
                }
                if keep {
                    nodes.push(TreeNode {
                        name,
                        path: full.to_string_lossy().to_string(),
                        kind: "dir".into(),
                        children: Some(children),
                    });
                    *count += 1;
                }
            } else if meta.is_file() {
                if options.show_all_files || is_markdown_file(&name) {
                    nodes.push(TreeNode {
                        name,
                        path: full.to_string_lossy().to_string(),
                        kind: "file".into(),
                        children: None,
                    });
                    *count += 1;
                }
            }
        }
        Ok(nodes)
    }

    let name = root_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.to_string());
    let children = walk(&root_path, 0, options, &mut count, &mut visited)?;
    Ok(TreeNode {
        name,
        path: root.to_string(),
        kind: "dir".into(),
        children: Some(sort_nodes(children)),
    })
}

pub fn flatten_files(node: &TreeNode, out: &mut Vec<String>) {
    if node.kind == "file" {
        out.push(node.path.clone());
    } else if let Some(c) = &node.children {
        for ch in c {
            flatten_files(ch, out);
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SearchOptions {
    #[serde(rename = "caseSensitive")]
    pub case_sensitive: bool,
    pub regex: bool,
    #[serde(rename = "wholeWord")]
    pub whole_word: bool,
    #[serde(flatten)]
    pub scan: ScanOptions,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SearchMatch {
    pub line: usize,
    pub column: usize,
    pub length: usize,
    pub text: String,
    #[serde(rename = "textOffset")]
    pub text_offset: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SearchFileResult {
    pub path: String,
    pub matches: Vec<SearchMatch>,
}

pub fn search_folder(
    root: &str,
    query: &str,
    options: &SearchOptions,
) -> Result<Vec<SearchFileResult>, String> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    let tree = scan_folder(root, &options.scan)?;
    let mut files = Vec::new();
    flatten_files(&tree, &mut files);
    files.retain(|f| {
        let name = Path::new(f)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        is_markdown_file(name) || (!is_binary_file(name) && !is_image_file(name))
    });

    let pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
        .map_err(|e| e.to_string())?;

    let mut results = Vec::new();
    let mut total = 0usize;
    for path in files {
        if total >= 5000 {
            break;
        }
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.len() > 5 * 1024 * 1024 {
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        if looks_binary(&bytes) {
            continue;
        }
        let decoded = decode_text(&bytes, None);
        let mut matches = Vec::new();
        for (line_no, line) in decoded.content.lines().enumerate() {
            let (mut last, mut column) = (0, 0);
            for m in re.find_iter(line) {
                let before = &line[..m.start()];
                let after = &line[m.end()..];
                let word = |c: char| c.is_alphanumeric() || c == '_';
                if m.is_empty()
                    || options.whole_word
                        && (before.chars().next_back().is_some_and(word)
                            || after.chars().next().is_some_and(word))
                {
                    continue;
                }
                column += line[last..m.start()].encode_utf16().count();
                last = m.start();
                let start = before.char_indices().rev().nth(59).map_or(0, |(i, _)| i);
                let end = after
                    .char_indices()
                    .nth(120)
                    .map_or(line.len(), |(i, _)| m.end() + i);
                let prefix = if start > 0 { "…" } else { "" };
                matches.push(SearchMatch {
                    line: line_no,
                    column,
                    length: m.as_str().encode_utf16().count(),
                    text: format!("{prefix}{}", &line[start..end]),
                    text_offset: usize::from(start > 0)
                        + line[start..m.start()].encode_utf16().count(),
                });
                if matches.len() >= 200 || total + matches.len() >= 5000 {
                    break;
                }
            }
            if matches.len() >= 200 || total + matches.len() >= 5000 {
                break;
            }
        }
        if !matches.is_empty() {
            total += matches.len();
            results.push(SearchFileResult { path, matches });
        }
    }
    Ok(results)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HeadingEntry {
    pub path: String,
    pub line: usize,
    pub level: usize,
    pub text: String,
}

pub fn list_headings(root: &str, options: &ScanOptions) -> Result<Vec<HeadingEntry>, String> {
    let tree = scan_folder(root, options)?;
    let mut files = Vec::new();
    flatten_files(&tree, &mut files);
    files.retain(|f| {
        is_markdown_file(
            Path::new(f)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(""),
        )
    });
    let mut out = Vec::new();
    let patterns = HeadingPatterns::new();
    for path in files {
        if out.len() >= 8000 {
            break;
        }
        if !fs::metadata(&path).is_ok_and(|m| m.len() <= 2 * 1024 * 1024) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        if looks_binary(&bytes) {
            continue;
        }
        let content = decode_text(&bytes, None).content;
        patterns.collect(&content, &path, &mut out);
    }
    Ok(out)
}

struct HeadingPatterns {
    fence: regex::Regex,
    atx: regex::Regex,
    underline: regex::Regex,
    list: regex::Regex,
    cleanup: Vec<(regex::Regex, &'static str)>,
}
impl HeadingPatterns {
    fn new() -> Self {
        let re = |p: &str| regex::Regex::new(p).unwrap();
        Self {
            fence: re(r"^\s{0,3}(\x60{3,}|~{3,})"),
            atx: re(r"^\s{0,3}(#{1,6})(?:\s+(.*))?$"),
            underline: re(r"^\s{0,3}(=+|-+)\s*$"),
            list: re(r"^(?:\s{4}|\s{0,3}(?:[-*+>]|\d+[.)])\s)"),
            cleanup: vec![
                (re(r"\s+#+\s*$"), ""),
                (re(r"!?\[([^\]]*)\]\([^)]*\)"), "$1"),
                (re(r"\[\[[^\]|]+\|([^\]]+)\]\]"), "$1"),
                (re(r"\[\[([^\]]+)\]\]"), "$1"),
                (
                    re(r"\*\*(.+?)\*\*|__(.+?)__|~~(.+?)~~|==(.+?)=="),
                    "$1$2$3$4",
                ),
                (
                    re(r"(^|[^\w*])[*_]([^\s*_][^*_]*?)[*_]($|[^\w*])"),
                    "$1$2$3",
                ),
                (re(r"\x60([^\x60]+)\x60"), "$1"),
                (re(r"\s*\{#[\w-]+\}\s*$"), ""),
            ],
        }
    }

    // Same source line conventions as src/shared/headings.ts.
    fn collect(&self, content: &str, path: &str, out: &mut Vec<HeadingEntry>) {
        let mut lines = content.lines().enumerate().peekable();
        if content.lines().next() == Some("---") {
            if let Some(end) = content.lines().skip(1).position(|l| l == "---") {
                lines.nth(end + 1);
            }
        }
        let mut fence: Option<&str> = None;
        let mut blank = true;
        while let Some((i, line)) = lines.next() {
            if out.len() >= 8000 {
                break;
            }
            let start = blank;
            blank = line.trim().is_empty();
            if let Some(m) = self.fence.captures(line) {
                let mark = m.get(1).unwrap().as_str();
                match fence {
                    None => fence = Some(mark),
                    Some(open) if mark.starts_with(open) => fence = None,
                    _ => (),
                }
                continue;
            }
            if fence.is_some() || blank {
                continue;
            }
            let (level, raw) = if let Some(m) = self.atx.captures(line) {
                (m[1].len(), m.get(2).map_or("", |m| m.as_str()))
            } else if start
                && !self.list.is_match(line)
                && !line.contains('|')
                && lines
                    .peek()
                    .is_some_and(|(_, l)| self.underline.is_match(l))
            {
                (
                    if lines.next().unwrap().1.trim().starts_with('=') {
                        1
                    } else {
                        2
                    },
                    line,
                )
            } else {
                continue;
            };
            let mut text = raw.to_owned();
            for (re, replacement) in &self.cleanup {
                if let std::borrow::Cow::Owned(clean) = re.replace_all(&text, *replacement) {
                    text = clean;
                }
            }
            let text = text.trim();
            if !text.is_empty() {
                out.push(HeadingEntry {
                    path: path.into(),
                    line: i,
                    level,
                    text: text.into(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_search_and_excerpt() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        fs::write(
            dir.path().join("a.md"),
            format!(
                "中文 hello world helloWorld\n😀中文 已中文\n{} hello",
                "😀".repeat(100)
            ),
        )
        .unwrap();
        let mut opts = SearchOptions {
            case_sensitive: false,
            regex: false,
            whole_word: true,
            scan: ScanOptions::default(),
        };
        let r = search_folder(root, "hello", &opts).unwrap();
        let a = &r[0].matches;
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].column, a[1].column), (3, 201));
        assert_eq!(
            a[1].text
                .encode_utf16()
                .skip(a[1].text_offset)
                .collect::<Vec<_>>(),
            "hello".encode_utf16().collect::<Vec<_>>()
        );
        let r = search_folder(root, "中文", &opts).unwrap();
        assert_eq!(r[0].matches.len(), 2);
        assert_eq!((r[0].matches[1].column, r[0].matches[1].length), (2, 2));
        opts.regex = true;
        assert!(search_folder(root, "[", &opts).is_err());
    }
    #[test]
    fn headings_exclude_code_and_metadata() {
        let mut out = vec![];
        HeadingPatterns::new().collect(
            "---\n# yaml\n---\n# **A** [B](url) ###\n~~~\n# code\n~~~\n\n\x60标题\x60\n---",
            "a.md",
            &mut out,
        );
        assert_eq!(
            out.iter()
                .map(|h| (h.line, h.level, h.text.as_str()))
                .collect::<Vec<_>>(),
            [(3, 1, "A B"), (8, 2, "标题")]
        );
    }
}
