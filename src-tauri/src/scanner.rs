use crate::textfile::{decode_text, looks_binary};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const IGNORED_DIRS: &[&str] = &[
    "node_modules", ".git", ".svn", ".hg", "__pycache__", ".DS_Store", ".Trash", "$RECYCLE.BIN",
    // Build output. Watching or returning these (this repo's `target/` is thousands of
    // directories) overflows the webview and the window stays blank, including on next launch.
    "target", "dist",
];

const MARKDOWN_EXTENSIONS: &[&str] = &[
    "md", "markdown", "mdown", "mkd", "mkdn", "mdwn", "mdtxt", "mdtext", "mdx", "rmd", "qmd",
];

const BINARY_EXTENSIONS: &[&str] = &[
    "zip", "gz", "pdf", "exe", "dll", "so", "dylib", "mp3", "mp4", "png", "jpg", "jpeg", "gif",
    "webp", "ico", "dmg", "sqlite",
];

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico"];

#[derive(Clone, Serialize, Deserialize, Default)]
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
    if IGNORED_DIRS.contains(&name) {
        return true;
    }
    !options.show_hidden_files && name.starts_with('.')
}

fn sort_nodes(mut nodes: Vec<TreeNode>) -> Vec<TreeNode> {
    nodes.sort_by(|a, b| {
        match (a.kind.as_str(), b.kind.as_str()) {
            ("dir", "file") => std::cmp::Ordering::Less,
            ("file", "dir") => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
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

pub fn search_folder(root: &str, query: &str, options: &SearchOptions) -> Result<Vec<SearchFileResult>, String> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    let tree = scan_folder(root, &options.scan)?;
    let mut files = Vec::new();
    flatten_files(&tree, &mut files);
    files.retain(|f| {
        let name = Path::new(f).file_name().and_then(|n| n.to_str()).unwrap_or("");
        is_markdown_file(name) || (!is_binary_file(name) && !is_image_file(name))
    });

    let pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let pattern = if options.whole_word {
        format!(r"(?<![\pL\pN_])(?:{})(?![\pL\pN_])", pattern)
    } else {
        pattern
    };
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
        .map_err(|e| e.to_string())?;

    let mut results = Vec::new();
    let mut total = 0usize;
    for path in files {
        if total > 5000 {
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
            for m in re.find_iter(line) {
                matches.push(SearchMatch {
                    line: line_no,
                    column: m.start(),
                    length: m.end() - m.start(),
                    text: line.to_string(),
                    text_offset: m.start(),
                });
                if matches.len() >= 200 {
                    break;
                }
            }
            if matches.len() >= 200 {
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
    files.retain(|f| is_markdown_file(Path::new(f).file_name().and_then(|n| n.to_str()).unwrap_or("")));
    let mut out = Vec::new();
    let heading_re = regex::Regex::new(r"^(#{1,6})\s+(.*)$").unwrap();
    for path in files {
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        if looks_binary(&bytes) {
            continue;
        }
        let text = decode_text(&bytes, None).content;
        for (i, line) in text.lines().enumerate() {
            if let Some(caps) = heading_re.captures(line) {
                out.push(HeadingEntry {
                    path: path.clone(),
                    line: i,
                    level: caps.get(1).map(|m| m.as_str().len()).unwrap_or(1),
                    text: caps.get(2).map(|m| m.as_str().to_string()).unwrap_or_default(),
                });
            }
        }
    }
    Ok(out)
}