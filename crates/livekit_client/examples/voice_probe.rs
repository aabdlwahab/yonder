//! Calls the Yonder hub's voice with a شعبنهالي explanation, the way the app
//! does, and prints which step and word the narrator tracks as it speaks.
//!
//! HUB=host:port TOKEN=... cargo run -p livekit_client --example voice_probe -- <scene.json>

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use async_tungstenite::tungstenite::Message;
use futures::{FutureExt as _, StreamExt as _, channel::mpsc};
use gpui::AsyncApp;
use livekit_client::{RealtimeVoice, VoiceEvent};
use serde_json::{Value, json};

fn main() {
    simplelog::SimpleLogger::init(log::LevelFilter::Info, simplelog::Config::default()).ok();
    let path = std::env::args().nth(1).expect("scene file");
    gpui_platform::application().run(move |cx| {
        cx.spawn(async move |cx| {
            if let Err(error) = probe(&path, cx).await {
                println!("FAILED: {error:#}");
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

async fn probe(path: &str, cx: &mut AsyncApp) -> Result<()> {
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let conversation = file["conversation"].as_str().context("conversation")?.to_owned();
    let scene: explain_ui::Scene = serde_json::from_value(file["scene"].clone())?;
    let steps = scene.narration();
    let events_to_send = explain_ui::narration_events(&steps);
    let mut narrator = explain_ui::Narrator::new(&steps);
    let start = Instant::now();
    let stamp = || format!("{:>6.1}s", start.elapsed().as_secs_f32());

    let (events, mut voice) = mpsc::unbounded();
    let (call, offer) = RealtimeVoice::start(events, cx).await?;
    println!("{} offer ready ({} bytes)", stamp(), offer.len());
    for line in offer.lines().filter(|line| line.starts_with("m=") || line.starts_with("a=send") || line.starts_with("a=recv") || line.starts_with("a=inactive") || line.starts_with("a=candidate")) {
        println!("    offer {line}");
    }

    let address = std::env::var("HUB")?;
    let token = std::env::var("TOKEN")?;
    let stream = smol::net::TcpStream::connect(&address).await?;
    let (mut socket, _) =
        async_tungstenite::client_async(format!("ws://{address}/hub?token={token}"), stream).await?;
    for (id, method, params) in [
        (0, "initialize", json!({ "protocolVersion": 2 })),
        (1, "_yonder/dispatch/voice/start", json!({ "sdp": offer, "explain": conversation })),
    ] {
        socket
            .send(Message::text(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()))
            .await?;
    }
    let mut said = String::new();
    loop {
        if start.elapsed() > Duration::from_secs(60) {
            break;
        }
        let tick = cx.background_executor().timer(Duration::from_millis(500)).fuse();
        futures::pin_mut!(tick);
        futures::select_biased! {
            message = socket.next() => {
                let Some(Ok(Message::Text(text))) = message else { continue };
                let message: Value = serde_json::from_str(&text)?;
                if let Some(error) = message.get("error") {
                    println!("{} hub error {error}", stamp());
                    break;
                }
                if message["method"] == "_yonder/dispatch/voice/update" {
                    let update = &message["params"];
                    match update["type"].as_str() {
                        Some("answer") => {
                            for line in update["sdp"].as_str().unwrap_or_default().lines().filter(|line| line.starts_with("m=") || line.starts_with("a=send") || line.starts_with("a=recv") || line.starts_with("a=inactive") || line.starts_with("a=candidate")) {
                                println!("    answer {line}");
                            }
                            call.accept(update["sdp"].as_str().unwrap_or_default()).await?;
                            println!("{} answered", stamp());
                        }
                        Some(kind @ ("error" | "closed" | "idle")) => {
                            println!("{} {kind} {}", stamp(), update);
                            break;
                        }
                        _ => {}
                    }
                }
            }
            event = voice.next() => match event {
                None | Some(VoiceEvent::Closed) => { println!("{} voice closed", stamp()); break; }
                Some(VoiceEvent::Open) => {
                    for event in &events_to_send {
                        call.send(event)?;
                    }
                    call.play_into_call(explain_ui::start_clip());
                    println!("{} channel open, steps sent, start clip playing", stamp());
                }
                Some(VoiceEvent::Message(text)) => {
                    let event: Value = serde_json::from_str(&text)?;
                    match event["type"].as_str() {
                        Some("output_transcript.added") => {
                            let piece = event["item"]["text"].as_str().unwrap_or_default();
                            said.push_str(piece);
                            for spoken in narrator.feed(piece) {
                                let word = steps[spoken.step].say.split_whitespace().nth(spoken.word).unwrap_or("");
                                println!("{} step {} word {:>2} {word}{}", stamp(), spoken.step + 1, spoken.word, if spoken.finished { "  (done)" } else { "" });
                            }
                        }
                        Some("turn.done") if event["turn"]["role"] == "assistant" => {
                            println!("{} turn done: {}", stamp(), event["turn"]["transcript"].as_str().unwrap_or_default());
                            for spoken in narrator.flush() {
                                println!("{} step {} word {:>2} (flush){}", stamp(), spoken.step + 1, spoken.word, if spoken.finished { " (done)" } else { "" });
                            }
                        }
                        Some(kind @ ("input_transcript.added" | "turn.created" | "error")) => {
                            println!("{} {kind} {}", stamp(), text.chars().take(160).collect::<String>());
                        }
                        _ => {}
                    }
                }
            },
            _ = tick => {}
        }
    }
    println!("voice said: {said}");
    Ok(())
}
