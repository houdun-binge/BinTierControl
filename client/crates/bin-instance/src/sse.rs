//! 增量 SSE 解析器：只关心事件名与是否有数据，不把内容展示给界面。
//!
//! 支持 LF / CRLF / CR 行结束符、注释心跳、多行 data、跨任意字节块（含
//! UTF-8 字符被拆开）与行/数据上限，畸形输入不会 panic。

const MAX_LINE_BYTES: usize = 64 * 1024;
const MAX_DATA_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
    pub id: Option<String>,
    pub retry: Option<u64>,
}

#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    event_type: String,
    data: Vec<String>,
    data_bytes: usize,
    last_event_id: Option<String>,
    retry: Option<u64>,
    skip_lf: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        let mut out = Vec::new();
        if bytes.is_empty() {
            return out;
        }
        let mut start = 0usize;
        if self.skip_lf {
            self.skip_lf = false;
            if bytes[0] == b'\n' {
                start = 1;
            }
        }
        self.buf.extend_from_slice(&bytes[start..]);
        loop {
            let Some(pos) = self
                .buf
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
            else {
                if self.buf.len() > MAX_LINE_BYTES {
                    // 超长无换行的垃圾输入：丢弃，避免内存无限增长。
                    self.buf.clear();
                    self.event_type.clear();
                    self.data.clear();
                    self.data_bytes = 0;
                }
                break;
            };
            let line: Vec<u8> = self.buf.drain(..pos).collect();
            let term = self.buf.remove(0);
            if term == b'\r' {
                if self.buf.first() == Some(&b'\n') {
                    self.buf.remove(0);
                } else if self.buf.is_empty() {
                    // 下一块可能以 \n 开头，构成 CRLF。
                    self.skip_lf = true;
                }
            }
            let line = String::from_utf8_lossy(&line);
            self.process_line(&line, &mut out);
        }
        out
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            let event_was_set = !self.event_type.is_empty();
            let event = if event_was_set {
                std::mem::take(&mut self.event_type)
            } else {
                "message".to_string()
            };
            let data = if self.data.is_empty() {
                String::new()
            } else {
                std::mem::take(&mut self.data).join("\n")
            };
            self.data_bytes = 0;
            if event_was_set || !data.is_empty() {
                out.push(SseEvent {
                    event,
                    data,
                    id: self.last_event_id.clone(),
                    retry: self.retry.take(),
                });
            } else {
                self.retry = None;
            }
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, raw_value) = match line.split_once(':') {
            Some((f, v)) => (f, v),
            None => (line, ""),
        };
        let value = raw_value.strip_prefix(' ').unwrap_or(raw_value);
        match field {
            "event" => self.event_type = value.to_string(),
            "data" => {
                if self.data_bytes + value.len() + 1 <= MAX_DATA_BYTES {
                    self.data_bytes += value.len() + 1;
                    self.data.push(value.to_string());
                }
            }
            "id" => {
                if !value.contains('\0') {
                    self.last_event_id = Some(value.to_string());
                }
            }
            "retry" => {
                if let Ok(ms) = value.parse::<u64>() {
                    self.retry = Some(ms);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events_and_comments_across_arbitrary_chunks() {
        let raw = "event: ready\ndata: {}\n\n: keep-alive\n\nevent: friends\ndata: {\"revision\":1}\n\n";
        let bytes = raw.as_bytes();
        let mut parser = SseParser::new();
        let mut events = Vec::new();
        for chunk in bytes.chunks(3) {
            events.extend(parser.feed(chunk));
        }
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event, "ready");
        assert_eq!(events[0].data, "{}");
        assert_eq!(events[1].event, "friends");
        assert_eq!(events[1].data, "{\"revision\":1}");
    }

    #[test]
    fn handles_crlf_split_between_chunks_and_multiline_data() {
        let mut parser = SseParser::new();
        assert!(parser.feed(b"event: friends\r").is_empty());
        let events = parser.feed(b"\ndata: line1\r\ndata: line2\r\n\r\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, "friends");
        assert_eq!(events[0].data, "line1\nline2");
    }

    #[test]
    fn parses_id_retry_and_ignores_unknown_fields() {
        let mut parser = SseParser::new();
        let events = parser.feed(
            b"id: 42\nretry: 5000\nfoo: bar\nevent: rooms\ndata: x\n\n",
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id.as_deref(), Some("42"));
        assert_eq!(events[0].retry, Some(5000));
        assert_eq!(events[0].event, "rooms");
        assert_eq!(parser.last_event_id(), Some("42"));
    }

    #[test]
    fn utf8_split_across_chunks_and_bare_cr_lines() {
        let text = "event: notifications\ndata: 中文\n\n".as_bytes();
        let split = text.iter().position(|&b| b >= 0x80).unwrap() + 1;
        let mut parser = SseParser::new();
        assert!(parser.feed(&text[..split]).is_empty());
        let events = parser.feed(&text[split..]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "中文");

        let mut parser = SseParser::new();
        let events = parser.feed(b"event: resync\rdata: {}\r\r");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, "resync");
    }

    #[test]
    fn oversized_line_is_discarded_without_panicking() {
        let mut parser = SseParser::new();
        let junk = vec![b'a'; MAX_LINE_BYTES + 10];
        assert!(parser.feed(&junk).is_empty());
        let events = parser.feed(b"\n\nevent: ready\ndata: {}\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, "ready");
    }
}