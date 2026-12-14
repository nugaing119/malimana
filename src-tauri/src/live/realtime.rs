use super::{
    has_unexpected_script, speech::RATE, AudioInput, AudioPacket, CaptureSource, SendEvent,
    SubtitleEvent,
};
use crate::openai::Error;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, watch},
    time::{interval, timeout, MissedTickBehavior},
};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{client::IntoClientRequest, http::header, protocol::WebSocketConfig, Message},
    MaybeTlsStream, WebSocketStream,
};

const TRANSCRIPTION_URL: &str = "wss://api.openai.com/v1/realtime?intent=transcription";
const TRANSLATION_URL: &str =
    "wss://api.openai.com/v1/realtime/translations?model=gpt-realtime-translate";
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const FINAL_TIMEOUT: Duration = Duration::from_secs(8);
const CHUNK_DURATION: Duration = Duration::from_millis(200);
const CHUNK_SAMPLES: usize = RATE / 5;
const TRANSCRIPTION_END: Duration = Duration::from_millis(600);
const TRANSCRIPTION_LIMIT: Duration = Duration::from_secs(8);
const TRANSLATION_IDLE: Duration = Duration::from_millis(1500);
const TRANSLATION_SPAN: Duration = Duration::from_secs(20);
const TRANSLATION_ALIGNMENT_GRACE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Transcription(&'static str),
    Translation(&'static str),
}

impl Mode {
    fn url(self) -> &'static str {
        match self {
            Self::Transcription(_) => TRANSCRIPTION_URL,
            Self::Translation(_) => TRANSLATION_URL,
        }
    }

    fn configuration(self) -> Value {
        let session = match self {
            Self::Transcription(language) => json!({
                "type": "transcription",
                "audio": {"input": {
                    "format": {"type": "audio/pcm", "rate": 24000},
                    "transcription": {"model": "gpt-live-transcribe", "languages": [language]},
                    "turn_detection": null
                }}
            }),
            Self::Translation(language) => json!({
                "audio": {
                    "input": {"transcription": {"model": "gpt-realtime-whisper"}},
                    "output": {"language": language}
                }
            }),
        };
        json!({"type": "session.update", "session": session})
    }
}

pub(super) struct Caption {
    pub(super) input: AudioInput,
    pub(super) sequence: u64,
    pub(super) original: String,
    pub(super) translation: Option<String>,
    pub(super) end: Instant,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ServerEvent {
    #[serde(rename = "session.updated")]
    Ready,
    #[serde(rename = "input_audio_buffer.committed")]
    Committed { item_id: String },
    #[serde(rename = "conversation.item.input_audio_transcription.delta")]
    Draft { item_id: String, delta: String },
    #[serde(rename = "conversation.item.input_audio_transcription.completed")]
    Transcript { item_id: String, transcript: String },
    #[serde(rename = "conversation.item.input_audio_transcription.failed")]
    TranscriptionFailed { item_id: String },
    #[serde(rename = "session.input_transcript.delta")]
    Source {
        delta: String,
        elapsed_ms: Option<u64>,
    },
    #[serde(rename = "session.output_transcript.delta")]
    Translation {
        delta: String,
        elapsed_ms: Option<u64>,
    },
    #[serde(rename = "session.closed")]
    Closed,
    #[serde(rename = "error")]
    Error { error: ServerError },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct ServerError {
    code: Option<String>,
}

impl ServerError {
    fn message(self) -> String {
        match self.code.as_deref() {
            Some("invalid_api_key" | "invalid_authentication") => Error::Key,
            Some("rate_limit_exceeded" | "insufficient_quota") => Error::RateLimited,
            Some("server_error") => Error::Unavailable,
            _ => Error::Rejected,
        }
        .message()
        .into()
    }
}

pub(super) struct Connections {
    microphone: Option<StreamConnection>,
    system: Option<StreamConnection>,
}

enum StreamConnection {
    OpenAi(Box<Connection>),
    Apple {
        connection: super::apple::Connection,
        source_is_korean: bool,
    },
}

impl Connections {
    pub(super) async fn open(source: CaptureSource, mode: Mode, key: &str) -> Result<Self, String> {
        Self::open_at(source, mode, key, mode.url()).await
    }

    async fn open_at(
        source: CaptureSource,
        mode: Mode,
        key: &str,
        endpoint: &str,
    ) -> Result<Self, String> {
        Self::open_selected(source, || async {
            Connection::open(endpoint, mode, key)
                .await
                .map(|connection| StreamConnection::OpenAi(Box::new(connection)))
        })
        .await
    }

    pub(super) async fn open_apple(
        source: CaptureSource,
        worker: &std::path::Path,
        language: &str,
    ) -> Result<Self, String> {
        Self::open_selected(source, || async {
            super::apple::Connection::open(worker, language)
                .await
                .map(|connection| StreamConnection::Apple {
                    connection,
                    source_is_korean: language == "ko",
                })
        })
        .await
    }

    async fn open_selected<F>(
        source: CaptureSource,
        connect: impl Fn() -> F,
    ) -> Result<Self, String>
    where
        F: std::future::Future<Output = Result<StreamConnection, String>>,
    {
        let open = |selected| {
            let connect = &connect;
            async move {
                if selected {
                    connect().await.map(Some)
                } else {
                    Ok(None)
                }
            }
        };
        let (microphone, system) = tokio::try_join!(
            open(matches!(
                source,
                CaptureSource::Microphone | CaptureSource::Both
            )),
            open(matches!(
                source,
                CaptureSource::System | CaptureSource::Both
            )),
        )?;
        Ok(Self { microphone, system })
    }

    pub(super) async fn run(
        self,
        audio: &mut mpsc::Receiver<AudioPacket>,
        overflow: &AtomicBool,
        next_sequence: &AtomicU64,
        captions: mpsc::Sender<Caption>,
        emit: &SendEvent,
    ) -> Result<(), String> {
        let (mic_tx, mic_rx) = mpsc::channel(24);
        let (sys_tx, sys_rx) = mpsc::channel(24);
        let (failed, mut failure) = watch::channel(false);
        let route = async move {
            loop {
                let packet = tokio::select! {
                    biased;
                    _ = failure.wait_for(|failed| *failed) => break,
                    packet = audio.recv() => packet,
                };
                let Some(packet) = packet else { break };
                let gap = overflow.swap(false, Ordering::Relaxed);
                let sender = match packet.input {
                    AudioInput::Microphone => &mic_tx,
                    AudioInput::System => &sys_tx,
                };
                let dropped = if audio.is_closed() {
                    if sender.send(packet).await.is_err() {
                        return Ok::<(), String>(());
                    }
                    false
                } else {
                    match sender.try_send(packet) {
                        Ok(()) => false,
                        Err(mpsc::error::TrySendError::Full(_)) => true,
                        Err(mpsc::error::TrySendError::Closed(_)) => return Ok(()),
                    }
                };
                if (gap || dropped) && !emit(SubtitleEvent::Skipped) {
                    return Ok(());
                }
            }
            if overflow.swap(false, Ordering::Relaxed) {
                emit(SubtitleEvent::Skipped);
            }
            drop((mic_tx, sys_tx));
            Ok(())
        };
        let run_input = |connection: Option<StreamConnection>, input, frames, captions| {
            let failed = failed.clone();
            async move {
                if let Some(connection) = connection {
                    let result = match connection {
                        StreamConnection::OpenAi(connection) => {
                            connection
                                .run(input, frames, next_sequence, captions, emit)
                                .await
                        }
                        StreamConnection::Apple {
                            connection,
                            source_is_korean,
                        } => {
                            connection
                                .run(
                                    frames,
                                    Output {
                                        input,
                                        next_sequence,
                                        finals: captions,
                                        emit,
                                        source_is_korean,
                                    },
                                )
                                .await
                        }
                    };
                    if result.is_err() {
                        emit(SubtitleEvent::Skipped);
                        failed.send_replace(true);
                    }
                    return result;
                }
                Ok(())
            }
        };
        let (routed, microphone, system) = tokio::join!(
            route,
            run_input(
                self.microphone,
                AudioInput::Microphone,
                mic_rx,
                captions.clone()
            ),
            run_input(self.system, AudioInput::System, sys_rx, captions),
        );
        routed.and(microphone).and(system)
    }
}

struct Connection {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    mode: Mode,
}

impl Connection {
    async fn open(endpoint: &str, mode: Mode, key: &str) -> Result<Self, String> {
        let mut request = endpoint
            .into_client_request()
            .map_err(|_| Error::Unavailable.message())?;
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| Error::Key.message())?;
        authorization.set_sensitive(true);
        request
            .headers_mut()
            .insert(header::AUTHORIZATION, authorization);
        let config = WebSocketConfig::default()
            .max_message_size(Some(1024 * 1024))
            .max_frame_size(Some(1024 * 1024));
        timeout(IO_TIMEOUT, async {
            let (socket, _) = connect_async_with_config(request, Some(config), false)
                .await
                .map_err(|cause| {
                    match cause {
                        tokio_tungstenite::tungstenite::Error::Http(response) => {
                            match response.status().as_u16() {
                                401 | 403 => Error::Key,
                                429 => Error::RateLimited,
                                400..=499 => Error::Rejected,
                                _ => Error::Unavailable,
                            }
                        }
                        _ => Error::Unavailable,
                    }
                    .message()
                })?;
            let mut connection = Self { socket, mode };
            connection.send(mode.configuration()).await?;
            while let Some(event) = connection.next().await? {
                if matches!(event, ServerEvent::Ready) {
                    return Ok(connection);
                }
            }
            Err(Error::Incomplete.message().into())
        })
        .await
        .map_err(|_| Error::Unavailable.message())?
    }

    async fn send(&mut self, event: Value) -> Result<(), String> {
        timeout(
            IO_TIMEOUT,
            self.socket.send(Message::Text(event.to_string().into())),
        )
        .await
        .map_err(|_| Error::Unavailable.message())?
        .map_err(|_| Error::Unavailable.message().into())
    }

    async fn next(&mut self) -> Result<Option<ServerEvent>, String> {
        while let Some(message) = self.socket.next().await {
            match message.map_err(|_| Error::Unavailable.message())? {
                Message::Text(text) => {
                    let event =
                        serde_json::from_str(&text).map_err(|_| Error::Incomplete.message())?;
                    return match event {
                        ServerEvent::Error { error } => Err(error.message()),
                        event => Ok(Some(event)),
                    };
                }
                Message::Ping(_) => {
                    timeout(IO_TIMEOUT, self.socket.flush())
                        .await
                        .map_err(|_| Error::Unavailable.message())?
                        .map_err(|_| Error::Unavailable.message())?;
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        Ok(None)
    }

    async fn run(
        mut self,
        input: AudioInput,
        mut frames: mpsc::Receiver<AudioPacket>,
        next_sequence: &AtomicU64,
        finals: mpsc::Sender<Caption>,
        emit: &SendEvent,
    ) -> Result<(), String> {
        let output = Output {
            input,
            next_sequence,
            finals,
            emit,
            source_is_korean: match self.mode {
                Mode::Transcription(language) => language == "ko",
                Mode::Translation(target) => target != "ko",
            },
        };
        let mut speech = Transcription::default();
        let mut interpretation = Interpretation::default();
        let mut audio = AudioChunks::default();
        let mut timer = interval(Duration::from_millis(50));
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut closing = None;
        let translating = matches!(self.mode, Mode::Translation(_));
        loop {
            if closing.is_some() && !translating && speech.drained() {
                let _ = timeout(IO_TIMEOUT, self.socket.close(None)).await;
                return Ok(());
            }
            tokio::select! {
                event = self.next() => {
                    let event = match event {
                        Ok(Some(event)) => event,
                        outcome => {
                            interpretation.publish(&output).await?;
                            return Err(outcome.err().unwrap_or_else(|| Error::Incomplete.message().into()));
                        }
                    };
                    if translating {
                        if matches!(event, ServerEvent::Closed) && closing.is_some() {
                            interpretation.publish(&output).await?;
                            let _ = timeout(IO_TIMEOUT, self.socket.close(None)).await;
                            return Ok(());
                        }
                        if matches!(event, ServerEvent::Closed) {
                            interpretation.publish(&output).await?;
                            return Err(Error::Incomplete.message().into());
                        }
                        interpretation.receive(event, &output);
                    } else {
                        speech.receive(event, &output).await?;
                    }
                }
                packet = frames.recv(), if closing.is_none() => {
                    if let Some(packet) = packet {
                        audio.push(packet);
                        while let Some(chunk) = audio.take(false) {
                            self.feed(chunk, &mut speech, &mut interpretation).await?;
                        }
                    } else {
                        closing = Some(Instant::now());
                        if audio.has_samples() {
                            self.feed(audio.take(true).unwrap(), &mut speech, &mut interpretation).await?;
                        }
                        if translating {
                            self.send(json!({"type": "session.close"})).await?;
                        } else {
                            speech.commit(&mut self).await?;
                        }
                    }
                }
                _ = timer.tick() => {
                    if closing.is_some_and(|at| at.elapsed() >= FINAL_TIMEOUT) {
                        interpretation.publish(&output).await?;
                        return Err(Error::Incomplete.message().into());
                    }
                    if closing.is_none() && audio.idle() && (translating || audio.has_samples()) {
                        self.feed(audio.take(true).unwrap(), &mut speech, &mut interpretation).await?;
                    }
                    if translating {
                        if closing.is_none() {
                            interpretation.advance(&output).await?;
                        }
                    } else {
                        if closing.is_none() && speech.quiet() {
                            speech.commit(&mut self).await?;
                        }
                        speech.check_deadline()?;
                    }
                }
            }
        }
    }

    async fn feed(
        &mut self,
        chunk: AudioChunk,
        speech: &mut Transcription,
        interpretation: &mut Interpretation,
    ) -> Result<(), String> {
        match self.mode {
            Mode::Transcription(_) => speech.append(self, chunk).await,
            Mode::Translation(_) => {
                interpretation.audio(&chunk);
                self.send(json!({
                    "type": "session.input_audio_buffer.append",
                    "audio": chunk.encoded
                }))
                .await
            }
        }
    }
}

struct AudioChunk {
    encoded: String,
    voiced: bool,
    end: Instant,
}

struct AudioChunks {
    samples: VecDeque<f32>,
    previous: f32,
    received: Instant,
    last_chunk: Instant,
}

impl Default for AudioChunks {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            samples: VecDeque::new(),
            previous: 0.0,
            received: now,
            last_chunk: now,
        }
    }
}

impl AudioChunks {
    fn has_samples(&self) -> bool {
        !self.samples.is_empty()
    }

    fn idle(&self) -> bool {
        self.last_chunk.elapsed() >= CHUNK_DURATION
    }

    fn push(&mut self, packet: AudioPacket) {
        self.samples.extend(packet.pcm);
        self.received = packet.received;
    }

    fn take(&mut self, pad: bool) -> Option<AudioChunk> {
        let count = self.samples.len().min(CHUNK_SAMPLES);
        if count < CHUNK_SAMPLES && !pad {
            return None;
        }
        let mut energy = 0.0;
        let mut samples = self
            .samples
            .drain(..count)
            .map(|value| if value.is_finite() { value } else { 0.0 })
            .inspect(|sample| energy += sample * sample)
            .chain(std::iter::repeat(0.0));
        let mut pcm = Vec::with_capacity(CHUNK_SAMPLES * 3);
        // Convert two consecutive 16 kHz samples into three 24 kHz samples
        // using the previous sample to keep the interpolation phase continuous.
        for _ in 0..(CHUNK_SAMPLES / 2) {
            let first = samples.next().unwrap();
            let second = samples.next().unwrap();
            for sample in [
                (self.previous + 2.0 * first) / 3.0,
                (2.0 * first + second) / 3.0,
                second,
            ] {
                pcm.extend(((sample * 32768.0).round() as i16).to_le_bytes());
            }
            self.previous = second;
        }
        self.last_chunk = Instant::now();
        Some(AudioChunk {
            encoded: STANDARD.encode(pcm),
            voiced: energy >= 0.009_f32.powi(2) * (RATE / 50) as f32,
            end: if count == 0 {
                self.last_chunk
            } else {
                self.received
            },
        })
    }
}

pub(super) struct Output<'a> {
    input: AudioInput,
    next_sequence: &'a AtomicU64,
    finals: mpsc::Sender<Caption>,
    emit: &'a SendEvent,
    source_is_korean: bool,
}

impl Output<'_> {
    pub(super) fn sequence(&self) -> u64 {
        self.next_sequence.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(super) fn preview(&self, sequence: u64, original: &str, translation: Option<&str>) {
        let (original, translation) = if has_unexpected_script(original, self.source_is_korean) {
            ("", None)
        } else {
            (
                original,
                translation.filter(|text| {
                    !has_unexpected_script(text, !self.source_is_korean)
                        && super::polarity::conflict(
                            original,
                            text,
                            if self.source_is_korean { "ko" } else { "en" },
                        )
                        .is_none()
                }),
            )
        };
        (self.emit)(SubtitleEvent::Preview {
            input: self.input,
            sequence,
            text: original.to_owned(),
            translation: translation.map(str::to_owned),
        });
    }

    pub(super) async fn caption(
        &self,
        sequence: u64,
        original: String,
        translation: Option<String>,
        end: Instant,
    ) -> Result<(), String> {
        self.finals
            .send(Caption {
                input: self.input,
                sequence,
                original,
                translation,
                end,
            })
            .await
            .map_err(|_| "실시간 자막 세션이 끝났습니다.".into())
    }
}

struct Turn {
    started: Instant,
    last_voice: Instant,
}

struct Commit {
    end: Instant,
    sent: Instant,
}

struct Item {
    sequence: u64,
    draft: String,
    result: Option<Result<String, ()>>,
    commit: Option<Commit>,
}

#[derive(Default)]
struct Transcription {
    lead: Option<String>,
    turn: Option<Turn>,
    awaiting_commit: VecDeque<Commit>,
    order: VecDeque<String>,
    items: HashMap<String, Item>,
}

impl Transcription {
    async fn append(
        &mut self,
        connection: &mut Connection,
        chunk: AudioChunk,
    ) -> Result<(), String> {
        if self.turn.is_none() {
            if !chunk.voiced {
                self.lead = Some(chunk.encoded);
                return Ok(());
            }
            if let Some(lead) = self.lead.take() {
                connection
                    .send(json!({"type": "input_audio_buffer.append", "audio": lead}))
                    .await?;
            }
        }
        let turn = self.turn.get_or_insert(Turn {
            started: chunk.end,
            last_voice: chunk.end,
        });
        if chunk.voiced {
            turn.last_voice = chunk.end;
        }
        let commit = chunk.end.saturating_duration_since(turn.last_voice) >= TRANSCRIPTION_END
            || chunk.end.saturating_duration_since(turn.started) >= TRANSCRIPTION_LIMIT;
        connection
            .send(json!({"type": "input_audio_buffer.append", "audio": chunk.encoded}))
            .await?;
        if commit {
            self.commit(connection).await?;
        }
        Ok(())
    }

    fn quiet(&self) -> bool {
        self.turn
            .as_ref()
            .is_some_and(|turn| turn.last_voice.elapsed() >= TRANSCRIPTION_END)
    }

    async fn commit(&mut self, connection: &mut Connection) -> Result<(), String> {
        if let Some(turn) = self.turn.take() {
            self.awaiting_commit.push_back(Commit {
                end: turn.last_voice,
                sent: Instant::now(),
            });
            connection
                .send(json!({"type": "input_audio_buffer.commit"}))
                .await?;
        }
        Ok(())
    }

    fn drained(&self) -> bool {
        self.order.is_empty() && self.awaiting_commit.is_empty() && self.items.is_empty()
    }

    fn check_deadline(&self) -> Result<(), String> {
        let acknowledged = self
            .order
            .front()
            .and_then(|id| self.items[id].commit.as_ref());
        if acknowledged
            .or_else(|| self.awaiting_commit.front())
            .is_some_and(|commit| commit.sent.elapsed() >= FINAL_TIMEOUT)
        {
            return Err(Error::Incomplete.message().into());
        }
        Ok(())
    }

    fn item(&mut self, id: String, output: &Output<'_>) -> &mut Item {
        self.items.entry(id).or_insert_with(|| Item {
            sequence: output.sequence(),
            draft: String::new(),
            result: None,
            commit: None,
        })
    }

    async fn receive(&mut self, event: ServerEvent, output: &Output<'_>) -> Result<(), String> {
        match event {
            ServerEvent::Committed { item_id } => {
                let commit = self
                    .awaiting_commit
                    .pop_front()
                    .ok_or(Error::Incomplete.message())?;
                self.item(item_id.clone(), output).commit = Some(commit);
                self.order.push_back(item_id);
            }
            ServerEvent::Draft { item_id, delta } => {
                let item = self.item(item_id, output);
                item.draft.push_str(&delta);
                output.preview(item.sequence, &item.draft, None);
            }
            ServerEvent::Transcript {
                item_id,
                transcript,
            } => {
                self.item(item_id, output).result = Some(Ok(transcript));
            }
            ServerEvent::TranscriptionFailed { item_id } => {
                self.item(item_id, output).result = Some(Err(()));
            }
            _ => {}
        }
        while let Some(id) = self.order.front() {
            if self.items[id].result.is_none() {
                break;
            }
            let item = self.items.remove(id).unwrap();
            self.order.pop_front();
            let transcript = item
                .result
                .unwrap()
                .map_err(|_| Error::Rejected.message())?;
            output
                .caption(item.sequence, transcript, None, item.commit.unwrap().end)
                .await?;
        }
        Ok(())
    }
}

struct Span {
    sequence: u64,
    original: String,
    translation: String,
    first_delta: Instant,
    last_delta: Instant,
    end: Instant,
}

#[derive(Default)]
struct Interpretation {
    span: Option<Span>,
    prior: Option<(Span, Instant)>,
    started: Option<Instant>,
    last_audio: Option<Instant>,
    last_voice: Option<Instant>,
}

impl Interpretation {
    fn audio(&mut self, audio: &AudioChunk) {
        self.started.get_or_insert(audio.end - CHUNK_DURATION);
        self.last_audio = Some(audio.end);
        if audio.voiced {
            self.last_voice = Some(audio.end);
        }
    }

    fn receive(&mut self, event: ServerEvent, output: &Output<'_>) {
        let (delta, elapsed_ms, source) = match event {
            ServerEvent::Source { delta, elapsed_ms } => (delta, elapsed_ms, true),
            ServerEvent::Translation { delta, elapsed_ms } => (delta, elapsed_ms, false),
            _ => return,
        };
        let now = Instant::now();
        let aligned = self
            .started
            .zip(elapsed_ms)
            .and_then(|(start, ms)| start.checked_add(Duration::from_millis(ms)))
            .filter(|&end| end <= now);
        let end = aligned
            .or(self.last_voice)
            .or(self.last_audio)
            .unwrap_or(now);
        let span = match &mut self.prior {
            Some((prior, _)) if aligned.is_some_and(|time| time <= prior.end) => prior,
            _ => self.span.get_or_insert_with(|| Span {
                sequence: output.sequence(),
                original: String::new(),
                translation: String::new(),
                first_delta: now,
                last_delta: now,
                end,
            }),
        };
        span.last_delta = now;
        span.end = span.end.max(end);
        if source {
            span.original.push_str(&delta);
        } else {
            span.translation.push_str(&delta);
        }
        output.preview(span.sequence, &span.original, Some(&span.translation));
    }

    fn span_finished(&self) -> bool {
        // The translation protocol emits continuous deltas without turn IDs or
        // done events. Only close a display span on a lull or a size bound.
        self.span.as_ref().is_some_and(|span| {
            span.first_delta.elapsed() >= TRANSLATION_SPAN
                || (span.last_delta.elapsed() >= TRANSLATION_IDLE
                    && self
                        .last_voice
                        .is_none_or(|voice| voice.elapsed() >= TRANSLATION_IDLE))
        })
    }

    async fn publish(&mut self, output: &Output<'_>) -> Result<(), String> {
        self.publish_prior(output).await?;
        if let Some(span) = self.span.take() {
            Self::send_span(span, output).await?;
        }
        Ok(())
    }

    async fn advance(&mut self, output: &Output<'_>) -> Result<(), String> {
        // Keep an ended span briefly so a matching delta from the other stream can still join it.
        if self
            .prior
            .as_ref()
            .is_some_and(|(_, closed)| closed.elapsed() >= TRANSLATION_ALIGNMENT_GRACE)
        {
            self.publish_prior(output).await?;
        }
        if self.prior.is_none() && self.span_finished() {
            self.prior = self.span.take().map(|span| (span, Instant::now()));
        }
        Ok(())
    }

    async fn publish_prior(&mut self, output: &Output<'_>) -> Result<(), String> {
        if let Some((span, _)) = self.prior.take() {
            Self::send_span(span, output).await?;
        }
        Ok(())
    }

    async fn send_span(span: Span, output: &Output<'_>) -> Result<(), String> {
        output
            .caption(
                span.sequence,
                span.original,
                Some(span.translation),
                span.end,
            )
            .await
    }
}

#[cfg(test)]
mod tests;
