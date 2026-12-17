//! 日志尾部读取。
//!
//! `easytier-core` 的日志会持续增长，不能整文件读进内存。这里从文件末尾
//! 反向读固定大小的窗口（默认 256 KiB），再按行切分取末尾 N 行。
//! 对 UI 的「查看日志」够用，也足够便宜。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const WINDOW_BYTES: u64 = 256 * 1024;
pub const DEFAULT_LINES: usize = 200;
pub const MAX_LINES: usize = 5_000;

/// 读取末尾 `max_lines` 行。返回 `(lines, truncated)`。
pub fn tail_lines(path: &Path, max_lines: usize) -> std::io::Result<(Vec<String>, bool)> {
    let want = max_lines.clamp(1, MAX_LINES);
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(WINDOW_BYTES);

    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut buf = Vec::with_capacity(WINDOW_BYTES as usize);
    file.take(WINDOW_BYTES).read_to_end(&mut buf)?;

    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.split('\n').collect();

    // 从中间截断时，第一行大概率是半行，丢掉。
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    // 末尾换行会产生一个空元素。
    if lines.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        lines.pop();
    }

    let total = lines.len();
    let truncated = total > want || start > 0;
    let from = total.saturating_sub(want);
    let out = lines[from..]
        .iter()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    Ok((out, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_file(name: &str, body: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("bintier-tail-{}-{name}.log", std::process::id()));
        let mut f = File::create(&p).unwrap();
        f.write_all(body.as_bytes()).unwrap();
        p
    }

    #[test]
    fn reads_last_lines_only() {
        let p = temp_file("simple", "a\nb\nc\nd\n");
        let (lines, truncated) = tail_lines(&p, 2).unwrap();
        assert_eq!(lines, vec!["c", "d"]);
        assert!(truncated);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn small_file_is_not_truncated() {
        let p = temp_file("small", "only\n");
        let (lines, truncated) = tail_lines(&p, 10).unwrap();
        assert_eq!(lines, vec!["only"]);
        assert!(!truncated);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn crlf_is_normalized() {
        let p = temp_file("crlf", "x\r\ny\r\n");
        let (lines, _) = tail_lines(&p, 10).unwrap();
        assert_eq!(lines, vec!["x", "y"]);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn big_file_reads_from_tail_window() {
        let mut body = String::new();
        for i in 0..20_000 {
            body.push_str(&format!("line {i:05} padding-padding-padding\n"));
        }
        let p = temp_file("big", &body);
        let (lines, truncated) = tail_lines(&p, 3).unwrap();
        assert_eq!(lines.len(), 3);
        assert!(truncated);
        assert!(lines[2].starts_with("line 19999"));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn empty_file_is_empty_not_error() {
        let p = temp_file("empty", "");
        let (lines, truncated) = tail_lines(&p, 5).unwrap();
        assert!(lines.is_empty());
        assert!(!truncated);
        let _ = std::fs::remove_file(p);
    }
}
