//! اسمع on the Mac: a voice call that reads an explanation while its diagram
//! follows the words.
//!
//! The call goes through the Yonder hub to Codex's realtime voice. The voice
//! only speaks after hearing someone, so the steps go in as context and the
//! call opens with a short recorded "اشرحلي". Each word it then says arrives
//! on the data channel and moves the diagram to the step that word is in.

use agent_client_protocol::v2::schema as acp;
use explain_ui::{ExplainScene, Voice};
use gpui::{App, Global, Task, WeakEntity};

#[cfg(feature = "audio")]
use {
    crate::hub_sync::HubSync,
    anyhow::{Result, anyhow, bail},
    explain_ui::Narrator,
    futures::channel::mpsc,
    futures::{FutureExt as _, StreamExt as _},
    gpui::{AppContext as _, AsyncApp},
    livekit_client::{RealtimeVoice, VoiceEvent},
    serde_json::Value,
    std::time::{Duration, Instant},
};

/// What the voice hears for this long after the start clip is the clip.
#[cfg(feature = "audio")]
const NARRATION_START: Duration = Duration::from_millis(2500);
/// A call with nothing said for this long hangs up, to save the voice quota.
#[cfg(feature = "audio")]
const QUIET_LIMIT: Duration = Duration::from_secs(120);

/// شعبنهالي's conversations on the hub all have ids that start with this.
const CONVERSATION_PREFIX: &str = "dispatch-explain-";

pub(crate) fn is_explain(conversation: &acp::SessionId) -> bool {
    conversation.to_string().starts_with(CONVERSATION_PREFIX)
}

/// What the voice call is doing. While there's a call the microphone is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
pub(crate) enum VoiceStatus {
    Connecting,
    /// The voice is reading out loud.
    Talking,
    /// The voice is waiting for the user to say something.
    Listening,
}

#[cfg_attr(not(feature = "audio"), allow(dead_code))]
struct ActiveVoice {
    scene: WeakEntity<ExplainScene>,
    conversation: acp::SessionId,
    status: VoiceStatus,
    _call: Task<()>,
}

/// The one شعبنهالي voice call on this Mac. Observe it to follow the call.
#[derive(Default)]
pub(crate) struct ExplainVoice(Option<ActiveVoice>);

impl Global for ExplainVoice {}

/// The conversation that has the voice call, and what the call is doing.
pub(crate) fn status(cx: &App) -> Option<(acp::SessionId, VoiceStatus)> {
    let active = cx.try_global::<ExplainVoice>()?.0.as_ref()?;
    Some((active.conversation.clone(), active.status))
}

/// Hangs up `conversation`'s voice call, if it has the call.
pub(crate) fn stop(conversation: &acp::SessionId, cx: &mut App) {
    if !status(cx).is_some_and(|(active, _)| &active == conversation) {
        return;
    }
    if let Some(active) = cx.default_global::<ExplainVoice>().0.take()
        && let Some(view) = active.scene.upgrade()
    {
        view.update(cx, |view, cx| view.set_voice(Voice::Off, cx));
    }
}

#[cfg(feature = "audio")]
fn set_status(scene: &WeakEntity<ExplainScene>, status: VoiceStatus, cx: &mut App) {
    let changed = cx
        .try_global::<ExplainVoice>()
        .and_then(|voice| voice.0.as_ref())
        .is_some_and(|active| &active.scene == scene && active.status != status);
    if changed && let Some(active) = cx.default_global::<ExplainVoice>().0.as_mut() {
        active.status = status;
    }
}

/// Starts the voice for `scene`, or stops it if it's the one talking. Only
/// one explanation talks at a time.
pub(crate) fn toggle(scene: WeakEntity<ExplainScene>, conversation: acp::SessionId, cx: &mut App) {
    let previous = cx.default_global::<ExplainVoice>().0.take();
    if let Some(previous) = previous {
        if let Some(view) = previous.scene.upgrade() {
            view.update(cx, |view, cx| view.set_voice(Voice::Off, cx));
        }
        if previous.scene == scene {
            return;
        }
    }
    let Some(view) = scene.upgrade() else {
        return;
    };
    // The voice call needs livekit's audio, which the headless hub and
    // machine server are built without.
    #[cfg(not(feature = "audio"))]
    {
        log::warn!("شعبنهالي voice: this build has no audio, so {conversation} can't talk");
        view.update(cx, |view, cx| {
            view.set_voice_error(Some("الصوت مش متاح في النسخة دي.".into()), cx)
        });
        return;
    }
    #[cfg(feature = "audio")]
    start_call(scene, view, conversation, cx);
}

#[cfg(feature = "audio")]
fn start_call(
    scene: WeakEntity<ExplainScene>,
    view: gpui::Entity<ExplainScene>,
    conversation: acp::SessionId,
    cx: &mut App,
) {
    let Some((address, token)) = HubSync::try_global(cx).and_then(|hub| hub.read(cx).credentials())
    else {
        log::warn!("شعبنهالي voice: not connected to the hub");
        view.update(cx, |view, cx| {
            view.set_voice_error(
                Some("مش متوصل بالـ hub. شغّل Tailscale وجرب تاني.".into()),
                cx,
            )
        });
        return;
    };
    log::info!("شعبنهالي voice: starting for {conversation}");
    let start = view.read(cx).index();
    let steps = view
        .read(cx)
        .steps()
        .iter()
        .skip(start)
        .cloned()
        .collect::<Vec<_>>();
    view.update(cx, |view, cx| view.set_voice(Voice::Connecting, cx));
    let call = cx.spawn({
        let scene = scene.clone();
        let conversation = conversation.clone();
        async move |cx| {
            let result = run(
                scene.clone(),
                address,
                token,
                conversation.clone(),
                explain_ui::narration_events(&steps),
                Narrator::new(&steps),
                start,
                cx,
            )
            .await;
            match &result {
                Ok(()) => log::info!("شعبنهالي voice: ended"),
                Err(error) => log::warn!("شعبنهالي voice: {error:#}"),
            }
            scene
                .update(cx, |view, cx| {
                    view.set_voice(Voice::Off, cx);
                    if let Err(error) = &result {
                        view.set_voice_error(Some(format!("الصوت وقف: {error:#}").into()), cx);
                    }
                })
                .ok();
            cx.update(|cx| {
                let voice = cx.default_global::<ExplainVoice>();
                if voice.0.as_ref().is_some_and(|active| active.scene == scene) {
                    voice.0 = None;
                }
            });
        }
    });
    cx.default_global::<ExplainVoice>().0 = Some(ActiveVoice {
        scene,
        conversation,
        status: VoiceStatus::Connecting,
        _call: call,
    });
}

#[cfg(feature = "audio")]
async fn run(
    scene: WeakEntity<ExplainScene>,
    address: String,
    token: String,
    conversation: acp::SessionId,
    events_to_send: Vec<String>,
    mut narrator: Narrator,
    start: usize,
    cx: &mut AsyncApp,
) -> Result<()> {
    let (voice_events, mut voice) = mpsc::unbounded();
    let (call, offer) = RealtimeVoice::start(voice_events, cx).await?;
    log::info!("شعبنهالي voice: offer ready");
    let (hub_updates, mut hub) = mpsc::unbounded();
    let dialer = cx.update(|cx| agent_servers::HubDialer::new(&address, cx));
    let _signal = cx.background_spawn(agent_servers::hub_voice(
        dialer,
        token,
        offer,
        Some(conversation.to_string()),
        hub_updates,
    ));
    let mut started_at: Option<Instant> = None;
    let mut last_heard = Instant::now();
    loop {
        if scene.upgrade().is_none() {
            return Ok(());
        }
        let quiet = cx
            .background_executor()
            .timer(Duration::from_secs(5))
            .fuse();
        futures::pin_mut!(quiet);
        futures::select_biased! {
            update = hub.next() => {
                let Some(update) = update else { return Ok(()) };
                match update["type"].as_str() {
                    Some("answer") => {
                        let sdp = update["sdp"].as_str().ok_or_else(|| anyhow!("the voice sent no answer"))?;
                        call.accept(sdp).await?;
                        log::info!("شعبنهالي voice: connected");
                        scene.update(cx, |view, cx| view.set_voice(Voice::Live, cx))?;
                    }
                    Some("error") => bail!("{}", update["message"].as_str().unwrap_or("the voice failed")),
                    Some("closed" | "idle") => return Ok(()),
                    _ => {}
                }
            }
            event = voice.next() => {
                match event {
                    None | Some(VoiceEvent::Closed) => return Ok(()),
                    Some(VoiceEvent::Open) => {
                        for event in &events_to_send {
                            call.send(event)?;
                        }
                        call.play_into_call(explain_ui::start_clip());
                        cx.update(|cx| set_status(&scene, VoiceStatus::Talking, cx));
                        log::info!("شعبنهالي voice: reading the explanation");
                        started_at = Some(Instant::now());
                    }
                    Some(VoiceEvent::Message(text)) => {
                        let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                        let spoken = match event["type"].as_str() {
                            Some("output_transcript.added") => {
                                last_heard = Instant::now();
                                cx.update(|cx| set_status(&scene, VoiceStatus::Talking, cx));
                                narrator.feed(event["item"]["text"].as_str().unwrap_or_default())
                            }
                            Some("turn.done") if event["turn"]["role"] == "assistant" => {
                                cx.update(|cx| set_status(&scene, VoiceStatus::Listening, cx));
                                narrator.flush()
                            }
                            Some("input_transcript.added")
                                if started_at.is_some_and(|start| start.elapsed() > NARRATION_START) =>
                            {
                                last_heard = Instant::now();
                                cx.update(|cx| set_status(&scene, VoiceStatus::Listening, cx));
                                scene.update(cx, |view, cx| view.hold(cx))?;
                                Vec::new()
                            }
                            _ => Vec::new(),
                        };
                        for mut word in spoken {
                            word.step += start;
                            scene.update(cx, |view, cx| view.spoken(word, cx))?;
                        }
                    }
                }
            }
            _ = quiet => {
                if last_heard.elapsed() > QUIET_LIMIT {
                    return Ok(());
                }
            }
        }
    }
}
