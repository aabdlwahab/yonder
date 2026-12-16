//! A WebRTC voice call with a realtime voice model: the microphone goes out
//! with echo cancellation, the model's voice plays on the speakers, and its
//! events come over the `oai-events` data channel.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use futures::channel::{mpsc, oneshot};
use futures::future::{Either, select};
use futures::StreamExt as _;
use gpui::{AsyncApp, Task};
use livekit::webrtc::{
    audio_track::RtcAudioTrack,
    data_channel::{DataChannel, DataChannelInit, DataChannelState},
    media_stream_track::MediaStreamTrack,
    peer_connection::{
        IceGatheringState, OfferOptions, PeerConnection, PeerConnectionState,
    },
    peer_connection_factory::{PeerConnectionFactory, RtcConfiguration},
    session_description::{SdpType, SessionDescription},
};
use audio::{CHANNEL_COUNT, SAMPLE_RATE};
use livekit::webrtc::audio_source::{AudioSourceOptions, native::NativeAudioSource};
use livekit::webrtc::peer_connection_factory::native::PeerConnectionFactoryExt as _;
use parking_lot::Mutex;

use super::playback::{AudioStack, AudioStream};

/// Adds ICE candidates to the media sections of an SDP offer, as a browser's
/// local description has them once gathering is done.
fn with_candidates(sdp: &str, candidates: &[(i32, String)]) -> String {
    let mut sections: Vec<String> = Vec::new();
    for line in sdp.split("\r\n").filter(|line| !line.is_empty()) {
        if line.starts_with("m=") || sections.is_empty() {
            sections.push(String::new());
        }
        let section = sections.last_mut().expect("a section was just added");
        section.push_str(line);
        section.push_str("\r\n");
    }
    let session_has_media = sdp.starts_with("v=") && sections.len() > 1;
    let mut out = String::new();
    for (index, section) in sections.iter().enumerate() {
        out.push_str(section);
        let media_index = if session_has_media { index as i32 - 1 } else { index as i32 };
        if media_index < 0 {
            continue;
        }
        for (_, candidate) in candidates.iter().filter(|(line, _)| *line == media_index) {
            out.push_str("a=");
            out.push_str(candidate.trim_start_matches("a="));
            out.push_str("\r\n");
        }
    }
    out
}

/// What happens in a voice call, in order.
#[derive(Debug, Clone)]
pub enum VoiceEvent {
    /// The data channel is open: the model can be told things.
    Open,
    /// A JSON event from the model.
    Message(String),
    /// The connection ended.
    Closed,
}

enum Internal {
    Open,
    Message(String),
    Track(RtcAudioTrack),
    Closed,
}

pub struct RealtimeVoice {
    peer: PeerConnection,
    channel: DataChannel,
    stack: Rc<AudioStack>,
    _microphone: AudioStream,
    _playback: Rc<RefCell<Option<AudioStream>>>,
    _events: Task<()>,
}

impl RealtimeVoice {
    /// Opens the microphone and makes the WebRTC offer to send to the voice
    /// model. Pass the model's answer to [`Self::accept`].
    pub async fn start(
        events: mpsc::UnboundedSender<VoiceEvent>,
        cx: &mut AsyncApp,
    ) -> Result<(Self, String)> {
        let stack = Rc::new(AudioStack::new(cx.background_executor().clone()));
        // The track and the connection must come from the same factory.
        let factory = PeerConnectionFactory::default();
        let source = NativeAudioSource::new(
            AudioSourceOptions::default(),
            SAMPLE_RATE.get(),
            CHANNEL_COUNT.get().into(),
            10,
        );
        let track = factory.create_audio_track("yonder-voice", source.clone());
        let (microphone, _input_lag) = stack.capture_microphone_into(source, cx);
        let peer = factory
            .create_peer_connection(RtcConfiguration::default())
            .map_err(|error| anyhow!("starting the voice connection: {error:?}"))?;
        peer.add_track(MediaStreamTrack::Audio(track), &["yonder-voice"])
            .map_err(|error| anyhow!("adding the microphone: {error:?}"))?;
        let channel = peer
            .create_data_channel("oai-events", DataChannelInit::default())
            .map_err(|error| anyhow!("opening the voice's event channel: {error:?}"))?;

        let (internal, mut internal_events) = mpsc::unbounded::<Internal>();
        channel.on_state_change(Some(Box::new({
            let internal = internal.clone();
            move |state| {
                let event = match state {
                    DataChannelState::Open => Internal::Open,
                    DataChannelState::Closed => Internal::Closed,
                    DataChannelState::Connecting | DataChannelState::Closing => return,
                };
                internal.unbounded_send(event).ok();
            }
        })));
        channel.on_message(Some(Box::new({
            let internal = internal.clone();
            move |buffer| {
                if !buffer.binary
                    && let Ok(text) = std::str::from_utf8(buffer.data)
                {
                    internal
                        .unbounded_send(Internal::Message(text.to_owned()))
                        .ok();
                }
            }
        })));
        peer.on_track(Some(Box::new({
            let internal = internal.clone();
            move |event| {
                if let MediaStreamTrack::Audio(track) = event.track {
                    internal.unbounded_send(Internal::Track(track)).ok();
                }
            }
        })));
        peer.on_connection_state_change(Some(Box::new({
            let internal = internal.clone();
            move |state| {
                if matches!(
                    state,
                    PeerConnectionState::Failed | PeerConnectionState::Closed
                ) {
                    internal.unbounded_send(Internal::Closed).ok();
                }
            }
        })));
        let candidates = std::sync::Arc::new(Mutex::new(Vec::<(i32, String)>::new()));
        peer.on_ice_candidate(Some(Box::new({
            let candidates = candidates.clone();
            move |candidate| {
                candidates
                    .lock()
                    .push((candidate.sdp_mline_index(), candidate.candidate()));
            }
        })));
        let (gathered, gathering_done) = oneshot::channel::<()>();
        let gathered = Mutex::new(Some(gathered));
        peer.on_ice_gathering_state_change(Some(Box::new(move |state| {
            if state == IceGatheringState::Complete
                && let Some(gathered) = gathered.lock().take()
            {
                gathered.send(()).ok();
            }
        })));

        // Without this the microphone track is offered send-only and the
        // voice answers "inactive": no audio either way.
        let offer = peer
            .create_offer(OfferOptions {
                offer_to_receive_audio: true,
                ..OfferOptions::default()
            })
            .await
            .map_err(|error| anyhow!("making the voice offer: {error:?}"))?;
        let offer_sdp = offer.to_string();
        peer.set_local_description(offer)
            .await
            .map_err(|error| anyhow!("making the voice offer: {error:?}"))?;
        // The model answers with its own candidates and never trickles, so
        // the offer goes out with ours, or with what we have after a while.
        let timeout = cx.background_executor().timer(Duration::from_secs(2));
        futures::pin_mut!(timeout);
        if let Either::Right(_) = select(gathering_done, timeout).await {
            log::debug!("voice offer sent before ICE gathering finished");
        }
        // The applied description only appears once the call connects, so the
        // offer goes out with the candidates gathered so far added to it.
        let sdp = match peer.current_local_description() {
            Some(description) => description.to_string(),
            None => with_candidates(&offer_sdp, &candidates.lock()),
        };

        let playback = Rc::new(RefCell::new(None));
        let events_task = cx.spawn({
            let stack = stack.clone();
            let playback = playback.clone();
            async move |_| {
                while let Some(event) = internal_events.next().await {
                    let event = match event {
                        Internal::Track(track) => {
                            *playback.borrow_mut() = Some(stack.play_rtc_audio_track(track, None));
                            continue;
                        }
                        Internal::Open => VoiceEvent::Open,
                        Internal::Message(text) => VoiceEvent::Message(text),
                        Internal::Closed => VoiceEvent::Closed,
                    };
                    if events.unbounded_send(event).is_err() {
                        break;
                    }
                }
            }
        });

        Ok((
            Self {
                peer,
                channel,
                stack,
                _microphone: microphone,
                _playback: playback,
                _events: events_task,
            },
            sdp,
        ))
    }

    /// Connects with the voice model's answer to the offer.
    pub async fn accept(&self, answer: &str) -> Result<()> {
        let answer = SessionDescription::parse(answer, SdpType::Answer)
            .map_err(|error| anyhow!("reading the voice answer: {error}"))?;
        self.peer
            .set_remote_description(answer)
            .await
            .map_err(|error| anyhow!("connecting the voice: {error:?}"))
    }

    /// Sends one JSON event to the model.
    pub fn send(&self, event: &str) -> Result<()> {
        self.channel
            .send(event.as_bytes(), false)
            .map_err(|error| anyhow!("sending to the voice: {error}"))
    }

    /// Plays `samples` into the call in place of the microphone: 48 kHz,
    /// two interleaved channels.
    pub fn play_into_call(&self, samples: impl IntoIterator<Item = i16>) {
        self.stack.inject_capture(samples);
    }
}

impl Drop for RealtimeVoice {
    fn drop(&mut self) {
        self.channel.close();
        self.peer.close();
    }
}
