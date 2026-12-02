use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::super::{JsonOutputMode, json_text::wipe};
use super::budget::FrameBudget;
use super::{FragmentOutput, JsonFragments, StreamRestoreError, TextFragments};
use crate::SseEvent;
use cyder_domain::{
    enums::DownstreamProtocol,
    sensitive_content::{ProcessingError, RestoreMap, SensitiveText, limits::MAX_STREAM_UNITS},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Supplied from the existing SSE transport configuration. No new settings.
#[derive(Clone, Copy, Debug)]
pub struct StreamLimits {
    pub line_limit_bytes: usize,
    pub event_limit_bytes: usize,
    pub buffer_limit_bytes: usize,
    pub frame_count_limit: u64,
    pub upstream_body_limit_bytes: usize,
    pub downstream_body_limit_bytes: usize,
}
/// Events are ready for the existing downstream serializer/capture boundary.
/// Debug intentionally omits the events and their recovered plaintext.
pub struct StreamRestoration {
    pub events: Vec<SseEvent>,
    pub restorations: u64,
}
impl std::fmt::Debug for StreamRestoration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamRestoration")
            .field("events", &self.events.len())
            .field("restorations", &self.restorations)
            .finish()
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Field {
    Text,
    Reasoning,
    Refusal,
    Tool,
}
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum UnitKey {
    Openai(u64, Option<u64>, Field),
    OpenaiPart(u64, u64, Field),
    Anthropic(u64),
    Responses(SensitiveText, u64, Field),
    Gemini(u64, u64, Field),
    GeminiTool(u64, u64, Option<SensitiveText>),
}
impl UnitKey {
    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + match self {
                Self::Responses(item, ..) => item.capacity(),
                Self::GeminiTool(_, _, Some(id)) => id.capacity(),
                _ => 0,
            }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Json,
    Tool,
}
enum Fragments {
    Text(TextFragments),
    Json(JsonFragments),
}
impl Fragments {
    fn set_memory_limit(&mut self, limit: usize) -> Result<(), StreamRestoreError> {
        match self {
            Self::Text(s) if s.memory_usage() > limit => Err(StreamRestoreError::TemporaryBytes),
            Self::Text(_) => Ok(()),
            Self::Json(s) => s.set_memory_limit(limit),
        }
    }
    fn new(kind: Kind, temporary: usize) -> Self {
        match kind {
            Kind::Text => Self::Text(TextFragments::default()),
            Kind::Json | Kind::Tool => {
                Self::Json(JsonFragments::new(kind == Kind::Tool, temporary))
            }
        }
    }
    fn push(
        &mut self,
        text: &str,
        map: &RestoreMap,
        max: usize,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        match self {
            Self::Text(s) => s.push(text, map, max, cancel),
            Self::Json(s) => s.push(text, map, max, cancel),
        }
    }
    fn finish(
        &mut self,
        map: &RestoreMap,
        max: usize,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        match self {
            Self::Text(s) => s.finish(map, max, cancel),
            Self::Json(s) => s.finish(map, max, cancel),
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Self::Text(s) => s.memory_usage(),
            Self::Json(s) => s.memory_usage(),
        }
    }
}
pub(super) struct PrivateValue(pub Value);
impl Drop for PrivateValue {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
#[derive(Default)]
struct PrivateEvents(Vec<SseEvent>);
impl PrivateEvents {
    fn take(&mut self) -> Vec<SseEvent> {
        std::mem::take(&mut self.0)
    }
}
impl std::ops::Deref for PrivateEvents {
    type Target = Vec<SseEvent>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for PrivateEvents {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Drop for PrivateEvents {
    fn drop(&mut self) {
        for event in &mut self.0 {
            wipe_event(event);
        }
    }
}
fn wipe_event(event: &mut SseEvent) {
    use zeroize::Zeroize;
    event.data.zeroize();
    if let Some(id) = &mut event.id {
        id.zeroize();
    }
    if let Some(kind) = &mut event.event {
        kind.zeroize();
    }
}
pub(super) struct Template {
    pub value: PrivateValue,
    pub path: String,
    pub event: Option<String>,
}
impl Template {
    pub fn new(value: Value, path: String, event: Option<&str>) -> Self {
        Self {
            value: PrivateValue(value),
            path,
            event: event.map(str::to_owned),
        }
    }
    fn bytes(&self) -> Result<usize, StreamRestoreError> {
        Ok(value_memory(&self.value.0)
            + self.path.len()
            + self.event.as_ref().map_or(0, String::len))
    }
}
struct Unit {
    kind: Kind,
    fragments: Option<Fragments>,
    seen: Sha256,
    input_bytes: usize,
    restorations: u64,
    template: Option<Template>,
    metadata_bytes: usize,
    sequence: usize,
}
impl Drop for Unit {
    fn drop(&mut self) {
        // A SHA-256 partial block may contain raw fragment bytes.
        use zeroize::Zeroize;
        let (_, mut buffer) = std::mem::take(&mut self.seen).decompose();
        buffer.pad_with_zeros()[..].zeroize();
    }
}
pub(super) struct HeldGemini {
    pub key: UnitKey,
    pub part: u64,
    pub template: Template,
    pub signed: bool,
    pub bytes: usize,
    pub raw_part: SensitiveText,
}

/// Owned by one request. All errors poison the projection and release the map
/// and pending payloads; the transport owns the guarded failure semantics.
pub struct SensitiveStreamRestorer {
    pub(super) protocol: DownstreamProtocol,
    mapping: Option<Arc<RestoreMap>>,
    pub(super) mode: JsonOutputMode,
    pub(super) limits: StreamLimits,
    units: HashMap<UnitKey, Unit>,
    pub(super) opaque_anthropic: HashMap<u64, bool>,
    pub(super) anthropic_closed: HashSet<u64>,
    pub(super) held_gemini: Vec<HeldGemini>,
    pub(super) responses_indices: HashMap<SensitiveText, u64>,
    metadata_bytes: usize,
    input_bytes: usize,
    output_bytes: usize,
    input_frames: u64,
    output_frames: u64,
    restorations: u64,
    closed: bool,
    response_sequence: Option<u64>,
    pub(super) frame_budget: Option<FrameBudget>,
    frame_input_bytes: usize,
}
impl std::fmt::Debug for SensitiveStreamRestorer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SensitiveStreamRestorer")
            .field("active_units", &self.active_units())
            .field("buffered_bytes", &self.buffered_bytes())
            .field("closed", &self.closed)
            .finish()
    }
}
impl SensitiveStreamRestorer {
    pub fn new(
        protocol: DownstreamProtocol,
        mapping: Arc<RestoreMap>,
        mode: JsonOutputMode,
        limits: StreamLimits,
    ) -> Self {
        Self {
            protocol,
            mapping: Some(mapping),
            mode,
            limits,
            units: HashMap::new(),
            opaque_anthropic: HashMap::new(),
            anthropic_closed: HashSet::new(),
            held_gemini: Vec::new(),
            responses_indices: HashMap::new(),
            metadata_bytes: 0,
            input_bytes: 0,
            output_bytes: 0,
            input_frames: 0,
            output_frames: 0,
            restorations: 0,
            closed: false,
            response_sequence: None,
            frame_budget: None,
            frame_input_bytes: 0,
        }
    }
    pub fn active_units(&self) -> usize {
        self.units
            .iter()
            .filter(|(key, u)| u.fragments.is_some() && !matches!(key, UnitKey::Anthropic(_)))
            .count()
            + self
                .opaque_anthropic
                .keys()
                .filter(|id| !self.anthropic_closed.contains(id))
                .count()
            + self
                .held_gemini
                .iter()
                .map(|u| &u.key)
                .collect::<HashSet<_>>()
                .len()
    }
    pub fn buffered_bytes(&self) -> usize {
        self.metadata_bytes
            + self.frame_input_bytes
            + self
                .units
                .values()
                .filter_map(|u| u.fragments.as_ref())
                .map(Fragments::bytes)
                .sum::<usize>()
            + self.held_gemini.iter().map(|u| u.bytes).sum::<usize>()
            + (self.opaque_anthropic.len() + self.anthropic_closed.len()) * 64
            + self
                .responses_indices
                .keys()
                .map(|id| id.capacity() + 64)
                .sum::<usize>()
            + self.frame_budget.as_ref().map_or(0, FrameBudget::bytes)
    }
    pub fn restorations(&self) -> u64 {
        self.restorations
    }
    pub fn is_closed(&self) -> bool {
        self.closed
    }
    pub fn cancel(&mut self) {
        self.units = HashMap::new();
        self.held_gemini = Vec::new();
        self.opaque_anthropic = HashMap::new();
        self.anthropic_closed = HashSet::new();
        self.responses_indices = HashMap::new();
        self.frame_budget = None;
        self.frame_input_bytes = 0;
        self.metadata_bytes = 0;
        self.mapping = None;
        self.closed = true;
    }
    pub(super) fn text_kind(&self) -> Kind {
        if self.mode == JsonOutputMode::DeclaredJson {
            Kind::Json
        } else {
            Kind::Text
        }
    }
    pub(super) fn mapping_ref(&self) -> Result<&RestoreMap, StreamRestoreError> {
        self.mapping
            .as_deref()
            .ok_or(StreamRestoreError::Inconsistent)
    }
    pub(super) fn text_limits(&self) -> cyder_domain::sensitive_content::TextLimits {
        cyder_domain::sensitive_content::TextLimits {
            max_input_bytes: self.limits.event_limit_bytes,
            max_output_bytes: self.limits.event_limit_bytes,
        }
    }
    pub(super) fn add_restorations(&mut self, count: u64) -> Result<(), StreamRestoreError> {
        self.restorations = self
            .restorations
            .checked_add(count)
            .ok_or(StreamRestoreError::Inconsistent)?;
        Ok(())
    }
    pub(super) fn has_unit(&self, key: &UnitKey) -> bool {
        self.units.contains_key(key)
    }
    pub(super) fn response_item_seen(&self, item: &str) -> bool {
        self.units
            .keys()
            .any(|key| matches!(key, UnitKey::Responses(id, ..) if id.expose() == item))
    }
    pub(super) fn openai_choice_seen(&self, choice: u64) -> bool {
        self.units.keys().any(|key| matches!(key, UnitKey::Openai(c, ..) | UnitKey::OpenaiPart(c, ..) if *c == choice))
    }
    pub(super) fn check_buffer(&self, extra: usize) -> Result<(), StreamRestoreError> {
        if self
            .buffered_bytes()
            .checked_add(extra)
            .is_none_or(|n| n > self.limits.buffer_limit_bytes)
        {
            Err(StreamRestoreError::TemporaryBytes)
        } else {
            Ok(())
        }
    }
    pub(super) fn preflight_template(&self, source: &Value) -> Result<(), StreamRestoreError> {
        self.preflight_template_with_payload(source, 0)
    }
    pub(super) fn preflight_template_with_payload(
        &self,
        source: &Value,
        payload: usize,
    ) -> Result<(), StreamRestoreError> {
        let metadata = [
            "id",
            "object",
            "created",
            "model",
            "responseId",
            "modelVersion",
        ]
        .iter()
        .filter_map(|key| source.get(*key))
        .map(value_memory)
        .sum::<usize>();
        // Reserve the bounded skeleton and unit before copying wire metadata.
        // ensure_unit replaces this conservative estimate with owned capacities.
        self.check_buffer(metadata + 2048 + payload)
    }
    fn ensure_unit(
        &mut self,
        key: &UnitKey,
        kind: Kind,
        template: Option<Template>,
    ) -> Result<(), StreamRestoreError> {
        if let Some(unit) = self.units.get(key) {
            return if unit.kind == kind && unit.fragments.is_some() {
                Ok(())
            } else {
                Err(StreamRestoreError::Inconsistent)
            };
        }
        let counted = matches!(key, UnitKey::Anthropic(block) if self.opaque_anthropic.contains_key(block) && !self.anthropic_closed.contains(block));
        if !counted && self.active_units() >= MAX_STREAM_UNITS {
            return Err(StreamRestoreError::Units);
        }
        let metadata = key.bytes()
            + std::mem::size_of::<Unit>()
            + template.as_ref().map_or(Ok(0), Template::bytes)?;
        self.check_buffer(metadata)?;
        self.metadata_bytes += metadata;
        let sequence = self.units.len();
        self.units.insert(
            key.clone(),
            Unit {
                kind,
                fragments: Some(Fragments::new(kind, self.limits.buffer_limit_bytes)),
                seen: Sha256::new(),
                input_bytes: 0,
                restorations: 0,
                template,
                metadata_bytes: metadata,
                sequence,
            },
        );
        Ok(())
    }
    pub(super) fn push(
        &mut self,
        key: UnitKey,
        kind: Kind,
        text: &str,
        template: Option<Template>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        self.ensure_unit(&key, kind, template)?;
        let prior = self
            .units
            .get(&key)
            .and_then(|u| u.fragments.as_ref())
            .map_or(0, Fragments::bytes);
        let available = self
            .limits
            .buffer_limit_bytes
            .saturating_sub(self.buffered_bytes().saturating_sub(prior));
        let limit = self.fragment_limit();
        let map = self
            .mapping
            .as_ref()
            .ok_or(StreamRestoreError::Inconsistent)?;
        let unit = self
            .units
            .get_mut(&key)
            .ok_or(StreamRestoreError::Inconsistent)?;
        unit.fragments
            .as_mut()
            .ok_or(StreamRestoreError::Inconsistent)?
            .set_memory_limit(available)?;
        let result = unit
            .fragments
            .as_mut()
            .ok_or(StreamRestoreError::Inconsistent)?
            .push(text, map, limit, cancel)?;
        unit.seen.update(text.as_bytes());
        unit.input_bytes = unit
            .input_bytes
            .checked_add(text.len())
            .ok_or(StreamRestoreError::Inconsistent)?;
        unit.restorations += result.restorations;
        self.restorations += result.restorations;
        self.check_buffer(0)?;
        Ok(result)
    }
    fn finish_fragments(
        &mut self,
        key: &UnitKey,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<(SensitiveText, Option<Template>)>, StreamRestoreError> {
        let map = self
            .mapping
            .as_ref()
            .ok_or(StreamRestoreError::Inconsistent)?;
        let Some(unit) = self.units.get_mut(key) else {
            return Ok(None);
        };
        let Some(mut fragments) = unit.fragments.take() else {
            return Ok(None);
        };
        let tail = fragments.finish(map, self.limits.event_limit_bytes, cancel)?;
        unit.restorations += tail.restorations;
        self.restorations += tail.restorations;
        let template = unit.template.take();
        if let Some(template) = &template {
            let bytes = template.bytes()?;
            unit.metadata_bytes -= bytes;
            self.metadata_bytes -= bytes;
        }
        Ok(Some((tail.text, template)))
    }
    /// A terminal frame can also contain the last delta. Its pending suffix
    /// belongs after that delta, within the same field, before the terminal.
    pub(super) fn finish_field(
        &mut self,
        key: &UnitKey,
        value: &mut Value,
        path: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        if let Some((tail, _)) = self.finish_fragments(key, cancel)? {
            self.append_text(value, path, tail)?;
        }
        Ok(())
    }
    pub(super) fn finish_unit(
        &mut self,
        key: &UnitKey,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let Some((tail, template)) = self.finish_fragments(key, cancel)? else {
            return Ok(());
        };
        if !tail.expose().is_empty() {
            let mut template = template.ok_or(StreamRestoreError::Inconsistent)?;
            set_text(&mut template.value.0, &template.path, tail)?;
            let event = SseEvent {
                event: template.event.take(),
                ..SseEvent::default()
            };
            self.emit_value(event, &mut template.value.0, out)?;
        }
        Ok(())
    }
    pub(super) fn finish_where(
        &mut self,
        test: impl Fn(&UnitKey) -> bool,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        let mut keys = self
            .units
            .keys()
            .filter(|key| test(key))
            .cloned()
            .collect::<Vec<_>>();
        // HashMap iteration must not reorder independent pending content.
        keys.sort_by_key(|key| self.units.get(key).map_or(usize::MAX, |u| u.sequence));
        for key in keys {
            self.finish_unit(&key, out, cancel)?;
        }
        Ok(())
    }
    /// Completion snapshots are read from their original wire text. The hash
    /// proves that the prefix is the same logical input without retaining it.
    pub(super) fn snapshot(
        &mut self,
        key: UnitKey,
        kind: Kind,
        original: &str,
        template: Template,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<SensitiveText, StreamRestoreError> {
        if !self.has_unit(&key) {
            self.ensure_unit(&key, kind, Some(template))?;
        }
        let unit = self
            .units
            .get(&key)
            .ok_or(StreamRestoreError::Inconsistent)?;
        if unit.kind != kind
            || original.len() < unit.input_bytes
            || !original.is_char_boundary(unit.input_bytes)
            || Sha256::digest(&original.as_bytes()[..unit.input_bytes])[..]
                != unit.seen.clone().finalize()[..]
        {
            return Err(StreamRestoreError::Inconsistent);
        }
        let seen = unit.input_bytes;
        if unit.fragments.is_none() && original.len() != seen {
            return Err(StreamRestoreError::Inconsistent);
        }
        if original.len() > seen {
            let result = self.push(key.clone(), kind, &original[seen..], None, cancel)?;
            if !result.text.expose().is_empty() {
                let unit = self
                    .units
                    .get(&key)
                    .ok_or(StreamRestoreError::Inconsistent)?;
                let template = unit
                    .template
                    .as_ref()
                    .ok_or(StreamRestoreError::Inconsistent)?;
                let mut copy = PrivateValue(template.value.0.clone());
                set_text(&mut copy.0, &template.path, result.text)?;
                self.emit_value(
                    SseEvent {
                        event: template.event.clone(),
                        ..SseEvent::default()
                    },
                    &mut copy.0,
                    out,
                )?;
            }
        }
        self.finish_unit(&key, out, cancel)?;
        let mut projection = Fragments::new(kind, self.limits.buffer_limit_bytes);
        let map = self
            .mapping
            .as_ref()
            .ok_or(StreamRestoreError::Inconsistent)?;
        let result = projection.push(original, map, self.fragment_limit(), cancel)?;
        let tail = projection.finish(map, self.limits.event_limit_bytes, cancel)?;
        if result.restorations + tail.restorations
            != self
                .units
                .get(&key)
                .ok_or(StreamRestoreError::Inconsistent)?
                .restorations
        {
            return Err(StreamRestoreError::Inconsistent);
        }
        let mut text = zeroize::Zeroizing::new(String::new());
        super::text::append(
            &mut text,
            result.text.expose(),
            self.limits.event_limit_bytes,
        )?;
        super::text::append(&mut text, tail.text.expose(), self.limits.event_limit_bytes)?;
        Ok(SensitiveText::new(std::mem::take(&mut *text)))
    }
    pub(super) fn emit_value(
        &mut self,
        event: SseEvent,
        value: &mut Value,
        out: &mut Vec<SseEvent>,
    ) -> Result<(), StreamRestoreError> {
        if self.protocol == DownstreamProtocol::Responses {
            if let Some(sequence) = self.response_sequence {
                value["sequence_number"] = json!(sequence);
                self.response_sequence = Some(
                    sequence
                        .checked_add(1)
                        .ok_or(StreamRestoreError::Inconsistent)?,
                );
            }
        }
        self.emit_serialized(event, value, out)
    }
    pub(super) fn emit_serialized(
        &mut self,
        mut event: SseEvent,
        value: &impl serde::Serialize,
        out: &mut Vec<SseEvent>,
    ) -> Result<(), StreamRestoreError> {
        let headers = event_bytes(&event, self.limits)?;
        let max = self.limits.event_limit_bytes.saturating_sub(headers).min(
            self.limits
                .downstream_body_limit_bytes
                .saturating_sub(self.output_bytes + headers),
        );
        let queued = out
            .iter()
            .map(|event| event.data.capacity() + std::mem::size_of::<SseEvent>())
            .sum::<usize>();
        let available = self
            .limits
            .buffer_limit_bytes
            .saturating_sub(self.buffered_bytes())
            .saturating_sub(queued + std::mem::size_of::<SseEvent>());
        if self.output_frames >= self.limits.frame_count_limit {
            return Err(StreamRestoreError::Frames);
        }
        event.data = super::wire::encode(value, self.limits, max.min(available))?;
        self.emit(event, out)
    }
    fn emit_projected(
        &mut self,
        mut event: SseEvent,
        value: &mut Value,
        original: &mut zeroize::Zeroizing<String>,
        out: &mut Vec<SseEvent>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StreamRestoreError> {
        if self.protocol == DownstreamProtocol::Responses {
            if let Some(sequence) = self.response_sequence {
                if value.get("sequence_number").and_then(Value::as_u64) != Some(sequence) {
                    self.frame_budget
                        .as_mut()
                        .ok_or(StreamRestoreError::Inconsistent)?
                        .changed
                        .insert("/sequence_number".into());
                }
                value["sequence_number"] = json!(sequence);
                self.response_sequence = Some(
                    sequence
                        .checked_add(1)
                        .ok_or(StreamRestoreError::Inconsistent)?,
                );
            }
        }
        let budget = self
            .frame_budget
            .as_ref()
            .ok_or(StreamRestoreError::Inconsistent)?;
        if budget.changed.is_empty() && budget.removed.is_empty() {
            event.data = std::mem::take(&mut **original);
            self.frame_input_bytes = 0;
        } else {
            let headers = event_bytes(&event, self.limits)?;
            let queued = out
                .iter()
                .map(|e| e.data.capacity() + std::mem::size_of::<SseEvent>())
                .sum::<usize>();
            let max = self
                .limits
                .event_limit_bytes
                .saturating_sub(headers)
                .min(
                    self.limits
                        .downstream_body_limit_bytes
                        .saturating_sub(self.output_bytes + headers),
                )
                .min(self.limits.buffer_limit_bytes.saturating_sub(
                    self.buffered_bytes() + queued + std::mem::size_of::<SseEvent>(),
                ));
            event.data = super::wire::project(
                original,
                value,
                &budget.changed,
                &budget.removed,
                self.limits,
                max,
                cancel,
            )?;
        }
        self.emit(event, out)
    }
    pub(super) fn emit(
        &mut self,
        mut event: SseEvent,
        out: &mut Vec<SseEvent>,
    ) -> Result<(), StreamRestoreError> {
        let result = (|| {
            let bytes = event_bytes(&event, self.limits)?;
            self.check_buffer(out.iter().map(|event| event.data.len()).sum::<usize>() + bytes)?;
            let total = self
                .output_bytes
                .checked_add(bytes)
                .filter(|n| *n <= self.limits.downstream_body_limit_bytes)
                .ok_or(StreamRestoreError::TransportBytes)?;
            if self.output_frames >= self.limits.frame_count_limit {
                return Err(StreamRestoreError::Frames);
            }
            self.output_frames += 1;
            self.output_bytes = total;
            Ok(())
        })();
        if let Err(error) = result {
            wipe_event(&mut event);
            return Err(error);
        }
        out.push(event);
        Ok(())
    }
    pub fn process_event(
        &mut self,
        event: SseEvent,
        cancelled: impl Fn() -> bool,
    ) -> Result<StreamRestoration, StreamRestoreError> {
        let before = self.restorations;
        let result = self.process_inner(event, &cancelled);
        self.frame_budget = None;
        self.frame_input_bytes = 0;
        match result {
            Ok(events) => Ok(StreamRestoration {
                events,
                restorations: self.restorations - before,
            }),
            Err(error) => {
                self.cancel();
                Err(error)
            }
        }
    }
    fn process_inner(
        &mut self,
        mut event: SseEvent,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<SseEvent>, StreamRestoreError> {
        if self.closed {
            return Err(StreamRestoreError::Inconsistent);
        }
        if cancel() {
            return Err(ProcessingError::Cancelled.into());
        }
        let input = event_bytes(&event, self.limits)?;
        self.input_bytes = self
            .input_bytes
            .checked_add(input)
            // This input is already projected downstream SSE. Raw upstream
            // bytes and its frame parser remain transport-owned.
            .filter(|n| *n <= self.limits.downstream_body_limit_bytes)
            .ok_or(StreamRestoreError::TransportBytes)?;
        if self.input_frames >= self.limits.frame_count_limit {
            return Err(StreamRestoreError::Frames);
        }
        self.input_frames += 1;
        let mut out = PrivateEvents::default();
        if self.mapping_ref()?.is_empty() && self.mode == JsonOutputMode::Plain {
            self.emit(event, &mut out)?;
            return Ok(out.take());
        }
        if event.data.trim() == "[DONE]" {
            self.finish_where(|_| true, &mut out, cancel)?;
            self.flush_gemini(None, &mut out, cancel)?;
            self.emit(event, &mut out)?;
            self.cancel();
            return Ok(out.take());
        }
        if event.data.trim().is_empty() {
            self.emit(event, &mut out)?;
            return Ok(out.take());
        }
        let mut original = zeroize::Zeroizing::new(std::mem::take(&mut event.data));
        self.frame_input_bytes = original.capacity();
        self.check_buffer(0)?;
        let mut value = PrivateValue(
            serde_json::from_str(&original).map_err(|_| StreamRestoreError::InvalidJson)?,
        );
        if self.protocol == DownstreamProtocol::Responses && self.response_sequence.is_none() {
            if let Some(sequence) = value.0.get("sequence_number") {
                self.response_sequence = Some(index(Some(sequence))?);
            }
        }
        let max = self
            .limits
            .event_limit_bytes
            .saturating_sub(event_bytes(&event, self.limits)? + 7);
        self.frame_budget = Some(FrameBudget::new(self, &value.0, &original, max)?);
        match self.protocol {
            DownstreamProtocol::Openai => self.openai(&mut value.0, &mut out, cancel)?,
            DownstreamProtocol::Responses => self.responses(&mut value.0, &mut out, cancel)?,
            DownstreamProtocol::Anthropic => {
                self.anthropic(&mut value.0, &original, &mut out, cancel)?
            }
            DownstreamProtocol::Gemini => self.gemini(&mut value.0, &original, &mut out, cancel)?,
        }
        self.emit_projected(event, &mut value.0, &mut original, &mut out, cancel)?;
        self.check_buffer(0)?;
        Ok(out.take())
    }
    /// Call before forwarding EOF-generated protocol terminal events. This
    /// method flushes content, but never invents a successful protocol terminal.
    pub fn finish_source(
        &mut self,
        cancelled: impl Fn() -> bool,
    ) -> Result<StreamRestoration, StreamRestoreError> {
        let before = self.restorations;
        let mut events = PrivateEvents::default();
        let result = (|| {
            if self.closed {
                return Err(StreamRestoreError::Inconsistent);
            }
            if cancelled() {
                return Err(ProcessingError::Cancelled.into());
            }
            self.finish_where(|_| true, &mut events, &cancelled)?;
            self.flush_gemini(None, &mut events, &cancelled)?;
            Ok(())
        })();
        match result {
            Ok(()) => Ok(StreamRestoration {
                events: events.take(),
                restorations: self.restorations - before,
            }),
            Err(error) => {
                self.cancel();
                Err(error)
            }
        }
    }
}
pub(super) fn index(value: Option<&Value>) -> Result<u64, StreamRestoreError> {
    value
        .and_then(Value::as_u64)
        .ok_or(StreamRestoreError::Inconsistent)
}
pub(super) fn set_text(
    value: &mut Value,
    path: &str,
    text: SensitiveText,
) -> Result<(), StreamRestoreError> {
    let field = value
        .pointer_mut(path)
        .ok_or(StreamRestoreError::Inconsistent)?;
    wipe(field);
    *field = Value::String(text.expose().to_owned());
    Ok(())
}
pub(super) fn text(value: &Value, path: &str) -> Result<SensitiveText, StreamRestoreError> {
    value
        .pointer(path)
        .and_then(Value::as_str)
        .map(SensitiveText::from)
        .ok_or(StreamRestoreError::Inconsistent)
}
pub(super) fn borrowed_text<'a>(
    value: &'a Value,
    path: &str,
) -> Result<&'a str, StreamRestoreError> {
    value
        .pointer(path)
        .and_then(Value::as_str)
        .ok_or(StreamRestoreError::Inconsistent)
}
pub(super) fn metadata(source: &Value) -> Value {
    let mut result = json!({});
    for field in [
        "id",
        "object",
        "created",
        "model",
        "responseId",
        "modelVersion",
    ] {
        if let Some(value) = source.get(field) {
            result[field] = value.clone();
        }
    }
    result
}
/// Owned buffers and container slots, not a process RSS estimate.
pub(super) fn value_memory(value: &Value) -> usize {
    std::mem::size_of::<Value>()
        + match value {
            Value::String(s) => s.capacity(),
            Value::Array(values) => {
                (values.capacity() - values.len()) * std::mem::size_of::<Value>()
                    + values.iter().map(value_memory).sum::<usize>()
            }
            Value::Object(map) => map
                .iter()
                .map(|(key, value)| {
                    key.capacity()
                        + std::mem::size_of::<String>()
                        + 3 * std::mem::size_of::<usize>()
                        + value_memory(value)
                })
                .sum::<usize>(),
            _ => 0,
        }
}
fn event_bytes(event: &SseEvent, limits: StreamLimits) -> Result<usize, StreamRestoreError> {
    let mut bytes = 1_usize;
    let mut line = |prefix: usize, len: usize| -> Result<(), StreamRestoreError> {
        let length = prefix
            .checked_add(len)
            .ok_or(StreamRestoreError::TransportBytes)?;
        if length > limits.line_limit_bytes {
            return Err(StreamRestoreError::TransportBytes);
        }
        bytes = bytes
            .checked_add(length + 1)
            .ok_or(StreamRestoreError::TransportBytes)?;
        Ok(())
    };
    if let Some(id) = &event.id {
        line(4, id.len())?;
    }
    if let Some(kind) = &event.event {
        line(7, kind.len())?;
    }
    if let Some(retry) = event.retry {
        line(7, retry.to_string().len())?;
    }
    if !event.data.is_empty() {
        for data in event.data.split('\n') {
            line(6, data.len())?;
        }
    }
    if bytes > limits.event_limit_bytes {
        return Err(StreamRestoreError::TransportBytes);
    }
    Ok(bytes)
}
