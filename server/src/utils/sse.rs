use bytes::{BufMut, Bytes, BytesMut};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::SseResponseConfig;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SseEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    pub data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry: Option<u32>,
}

impl SseEvent {
    pub fn to_bytes(&self) -> BytesMut {
        let mut buffer = BytesMut::new();

        if let Some(id) = &self.id {
            buffer.put_slice(b"id: ");
            buffer.put_slice(id.as_bytes());
            buffer.put_u8(b'\n');
        }

        if let Some(event) = &self.event {
            buffer.put_slice(b"event: ");
            buffer.put_slice(event.as_bytes());
            buffer.put_u8(b'\n');
        }

        if let Some(retry) = self.retry {
            buffer.put_slice(b"retry: ");
            buffer.put_slice(retry.to_string().as_bytes());
            buffer.put_u8(b'\n');
        }

        if !self.data.is_empty() {
            for line in self.data.split('\n') {
                buffer.put_slice(b"data: ");
                buffer.put_slice(line.as_bytes());
                buffer.put_u8(b'\n');
            }
        }

        buffer.put_u8(b'\n');
        buffer
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SseFrame {
    Event(SseEvent),
    NonDispatch,
}

/// One blank-line-terminated SSE record and its logical parser result.
///
/// `raw` contains the exact application bytes received for the record,
/// including the UTF-8 BOM on the first record (when present), every line
/// terminator, and the terminating blank line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseRawRecord {
    pub raw: Bytes,
    pub frame: SseFrame,
}

/// An item produced while normally finishing an SSE parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SseNormalFinishItem {
    Record(SseRawRecord),
    /// Exact valid bytes read at EOF that did not form a complete record.
    Tail(Bytes),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SseBodyPrefixDecision {
    pub accepted_prefix_bytes: usize,
    pub limit_exceeded: bool,
}

/// Per-request, per-direction application-byte hard-limit counter.
///
/// Upstream callers use [`Self::take_prefix`] before parsing a reqwest chunk.
/// Downstream callers use [`Self::try_accept_unit`] after serializing one
/// complete event. A counter is terminal after it observes an excess byte or
/// rejects a complete unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseBodyLimitCounter {
    limit_bytes: usize,
    accepted_bytes: usize,
    exceeded: bool,
}

impl SseBodyLimitCounter {
    pub const fn new(limit_bytes: usize) -> Self {
        Self {
            limit_bytes,
            accepted_bytes: 0,
            exceeded: false,
        }
    }

    pub const fn limit_bytes(&self) -> usize {
        self.limit_bytes
    }

    pub const fn accepted_bytes(&self) -> usize {
        self.accepted_bytes
    }

    pub const fn exceeded(&self) -> bool {
        self.exceeded
    }

    /// Accepts at most the remaining prefix of a transport chunk.
    ///
    /// A chunk ending exactly at the limit is accepted. The counter reports
    /// exhaustion only after a later non-empty chunk supplies the first byte
    /// beyond the limit.
    pub fn take_prefix(&mut self, chunk_bytes: usize) -> SseBodyPrefixDecision {
        if self.exceeded {
            return SseBodyPrefixDecision {
                accepted_prefix_bytes: 0,
                limit_exceeded: true,
            };
        }

        let remaining = self.limit_bytes.saturating_sub(self.accepted_bytes);
        let accepted_prefix_bytes = chunk_bytes.min(remaining);
        self.accepted_bytes += accepted_prefix_bytes;
        let limit_exceeded = chunk_bytes > remaining;
        self.exceeded = limit_exceeded;

        SseBodyPrefixDecision {
            accepted_prefix_bytes,
            limit_exceeded,
        }
    }

    /// Atomically admits or rejects one complete serialized SSE unit.
    pub fn try_accept_unit(&mut self, unit_bytes: usize) -> bool {
        if self.exceeded {
            return false;
        }

        let remaining = self.limit_bytes.saturating_sub(self.accepted_bytes);
        if unit_bytes > remaining {
            self.exceeded = true;
            return false;
        }

        self.accepted_bytes += unit_bytes;
        true
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SseParseError {
    #[error("SSE stream contains invalid UTF-8")]
    InvalidUtf8,
    #[error("SSE line exceeded {limit_bytes} bytes (observed at least {observed_bytes})")]
    LineLimitExceeded {
        limit_bytes: usize,
        observed_bytes: usize,
    },
    #[error("SSE event exceeded {limit_bytes} bytes (observed at least {observed_bytes})")]
    EventLimitExceeded {
        limit_bytes: usize,
        observed_bytes: usize,
    },
    #[error(
        "SSE retained buffer exceeded {limit_bytes} bytes (observed at least {observed_bytes})"
    )]
    BufferLimitExceeded {
        limit_bytes: usize,
        observed_bytes: usize,
    },
    #[error("SSE frame count exceeded {limit_frames} frames (observed at least {observed_frames})")]
    FrameCountLimitExceeded {
        limit_frames: u64,
        observed_frames: u64,
    },
    #[error("SSE parser was fed after EOF")]
    FeedAfterFinish,
}

#[derive(Debug)]
pub struct SseParser {
    limits: SseResponseConfig,
    /// Exact bytes retained for the current record and any later records
    /// already present in the most recently appended chunk.
    buffer: BytesMut,
    /// Start of the next logical line within `buffer`.
    line_cursor: usize,
    /// BOM bytes retained in `buffer` but excluded from logical SSE limits.
    raw_prefix_bytes: usize,
    current_event: SseEvent,
    current_event_bytes: usize,
    current_has_data: bool,
    frame_count: u64,
    is_start: bool,
    finishing: bool,
    finished: bool,
}

impl SseParser {
    pub fn new(limits: SseResponseConfig) -> Self {
        Self {
            limits,
            buffer: BytesMut::new(),
            line_cursor: 0,
            raw_prefix_bytes: 0,
            current_event: SseEvent::default(),
            current_event_bytes: 0,
            current_has_data: false,
            frame_count: 0,
            is_start: true,
            finishing: false,
            finished: false,
        }
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Result<Option<SseFrame>, SseParseError> {
        Ok(self.feed_raw(chunk)?.map(|record| record.frame))
    }

    pub fn feed_raw(&mut self, chunk: &[u8]) -> Result<Option<SseRawRecord>, SseParseError> {
        if self.finishing || self.finished {
            return Err(SseParseError::FeedAfterFinish);
        }
        self.append_chunk(chunk)?;
        if !self.resolve_bom(false)? {
            return Ok(None);
        }
        self.next_record(false)
    }

    pub fn finish(&mut self) -> Result<Option<SseFrame>, SseParseError> {
        match self.finish_raw()? {
            Some(SseNormalFinishItem::Record(record)) => Ok(Some(record.frame)),
            Some(SseNormalFinishItem::Tail(_)) | None => Ok(None),
        }
    }

    /// Finishes at normal upstream EOF, yielding all complete records first
    /// and then the exact remaining tail once. Call until it returns `None`.
    pub fn finish_raw(&mut self) -> Result<Option<SseNormalFinishItem>, SseParseError> {
        if self.finished {
            return Ok(None);
        }
        self.finishing = true;
        self.resolve_bom(true)?;
        if let Some(record) = self.next_record(true)? {
            return Ok(Some(SseNormalFinishItem::Record(record)));
        }

        if std::str::from_utf8(&self.buffer).is_err() {
            return Err(SseParseError::InvalidUtf8);
        }
        let tail = self.buffer.split().freeze();
        self.reset_current_record();
        self.finished = true;

        if tail.is_empty() {
            Ok(None)
        } else {
            Ok(Some(SseNormalFinishItem::Tail(tail)))
        }
    }

    /// Terminates parsing abnormally and intentionally discards the pending
    /// unclosed record. No EOF tail can be observed after this call.
    pub fn finish_abnormally(&mut self) {
        self.buffer.clear();
        self.reset_current_record();
        self.finishing = true;
        self.finished = true;
    }

    fn reset_current_record(&mut self) {
        self.line_cursor = 0;
        self.raw_prefix_bytes = 0;
        self.current_event = SseEvent::default();
        self.current_event_bytes = 0;
        self.current_has_data = false;
    }

    pub const fn frame_count(&self) -> u64 {
        self.frame_count
    }

    fn append_chunk(&mut self, chunk: &[u8]) -> Result<(), SseParseError> {
        let retained = self
            .buffer
            .len()
            .saturating_sub(self.raw_prefix_bytes)
            .checked_add(chunk.len())
            .unwrap_or(usize::MAX);
        if retained > self.limits.buffer_limit_bytes {
            return Err(SseParseError::BufferLimitExceeded {
                limit_bytes: self.limits.buffer_limit_bytes,
                observed_bytes: self.limits.buffer_limit_bytes.saturating_add(1),
            });
        }
        self.buffer.extend_from_slice(chunk);
        Ok(())
    }

    fn resolve_bom(&mut self, eof: bool) -> Result<bool, SseParseError> {
        if !self.is_start {
            return Ok(true);
        }
        const BOM: &[u8; 3] = b"\xef\xbb\xbf";
        if self.buffer.len() < BOM.len()
            && self.buffer.as_ref() == &BOM[..self.buffer.len()]
            && !eof
        {
            return Ok(false);
        }
        if self.buffer.starts_with(BOM) {
            self.raw_prefix_bytes = BOM.len();
            self.line_cursor = BOM.len();
        }
        self.is_start = false;
        Ok(true)
    }

    fn next_record(&mut self, eof: bool) -> Result<Option<SseRawRecord>, SseParseError> {
        loop {
            let Some((line_end, terminator_bytes)) = self.next_line_boundary(eof) else {
                self.enforce_pending_line_limit()?;
                return Ok(None);
            };
            if line_end > self.limits.line_limit_bytes {
                return Err(SseParseError::LineLimitExceeded {
                    limit_bytes: self.limits.line_limit_bytes,
                    observed_bytes: self.limits.line_limit_bytes.saturating_add(1),
                });
            }
            let consumed = line_end.checked_add(terminator_bytes).unwrap_or(usize::MAX);
            let event_bytes = self
                .current_event_bytes
                .checked_add(consumed)
                .unwrap_or(usize::MAX);
            if event_bytes > self.limits.event_limit_bytes {
                return Err(SseParseError::EventLimitExceeded {
                    limit_bytes: self.limits.event_limit_bytes,
                    observed_bytes: self.limits.event_limit_bytes.saturating_add(1),
                });
            }

            let line_start = self.line_cursor;
            let line_end_absolute =
                line_start
                    .checked_add(line_end)
                    .ok_or(SseParseError::BufferLimitExceeded {
                        limit_bytes: self.limits.buffer_limit_bytes,
                        observed_bytes: self.limits.buffer_limit_bytes.saturating_add(1),
                    })?;
            let record_end = line_end_absolute.checked_add(terminator_bytes).ok_or(
                SseParseError::BufferLimitExceeded {
                    limit_bytes: self.limits.buffer_limit_bytes,
                    observed_bytes: self.limits.buffer_limit_bytes.saturating_add(1),
                },
            )?;
            let line = std::str::from_utf8(&self.buffer[line_start..line_end_absolute])
                .map_err(|_| SseParseError::InvalidUtf8)?;
            self.current_event_bytes = event_bytes;
            self.line_cursor = record_end;

            if line.is_empty() {
                self.frame_count = self.frame_count.checked_add(1).unwrap_or(u64::MAX);
                if self.frame_count > self.limits.frame_count_limit {
                    return Err(SseParseError::FrameCountLimitExceeded {
                        limit_frames: self.limits.frame_count_limit,
                        observed_frames: self.limits.frame_count_limit.saturating_add(1),
                    });
                }
                let event = std::mem::take(&mut self.current_event);
                let dispatch = self.current_has_data;
                let frame = if dispatch {
                    SseFrame::Event(event)
                } else {
                    SseFrame::NonDispatch
                };
                let raw = self.buffer.split_to(record_end).freeze();
                self.reset_current_record();
                return Ok(Some(SseRawRecord { raw, frame }));
            }
            parse_line(&mut self.current_event, &mut self.current_has_data, line);
        }
    }

    fn next_line_boundary(&self, eof: bool) -> Option<(usize, usize)> {
        let pending = &self.buffer[self.line_cursor..];
        for (index, byte) in pending.iter().copied().enumerate() {
            match byte {
                b'\n' => return Some((index, 1)),
                b'\r' if index + 1 < pending.len() => {
                    return Some((index, if pending[index + 1] == b'\n' { 2 } else { 1 }));
                }
                b'\r' if eof => return Some((index, 1)),
                b'\r' => return None,
                _ => {}
            }
        }
        None
    }

    fn enforce_pending_line_limit(&self) -> Result<(), SseParseError> {
        let pending_line_bytes = self.buffer[self.line_cursor..]
            .iter()
            .position(|byte| *byte == b'\r')
            .unwrap_or(self.buffer.len().saturating_sub(self.line_cursor));
        if pending_line_bytes > self.limits.line_limit_bytes {
            return Err(SseParseError::LineLimitExceeded {
                limit_bytes: self.limits.line_limit_bytes,
                observed_bytes: self.limits.line_limit_bytes.saturating_add(1),
            });
        }
        Ok(())
    }
}

fn parse_line(current_event: &mut SseEvent, current_has_data: &mut bool, line: &str) {
    if line.starts_with(':') {
        return; // Ignore comments
    }

    let (field, value) = if let Some((f, v)) = line.split_once(':') {
        (f, v)
    } else {
        (line, "") // Field with no value
    };

    // Remove leading space from value if present
    let value = if let Some(value) = value.strip_prefix(' ') {
        value
    } else {
        value
    };

    match field {
        "event" => current_event.event = Some(value.to_string()),
        "data" => {
            let had_data = *current_has_data;
            *current_has_data = true;
            if had_data {
                current_event.data.push('\n');
            }
            current_event.data.push_str(value);
        }
        "id" => {
            if !value.contains('\0') {
                current_event.id = Some(value.to_string());
            }
        }
        "retry" => {
            if let Ok(retry) = value.trim().parse::<u32>() {
                current_event.retry = Some(retry);
            }
        }
        _ => {} // Ignore unknown fields
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(line: usize, event: usize, buffer: usize, frames: u64) -> SseResponseConfig {
        SseResponseConfig {
            line_limit_bytes: line,
            event_limit_bytes: event,
            buffer_limit_bytes: buffer,
            frame_count_limit: frames,
            ..SseResponseConfig::default()
        }
    }

    fn generous_limits() -> SseResponseConfig {
        limits(1024, 4096, 8192, 1024)
    }

    fn drain_feed(
        parser: &mut SseParser,
        chunk: &[u8],
        frames: &mut Vec<SseFrame>,
    ) -> Result<(), SseParseError> {
        let mut next = parser.feed(chunk)?;
        while let Some(frame) = next {
            frames.push(frame);
            next = parser.feed(&[])?;
        }
        Ok(())
    }

    fn collect(
        chunks: &[&[u8]],
        limits: SseResponseConfig,
    ) -> Result<Vec<SseFrame>, SseParseError> {
        let mut parser = SseParser::new(limits);
        let mut frames = Vec::new();
        for chunk in chunks {
            drain_feed(&mut parser, chunk, &mut frames)?;
        }
        while let Some(frame) = parser.finish()? {
            frames.push(frame);
        }
        Ok(frames)
    }

    fn drain_raw_feed(
        parser: &mut SseParser,
        chunk: &[u8],
        records: &mut Vec<SseRawRecord>,
    ) -> Result<(), SseParseError> {
        let mut next = parser.feed_raw(chunk)?;
        while let Some(record) = next {
            records.push(record);
            next = parser.feed_raw(&[])?;
        }
        Ok(())
    }

    fn collect_raw(
        chunks: &[&[u8]],
        limits: SseResponseConfig,
    ) -> Result<(Vec<SseRawRecord>, Bytes), SseParseError> {
        let mut parser = SseParser::new(limits);
        let mut records = Vec::new();
        for chunk in chunks {
            drain_raw_feed(&mut parser, chunk, &mut records)?;
        }

        let mut tail = Bytes::new();
        while let Some(item) = parser.finish_raw()? {
            match item {
                SseNormalFinishItem::Record(record) => records.push(record),
                SseNormalFinishItem::Tail(value) => {
                    assert!(tail.is_empty(), "normal EOF tail must be emitted once");
                    tail = value;
                }
            }
        }
        Ok((records, tail))
    }

    fn events(frames: &[SseFrame]) -> Vec<&SseEvent> {
        frames
            .iter()
            .filter_map(|frame| match frame {
                SseFrame::Event(event) => Some(event),
                SseFrame::NonDispatch => None,
            })
            .collect()
    }

    #[test]
    fn valid_fields_comments_multiline_bom_and_line_endings_are_preserved() {
        let input = b"\xef\xbb\xbf: comment\r\nid: 123\revent: update\nretry: 1000\r\ndata: line1\ndata: line2\r\n\r\n";
        let frames = collect(&[input], generous_limits()).unwrap();
        let parsed = events(&frames);
        assert_eq!(frames.len(), 1);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id.as_deref(), Some("123"));
        assert_eq!(parsed[0].event.as_deref(), Some("update"));
        assert_eq!(parsed[0].retry, Some(1000));
        assert_eq!(parsed[0].data, "line1\nline2");
    }

    #[test]
    fn raw_records_preserve_bom_non_dispatch_fields_empty_records_and_line_endings() {
        let input = b"\xef\xbb\xbf: comment\r\nunknown: keep\rid: 7\nretry: 42\r\n\r\n\ndata: hello\r\rretry: 9\n";
        let (records, tail) = collect_raw(&[input], generous_limits()).unwrap();

        assert_eq!(records.len(), 3);
        assert_eq!(
            records[0].raw,
            Bytes::from_static(b"\xef\xbb\xbf: comment\r\nunknown: keep\rid: 7\nretry: 42\r\n\r\n")
        );
        assert!(matches!(records[0].frame, SseFrame::NonDispatch));
        assert_eq!(records[1].raw, Bytes::from_static(b"\n"));
        assert!(matches!(records[1].frame, SseFrame::NonDispatch));
        assert_eq!(records[2].raw, Bytes::from_static(b"data: hello\r\r"));
        assert!(matches!(&records[2].frame, SseFrame::Event(event) if event.data == "hello"));
        assert_eq!(tail, Bytes::from_static(b"retry: 9\n"));

        let reconstructed = records
            .iter()
            .flat_map(|record| record.raw.iter().copied())
            .chain(tail.iter().copied())
            .collect::<Vec<_>>();
        assert_eq!(reconstructed, input);
    }

    #[test]
    fn raw_record_order_and_bytes_are_invariant_across_chunk_boundaries() {
        let input =
            b"\xef\xbb\xbfdata: one\r\n\r\n: comment\n\nid: only\r\rdata: three\n\npartial: tail";
        let whole = collect_raw(&[input], generous_limits()).unwrap();
        let single_byte_chunks = input.iter().map(std::slice::from_ref).collect::<Vec<_>>();
        let split = collect_raw(&single_byte_chunks, generous_limits()).unwrap();

        assert_eq!(split, whole);
        assert_eq!(whole.0.len(), 4);
        assert!(matches!(&whole.0[0].frame, SseFrame::Event(event) if event.data == "one"));
        assert!(
            whole.0[1..3]
                .iter()
                .all(|record| matches!(record.frame, SseFrame::NonDispatch))
        );
        assert!(matches!(&whole.0[3].frame, SseFrame::Event(event) if event.data == "three"));
        assert_eq!(whole.1, Bytes::from_static(b"partial: tail"));
    }

    #[test]
    fn normal_finish_returns_exact_tail_and_abnormal_finish_discards_it() {
        let input = b"data: complete\n\ndata: pending\n";
        let (records, tail) = collect_raw(&[input], generous_limits()).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(tail, Bytes::from_static(b"data: pending\n"));

        let mut parser = SseParser::new(generous_limits());
        let mut records = Vec::new();
        drain_raw_feed(&mut parser, input, &mut records).unwrap();
        parser.finish_abnormally();
        assert_eq!(parser.finish_raw().unwrap(), None);
        assert_eq!(records.len(), 1);
        assert_eq!(
            parser.feed_raw(b"data: late\n\n"),
            Err(SseParseError::FeedAfterFinish)
        );
    }

    #[test]
    fn body_limit_prefix_and_atomic_unit_algorithms_preserve_sse_units() {
        let complete = b"data: one\n\n";
        let crossing = b"data: unfinished\n\n";

        let mut exact_upstream_limit = SseBodyLimitCounter::new(complete.len());
        assert_eq!(
            exact_upstream_limit.take_prefix(complete.len()),
            SseBodyPrefixDecision {
                accepted_prefix_bytes: complete.len(),
                limit_exceeded: false,
            }
        );
        let (exact_records, exact_tail) =
            collect_raw(&[complete], generous_limits()).expect("exact-limit record should parse");
        assert_eq!(exact_records.len(), 1);
        assert!(exact_tail.is_empty());
        assert_eq!(
            exact_upstream_limit.take_prefix(1),
            SseBodyPrefixDecision {
                accepted_prefix_bytes: 0,
                limit_exceeded: true,
            }
        );

        let limit = complete.len() + 5;
        let mut upstream_limit = SseBodyLimitCounter::new(limit);
        let mut parser = SseParser::new(generous_limits());
        let mut records = Vec::new();

        let decision = upstream_limit.take_prefix(complete.len());
        assert_eq!(decision.accepted_prefix_bytes, complete.len());
        assert!(!decision.limit_exceeded);
        drain_raw_feed(
            &mut parser,
            &complete[..decision.accepted_prefix_bytes],
            &mut records,
        )
        .unwrap();

        let decision = upstream_limit.take_prefix(crossing.len());
        assert_eq!(decision.accepted_prefix_bytes, 5);
        assert!(decision.limit_exceeded);
        drain_raw_feed(
            &mut parser,
            &crossing[..decision.accepted_prefix_bytes],
            &mut records,
        )
        .unwrap();
        parser.finish_abnormally();

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].raw.as_ref(), complete);
        assert_eq!(upstream_limit.accepted_bytes(), limit);
        assert!(upstream_limit.exceeded());
        assert_eq!(
            upstream_limit.take_prefix(1),
            SseBodyPrefixDecision {
                accepted_prefix_bytes: 0,
                limit_exceeded: true,
            }
        );

        let mut downstream_limit = SseBodyLimitCounter::new(complete.len());
        assert!(downstream_limit.try_accept_unit(complete.len()));
        assert_eq!(downstream_limit.accepted_bytes(), complete.len());
        assert!(!downstream_limit.exceeded());
        assert!(!downstream_limit.try_accept_unit(1));
        assert!(downstream_limit.exceeded());

        let mut reject_whole = SseBodyLimitCounter::new(complete.len() - 1);
        assert!(!reject_whole.try_accept_unit(complete.len()));
        assert_eq!(reject_whole.accepted_bytes(), 0);
    }

    #[test]
    fn every_blank_line_counts_a_frame_but_only_data_fields_dispatch() {
        let input = b":comment\n\nunknown: value\n\nid: 1\n\ndata:\n\ndata: value\n\n\n";
        let frames = collect(&[input], generous_limits()).unwrap();
        assert_eq!(frames.len(), 6);
        assert!(matches!(frames[0], SseFrame::NonDispatch));
        assert!(matches!(frames[1], SseFrame::NonDispatch));
        assert!(matches!(frames[2], SseFrame::NonDispatch));
        assert!(matches!(&frames[3], SseFrame::Event(event) if event.data.is_empty()));
        assert!(matches!(&frames[4], SseFrame::Event(event) if event.data == "value"));
        assert!(matches!(frames[5], SseFrame::NonDispatch));
    }

    #[test]
    fn split_bom_crlf_and_utf8_codepoint_are_chunk_invariant() {
        let chunks: Vec<&[u8]> = vec![
            &[0xef],
            &[0xbb],
            &[0xbf, b'd', b'a', b't', b'a', b':', b' '],
            &[0xf0, 0x9f],
            &[0x9a, 0x80, b'\r'],
            &[b'\n', b'\r'],
            &[b'\n'],
        ];
        let frames = collect(&chunks, generous_limits()).unwrap();
        assert!(matches!(&frames[0], SseFrame::Event(event) if event.data == "🚀"));
    }

    #[test]
    fn invalid_utf8_fails_in_line_across_chunks_and_at_eof_without_replacement() {
        assert_eq!(
            collect(&[b"data: \xff\n\n"], generous_limits()),
            Err(SseParseError::InvalidUtf8)
        );
        assert_eq!(
            collect(&[b"data: \xf0\x9f", b"x\n\n"], generous_limits()),
            Err(SseParseError::InvalidUtf8)
        );
        assert_eq!(
            collect(&[b"data: \xf0\x9f"], generous_limits()),
            Err(SseParseError::InvalidUtf8)
        );
    }

    #[test]
    fn line_event_buffer_and_frame_limits_allow_exact_and_reject_plus_one() {
        assert!(collect(&[b"data:x\n\n"], limits(6, 8, 8, 1)).is_ok());
        assert_eq!(
            collect(&[b"data:xx\n\n"], limits(6, 9, 9, 1)),
            Err(SseParseError::LineLimitExceeded {
                limit_bytes: 6,
                observed_bytes: 7,
            })
        );

        assert!(collect(&[b"data:x\n\n"], limits(6, 8, 8, 1)).is_ok());
        assert_eq!(
            collect(&[b"data:xx\n\n"], limits(7, 8, 9, 1)),
            Err(SseParseError::EventLimitExceeded {
                limit_bytes: 8,
                observed_bytes: 9,
            })
        );

        let mut parser = SseParser::new(limits(6, 6, 6, 1));
        assert_eq!(parser.feed(b"data:x").unwrap(), None);
        let mut parser = SseParser::new(limits(7, 7, 6, 1));
        assert_eq!(
            parser.feed(b"data:xx"),
            Err(SseParseError::BufferLimitExceeded {
                limit_bytes: 6,
                observed_bytes: 7,
            })
        );

        assert_eq!(collect(&[b"\n\n"], limits(1, 1, 2, 2)).unwrap().len(), 2);
        assert_eq!(
            collect(&[b"\n\n\n"], limits(1, 1, 3, 2)),
            Err(SseParseError::FrameCountLimitExceeded {
                limit_frames: 2,
                observed_frames: 3,
            })
        );
    }

    #[test]
    fn terminators_count_toward_event_and_retained_limits() {
        assert!(collect(&[b"data:x\r\n\r\n"], limits(6, 10, 10, 1)).is_ok());
        assert_eq!(
            collect(&[b"data:x\r\n\r\n"], limits(6, 9, 10, 1)),
            Err(SseParseError::EventLimitExceeded {
                limit_bytes: 9,
                observed_bytes: 10,
            })
        );
    }

    #[test]
    fn eof_drops_unterminated_event_but_terminal_cr_can_complete_a_blank_line() {
        assert!(events(&collect(&[b"data: value\n"], generous_limits()).unwrap()).is_empty());
        let frames = collect(&[b"data: value\r\r"], generous_limits()).unwrap();
        assert!(matches!(&frames[0], SseFrame::Event(event) if event.data == "value"));
        let frames = collect(&[b"data: value\n\n"], generous_limits()).unwrap();
        assert!(matches!(&frames[0], SseFrame::Event(event) if event.data == "value"));
    }

    #[test]
    fn whole_single_byte_and_fixed_random_splits_have_identical_results() {
        let input = b"data: one\n\n:comment\n\ndata: two\ndata: three\r\n\r\n";
        let whole = collect(&[input], generous_limits()).unwrap();
        let single = input.iter().map(std::slice::from_ref).collect::<Vec<_>>();
        assert_eq!(collect(&single, generous_limits()).unwrap(), whole);

        let mut chunks = Vec::new();
        let mut offset = 0;
        let widths = [3usize, 1, 7, 2, 5];
        let mut index = 0;
        while offset < input.len() {
            let end = (offset + widths[index % widths.len()]).min(input.len());
            chunks.push(&input[offset..end]);
            offset = end;
            index += 1;
        }
        assert_eq!(collect(&chunks, generous_limits()).unwrap(), whole);

        let invalid = b"data: valid\ndata: \xf0\x9fbroken\n\n";
        let whole_error = collect(&[invalid], generous_limits()).unwrap_err();
        let single = invalid.iter().map(std::slice::from_ref).collect::<Vec<_>>();
        assert_eq!(
            collect(&single, generous_limits()).unwrap_err(),
            whole_error
        );
    }

    #[test]
    fn feed_and_finish_each_deliver_at_most_one_frame_per_call() {
        let mut parser = SseParser::new(generous_limits());
        assert!(matches!(
            parser.feed(b"data: one\n\ndata: two\n\n").unwrap(),
            Some(SseFrame::Event(_))
        ));
        assert!(matches!(
            parser.feed(&[]).unwrap(),
            Some(SseFrame::Event(_))
        ));
        assert_eq!(parser.feed(&[]).unwrap(), None);
        assert_eq!(parser.finish().unwrap(), None);
        assert_eq!(parser.frame_count(), 2);
        assert_eq!(
            parser.feed(b"data: late\n\n"),
            Err(SseParseError::FeedAfterFinish)
        );
    }

    #[test]
    fn test_event_to_bytes() {
        let event = SseEvent {
            id: Some("1".to_string()),
            event: Some("message".to_string()),
            data: "hello\nworld".to_string(),
            retry: Some(123),
        };

        let expected = "id: 1\nevent: message\nretry: 123\ndata: hello\ndata: world\n\n";
        assert_eq!(event.to_bytes(), expected.as_bytes());
    }
}
