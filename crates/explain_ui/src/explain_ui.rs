//! شعبنهالي in the app: the steps the Yonder hub's explainer sends, drawn as
//! a summary, a diagram that changes with each step, and a caption, plus the
//! messages it prepares for a thread.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use gpui::{
    AnimationExt as _,
    AnyElement, AvailableSpace, Bounds, ClickEvent, Context, Element, FontWeight,
    GlobalElementId, Hsla, Image, ImageFormat, InspectorElementId, IntoElement, LayoutId,
    ParentElement, Render, SharedString, Style, Styled, Task, TextAlign, Window, img, point, px,
    size,
};
use serde::Deserialize;
use serde_json::Value;
use ui::{TintColor, Tooltip, prelude::*};

/// What the button and the explainer are called.
pub const NAME: &str = "شعبنهالي";

/// Reading pace: each step stays up this long per word, plus a pause.
const WORD_TIME: Duration = Duration::from_millis(320);
const STEP_PAUSE: Duration = Duration::from_millis(1500);
const SHORTEST_STEP: Duration = Duration::from_secs(3);

/// "اشرحلي", played into a voice call so the voice starts reading: 48 kHz,
/// two interleaved channels, 16-bit little-endian.
const START_CLIP: &[u8] = include_bytes!("../assets/explain-start.pcm");

/// The start clip's samples, ready for a voice call.
pub fn start_clip() -> impl Iterator<Item = i16> {
    START_CLIP
        .chunks_exact(2)
        .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]))
}

// Each context append is limited to 500 tokens. UTF-8 bytes conservatively
// bound byte-based tokens even for Arabic, emoji and unbroken identifiers.
const VOICE_TEXT_BYTES: usize = 480;
const VOICE_HEADER: &str = "THE EXPLANATION. When asked to explain, read the text below and all its continuations in order, word for word, as one flowing Egyptian Arabic passage. Never announce parts or add words.\n";

/// Queue these in order before playing the single start clip.
pub fn narration_events(steps: &[Step]) -> Vec<String> {
    let mut passage = String::from(VOICE_HEADER);
    for (index, step) in steps.iter().enumerate() {
        if index > 0 {
            passage.push(' ');
        }
        passage.push_str(&step.say);
    }
    let mut remaining = passage.as_str();
    let mut events = Vec::new();
    while !remaining.is_empty() {
        let limit = remaining.floor_char_boundary(VOICE_TEXT_BYTES);
        let end = if limit == remaining.len() {
            limit
        } else {
            remaining[..limit]
                .rfind([' ', '\n'])
                .map_or(limit, |space| space + 1)
        };
        let (text, rest) = remaining.split_at(end);
        events.push(serde_json::json!({
            "type": "session.context.append",
            "content": [{ "type": "input_text", "text": text }],
        }).to_string());
        remaining = rest;
    }
    events
}

static FACE: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../assets/shaabenhali.png").to_vec(),
    ))
});

mod diagram;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Flow,
    Sequence,
    Swimlane,
    Usecase,
    Class,
    State,
    Layers,
    Chart,
    Code,
    Git,
    Journey,
    Timeline,
    Tree,
    Checklist,
    Data,
    Stack,
    Plot,
    Canvas,
    Illustration,
    Compare,
    Steps,
    Files,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Actor,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkStyle {
    #[default]
    Solid,
    Dashed,
    Extends,
    Has,
    /// A style from a newer hub, drawn plain.
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Group {
    pub id: String,
    pub label: String,
}

/// A link, or a `[from, to]` pair as explanations saved it before links
/// could carry a label.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Link {
    Pair([String; 2]),
    Full {
        from: String,
        to: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        style: Option<LinkStyle>,
    },
}

impl Link {
    pub fn from(&self) -> &str {
        match self {
            Link::Pair([from, _]) | Link::Full { from, .. } => from,
        }
    }

    pub fn to(&self) -> &str {
        match self {
            Link::Pair([_, to]) | Link::Full { to, .. } => to,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Link::Pair(_) => None,
            Link::Full { label, .. } => label.as_deref(),
        }
    }

    pub fn style(&self) -> LinkStyle {
        match self {
            Link::Pair(_) => LinkStyle::Solid,
            Link::Full { style, .. } => match style {
                Some(LinkStyle::Other) | None => LinkStyle::Solid,
                Some(style) => *style,
            },
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub from: String,
    pub to: String,
    pub text: String,
    #[serde(default)]
    pub reply: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Problem,
    Good,
    New,
    Plain,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Part {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub term: Option<String>,
    #[serde(default)]
    pub side: Option<Side>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub shape: Option<Shape>,
    #[serde(default)]
    pub fields: Vec<String>,
    /// The idea's color, kept on the part and on its words in the caption.
    #[serde(default)]
    pub color: Option<String>,
    /// A chart bar's value.
    #[serde(default)]
    pub value: Option<f64>,
    /// A code line's number in its file.
    #[serde(default)]
    pub line: Option<u32>,
    /// When a timeline task starts and ends.
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    /// A plot curve's points, as [x, y] with x rising; on a canvas, any
    /// curve's points in canvas units.
    #[serde(default)]
    pub points: Vec<[f64; 2]>,
    /// What a canvas object is: circle, box, dot, line, arrow, curve, text.
    #[serde(default)]
    pub draw: Option<String>,
    /// A canvas object's center, or a line's start, in canvas units: x from
    /// -8 to 8, y from -4.5 to 4.5, up is positive.
    #[serde(default)]
    pub at: Option<[f64; 2]>,
    /// A canvas line or arrow's end.
    #[serde(default)]
    pub to: Option<[f64; 2]>,
    /// A canvas object's width and height; a circle uses the width, text
    /// the height of its letters.
    #[serde(default)]
    pub size: Option<[f64; 2]>,
}

/// What a plot's axes measure.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Axes {
    #[serde(default)]
    pub x: Option<String>,
    #[serde(default)]
    pub y: Option<String>,
}

/// One part turning into another.
#[derive(Debug, Clone, Deserialize)]
pub struct Morph {
    pub from: String,
    pub to: String,
}

/// A number on a part rolling from one value to another.
#[derive(Debug, Clone, Deserialize)]
pub struct Count {
    pub part: String,
    pub from: f64,
    pub to: f64,
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Note {
    pub part: String,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Step {
    pub say: String,
    #[serde(default)]
    pub focus: Vec<String>,
    #[serde(default)]
    pub mark: BTreeMap<String, Mark>,
    #[serde(default, rename = "move")]
    pub moves: Option<[String; 2]>,
    #[serde(default)]
    pub note: Option<Note>,
    #[serde(default)]
    pub messages: Vec<Message>,
    /// The parts the camera moves in on; none shows the whole diagram.
    #[serde(default)]
    pub zoom: Vec<String>,
    #[serde(default)]
    pub morph: Option<Morph>,
    #[serde(default)]
    pub count: Option<Count>,
    /// New values for chart bars, or new ends for timeline tasks.
    #[serde(default)]
    pub values: BTreeMap<String, f64>,
    /// What the moving dot carries, written beside it.
    #[serde(default)]
    pub carry: Option<String>,
    /// Canvas objects gliding to a new center.
    #[serde(default)]
    pub shift: BTreeMap<String, [f64; 2]>,
    /// Canvas objects fading away for good.
    #[serde(default)]
    pub fade: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Chapter {
    title: String,
    question: Option<String>,
    start: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Scene {
    #[serde(default, rename = "lessonId")]
    pub lesson_id: Option<String>,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub interrupted: bool,
    pub summary: String,
    pub kind: Kind,
    #[serde(default)]
    pub scenes: Vec<Scene>,
    #[serde(default)]
    pub illustration: Option<yonder_visuals::Illustration>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub parts: Vec<Part>,
    #[serde(default)]
    pub links: Vec<Link>,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub axes: Option<Axes>,
}

impl Scene {
    pub fn narration(&self) -> Vec<Step> {
        if self.scenes.is_empty() {
            return self.steps.clone();
        }
        self.scenes
            .iter()
            .flat_map(|scene| scene.steps.iter().cloned())
            .collect()
    }

    /// The steps the hub put on a tool call, under `_meta.yonder.scene`.
    pub fn from_meta(meta: &serde_json::Map<String, Value>) -> Option<Self> {
        let scene = meta.get("yonder")?.get("scene")?;
        let scene: Self = serde_json::from_value(scene.clone()).ok()?;
        let valid = |item: &Scene| {
            !item.steps.is_empty()
                && match (&item.kind, &item.illustration) {
                    (Kind::Illustration, Some(art)) => art.validate(item.steps.len()).is_ok(),
                    (Kind::Illustration, None) | (_, Some(_)) => false,
                    _ => true,
                }
        };
        (valid(&scene)
            && scene.scenes.len() <= 30
            && scene.chapters.len() <= 10
            && (scene.chapters.is_empty() || (scene.chapters.first()?.start == Some(0)
                && scene.chapters.iter().all(|c| c.start.is_none_or(|s| s < scene.scenes.len()))
                && scene.chapters.windows(2).all(|pair| pair[1].start.is_none() ||
                    pair[0].start.zip(pair[1].start).is_some_and(|(a,b)| a < b))))
            && scene
                .scenes
                .iter()
                .all(|item| item.scenes.is_empty() && valid(item)))
        .then_some(scene)
    }

    /// The parts flowing from top to bottom: each part sits below every part
    /// that links to it. Parts in a loop keep their place in the list.
    #[cfg(test)]
    fn rows(&self) -> Vec<Vec<&Part>> {
        let rank = diagram::ranks(self);
        let mut rows: Vec<Vec<&Part>> = Vec::new();
        for (part, &row) in self.parts.iter().zip(&rank) {
            if rows.len() <= row {
                rows.resize_with(row + 1, Vec::new);
            }
            rows[row].push(part);
        }
        rows.retain(|row| !row.is_empty());
        rows
    }
}

/// Starts each line so it's laid out right to left even when its first word
/// is English: without it, a line beginning "Hippo …" runs left to right and
/// the Arabic around it reads backwards.
const RIGHT_TO_LEFT_MARK: char = '\u{200F}';

/// Right-to-left text that wraps into lines in reading order. GPUI shapes
/// Arabic correctly within a line, but when it wraps a paragraph itself the
/// first words land on the last line, so this breaks lines by words first.
pub struct RtlText {
    text: SharedString,
    /// A color for each word, for words that name a part with an idea
    /// color.
    word_colors: Option<Rc<Vec<Option<Hsla>>>>,
    /// The word being spoken, and the colors of that word and the words
    /// still to come. Earlier words keep the text color.
    highlight: Option<(usize, Hsla, Hsla)>,
}

pub fn rtl_text(text: impl Into<SharedString>) -> RtlText {
    RtlText {
        text: text.into(),
        word_colors: None,
        highlight: None,
    }
}

impl RtlText {
    pub fn word_colors(mut self, colors: Rc<Vec<Option<Hsla>>>) -> Self {
        self.word_colors = Some(colors);
        self
    }

    pub fn highlight(mut self, word: usize, now: Hsla, later: Hsla) -> Self {
        self.highlight = Some((word, now, later));
        self
    }
}

#[derive(Default)]
pub struct RtlLines {
    /// Each line, with the index of its first word in the whole text.
    lines: Vec<(SharedString, usize)>,
    line_height: Pixels,
}

impl Element for RtlText {
    type RequestLayoutState = Rc<RefCell<RtlLines>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());
        let lines = Rc::new(RefCell::new(RtlLines::default()));
        let text = self.text.clone();
        let mut layout_style = Style::default();
        layout_style.size.width = relative(1.).into();
        let layout_id = window.request_measured_layout(layout_style, {
            let lines = lines.clone();
            move |known, available, window, _| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let measure = |line: &str| {
                    let line = format!("{RIGHT_TO_LEFT_MARK}{line}");
                    window
                        .text_system()
                        .shape_line(
                            SharedString::from(line.clone()),
                            font_size,
                            &[style.to_run(line.len())],
                            None,
                        )
                        .width
                };
                let mut wrapped: Vec<(SharedString, usize)> = Vec::new();
                let mut widest = px(0.);
                let mut words_before = 0;
                for paragraph in text.split('\n') {
                    let mut line = String::new();
                    let mut first_word = words_before;
                    for word in paragraph.split_whitespace() {
                        let candidate = if line.is_empty() {
                            word.to_owned()
                        } else {
                            format!("{line} {word}")
                        };
                        let fits = width.is_none_or(|width| measure(&candidate) <= width);
                        if fits || line.is_empty() {
                            line = candidate;
                        } else {
                            widest = widest.max(measure(&line));
                            wrapped.push((std::mem::take(&mut line).into(), first_word));
                            first_word = words_before;
                            line = word.to_owned();
                        }
                        words_before += 1;
                    }
                    widest = widest.max(measure(&line));
                    wrapped.push((line.into(), first_word));
                }
                let count = wrapped.len().max(1);
                *lines.borrow_mut() = RtlLines {
                    lines: wrapped,
                    line_height,
                };
                size(width.unwrap_or(widest), line_height * count as f32)
            }
        });
        (layout_id, lines)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _lines: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        lines: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let lines = lines.borrow();
        for (index, (line, first_word)) in lines.lines.iter().enumerate() {
            let mark = RIGHT_TO_LEFT_MARK.len_utf8();
            let text: SharedString = format!("{RIGHT_TO_LEFT_MARK}{line}").into();
            let origin = point(
                bounds.origin.x,
                bounds.origin.y + lines.line_height * index as f32,
            );
            // GPUI hands out run colors in visual order, which mixes them up
            // on a right-to-left line, so each color is painted on its own,
            // clipped to its words.
            let mut colors: Vec<(Hsla, Vec<(usize, usize)>)> = Vec::new();
            let mut start = mark;
            for (offset, word) in line.split(' ').enumerate() {
                let end = start + word.len();
                let word_index = first_word + offset;
                let mut color = self
                    .word_colors
                    .as_ref()
                    .and_then(|colors| colors.get(word_index).copied().flatten())
                    .unwrap_or(style.color);
                if let Some((spoken, now, later)) = self.highlight {
                    if word_index == spoken {
                        color = now;
                    } else if word_index > spoken {
                        color = later;
                    }
                }
                match colors.iter_mut().find(|(existing, _)| *existing == color) {
                    Some((_, words)) => words.push((start, end)),
                    None => colors.push((color, vec![(start, end)])),
                }
                start = end + 1;
            }
            if let [(color, _)] = colors.as_slice() {
                let mut run = style.to_run(text.len());
                run.color = *color;
                let shaped = window.text_system().shape_line(text, font_size, &[run], None);
                if let Err(error) = shaped.paint(origin, lines.line_height, TextAlign::Right, Some(bounds.size.width), window, cx) {
                    log::debug!("painting right-to-left text: {error:#}");
                }
                continue;
            }
            for (color, words) in colors {
                let mut run = style.to_run(text.len());
                run.color = color;
                let shaped = window.text_system().shape_line(text.clone(), font_size, &[run], None);
                // Glyphs in visual order, each with its width.
                let mut glyphs: Vec<(usize, Pixels)> = shaped
                    .runs
                    .iter()
                    .flat_map(|run| run.glyphs.iter().map(|glyph| (glyph.index, glyph.position.x)))
                    .collect();
                glyphs.sort_by(|a, b| a.1.as_f32().total_cmp(&b.1.as_f32()));
                let edges: Vec<(usize, Pixels, Pixels)> = glyphs
                    .iter()
                    .enumerate()
                    .map(|(at, &(index, x))| {
                        let next = glyphs.get(at + 1).map_or(shaped.width, |glyph| glyph.1);
                        (index, x, next)
                    })
                    .collect();
                let left = bounds.origin.x + (bounds.size.width - shaped.width);
                for (start, end) in words {
                    let span = edges
                        .iter()
                        .filter(|(index, _, _)| (start..end).contains(index))
                        .fold(None, |span: Option<(Pixels, Pixels)>, &(_, x, next)| {
                            Some(span.map_or((x, next), |(a, b)| (a.min(x), b.max(next))))
                        });
                    let Some((from, to)) = span else { continue };
                    let mask = gpui::ContentMask {
                        bounds: Bounds::new(
                            point(left + from, origin.y),
                            size(to - from, lines.line_height),
                        ),
                    };
                    window.with_content_mask(Some(mask), |window| {
                        if let Err(error) = shaped.paint(origin, lines.line_height, TextAlign::Right, Some(bounds.size.width), window, cx) {
                            log::debug!("painting right-to-left text: {error:#}");
                        }
                    });
                }
            }
        }
    }
}

/// A word the voice said, placed in the steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spoken {
    pub step: usize,
    /// The word's index in its step's sentence.
    pub word: usize,
    /// The last word of the last step.
    pub finished: bool,
}

/// Follows the voice through the steps: each spoken word is matched to the
/// next few words of the script, so a skipped or extra word doesn't lose it.
pub struct Narrator {
    script: Vec<(String, usize, usize)>,
    position: usize,
    pending: String,
}

/// Arabic words compared loosely: no diacritics or punctuation, one form of
/// alef, yeh and teh marbuta.
pub fn normalize_word(word: &str) -> String {
    word.to_lowercase()
        .chars()
        .filter_map(|character| match character {
            '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}' => None,
            'أ' | 'إ' | 'آ' | 'ٱ' => Some('ا'),
            'ى' => Some('ي'),
            'ة' => Some('ه'),
            character if character.is_alphanumeric() => Some(character),
            _ => None,
        })
        .collect()
}

fn same_word(expected: &str, heard: &str) -> bool {
    expected == heard
        || (expected.chars().count() > 3
            && heard.chars().count() > 3
            && (expected.starts_with(heard) || heard.starts_with(expected)))
}

impl Narrator {
    pub fn new(steps: &[Step]) -> Self {
        let script = steps
            .iter()
            .enumerate()
            .flat_map(|(step, said)| {
                said.say
                    .split_whitespace()
                    .enumerate()
                    .filter_map(move |(word, raw)| {
                        let token = normalize_word(raw);
                        (!token.is_empty()).then_some((token, step, word))
                    })
            })
            .collect();
        Self {
            script,
            position: 0,
            pending: String::new(),
        }
    }

    /// Takes the next piece of what the voice said. The last word stays
    /// pending until a space or [`Self::flush`] shows it is complete.
    pub fn feed(&mut self, text: &str) -> Vec<Spoken> {
        self.pending.push_str(text);
        let ends_with_space = self.pending.ends_with(char::is_whitespace);
        let mut words: Vec<String> = self
            .pending
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.pending = if ends_with_space {
            String::new()
        } else {
            words.pop().unwrap_or_default()
        };
        words.iter().filter_map(|word| self.matched(word)).collect()
    }

    pub fn flush(&mut self) -> Vec<Spoken> {
        let pending = std::mem::take(&mut self.pending);
        self.matched(&pending).into_iter().collect()
    }

    fn matched(&mut self, raw: &str) -> Option<Spoken> {
        let heard = normalize_word(raw);
        if heard.is_empty() {
            return None;
        }
        let end = self.script.len().min(self.position + 8);
        let index = (self.position..end).find(|&index| same_word(&self.script[index].0, &heard))?;
        self.position = index + 1;
        let (_, step, word) = &self.script[index];
        Some(Spoken {
            step: *step,
            word: *word,
            finished: self.position >= self.script.len(),
        })
    }
}

/// How the voice is doing for one explanation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Off,
    Connecting,
    Live,
}

/// A message شعبنهالي prepared for its thread, waiting for the user.
#[derive(Debug, Clone, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub text: String,
    pub status: String,
}

/// What شعبنهالي is doing while it works on an answer.
#[derive(Debug, Clone, Deserialize)]
pub struct Progress {
    pub text: String,
    /// When it started, in Unix milliseconds.
    #[serde(default)]
    pub started: u64,
    #[serde(default)]
    pub done: bool,
}

impl Progress {
    pub fn from_meta(meta: &serde_json::Map<String, Value>) -> Option<Self> {
        let progress = meta.get("yonder")?.get("progress")?;
        serde_json::from_value(progress.clone()).ok()
    }
}

/// The status row while شعبنهالي works: its face, what it is doing now and
/// the seconds so far. The pulsing dots keep it redrawing, so the seconds
/// count up.
pub fn progress_row(progress: &Progress, cx: &App) -> AnyElement {
    let colors = cx.theme().colors();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let seconds = now.saturating_sub(progress.started) / 1000;
    h_flex()
        .w_full()
        .flex_row_reverse()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_lg()
        .border_1()
        .border_color(colors.border_variant)
        .bg(colors.element_background)
        .child(face(px(22.)))
        .child(
            div()
                .flex_1()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(rtl_text(progress.text.clone())),
        )
        .child(
            Label::new("●●●")
                .size(LabelSize::XSmall)
                .color(Color::Accent)
                .with_animation(
                    "explain-progress",
                    gpui::Animation::new(Duration::from_millis(1200))
                        .repeat()
                        .with_easing(gpui::pulsating_between(0.25, 1.)),
                    |label, delta| label.alpha(delta),
                ),
        )
        .when(progress.started > 0, |this| {
            this.child(
                Label::new(format!("{seconds}s"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
        })
        .into_any_element()
}

impl Proposal {
    pub fn from_meta(meta: &serde_json::Map<String, Value>) -> Option<Self> {
        let proposal = meta.get("yonder")?.get("proposal")?;
        serde_json::from_value(proposal.clone()).ok()
    }

    pub fn is_ready(&self) -> bool {
        self.status == "ready"
    }
}

struct LessonWindow(gpui::Entity<ExplainScene>);

impl Render for LessonWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().id("lesson-window").size_full().overflow_y_scroll()
            .bg(cx.theme().colors().panel_background).text_color(cx.theme().colors().text)
            .p_6().child(div().w_full().max_w(px(1100.)).mx_auto().child(self.0.clone()))
    }
}

pub struct ExplainScene {
    lesson_id: Option<String>,
    chapters: Vec<Chapter>,
    outline_open: bool,
    pending: bool,
    interrupted: bool,
    waiting: bool,
    autoplay_voice: bool,
    zoom: f32,
    resume: Option<usize>,
    save: Option<Rc<dyn Fn(usize, &mut App)>>,
    on_question: Option<Rc<dyn Fn(String, &mut App)>>,
    summary: String,
    scenes: Vec<Rc<Scene>>,
    steps: Vec<Step>,
    index: usize,
    /// When the current step went up, which its animations count from.
    shown_at: Instant,
    /// A fixed time into the step, for previews and tests.
    clock: Option<Duration>,
    playing: bool,
    advance: Option<Task<()>>,
    voice: Voice,
    /// The word of the current step the voice is saying; past the end once
    /// it has said everything.
    spoken_word: Option<usize>,
    /// The user is talking over the voice.
    holding: bool,
    /// Why the voice couldn't start or stopped, shown under the controls.
    voice_error: Option<SharedString>,
    on_listen: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl ExplainScene {
    pub fn new(mut scene: Scene, play: bool, cx: &mut Context<Self>) -> Self {
        let summary = scene.summary.clone();
        let lesson_id = scene.lesson_id.take();
        let chapters = std::mem::take(&mut scene.chapters);
        let pending = scene.pending;
        let interrupted = scene.interrupted;
        let steps = scene.narration();
        let scenes = if scene.scenes.is_empty() {
            vec![Rc::new(scene)]
        } else {
            std::mem::take(&mut scene.scenes)
                .into_iter()
                .map(Rc::new)
                .collect()
        };
        let mut this = Self {
            lesson_id, chapters, pending, interrupted, autoplay_voice: play,
            outline_open: false,
            waiting: false, zoom: 1., resume: None, save: None, on_question: None,
            summary,
            scenes,
            steps,
            index: 0,
            shown_at: cx.background_executor().now(),
            clock: None,
            playing: false,
            advance: None,
            voice: Voice::Off,
            spoken_word: None,
            holding: false,
            voice_error: None,
            on_listen: None,
        };
        // The voice needs a complete passage. Leave chapter one on its
        // opening frame until narration is ready or the reader presses play.
        if play && !pending {
            this.set_playing(true, cx);
        }
        this
    }

    fn chapter_index(&self) -> usize {
        self.chapters.iter().rposition(|chapter| {
            chapter.start.is_some_and(|start| self.first_step(start) <= self.index)
        }).unwrap_or(0)
    }

    fn first_step(&self, scene: usize) -> usize {
        self.scenes.iter().take(scene).map(|scene| scene.steps.len()).sum()
    }

    fn chapter_range(&self) -> std::ops::Range<usize> {
        let index = self.chapter_index();
        let start = self.chapters.get(index).and_then(|c| c.start).unwrap_or(0);
        let end = self.chapters.get(index + 1).and_then(|c| c.start).unwrap_or(self.scenes.len());
        start..end
    }

    pub fn set_position_handler(
        &mut self,
        position: usize,
        save: impl Fn(usize, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.resume = Some(position);
        self.restore_position(cx);
        self.save = Some(Rc::new(save));
    }

    fn restore_position(&mut self, cx: &mut Context<Self>) {
        if let Some(position) = self.resume && (position < self.steps.len() || !self.pending) {
            self.resume = None;
            self.set_index(position, cx);
        }
    }

    pub fn set_question_handler(&mut self, handler: impl Fn(String, &mut App) + 'static) {
        self.on_question = Some(Rc::new(handler));
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn can_autoplay_voice(&self) -> bool {
        self.autoplay_voice && !self.pending && !self.interrupted
    }

    /// During replay several prefixes can arrive for the same tool id.
    /// Preserve the user's selection, timers and fullscreen window.
    pub fn extend(&mut self, scene: Scene, cx: &mut Context<Self>) -> bool {
        if self.lesson_id.is_none() || self.lesson_id != scene.lesson_id || !self.pending
            || scene.scenes.len() < self.scenes.len() {
            return false;
        }
        self.pending = scene.pending;
        self.interrupted = scene.interrupted;
        self.chapters = scene.chapters;
        for visual in scene.scenes.into_iter().skip(self.scenes.len()) {
            self.steps.extend(visual.steps.iter().cloned());
            self.scenes.push(Rc::new(visual));
        }
        self.restore_position(cx);
        if self.playing && self.waiting {
            self.waiting = false;
            if self.index + 1 < self.steps.len() {
                self.show(self.index + 1, cx);
            } else if !self.pending {
                self.set_playing(false, cx);
            }
        }
        cx.notify();
        self.can_autoplay_voice()
    }

    fn render_chapters(&self, cx: &Context<Self>) -> impl IntoElement {
        let current = self.chapter_index();
        let colors = cx.theme().colors().clone();
        v_flex().w_full().gap_1().children(self.chapters.iter().enumerate().map(|(i, chapter)| {
            let first = chapter.start.map(|start| self.first_step(start));
            let selected = current == i;
            h_flex()
                .id(("lesson-chapter", i))
                .w_full()
                .flex_row_reverse()
                .gap_2()
                .px_2().py_1().rounded_md()
                .role(gpui::Role::Button)
                .aria_label(chapter.title.clone())
                .aria_selected(selected)
                .when(selected, |row| row.bg(colors.text_accent.opacity(0.1)))
                .when(first.is_none(), |row| row.opacity(0.5))
                .when_some(first, |row, index| {
                    row.cursor_pointer().hover(|style| style.bg(colors.element_hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.jump(index, window, cx)))
                })
                .child(Label::new(format!("{:02}", i+1)).size(LabelSize::Small)
                    .color(if selected { Color::Accent } else { Color::Muted }))
                .child(div().flex_1().min_w_0().text_sm().child(rtl_text(chapter.title.clone())))
                .when(first.is_none(), |row| row.child(Label::new(if self.interrupted { "—" } else { "…" })))
        }))
    }

    fn render_tools(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let expanded = window.window_handle().downcast::<LessonWindow>().is_some();
        h_flex().flex_wrap().gap_1()
            .child(Button::new("expand-lesson", if expanded { "رجوع" } else { "ملء الشاشة" })
                .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                    if expanded {
                        window.remove_window();
                        return;
                    }
                    let player = cx.entity();
                    let options = gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Fullscreen(window.bounds())),
                        ..Default::default()
                    };
                    window.defer(cx, move |_, cx| {
                        if let Err(error) = cx.open_window(options, |window, cx| {
                            window.set_window_title(NAME);
                            cx.new(|_| LessonWindow(player))
                        }) {
                            log::error!("Opening explanation window: {error:#}");
                        }
                    });
                })))
            .child(Button::new("zoom-out", "−").disabled(self.zoom <= 1.)
                .on_click(cx.listener(|this, _, _, cx| { this.zoom = (this.zoom - 0.25).max(1.); cx.notify(); })))
            .child(Button::new("reset-zoom", format!("{:.0}%", self.zoom * 100.))
                .on_click(cx.listener(|this, _, _, cx| { this.zoom = 1.; cx.notify(); })))
            .child(Button::new("zoom-in", "+").disabled(self.zoom >= 3.)
                .on_click(cx.listener(|this, _, _, cx| { this.zoom = (this.zoom + 0.25).min(3.); cx.notify(); })))
    }

    fn render_questions(&self, cx: &Context<Self>) -> impl IntoElement {
        let title = self.chapters.get(self.chapter_index()).map_or(&self.summary, |c| &c.title);
        h_flex().flex_row_reverse().flex_wrap().gap_1().children(
            ["اشرح أكتر", "اديني مثال", "بسطهالي", "وريني الكود", "ليه؟"].into_iter().enumerate().map(|(i, label)| {
                let question = format!("{label} — {title} ({})", self.current().0.summary);
                Button::new(("chapter-question", i), label)
                    .style(ButtonStyle::Filled)
                    .disabled(self.pending)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_playing(false, cx);
                        if let Some(handler) = this.on_question.clone() {
                            let question = question.clone();
                            let expanded = window.window_handle().downcast::<LessonWindow>().is_some();
                            cx.defer(move |cx| handler(question, cx));
                            if expanded { window.remove_window(); }
                        }
                    }))
            })
        )
    }

    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    fn current(&self) -> (&Rc<Scene>, usize) {
        let mut local = self.index;
        for scene in &self.scenes {
            if local < scene.steps.len() {
                return (scene, local);
            }
            local = local.saturating_sub(scene.steps.len());
        }
        // Even a malformed empty preview has the original scene.
        (&self.scenes[0], 0)
    }

    /// Draws every frame at this time into its step instead of animating.
    pub fn freeze_clock(&mut self, at: Option<Duration>, cx: &mut Context<Self>) {
        self.clock = at;
        cx.notify();
    }

    fn set_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let index = index.min(self.steps.len().saturating_sub(1));
        if index != self.index {
            self.index = index;
            if let Some(save) = &self.save && self.resume.is_none() {
                save(index, cx);
            }
            self.shown_at = cx.background_executor().now();
        }
    }

    /// Plays the current step's animations again from the start.
    fn replay(&mut self, cx: &mut Context<Self>) {
        self.shown_at = cx.background_executor().now();
        cx.notify();
    }

    /// What اسمع does: start or stop the voice for this explanation.
    pub fn set_listen_handler(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_listen = Some(Rc::new(handler));
    }

    /// The steps as one passage, for the voice to read.
    pub fn passage(&self) -> String {
        self.steps
            .iter()
            .map(|step| step.say.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn voice(&self) -> Voice {
        self.voice
    }

    pub fn set_voice_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        self.voice_error = error;
        cx.notify();
    }

    pub fn set_voice(&mut self, voice: Voice, cx: &mut Context<Self>) {
        if voice != Voice::Off {
            self.voice_error = None;
        }
        if voice != Voice::Off && self.voice == Voice::Off {
            self.playing = false;
            self.advance = None;
            self.spoken_word = None;
        }
        if voice == Voice::Off {
            self.spoken_word = None;
        }
        self.holding = false;
        self.voice = voice;
        cx.notify();
    }

    /// The voice said a word: show its step and light up the words so far.
    pub fn spoken(&mut self, spoken: Spoken, cx: &mut Context<Self>) {
        if self.voice == Voice::Off {
            return;
        }
        self.holding = false;
        // The voice starts on a step that was already up silently, so its
        // first word plays the step's animations again.
        let restart = self.spoken_word.is_none() && spoken.step == self.index;
        self.set_index(spoken.step, cx);
        if restart {
            self.shown_at = cx.background_executor().now();
        }
        self.spoken_word = Some(if spoken.finished {
            usize::MAX
        } else {
            spoken.word
        });
        cx.notify();
    }

    /// The user is talking; the caption dims until the voice goes on.
    pub fn hold(&mut self, cx: &mut Context<Self>) {
        if self.voice != Voice::Off {
            self.holding = true;
            cx.notify();
        }
    }

    /// Shows step `index` (from zero) and keeps playing if it was.
    pub fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        self.show(index, cx);
    }

    fn show(&mut self, index: usize, cx: &mut Context<Self>) {
        let index = index.min(self.steps.len().saturating_sub(1));
        if index == self.index {
            self.shown_at = cx.background_executor().now();
        }
        self.set_index(index, cx);
        self.schedule(cx);
        cx.notify();
    }

    fn set_playing(&mut self, playing: bool, cx: &mut Context<Self>) {
        self.waiting = false;
        if playing && !self.playing && !self.pending && self.index + 1 == self.steps.len() {
            self.set_index(0, cx);
        }
        self.playing = playing;
        self.schedule(cx);
        cx.notify();
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.advance = None;
        if !self.playing {
            return;
        }
        let words = self
            .steps
            .get(self.index)
            .map_or(0, |step| step.say.split_whitespace().count());
        let (scene, local) = self.current();
        let wait = (WORD_TIME * words as u32 + STEP_PAUSE)
            .max(SHORTEST_STEP)
            .max(diagram::settle_time(scene, local));
        self.advance = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                if this.index + 1 < this.steps.len() {
                    this.show(this.index + 1, cx);
                } else if this.pending {
                    this.waiting = true;
                } else {
                    this.set_playing(false, cx);
                }
            })
            .ok();
        }));
    }

    fn render_diagram(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (scene, local) = self.current();
        if scene.kind == Kind::None {
            return None;
        }
        let colors = cx.theme().colors();
        let still = cx.reduce_motion();
        let elapsed = match self.clock {
            Some(at) => at,
            None if still => Duration::from_secs(60),
            None => cx
                .background_executor()
                .now()
                .saturating_duration_since(self.shown_at),
        };
        let animate = self.clock.is_none() && !still;
        Some(
            div()
                .id("explain-diagram")
                .aria_label(
                    scene
                        .illustration
                        .as_ref()
                        .map_or_else(|| scene.summary.clone(), |art| art.alt.clone()),
                )
                .w_full()
                .rounded_lg()
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.panel_background)
                .max_h(window.viewport_size().height * 0.58)
                .overflow_scroll()
                .cursor_pointer()
                .tooltip(Tooltip::text("اضغط عشان تعيد الحركة"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.replay(cx)))
                .child(div().w(gpui::relative(self.zoom)).flex_none().child(diagram::Diagram::new(
                    scene.clone(),
                    local,
                    elapsed,
                    animate,
                    window,
                    cx,
                ).magnify(self.zoom)))
                .into_any_element(),
        )
    }

    fn jump(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.autoplay_voice = false;
        self.outline_open = false;
        if self.voice != Voice::Off {
            // The voice handler updates this same entity, so it must run
            // after the click handler has released the view.
            if let Some(handler) = self.on_listen.clone() {
                window.defer(cx, move |window, cx| handler(window, cx));
            }
            self.set_voice(Voice::Off, cx);
        }
        self.playing = false;
        self.waiting = false;
        self.show(index, cx);
    }

    fn render_scenes(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let range = self.chapter_range();
        let mut start = self.first_step(range.start);
        h_flex()
            .w_full()
            .tab_group()
            .flex_row_reverse()
            .flex_wrap()
            .gap_1()
            .children(self.scenes.iter().enumerate().filter(|(i, _)| range.contains(i)).map(|(number, scene)| {
                let first = start;
                start += scene.steps.len();
                let selected = (first..start).contains(&self.index);
                let accent = colors.text_accent;
                v_flex()
                    .id(("explain-scene", number))
                    .role(gpui::Role::Button)
                    .aria_label(scene.summary.clone())
                    .aria_selected(selected)
                    .tab_index(number as isize)
                    .focus_visible(move |style| style.border_color(accent).border_2())
                    .flex_basis(px(82.))
                    .flex_grow_1()
                    .min_w_0()
                    .p_1()
                    .gap_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(if selected {
                        accent
                    } else {
                        colors.border_variant
                    })
                    .when(selected, |this| this.bg(accent.opacity(0.1)))
                    .cursor_pointer()
                    .overflow_hidden()
                    .child(diagram::Diagram::thumbnail(scene.clone(), window, cx))
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_center()
                            .truncate()
                            .child(scene.summary.clone()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.jump(first, window, cx)
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.jump(first, window, cx);
                            }
                        },
                    ))
            }))
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let count = self.steps.len();
        let range = self.chapter_range();
        let dots = h_flex()
            .flex_1()
            .justify_center()
            .gap_1()
            .children((self.first_step(range.start)..self.first_step(range.end)).map(|index| {
                let on = index == self.index;
                div()
                    .h(px(6.))
                    .w(if on { px(16.) } else { px(6.) })
                    .rounded_full()
                    .bg(if on {
                        colors.text_accent
                    } else if index < self.index {
                        colors.text_muted
                    } else {
                        colors.border
                    })
            }));
        h_flex()
            .gap_1()
            .child(
                IconButton::new("explain-previous", IconName::ChevronLeft)
                    .disabled(self.index == 0)
                    .tooltip(Tooltip::text("اللي فات"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.jump(this.index.saturating_sub(1), window, cx)
                    })),
            )
            .child(
                IconButton::new(
                    "explain-play",
                    if self.playing {
                        IconName::DebugPause
                    } else {
                        IconName::PlayFilled
                    },
                )
                .icon_color(Color::Accent)
                .tooltip(Tooltip::text(if self.playing { "وقّف" } else { "شغّل" }))
                .disabled(self.voice != Voice::Off)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.set_playing(!this.playing, cx)
                })),
            )
            .child(
                IconButton::new("explain-next", IconName::ChevronRight)
                    .disabled(self.index + 1 >= count)
                    .tooltip(Tooltip::text("اللي بعده"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.jump(this.index + 1, window, cx)
                    })),
            )
            .child(dots)
            .when(self.on_listen.is_some(), |this| {
                let label = match self.voice {
                    Voice::Off => "اسمع",
                    Voice::Connecting => "بيوصل…",
                    Voice::Live => "وقّف الصوت",
                };
                let handler = self.on_listen.clone();
                this.child(
                    Button::new("explain-listen", label)
                        .disabled(self.pending)
                        .style(if self.voice == Voice::Off {
                            ButtonStyle::Filled
                        } else {
                            ButtonStyle::Tinted(TintColor::Accent)
                        })
                        .start_icon(Icon::new(IconName::AudioOn).size(IconSize::Small))
                        .on_click(move |_, window, cx| {
                            if let Some(handler) = &handler {
                                handler(window, cx);
                            }
                        }),
                )
            })
    }
}

impl ExplainScene {
    /// Colors the caption's words that name a part with an idea color, so
    /// the words and the part read as one idea.
    fn caption_colors(&self, caption: &str) -> Rc<Vec<Option<Hsla>>> {
        let mut names: Vec<(String, Hsla)> = Vec::new();
        // A word naming two parts goes to the one this step talks about,
        // and never to a part that has turned into another.
        let (scene, local) = self.current();
        let timeline = diagram::Timeline::new(scene);
        let named: Vec<&str> = scene.steps
            .get(local)
            .map(diagram::mentions)
            .unwrap_or_default();
        let mut parts: Vec<(usize, &Part)> = scene.parts
            .iter()
            .enumerate()
            .filter(|(index, _)| !timeline.gone(*index, local))
            .collect();
        parts.sort_by_key(|(_, part)| !named.contains(&part.id.as_str()));
        for (_, part) in parts {
            let Some(color) = part.color.as_deref().and_then(diagram::idea_color) else {
                continue;
            };
            let words = part.label.split_whitespace().chain(part.term.iter().flat_map(|term| term.split_whitespace()));
            for word in words {
                let word = normalize_word(word);
                // "الـ" alone names nothing.
                if word.chars().count() > 2 {
                    names.push((word, color));
                }
            }
        }
        Rc::new(
            caption
                .split_whitespace()
                .map(|word| {
                    let word = normalize_word(word);
                    names
                        .iter()
                        .find(|(name, _)| *name == word || (word.starts_with("ال") && word[("ال".len())..] == **name))
                        .map(|(_, color)| *color)
                })
                .collect(),
        )
    }
}

impl Render for ExplainScene {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let diagram = self.render_diagram(window, cx);
        let colors = cx.theme().colors().clone();
        let caption = self.steps
            .get(self.index)
            .map(|step| step.say.clone())
            .unwrap_or_default();
        let caption_colors = self.caption_colors(&caption);
        let current = self.chapter_index();
        let question = self.chapters.get(current).map(|c| c.question.as_ref().unwrap_or(&c.title))
            .filter(|_| self.chapters.len() > 1).unwrap_or(&self.summary);
        v_flex()
            .w_full()
            .gap_2()
            .child(
                v_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_0p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.element_background)
                    .child(
                        div()
                            .w_full()
                            .text_right()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(colors.text_accent)
                            .child(if self.chapters.len() > 1 {
                                format!("الفصل {} من {}", current + 1, self.chapters.len())
                            } else {
                                "الشرح".to_string()
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(rtl_text(question.clone())),
                    ),
            )
            .when(self.chapters.len() > 3, |this| this.child(
                Button::new("lesson-index", if self.outline_open { "اخفي الفصول" } else { "كل الفصول" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.outline_open = !this.outline_open;
                        cx.notify();
                    }))
            ))
            .when(self.chapters.len() > 1 && (self.chapters.len() <= 3 || self.outline_open), |this| this.child(self.render_chapters(cx)))
            .when(self.interrupted, |this| this.child(Label::new("الشرح وقف قبل ما كل الفصول تجهز").color(Color::Warning)))
            .when(self.scenes.len() > 1, |this| this.child(self.render_scenes(window, cx)))
            .child(self.render_tools(window, cx))
            .children(diagram)
            .child(
                div()
                    .id("explain-caption")
                    .w_full()
                    .min_h(px(44.))
                    .text_base()
                    .line_height(rems(1.7))
                    .when(self.holding, |this| this.opacity(0.55))
                    .child(match self.voice {
                        Voice::Off => rtl_text(caption).word_colors(caption_colors),
                        Voice::Connecting | Voice::Live => {
                            // Nothing heard yet lights nothing up.
                            let word = self.spoken_word.unwrap_or(0);
                            let later = colors.text_muted.opacity(0.6);
                            let now = if self.spoken_word.is_some() {
                                colors.text_accent
                            } else {
                                later
                            };
                            rtl_text(caption)
                                .word_colors(caption_colors)
                                .highlight(word, now, later)
                        }
                    }),
            )
            .child(self.render_controls(cx))
            .when(self.on_question.is_some(), |this| this.child(self.render_questions(cx)))
            .when_some(self.voice_error.clone(), |this, error| {
                this.child(
                    div()
                        .w_full()
                        .text_sm()
                        .text_color(cx.theme().status().error)
                        .child(rtl_text(error)),
                )
            })
    }
}

/// شعبنهالي's Markdown as plain lines: bullets become dots, and emphasis
/// and code marks go, since the lines are drawn as plain text.
pub fn plain_text(markdown: &str) -> String {
    markdown
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            let line = match trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
                Some(rest) => format!("• {rest}"),
                None => trimmed.trim_start_matches('#').trim_start().to_owned(),
            };
            line.replace("**", "").replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The face on the شعبنهالي button.
pub fn face(size: Pixels) -> impl IntoElement {
    img(FACE.clone()).size(size).rounded_full().flex_none()
}

/// The شعبنهالي button that explains a thread's latest output.
pub fn explain_button(
    id: impl Into<ElementId>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let colors = cx.theme().colors();
    h_flex()
        .id(id.into())
        .gap_2()
        .pl_1()
        .pr_3()
        .py_1()
        .rounded_full()
        .border_1()
        .border_color(colors.border)
        .bg(colors.element_background)
        .hover(|style| style.bg(colors.element_hover))
        .cursor_pointer()
        .child(face(px(22.)))
        .child(
            Label::new(NAME)
                .size(LabelSize::Small)
                .weight(FontWeight::SEMIBOLD)
                .color(Color::Accent),
        )
        .tooltip(Tooltip::text("اشرحلي آخر رد بالعربي"))
        .on_click(on_click)
}

/// A message شعبنهالي prepared for the thread. Nothing goes out until the
/// user sends it.
pub fn proposal_card(
    proposal: &Proposal,
    on_answer: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let colors = cx.theme().colors();
    let status = cx.theme().status();
    let (heading, border, background): (&str, Hsla, Hsla) = match proposal.status.as_str() {
        "sent" => (
            "اتبعت للـ thread:",
            status.success.opacity(0.6),
            status.success.opacity(0.1),
        ),
        "sending" => (
            "بيتبعت للـ thread…",
            status.info.opacity(0.6),
            status.info.opacity(0.1),
        ),
        "dismissed" => ("اتلغى:", colors.border_variant, colors.panel_background),
        _ => (
            "جاهز يتبعت للـ thread بالإنجليزي:",
            status.info.opacity(0.6),
            status.info.opacity(0.1),
        ),
    };
    let on_answer = Arc::new(on_answer);
    v_flex()
        .w_full()
        .p_3()
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(background)
        .when(proposal.status == "dismissed", |this| this.opacity(0.6))
        .child(
            div()
                .w_full()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .child(rtl_text(heading)),
        )
        .child(Label::new(proposal.text.clone()).size(LabelSize::Small))
        .when(proposal.is_ready(), |this| {
            let send = on_answer.clone();
            let drop = on_answer.clone();
            this.child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("proposal-send", proposal.id.len()), "ابعت")
                            .style(ButtonStyle::Filled)
                            .on_click(move |_, window, cx| send(true, window, cx)),
                    )
                    .child(
                        Button::new(("proposal-drop", proposal.id.len()), "مش دلوقتي")
                            .on_click(move |_, window, cx| drop(false, window, cx)),
                    ),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene() -> Scene {
        let meta = json!({ "yonder": { "scene": {
            "summary": "s",
            "kind": "flow",
            "parts": [
                { "id": "a", "label": "a" },
                { "id": "b", "label": "b" },
                { "id": "c", "label": "c" },
                { "id": "d", "label": "d" },
            ],
            "links": [["a", "b"], ["b", "c"], ["a", "d"]],
            "steps": [
                { "say": "one", "move": ["a", "b"] },
                { "say": "two", "mark": { "c": "problem" }, "note": { "part": "c", "text": "2,000" } },
            ],
        } } });
        Scene::from_meta(meta.as_object().unwrap()).unwrap()
    }

    #[test]
    fn flows_lay_parts_below_what_links_to_them() {
        let scene = scene();
        let rows: Vec<Vec<&str>> = scene
            .rows()
            .iter()
            .map(|row| row.iter().map(|part| part.id.as_str()).collect())
            .collect();
        assert_eq!(rows, vec![vec!["a"], vec!["b", "d"], vec!["c"]]);
    }

    #[test]
    fn parts_wait_for_the_step_that_names_them() {
        let scene = scene();
        let timeline = diagram::Timeline::new(&scene);
        let index = |id: &str| scene.parts.iter().position(|part| part.id == id).unwrap();
        assert_eq!(timeline.appear(index("c"), 0, 5_000.), 0., "c only shows up in step two");
        assert_eq!(timeline.appear(index("c"), 1, 0.), 0., "and pops in a moment after it starts");
        assert_eq!(timeline.appear(index("c"), 1, 5_000.), 1.);
        assert_eq!(timeline.appear(index("d"), 1, 0.), 1., "d is never named, so it shows all along");
        let marks = diagram::marks_until(&scene, Some(1));
        assert_eq!(marks.get("c"), Some(&Mark::Problem));
        assert!(diagram::marks_until(&scene, Some(0)).is_empty());
    }

    #[gpui::test]
    fn caption_words_take_their_parts_colors(cx: &mut gpui::TestAppContext) {
        let meta = json!({ "yonder": { "scene": {
            "summary": "s",
            "kind": "flow",
            "parts": [{ "id": "hub", "label": "الـ hub", "color": "yellow" }],
            "steps": [{ "say": "الـ hub كان بيقص." }],
        } } });
        let scene = Scene::from_meta(meta.as_object().unwrap()).unwrap();
        let view = cx.new(|cx| ExplainScene::new(scene, false, cx));
        view.update(cx, |view, _| {
            let colors = view.caption_colors("الـ hub كان بيقص.");
            assert_eq!(colors.len(), 4);
            assert!(colors[0].is_none(), "الـ alone names nothing");
            assert_eq!(colors[1], diagram::idea_color("yellow"));
            assert!(colors[2].is_none());
        });
    }

    #[gpui::test]
    fn restored_visuals_share_one_voice_timeline(cx: &mut gpui::TestAppContext) {
        let saved: Value =
            serde_json::from_str(include_str!("../examples/fixtures/mixed.json")).unwrap();
        let meta = json!({"yonder":{"scene":saved}});
        let scene = Scene::from_meta(meta.as_object().unwrap()).unwrap();
        let view = cx.new(|cx| ExplainScene::new(scene, false, cx));
        view.update(cx, |view, cx| {
            assert_eq!(view.steps().len(), 5);
            assert_eq!(view.passage(), "الـ App بيسأل الـ cache. تخيّل إنك جبت كتاب من الرف. لو سيبته مفتوح على مكتبك هترجعله أسرع. الـ App بيطلب نفس البيانات. الـ cache بيرد فورًا.");
            assert!(!view.playing);
            view.set_voice(Voice::Live, cx);
            for (step, kind, local) in [(0, Kind::Flow, 0), (1, Kind::Illustration, 0),
                (2, Kind::Illustration, 1), (3, Kind::Sequence, 0), (4, Kind::Sequence, 1)] {
                view.spoken(Spoken { step, word: 0, finished: false }, cx);
                assert_eq!((view.current().0.kind, view.current().1), (kind, local));
            }
            view.set_voice(Voice::Off, cx);
            view.go_to(2, cx);
            let art = view.current().0.illustration.as_ref().unwrap();
            assert_eq!(art.layers[1].frame(1, 0.5).offset, [0., -10.]);
            view.go_to(4, cx);
            view.set_playing(true, cx);
            assert_eq!(view.index, 0);
        });
    }

    #[gpui::test]
    fn chapter_updates_keep_playback_position_and_resume_after_replay(cx: &mut gpui::TestAppContext) {
        let mut saved: Value =
            serde_json::from_str(include_str!("../examples/fixtures/mixed.json")).unwrap();
        saved["lessonId"] = json!("lesson");
        saved["chapters"] = json!([{"title":"أ","start":0},{"title":"ب","start":null}]);
        saved["pending"] = json!(true);
        let parse = |saved: &Value| {
            let meta = json!({"yonder":{"scene":saved}});
            Scene::from_meta(meta.as_object().unwrap()).unwrap()
        };
        let prefix = parse(&saved);
        let scenes = saved["scenes"].as_array().unwrap().clone();
        saved["scenes"].as_array_mut().unwrap().extend(scenes);
        saved["chapters"][1]["start"] = json!(3);
        saved["pending"] = json!(false);
        let view = cx.new(|cx| ExplainScene::new(prefix.clone(), false, cx));
        view.update(cx, |view, cx| {
            view.go_to(3, cx);
            assert!(!view.extend(parse(&saved), cx));
            assert_eq!(view.index(), 3);
            assert_eq!(view.steps().len(), 10);
            assert_eq!(view.chapter_range(), 0..3);
            view.go_to(5, cx);
            assert_eq!(view.chapter_index(), 1);
            assert_eq!(view.chapter_range(), 3..6);
            assert!(!view.extend(parse(&saved), cx));
            assert_eq!(view.steps().len(), 10);
        });
        let live = cx.new(|cx| ExplainScene::new(prefix.clone(), true, cx));
        live.update(cx, |view, cx| {
            assert!(!view.playing);
            assert!(!view.can_autoplay_voice());
            assert!(view.extend(parse(&saved), cx));
            assert_eq!(view.index(), 0);
        });
        let replay = cx.new(|cx| ExplainScene::new(prefix, false, cx));
        replay.update(cx, |view, cx| {
            view.set_position_handler(7, |_, _| {}, cx);
            view.extend(parse(&saved), cx);
            assert_eq!(view.index(), 7);
            view.set_voice(Voice::Connecting, cx);
            assert_eq!(view.index(), 7);
        });
    }

    #[test]
    fn links_read_as_pairs_or_with_labels() {
        let links: Vec<Link> = serde_json::from_value(json!([
            ["a", "b"],
            { "from": "b", "to": "c", "label": "on error", "style": "dashed" },
            { "from": "c", "to": "d", "style": "sparkly" },
        ]))
        .unwrap();
        assert_eq!((links[0].from(), links[0].to(), links[0].label()), ("a", "b", None));
        assert_eq!(links[1].label(), Some("on error"));
        assert_eq!(links[1].style(), LinkStyle::Dashed);
        assert_eq!(links[2].style(), LinkStyle::Solid, "an unknown style draws plain");
    }

    #[test]
    fn voice_appends_preserve_the_remaining_passage_within_the_limit() -> anyhow::Result<()> {
        let steps: Vec<Step> = serde_json::from_value(json!([
            { "say": "خطوة فاتت" },
            { "say": "الـ hub بيرجع كل المحادثات." },
            { "say": "إِزّاي نكمّل من نفس المكان؟ 🎧 ".repeat(100) },
            { "say": "🦀".repeat(220) },
            { "say": "آخر خطوة." },
        ]))?;
        assert_eq!(narration_events(&steps[1..2]).len(), 1);
        let events = narration_events(&steps[1..]);
        assert!(events.len() > 2);
        let mut received = String::new();
        for event in events {
            let event: Value = serde_json::from_str(&event)?;
            assert_eq!(event["type"], "session.context.append");
            assert_eq!(event["content"][0]["type"], "input_text");
            let text = event["content"][0]["text"].as_str().unwrap_or_default();
            assert!((1..=480).contains(&text.len()));
            received.push_str(text);
        }
        let expected = steps[1..].iter().map(|step| step.say.as_str()).collect::<Vec<_>>().join(" ");
        assert_eq!(received, format!("{VOICE_HEADER}{expected}"));
        Ok(())
    }

    #[test]
    fn the_narrator_follows_the_voice_through_the_steps() {
        let steps: Vec<Step> = serde_json::from_value(json!([
            { "say": "الـ agent كتب رد طويل." },
            { "say": "الـ hub كان بيقص عند ألفين حرف." },
        ]))
        .unwrap();
        let mut narrator = Narrator::new(&steps);
        // The voice adds a word of its own and sends words in pieces.
        let mut heard = narrator.feed("تمام، الـ agent ك");
        heard.extend(narrator.feed("تب رد طويل. الـ "));
        heard.extend(narrator.feed("hub كان بيقص عند ألفين حرف."));
        heard.extend(narrator.flush());
        let positions: Vec<(usize, usize)> = heard.iter().map(|spoken| (spoken.step, spoken.word)).collect();
        assert_eq!(
            positions,
            vec![(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (1, 0), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (1, 6)]
        );
        assert!(heard.last().unwrap().finished);
        assert!(!heard[4].finished);
    }

    #[test]
    fn words_match_without_diacritics_or_alef_forms() {
        assert_eq!(normalize_word("إِنتَ،"), normalize_word("انت"));
        assert_eq!(normalize_word("رسالةٌ"), normalize_word("رساله"));
    }

    #[test]
    fn proposals_read_from_tool_call_meta() {
        let meta = json!({ "yonder": { "proposal": { "id": "call_1", "text": "Add a test.", "status": "ready" } } });
        let proposal = Proposal::from_meta(meta.as_object().unwrap()).unwrap();
        assert!(proposal.is_ready());
        assert_eq!(proposal.text, "Add a test.");
    }
}

