use crate::test;

pub(crate) mod participant;
pub(crate) mod publication;
pub(crate) mod track;

pub type RemoteVideoTrack = track::RemoteVideoTrack;
pub type RemoteAudioTrack = track::RemoteAudioTrack;
pub type RemoteTrackPublication = publication::RemoteTrackPublication;
pub type RemoteParticipant = participant::RemoteParticipant;

pub type LocalVideoTrack = track::LocalVideoTrack;
pub type LocalAudioTrack = track::LocalAudioTrack;
pub type LocalTrackPublication = publication::LocalTrackPublication;
pub type LocalParticipant = participant::LocalParticipant;

pub type Room = test::Room;
pub use test::{ConnectionState, ParticipantIdentity, RtcStats, SessionStats, TrackSid};

pub struct AudioStream {}

impl AudioStream {
    pub fn remote_playback_stats(&self) -> Option<crate::RemoteAudioPlaybackStats> {
        None
    }
}

#[cfg(not(target_os = "macos"))]
pub type RemoteVideoFrame = std::sync::Arc<gpui::RenderImage>;

#[cfg(target_os = "macos")]
#[derive(Clone)]
pub(crate) struct RemoteVideoFrame {}
#[cfg(target_os = "macos")]
impl Into<gpui::SurfaceSource> for RemoteVideoFrame {
    fn into(self) -> gpui::SurfaceSource {
        unimplemented!()
    }
}
pub(crate) fn play_remote_video_track(
    _track: &crate::RemoteVideoTrack,
    _: &gpui::BackgroundExecutor,
) -> impl futures::Stream<Item = RemoteVideoFrame> + use<> {
    futures::stream::pending()
}


/// Voice calls need the real WebRTC stack, which tests don't load.
pub struct RealtimeVoice;

#[derive(Debug, Clone)]
pub enum VoiceEvent {
    Open,
    Message(String),
    Closed,
}

impl RealtimeVoice {
    pub async fn start(
        _events: futures::channel::mpsc::UnboundedSender<VoiceEvent>,
        _cx: &mut gpui::AsyncApp,
    ) -> anyhow::Result<(Self, String)> {
        anyhow::bail!("Voice calls aren't available in tests")
    }

    pub async fn accept(&self, _answer: &str) -> anyhow::Result<()> {
        Ok(())
    }

    pub fn send(&self, _event: &str) -> anyhow::Result<()> {
        Ok(())
    }

    pub fn play_into_call(&self, _samples: impl IntoIterator<Item = i16>) {}
}
