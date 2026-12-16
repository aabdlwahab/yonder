//! Renders شعبنهالي's views in an offscreen window and saves them as PNGs,
//! to check how Arabic lays out without opening the app.
//!
//! cargo run -p explain_ui --example explain_preview -- <output folder>

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use std::sync::Arc;

    use explain_ui::{ExplainScene, Proposal, Scene};
    use gpui::{AppContext as _, Context, Entity, HeadlessAppContext, Render, Window, px, size};
    use ui::prelude::*;

    struct Preview {
        scene: Entity<ExplainScene>,
        _proposal: Proposal,
    }

    impl Render for Preview {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .size_full()
                .p_4()
                .gap_3()
                .bg(cx.theme().colors().panel_background)
                .text_color(cx.theme().colors().text)
                .font_family("IBM Plex Sans")
                .text_size(px(14.))
                .child(self.scene.clone())
        }
    }

    let output = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "explain-preview".into()),
    );
    std::fs::create_dir_all(&output)?;
    let sample = serde_json::json!({
        "summary": "الردود الطويلة كانت بتتقص من أولها، ودلوقتي بتوصل كاملة ومتنسقة.",
        "kind": "flow",
        "parts": [
            { "id": "agent", "label": "الـ agent", "term": "Codex" },
            { "id": "hub", "label": "الـ hub", "term": "relay log" },
            { "id": "phone", "label": "الموبايل", "term": "Dispatch" },
            { "id": "mac", "label": "الـ Mac app", "term": "Yonder" },
        ],
        "links": [["agent", "hub"], ["hub", "phone"], ["hub", "mac"]],
        "steps": [
            { "say": "الـ agent كتب رد طويل، والـ hub حفظه كامل في الـ log.", "move": ["agent", "hub"], "focus": ["agent"] },
            { "say": "لما الموبايل بيفتح الـ thread، الـ hub كان بيقص كل رسالة عند ألفين حرف.", "mark": { "hub": "problem" }, "note": { "part": "hub", "text": "2,000" } },
            { "say": "دلوقتي الحد بقى أكبر بكتير، والرد بيوصل كامل على الموبايل والـ Mac.", "mark": { "hub": "good", "phone": "good", "mac": "good" }, "note": { "part": "hub", "text": "128k" } },
        ],
    });
    // SCENE_META: a tool call's `_meta` saved from the hub, to preview a real
    // explanation.
    // SCENE: a scene as show_steps sends it.
    let scene: Scene = match (std::env::var("SCENE_META"), std::env::var("SCENE")) {
        (Ok(path), _) => {
            let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
            serde_json::from_value(meta["yonder"]["scene"].clone())?
        }
        (_, Ok(path)) => serde_json::from_str(&std::fs::read_to_string(path)?)?,
        _ => serde_json::from_value(sample)?,
    };
    // AT: milliseconds into each step to capture, to see animations midway.
    let times: Vec<u64> = std::env::var("AT")
        .unwrap_or_else(|_| "5000".into())
        .split(',')
        .filter_map(|time| time.trim().parse().ok())
        .collect();
    let width: f32 = std::env::var("WIDTH").ok().and_then(|width| width.parse().ok()).unwrap_or(440.);
    let proposal = Proposal {
        id: "call_1".into(),
        text: "Add a test for very wide tables in the phone view: they should scroll sideways inside their own box.".into(),
        status: "ready".into(),
    };

    // Real text shaping and Metal rendering, without a window on screen.
    let mut cx = HeadlessAppContext::with_platform(
        gpui_platform::current_platform(true).text_system(),
        Arc::new(assets::Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| {
        assets::Assets.load_fonts(cx)?;
        settings::init(cx);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        // Offscreen captures can't draw subpixel glyphs.
        cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
        anyhow::Ok(())
    })?;
    let scene_view = cx.update(|cx| cx.new(|cx| ExplainScene::new(scene, false, cx)));
    let height: f32 = std::env::var("HEIGHT").ok().and_then(|height| height.parse().ok()).unwrap_or(900.);
    let window = cx.open_window(size(px(width), px(height)), |_, cx| {
        cx.new(|_| Preview {
            scene: scene_view.clone(),
            _proposal: proposal,
        })
    })?;
    let steps = scene_view.read_with(&cx, |scene, _| scene.steps().len());
    for step in 0..steps {
        scene_view.update(&mut cx, |scene, cx| scene.go_to(step, cx));
        // SPOKEN: a word index, to see the caption as the voice reaches it.
        if let Some(word) = std::env::var("SPOKEN").ok().and_then(|word| word.parse().ok()) {
            scene_view.update(&mut cx, |scene, cx| {
                scene.set_voice(explain_ui::Voice::Live, cx);
                scene.spoken(explain_ui::Spoken { step, word, finished: false }, cx);
            });
        }
        for &time in &times {
            scene_view.update(&mut cx, |scene, cx| {
                scene.freeze_clock(Some(std::time::Duration::from_millis(time)), cx)
            });
            for _ in 0..2 {
                cx.update_window(window.into(), |_, window, _| window.refresh())?;
                cx.run_until_parked();
            }
            let image = cx.capture_screenshot(window.into())?;
            let path = output.join(format!("step-{}-{time}.png", step + 1));
            image.save(&path)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {}
