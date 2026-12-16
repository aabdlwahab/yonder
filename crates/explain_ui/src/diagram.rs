//! The diagram under an explanation, drawn by hand so that parts can pop in,
//! arrows can draw themselves, messages can fly between lifelines and a dot
//! can travel along a link while the voice talks about it.

use std::cell::RefCell;
use std::f32::consts::FRAC_PI_2;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AvailableSpace, BorderStyle, Bounds, Element, Font, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, PathBuilder, Pixels, Rgba, SharedString,
    ShapedLine, Size, Style, TextAlign, TextRun, Window, px, quad, relative, size,
};
use ui::prelude::*;

use crate::{Kind, LinkStyle, Mark, Part, RIGHT_TO_LEFT_MARK, Scene, Shape, Side, Step};

const PAD: f32 = 12.;
const GAP: f32 = 10.;
const LABEL_SIZE: f32 = 13.;
const LINE: f32 = 19.;
const SMALL_SIZE: f32 = 11.;
const SMALL_LINE: f32 = 15.;
const MESSAGE_SIZE: f32 = 12.;
const BOX_PAD_X: f32 = 10.;
const BOX_PAD_Y: f32 = 8.;
/// Room above the first row for a note badge sitting on a part's edge.
const NOTE_ROOM: f32 = 10.;
/// The stick figure's height above an actor's name.
const FIGURE: f32 = 42.;
const ACTOR_COLUMN: f32 = 84.;
/// A chart row's share for the bar's name; the bar takes the rest.
const BAR_LABEL: f32 = 0.36;
/// Room left of a bar for its number.
const BAR_NUMBER: f32 = 58.;
/// The code kind's line height and its line-number gutter.
const CODE_LINE: f32 = 22.;
const CODE_GUTTER: f32 = 34.;
const CHECK_BOX: f32 = 18.;
/// Space between git branch columns.
const BRANCH_GAP: f32 = 24.;
/// The furthest the camera moves in.
const MOST_ZOOM: f32 = 1.8;

/// How long a step's animations run; frames stop after this.
const SETTLE: Duration = Duration::from_millis(3400);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pt {
    x: f32,
    y: f32,
}

fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn cx(&self) -> f32 {
        self.x + self.w / 2.
    }
    fn cy(&self) -> f32 {
        self.y + self.h / 2.
    }
    fn center(&self) -> Pt {
        pt(self.cx(), self.cy())
    }
    fn right(&self) -> f32 {
        self.x + self.w
    }
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn dilate(&self, amount: f32) -> Self {
        Rect {
            x: self.x - amount,
            y: self.y - amount,
            w: self.w + amount * 2.,
            h: self.h + amount * 2.,
        }
    }
    fn scaled(&self, scale: f32) -> Self {
        let w = self.w * scale;
        let h = self.h * scale;
        Rect {
            x: self.cx() - w / 2.,
            y: self.cy() - h / 2.,
            w,
            h,
        }
    }
}

/// The fonts the diagram draws with.
#[derive(Clone)]
pub(crate) struct Fonts {
    ui: Font,
    bold: Font,
    mono: Font,
    mono_bold: Font,
}

impl Fonts {
    pub(crate) fn new(window: &Window, cx: &App) -> Self {
        let ui = window.text_style().font();
        let mono = Font {
            family: theme::theme_settings(cx).buffer_font(cx).family.clone(),
            ..ui.clone()
        };
        Self {
            bold: Font {
                weight: FontWeight::SEMIBOLD,
                ..ui.clone()
            },
            mono_bold: Font {
                weight: FontWeight::SEMIBOLD,
                ..mono.clone()
            },
            ui,
            mono,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    border: Hsla,
    faint: Hsla,
    surface: Hsla,
    stage: Hsla,
    lane: Hsla,
    error: Hsla,
    success: Hsla,
    info: Hsla,
}

impl Palette {
    pub(crate) fn new(cx: &App) -> Self {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        Self {
            text: colors.text,
            muted: colors.text_muted,
            accent: colors.text_accent,
            border: colors.border,
            faint: colors.border_variant,
            surface: colors.editor_background,
            stage: colors.panel_background,
            lane: colors.element_background,
            error: status.error,
            success: status.success,
            info: status.info,
        }
    }

    /// Status backgrounds are solid in some themes; a light tint keeps the
    /// label readable in all of them.
    fn mark(&self, mark: Mark) -> (Hsla, Hsla) {
        match mark {
            Mark::Problem => (self.error.opacity(0.16), self.error.opacity(0.8)),
            Mark::Good => (self.success.opacity(0.16), self.success.opacity(0.8)),
            Mark::New => (self.info.opacity(0.16), self.info.opacity(0.8)),
            Mark::Plain => (self.surface, self.border),
        }
    }
}

fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let from = Rgba::from(from);
    let to = Rgba::from(to);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    Hsla::from(Rgba {
        r: lerp(from.r, to.r),
        g: lerp(from.g, to.g),
        b: lerp(from.b, to.b),
        a: lerp(from.a, to.a),
    })
}

/// Colors for ideas, so a part and the words about it share one color.
pub(crate) fn idea_color(name: &str) -> Option<Hsla> {
    let hex = match name {
        "blue" => 0x58C4DD,
        "teal" => 0x5CD0B3,
        "green" => 0x83C167,
        "yellow" => 0xE8C547,
        "orange" => 0xF0883E,
        "red" => 0xFC6255,
        "pink" => 0xD147BD,
        "purple" => 0x9A72AC,
        _ => return None,
    };
    Some(Hsla::from(gpui::rgb(hex)))
}

fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

fn lerp_rect(from: Rect, to: Rect, t: f32) -> Rect {
    Rect {
        x: lerp(from.x, to.x, t),
        y: lerp(from.y, to.y, t),
        w: lerp(from.w, to.w, t),
        h: lerp(from.h, to.h, t),
    }
}

/// A number as people read it: thousands grouped, a decimal only when the
/// values have one.
pub(crate) fn format_number(value: f64, decimals: bool) -> String {
    if decimals {
        return format!("{value:.1}");
    }
    let rounded = value.round() as i64;
    let digits = rounded.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if rounded < 0 {
        format!("-{grouped}")
    } else {
        grouped
    }
}

fn has_fraction(values: &[f64]) -> bool {
    values.iter().any(|value| value.fract().abs() > 1e-9)
}

fn progress(elapsed: f32, delay: f32, duration: f32) -> f32 {
    ((elapsed - delay) / duration).clamp(0., 1.)
}

fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4. * t * t * t
    } else {
        1. - (-2. * t + 2.).powi(3) / 2.
    }
}

/// Overshoots a little before settling, so things pop in.
fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.70158;
    let c3 = c1 + 1.;
    1. + c3 * (t - 1.).powi(3) + c1 * (t - 1.).powi(2)
}

fn is_rtl(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{0590}'..='\u{08FF}').contains(&c) || ('\u{FB1D}'..='\u{FEFC}').contains(&c))
}

fn shape_text(window: &Window, text: &str, font: &Font, size: f32, color: Hsla) -> ShapedLine {
    // A leading mark keeps a line that starts with an English word laid out
    // right to left.
    let text: SharedString = if is_rtl(text) {
        format!("{RIGHT_TO_LEFT_MARK}{text}").into()
    } else {
        text.to_owned().into()
    };
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, px(size), &[run], None)
}

#[derive(Clone)]
struct TextBlock {
    lines: Vec<SharedString>,
    font: Font,
    size: f32,
    line_height: f32,
    align: TextAlign,
}

impl TextBlock {
    fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_height
    }
}

struct Measure<'a> {
    window: &'a Window,
    fonts: &'a Fonts,
}

impl Measure<'_> {
    fn width(&self, text: &str, font: &Font, size: f32) -> f32 {
        shape_text(self.window, text, font, size, Hsla::default())
            .width
            .as_f32()
    }

    /// Breaks text into lines by words, in reading order.
    fn wrap(&self, text: &str, font: &Font, size: f32, width: f32) -> Vec<SharedString> {
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                let candidate = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if line.is_empty() || self.width(&candidate, font, size) <= width {
                    line = candidate;
                } else {
                    lines.push(SharedString::from(std::mem::take(&mut line)));
                    line = word.to_owned();
                }
            }
            lines.push(line.into());
        }
        lines
    }

    /// One line, cut with an ellipsis to fit. Paths keep their end, which
    /// says more than their start.
    fn fit(&self, text: &str, font: &Font, size: f32, width: f32, keep_end: bool) -> SharedString {
        if self.width(text, font, size) <= width {
            return text.to_owned().into();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut keep = chars.len();
        while keep > 1 {
            keep -= 1;
            let candidate: String = if keep_end {
                std::iter::once('…')
                    .chain(chars[chars.len() - keep..].iter().copied())
                    .collect()
            } else {
                chars[..keep].iter().copied().chain(std::iter::once('…')).collect()
            };
            if self.width(&candidate, font, size) <= width {
                return candidate.into();
            }
        }
        "…".into()
    }

    fn block(&self, text: &str, font: &Font, size: f32, line: f32, width: f32, align: TextAlign) -> TextBlock {
        TextBlock {
            lines: self.wrap(text, font, size, width),
            font: font.clone(),
            size,
            line_height: line,
            align,
        }
    }

    fn single(&self, text: &str, font: &Font, size: f32, line: f32, width: f32, align: TextAlign) -> TextBlock {
        TextBlock {
            lines: vec![self.fit(text, font, size, width, false)],
            font: font.clone(),
            size,
            line_height: line,
            align,
        }
    }

    fn node(&self, part: &Part, shape: NodeShape, width: f32) -> Node {
        let fonts = self.fonts;
        let mut node = Node {
            rect: Rect::default(),
            shape,
            label: self.block("", &fonts.bold, LABEL_SIZE, LINE, width, TextAlign::Center),
            term: None,
            fields: None,
            header: 0.,
        };
        let term = |inner: f32, align: TextAlign| {
            part.term
                .as_ref()
                .map(|term| self.single(term, &fonts.mono, SMALL_SIZE, SMALL_LINE, inner, align))
        };
        let height = match shape {
            NodeShape::Ellipse => {
                let inner = width * 0.72;
                node.label = self.block(&part.label, &fonts.bold, LABEL_SIZE, LINE, inner, TextAlign::Center);
                node.term = term(inner, TextAlign::Center);
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                (node.label.height() + term_height + 22.).max(46.)
            }
            NodeShape::Actor => {
                node.label = self.block(&part.label, &fonts.bold, MESSAGE_SIZE, SMALL_LINE + 1., width, TextAlign::Center);
                node.term = term(width, TextAlign::Center);
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                FIGURE + 4. + node.label.height() + term_height
            }
            NodeShape::Class => {
                let inner = width - BOX_PAD_X * 2.;
                let mut header = BOX_PAD_Y;
                match &part.term {
                    Some(term) => {
                        node.term = Some(self.single(term, &fonts.mono_bold, LABEL_SIZE, LINE, inner, TextAlign::Center));
                        node.label = self.block(&part.label, &fonts.ui, MESSAGE_SIZE, SMALL_LINE + 1., inner, TextAlign::Center);
                        header += LINE + node.label.height();
                    }
                    None => {
                        node.label = self.block(&part.label, &fonts.bold, LABEL_SIZE, LINE, inner, TextAlign::Center);
                        header += node.label.height();
                    }
                }
                header += BOX_PAD_Y * 0.75;
                node.header = header;
                if part.fields.is_empty() {
                    header + BOX_PAD_Y * 0.25
                } else {
                    let lines = part
                        .fields
                        .iter()
                        .map(|field| self.fit(field, &fonts.mono, SMALL_SIZE, inner, false))
                        .collect();
                    let fields = TextBlock {
                        lines,
                        font: fonts.mono.clone(),
                        size: SMALL_SIZE,
                        line_height: SMALL_LINE,
                        align: TextAlign::Left,
                    };
                    let height = header + 6. + fields.height() + BOX_PAD_Y;
                    node.fields = Some(fields);
                    height
                }
            }
            NodeShape::File => {
                let badge = part.term.as_deref().unwrap_or_default();
                let badge_width = if badge.is_empty() {
                    0.
                } else {
                    self.width(badge, &fonts.mono, SMALL_SIZE) + 14.
                };
                node.term = (!badge.is_empty())
                    .then(|| self.single(badge, &fonts.mono, SMALL_SIZE, SMALL_LINE, badge_width, TextAlign::Center));
                node.header = badge_width;
                let inner = width - BOX_PAD_X * 2. - badge_width - 8.;
                node.label = TextBlock {
                    lines: vec![self.fit(&part.label, &fonts.mono, MESSAGE_SIZE, inner, true)],
                    font: fonts.mono.clone(),
                    size: MESSAGE_SIZE,
                    line_height: LINE,
                    align: TextAlign::Left,
                };
                34.
            }
            NodeShape::CodeLine => {
                let inner = width - CODE_GUTTER - BOX_PAD_X * 2.;
                node.label = TextBlock {
                    lines: vec![self.fit(&part.label, &fonts.mono, MESSAGE_SIZE, inner, false)],
                    font: fonts.mono.clone(),
                    size: MESSAGE_SIZE,
                    line_height: CODE_LINE,
                    align: TextAlign::Left,
                };
                CODE_LINE
            }
            NodeShape::Field => {
                let key_width = width * 0.42;
                node.label = TextBlock {
                    lines: vec![self.fit(&part.label, &fonts.mono, MESSAGE_SIZE, key_width - 12., false)],
                    font: fonts.mono.clone(),
                    size: MESSAGE_SIZE,
                    line_height: CODE_LINE,
                    align: TextAlign::Left,
                };
                let value = part.term.as_deref().unwrap_or_default();
                node.term = Some(TextBlock {
                    lines: vec![self.fit(value, &fonts.mono_bold, MESSAGE_SIZE, width - key_width - BOX_PAD_X * 2., false)],
                    font: fonts.mono_bold.clone(),
                    size: MESSAGE_SIZE,
                    line_height: CODE_LINE,
                    align: TextAlign::Left,
                });
                node.header = key_width;
                CODE_LINE
            }
            NodeShape::Frame => {
                let inner = width - BOX_PAD_X * 2.;
                node.label = TextBlock {
                    lines: vec![self.fit(&part.label, &fonts.mono_bold, MESSAGE_SIZE, inner, false)],
                    font: fonts.mono_bold.clone(),
                    size: MESSAGE_SIZE,
                    line_height: LINE,
                    align: TextAlign::Left,
                };
                node.term = part.term.as_ref().map(|term| TextBlock {
                    lines: vec![self.fit(term, &fonts.mono, SMALL_SIZE, inner, true)],
                    font: fonts.mono.clone(),
                    size: SMALL_SIZE,
                    line_height: SMALL_LINE,
                    align: TextAlign::Left,
                });
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                BOX_PAD_Y * 2. + LINE + term_height
            }
            NodeShape::Legend => {
                node.label = self.single(&part.label, &fonts.bold, MESSAGE_SIZE, 22., width - 22., TextAlign::Right);
                22.
            }
            NodeShape::Commit => {
                node.label = self.block(&part.label, &fonts.bold, MESSAGE_SIZE + 1., LINE, width, TextAlign::Right);
                node.term = term(width, TextAlign::Right);
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                (node.label.height() + term_height + 8.).max(28.)
            }
            NodeShape::Check => {
                let inner = width - BOX_PAD_X * 2. - CHECK_BOX - 10.;
                node.label = self.block(&part.label, &fonts.bold, LABEL_SIZE, LINE, inner, TextAlign::Right);
                node.term = term(inner, TextAlign::Right);
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                (node.label.height() + term_height + BOX_PAD_Y * 2.).max(36.)
            }
            NodeShape::Bar | NodeShape::Span => {
                let inner = width * BAR_LABEL - BOX_PAD_X;
                node.label = self.block(&part.label, &fonts.bold, LABEL_SIZE, LINE, inner, TextAlign::Right);
                node.term = term(inner, TextAlign::Right);
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                (node.label.height() + term_height + 12.).max(34.)
            }
            NodeShape::Box | NodeShape::Pill | NodeShape::Layer | NodeShape::Step => {
                let pad = if shape == NodeShape::Pill { 16. } else { BOX_PAD_X };
                let inner = width - pad * 2.;
                let align = match shape {
                    NodeShape::Layer | NodeShape::Step => TextAlign::Right,
                    _ => TextAlign::Center,
                };
                node.label = self.block(&part.label, &fonts.bold, LABEL_SIZE, LINE, inner, align);
                node.term = term(inner, align);
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                BOX_PAD_Y * 2. + node.label.height() + term_height
            }
        };
        node.rect = Rect {
            x: 0.,
            y: 0.,
            w: width,
            h: height,
        };
        node
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeShape {
    Box,
    Pill,
    Ellipse,
    Actor,
    Class,
    Layer,
    Step,
    File,
    Bar,
    CodeLine,
    Commit,
    Span,
    Check,
    Field,
    Frame,
    Legend,
}

#[derive(Clone)]
struct Node {
    rect: Rect,
    shape: NodeShape,
    label: TextBlock,
    term: Option<TextBlock>,
    fields: Option<TextBlock>,
    /// A class's header height, or a file's badge width.
    header: f32,
}

impl Node {
    fn placed(mut self, x: f32, y: f32) -> Self {
        self.rect.x = x;
        self.rect.y = y;
        self
    }

    /// Where a line toward `toward` leaves this node.
    fn anchor(&self, toward: Pt) -> Pt {
        let center = self.rect.center();
        match self.shape {
            NodeShape::Actor => {
                let body = pt(center.x, self.rect.y + FIGURE * 0.55);
                let side = if toward.x >= body.x { 13. } else { -13. };
                pt(body.x + side, body.y)
            }
            NodeShape::Ellipse => {
                let (rx, ry) = (self.rect.w / 2., self.rect.h / 2.);
                let (dx, dy) = (toward.x - center.x, toward.y - center.y);
                let scale = 1. / ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt().max(f32::EPSILON);
                pt(center.x + dx * scale.min(1.), center.y + dy * scale.min(1.))
            }
            _ => center,
        }
    }
}

struct Edge {
    from: usize,
    to: usize,
    points: Vec<Pt>,
    label: Option<SharedString>,
    style: LinkStyle,
    /// Use case links between an actor and a use case have no arrowhead.
    arrow: bool,
    /// A git branch's color, instead of the usual gray.
    color: Option<Hsla>,
}

struct Lane {
    rect: Rect,
    label: TextBlock,
}

struct MessageRow {
    step: usize,
    order: usize,
    points: Vec<Pt>,
    label: TextBlock,
    label_rect: Rect,
    reply: bool,
}

#[derive(Default)]
pub(crate) struct Layout {
    width: f32,
    height: f32,
    /// One per part, in the scene's order.
    nodes: Vec<Option<Node>>,
    edges: Vec<Edge>,
    lanes: Vec<Lane>,
    boundary: Option<(Rect, Option<TextBlock>)>,
    lifelines: Vec<(usize, f32, f32, f32)>,
    messages: Vec<MessageRow>,
    headings: Vec<(Rect, SharedString)>,
    compare_arrow: Option<Pt>,
    rail: Option<f32>,
    start: Option<Pt>,
    /// The code kind's editor background.
    panel: Option<Rect>,
    /// The journey kind's track: its x, and the stops' dots on it.
    track: Option<f32>,
    /// The git kind's branches: name, color and where their line runs.
    branches: Vec<Branch>,
    /// The timeline kind's time axis.
    axis: Option<Axis>,
    plot: Option<PlotArea>,
    stage: Option<Stage>,
}

/// The canvas kind's stage: canvas units (x from -8 to 8, y from -4.5 to
/// 4.5, up positive, like Manim's) mapped onto the diagram.
#[derive(Clone, Copy)]
struct Stage {
    rect: Rect,
    unit: f32,
    /// The canvas point at the middle of the view.
    center: [f64; 2],
}

impl Stage {
    fn at(&self, [x, y]: [f64; 2]) -> Pt {
        pt(
            self.rect.cx() + (x - self.center[0]) as f32 * self.unit,
            self.rect.cy() - (y - self.center[1]) as f32 * self.unit,
        )
    }

    /// A stage that zooms to what the scene draws, at any step, so a few
    /// objects fill the view instead of sitting small in a corner.
    fn fitted(scene: &Scene, rect: Rect) -> Self {
        let mut low = [f64::MAX, f64::MAX];
        let mut high = [f64::MIN, f64::MIN];
        let mut include = |[x, y]: [f64; 2]| {
            low = [low[0].min(x), low[1].min(y)];
            high = [high[0].max(x), high[1].max(y)];
        };
        for (part, object) in scene.parts.iter().enumerate() {
            let places = std::iter::once(None).chain((0..scene.steps.len()).map(Some));
            for index in places {
                let center = canvas_center(scene, part, index);
                match canvas_outline(object, center) {
                    Some((outline, _)) => outline.into_iter().for_each(&mut include),
                    None => {
                        // Words take about half their letter height per letter.
                        let height = object.size.map(|[_, height]| height).filter(|height| *height > 0.).unwrap_or(0.45);
                        let half = (object.label.chars().count() as f64 * height * 0.28).max(0.6);
                        include([center[0] - half, center[1] - height]);
                        include([center[0] + half, center[1] + height]);
                    }
                }
            }
        }
        let whole = rect.w / 16.;
        if low[0] > high[0] {
            return Self { rect, unit: whole, center: [0., 0.] };
        }
        let (width, height) = (high[0] - low[0] + 1.6, high[1] - low[1] + 1.4);
        let unit = (rect.w / width as f32).min(rect.h / height as f32).clamp(whole, whole * 2.2);
        Self {
            rect,
            unit,
            center: [(low[0] + high[0]) / 2., (low[1] + high[1]) / 2.],
        }
    }
}

/// Where a canvas object sits at a step: its own place, or the last place a
/// shift moved it to.
fn canvas_center(scene: &Scene, part: usize, index: Option<usize>) -> [f64; 2] {
    let object = &scene.parts[part];
    let id = object.id.as_str();
    index
        .and_then(|index| {
            scene
                .steps
                .iter()
                .take(index + 1)
                .rev()
                .find_map(|step| step.shift.get(id).copied())
        })
        .or(object.at)
        .unwrap_or_default()
}

/// A canvas object's outline in canvas units around `center`, and whether
/// it is closed. Text has none.
fn canvas_outline(object: &Part, center: [f64; 2]) -> Option<(Vec<[f64; 2]>, bool)> {
    let [cx, cy] = center;
    let [width, height] = object.size.unwrap_or([0., 0.]);
    let ring = |radius_x: f64, radius_y: f64, count: usize| {
        (0..count)
            .map(|step| {
                let angle = step as f64 / count as f64 * std::f64::consts::TAU;
                [cx + radius_x * angle.cos(), cy + radius_y * angle.sin()]
            })
            .collect::<Vec<_>>()
    };
    let shift = |points: &[[f64; 2]]| {
        let [ax, ay] = object.at.unwrap_or_default();
        points.iter().map(|[x, y]| [x - ax + cx, y - ay + cy]).collect::<Vec<_>>()
    };
    match object.draw.as_deref()? {
        "circle" => {
            let radius = if width > 0. { width / 2. } else { 0.6 };
            Some((ring(radius, radius, 64), true))
        }
        "dot" => Some((ring(0.09, 0.09, 24), true)),
        "box" => {
            let (w, h) = (if width > 0. { width } else { 2. }, if height > 0. { height } else { 1. });
            let corners = [[cx - w / 2., cy + h / 2.], [cx + w / 2., cy + h / 2.], [cx + w / 2., cy - h / 2.], [cx - w / 2., cy - h / 2.]];
            let mut outline = Vec::new();
            for side in 0..4 {
                let (a, b) = (corners[side], corners[(side + 1) % 4]);
                for step in 0..16 {
                    let t = step as f64 / 16.;
                    outline.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                }
            }
            Some((outline, true))
        }
        "line" | "arrow" => {
            let start = object.at.unwrap_or_default();
            let end = object.to.unwrap_or([start[0] + 2., start[1]]);
            Some((shift(&[start, end]), false))
        }
        "curve" if object.points.len() >= 2 => Some((shift(&object.points), false)),
        _ => None,
    }
}

/// Where a canvas object sits on screen at a step, for the camera.
fn canvas_rect(scene: &Scene, stage: Stage, part: usize, index: Option<usize>) -> Rect {
    let center = canvas_center(scene, part, index);
    let points: Vec<Pt> = match canvas_outline(&scene.parts[part], center) {
        Some((outline, _)) => outline.iter().map(|point| stage.at(*point)).collect(),
        None => {
            let [_, height] = scene.parts[part].size.unwrap_or([0., 0.45]);
            let middle = stage.at(center);
            let half = stage.unit * height.max(0.3) as f32 * 2.;
            vec![pt(middle.x - half * 2., middle.y - half / 2.), pt(middle.x + half * 2., middle.y + half / 2.)]
        }
    };
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for point in points {
        left = left.min(point.x);
        right = right.max(point.x);
        top = top.min(point.y);
        bottom = bottom.max(point.y);
    }
    Rect { x: left, y: top, w: (right - left).max(1.), h: (bottom - top).max(1.) }
}

/// The same path as evenly spaced points, so two outlines can blend.
fn resample_path(points: &[Pt], count: usize, closed: bool) -> Vec<Pt> {
    let mut path = points.to_vec();
    if closed && let Some(&first) = points.first() {
        path.push(first);
    }
    if path.len() < 2 {
        return vec![path.first().copied().unwrap_or_default(); count];
    }
    (0..count)
        .map(|step| point_along(&path, step as f32 / (count - 1).max(1) as f32))
        .collect()
}

/// The plot kind's area and the ranges it shows.
#[derive(Clone, Copy)]
struct PlotArea {
    rect: Rect,
    x: (f64, f64),
    y: (f64, f64),
    y_ticks: usize,
}

impl PlotArea {
    fn at(&self, [x, y]: [f64; 2]) -> Pt {
        let fx = ((x - self.x.0) / (self.x.1 - self.x.0).max(f64::EPSILON)) as f32;
        let fy = ((y - self.y.0) / (self.y.1 - self.y.0).max(f64::EPSILON)) as f32;
        pt(self.rect.x + fx * self.rect.w, self.rect.bottom() - fy * self.rect.h)
    }
}

/// The round step (1, 2, 2.5 or 5 times a power of ten) at or above `raw`.
pub(crate) fn nice_step(raw: f64) -> f64 {
    if raw <= 0. || !raw.is_finite() {
        return 1.;
    }
    let power = 10f64.powf(raw.log10().floor());
    [1., 1.5, 2., 2.5, 3., 4., 5., 6., 8., 10.]
        .into_iter()
        .map(|factor| factor * power)
        .find(|step| *step >= raw - 1e-9)
        .unwrap_or(10. * power)
}

/// A curve resampled to evenly spaced points along its own x range, so two
/// curves can blend point by point.
fn resample(points: &[[f64; 2]], count: usize) -> Vec<[f64; 2]> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    (0..count)
        .map(|index| {
            let x = first[0] + (last[0] - first[0]) * index as f64 / (count - 1).max(1) as f64;
            let after = points.iter().position(|point| point[0] >= x).unwrap_or(points.len() - 1);
            let before = after.saturating_sub(1);
            let (a, b) = (points[before], points[after]);
            let t = if b[0] > a[0] { (x - a[0]) / (b[0] - a[0]) } else { 0. };
            [x, a[1] + (b[1] - a[1]) * t]
        })
        .collect()
}

struct Branch {
    name: TextBlock,
    name_rect: Rect,
    color: Hsla,
    line: Option<(Pt, Pt)>,
}

#[derive(Clone, Copy)]
struct Axis {
    /// Where the earliest time sits (on the right) and the latest (left).
    right: f32,
    left: f32,
    y: f32,
    first: f64,
    last: f64,
}

impl Axis {
    fn x(&self, time: f64) -> f32 {
        let span = (self.last - self.first).max(f64::EPSILON);
        self.right - (self.right - self.left) * ((time - self.first) / span) as f32
    }
}

fn cubic(from: Pt, c1: Pt, c2: Pt, to: Pt) -> Vec<Pt> {
    (0..=24)
        .map(|index| {
            let t = index as f32 / 24.;
            let u = 1. - t;
            pt(
                u * u * u * from.x + 3. * u * u * t * c1.x + 3. * u * t * t * c2.x + t * t * t * to.x,
                u * u * u * from.y + 3. * u * u * t * c1.y + 3. * u * t * t * c2.y + t * t * t * to.y,
            )
        })
        .collect()
}

/// A curved arrow between two boxes: down into the box below, sideways to a
/// box on the same row, and around the outside back up to an earlier one.
fn route(from: Rect, to: Rect, spread: f32, width: f32) -> Vec<Pt> {
    if to.y >= from.bottom() - 2. {
        let start = pt(from.cx() + spread, from.bottom());
        let end = pt(to.cx() + spread * 0.3, to.y - 2.);
        let reach = (end.y - start.y) * 0.5;
        cubic(start, pt(start.x, start.y + reach), pt(end.x, end.y - reach), end)
    } else if from.y >= to.bottom() - 2. {
        let room_right = width - from.right().max(to.right());
        let room_left = from.x.min(to.x);
        if room_right >= room_left {
            let side = from.right().max(to.right()) + (room_right - 4.).clamp(8., 34.);
            let start = pt(from.right(), from.cy());
            let end = pt(to.right() + 2., to.cy());
            cubic(start, pt(side, start.y), pt(side, end.y), end)
        } else {
            let side = from.x.min(to.x) - (room_left - 4.).clamp(8., 34.);
            let start = pt(from.x, from.cy());
            let end = pt(to.x - 2., to.cy());
            cubic(start, pt(side, start.y), pt(side, end.y), end)
        }
    } else if to.x >= from.right() {
        let start = pt(from.right(), from.cy());
        let end = pt(to.x - 2., to.cy());
        let reach = (end.x - start.x) * 0.5;
        cubic(start, pt(start.x + reach, start.y), pt(end.x - reach, end.y), end)
    } else {
        let start = pt(from.x, from.cy());
        let end = pt(to.right() + 2., to.cy());
        let reach = (start.x - end.x) * 0.5;
        cubic(start, pt(start.x - reach, start.y), pt(end.x + reach, end.y), end)
    }
}

fn node_radius(shape: NodeShape, rect: Rect) -> f32 {
    match shape {
        NodeShape::Pill => rect.h / 2.,
        NodeShape::Layer | NodeShape::Class | NodeShape::File | NodeShape::CodeLine => 6.,
        NodeShape::Check => 8.,
        NodeShape::Frame => 6.,
        _ => 9.,
    }
}

fn length(points: &[Pt]) -> f32 {
    points
        .windows(2)
        .map(|pair| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y))
        .sum()
}

/// The first `fraction` of a polyline, by length.
fn trim(points: &[Pt], fraction: f32) -> Vec<Pt> {
    if fraction >= 1. || points.len() < 2 {
        return points.to_vec();
    }
    let target = length(points) * fraction.max(0.);
    let mut walked = 0.;
    let mut trimmed = vec![points[0]];
    for pair in points.windows(2) {
        let segment = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
        if walked + segment >= target {
            let t = if segment > 0. { (target - walked) / segment } else { 0. };
            trimmed.push(pt(
                pair[0].x + (pair[1].x - pair[0].x) * t,
                pair[0].y + (pair[1].y - pair[0].y) * t,
            ));
            return trimmed;
        }
        walked += segment;
        trimmed.push(pair[1]);
    }
    trimmed
}

fn point_along(points: &[Pt], fraction: f32) -> Pt {
    trim(points, fraction).last().copied().unwrap_or_default()
}

/// Each part's row: below every part that links to it. Parts in a loop
/// keep their place in the list.
pub(crate) fn ranks(scene: &Scene) -> Vec<usize> {
    let index: HashMap<&str, usize> = scene
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| (part.id.as_str(), index))
        .collect();
    let mut rank = vec![0; scene.parts.len()];
    for _ in 0..scene.parts.len() {
        let mut changed = false;
        for link in &scene.links {
            let (Some(&from), Some(&to)) = (index.get(link.from()), index.get(link.to())) else {
                continue;
            };
            if rank[from] + 1 > rank[to] && rank[from] + 1 < scene.parts.len() {
                rank[to] = rank[from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    rank
}

fn part_index(scene: &Scene) -> HashMap<&str, usize> {
    scene
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| (part.id.as_str(), index))
        .collect()
}

fn link_edges(scene: &Scene, nodes: &[Option<Node>], width: f32) -> Vec<Edge> {
    let index = part_index(scene);
    let mut downward: HashMap<usize, (usize, usize)> = HashMap::new();
    let pairs: Vec<(usize, usize)> = scene
        .links
        .iter()
        .filter_map(|link| Some((*index.get(link.from())?, *index.get(link.to())?)))
        .collect();
    for &(from, to) in &pairs {
        if let (Some(a), Some(b)) = (&nodes[from], &nodes[to])
            && b.rect.y >= a.rect.bottom() - 2.
        {
            downward.entry(from).or_default().1 += 1;
        }
    }
    let mut edges = Vec::new();
    for link in &scene.links {
        let (Some(&from), Some(&to)) = (index.get(link.from()), index.get(link.to())) else {
            continue;
        };
        let (Some(a), Some(b)) = (&nodes[from], &nodes[to]) else {
            continue;
        };
        let style = link.style();
        let usecase = scene.kind == Kind::Usecase;
        let points = if usecase || from == to {
            let start = a.anchor(b.rect.center());
            let end = b.anchor(a.rect.center());
            vec![start, end]
        } else {
            let spread = match downward.get_mut(&from) {
                Some((taken, count)) if b.rect.y >= a.rect.bottom() - 2. => {
                    let offset = (*taken as f32 - (*count as f32 - 1.) / 2.) * 16.;
                    *taken += 1;
                    offset.clamp(-a.rect.w / 3., a.rect.w / 3.)
                }
                _ => 0.,
            };
            route(a.rect, b.rect, spread, width)
        };
        let actor = |node: &Node| node.shape == NodeShape::Actor;
        edges.push(Edge {
            from,
            to,
            points,
            label: link.label().map(|label| SharedString::from(label.to_owned())),
            style,
            arrow: !(usecase && (actor(a) || actor(b))),
            color: None,
        });
    }
    edges
}

pub(crate) fn layout(scene: &Scene, width: f32, window: &Window, fonts: &Fonts) -> Layout {
    let measure = Measure { window, fonts };
    let width = width.max(200.);
    let mut layout = match scene.kind {
        Kind::Flow => rows_layout(scene, &measure, width, NodeShape::Box, 240.),
        Kind::Class => rows_layout(scene, &measure, width, NodeShape::Class, 250.),
        Kind::State => rows_layout(scene, &measure, width, NodeShape::Pill, 210.),
        Kind::Swimlane => swimlane_layout(scene, &measure, width),
        Kind::Sequence => sequence_layout(scene, &measure, width),
        Kind::Usecase => usecase_layout(scene, &measure, width),
        Kind::Layers => stack_layout(scene, &measure, width, NodeShape::Layer, 8.),
        Kind::Chart => stack_layout(scene, &measure, width, NodeShape::Bar, 8.),
        Kind::Code => code_layout(scene, &measure, width, NodeShape::CodeLine),
        Kind::Data => code_layout(scene, &measure, width, NodeShape::Field),
        Kind::Stack => stack_layout(scene, &measure, width, NodeShape::Frame, 5.),
        Kind::Plot => plot_layout(scene, &measure, width),
        Kind::Canvas => {
            let rect = Rect { x: PAD, y: PAD, w: width - PAD * 2., h: (width - PAD * 2.) * 9. / 16. };
            Layout {
                height: rect.bottom() + PAD,
                nodes: vec![None; scene.parts.len()],
                stage: Some(Stage::fitted(scene, rect)),
                ..Layout::default()
            }
        }
        Kind::Git => git_layout(scene, &measure, width),
        Kind::Journey => journey_layout(scene, &measure, width),
        Kind::Timeline => timeline_layout(scene, &measure, width),
        Kind::Tree => tree_layout(scene, &measure, width),
        Kind::Checklist => stack_layout(scene, &measure, width, NodeShape::Check, 6.),
        Kind::Files => stack_layout(scene, &measure, width, NodeShape::File, 6.),
        Kind::Steps => steps_layout(scene, &measure, width),
        Kind::Compare => compare_layout(scene, &measure, width),
        Kind::Illustration => Layout {
            height: width * 9. / 16.,
            ..Layout::default()
        },
        Kind::None => Layout::default(),
    };
    layout.width = width;
    layout
}

fn rows_layout(scene: &Scene, measure: &Measure, width: f32, shape: NodeShape, widest: f32) -> Layout {
    let rank = ranks(scene);
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for (index, &row) in rank.iter().enumerate() {
        if rows.len() <= row {
            rows.resize_with(row + 1, Vec::new);
        }
        rows[row].push(index);
    }
    rows.retain(|row| !row.is_empty());
    let labelled = scene.links.iter().any(|link| link.label().is_some());
    let row_gap = if labelled { 54. } else { 40. };
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    let start = (shape == NodeShape::Pill).then(|| PAD + 6.);
    let mut y = PAD + NOTE_ROOM + if start.is_some() { 26. } else { 0. };
    for row in &rows {
        let count = row.len() as f32;
        let box_width = ((width - PAD * 2. - (count - 1.) * GAP) / count).min(widest);
        let measured: Vec<Node> = row
            .iter()
            .map(|&index| measure.node(&scene.parts[index], shape, box_width))
            .collect();
        let height = measured.iter().map(|node| node.rect.h).fold(0., f32::max);
        let total = count * box_width + (count - 1.) * GAP;
        // Arabic reads right to left, so a row's first part is on the right.
        let right = width / 2. + total / 2.;
        for (column, (node, &index)) in measured.into_iter().zip(row).enumerate() {
            let x = right - (column as f32 + 1.) * box_width - column as f32 * GAP;
            let top = y + (height - node.rect.h) / 2.;
            nodes[index] = Some(node.placed(x, top));
        }
        y += height + row_gap;
    }
    let start = start.and_then(|top| {
        let first = rows.first()?.first()?;
        let node = nodes[*first].as_ref()?;
        Some(pt(node.rect.cx(), top))
    });
    Layout {
        height: y - row_gap + PAD,
        edges: link_edges(scene, &nodes, width),
        nodes,
        start,
        ..Layout::default()
    }
}

fn swimlane_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let lanes = scene.groups.len().max(1);
    let lane_width = (width - PAD * 2.) / lanes as f32;
    let lane_of: Vec<usize> = scene
        .parts
        .iter()
        .map(|part| {
            part.group
                .as_ref()
                .and_then(|group| scene.groups.iter().position(|lane| lane.id == *group))
                .unwrap_or(0)
        })
        .collect();
    let index = part_index(scene);
    let rank = ranks(scene);
    let mut order: Vec<usize> = (0..scene.parts.len()).collect();
    order.sort_by_key(|&part| (rank[part], part));
    let mut row: Vec<Option<usize>> = vec![None; scene.parts.len()];
    let mut taken = std::collections::HashSet::new();
    for &part in &order {
        let after = scene
            .links
            .iter()
            .filter(|link| index.get(link.to()) == Some(&part))
            .filter_map(|link| row[*index.get(link.from())?])
            .map(|row| row + 1)
            .max()
            .unwrap_or(0);
        let mut placed = after;
        while taken.contains(&(lane_of[part], placed)) {
            placed += 1;
        }
        taken.insert((lane_of[part], placed));
        row[part] = Some(placed);
    }
    let rows = row.iter().flatten().max().map_or(0, |last| last + 1);
    let box_width = lane_width - 14.;
    let measured: Vec<Node> = scene
        .parts
        .iter()
        .map(|part| measure.node(part, NodeShape::Box, box_width))
        .collect();
    let mut heights = vec![0f32; rows];
    for (part, node) in measured.iter().enumerate() {
        if let Some(row) = row[part] {
            heights[row] = heights[row].max(node.rect.h);
        }
    }
    let header = 30.;
    let row_gap = 30.;
    let mut tops = Vec::with_capacity(rows);
    let mut y = PAD + header + NOTE_ROOM + 6.;
    for height in &heights {
        tops.push(y);
        y += height + row_gap;
    }
    let bottom = y - row_gap + PAD;
    let lane_x = |lane: usize| width - PAD - (lane as f32 + 1.) * lane_width;
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    for (part, node) in measured.into_iter().enumerate() {
        if let Some(row) = row[part] {
            let x = lane_x(lane_of[part]) + 7.;
            let top = tops[row] + (heights[row] - node.rect.h) / 2.;
            nodes[part] = Some(node.placed(x, top));
        }
    }
    let lanes = scene
        .groups
        .iter()
        .enumerate()
        .map(|(lane, group)| Lane {
            rect: Rect {
                x: lane_x(lane),
                y: PAD,
                w: lane_width,
                h: bottom - PAD,
            },
            label: TextBlock {
                lines: vec![measure.fit(&group.label, &measure.fonts.bold, MESSAGE_SIZE, lane_width - 10., false)],
                font: measure.fonts.bold.clone(),
                size: MESSAGE_SIZE,
                line_height: header,
                align: TextAlign::Center,
            },
        })
        .collect();
    Layout {
        height: bottom + PAD,
        edges: link_edges(scene, &nodes, width),
        nodes,
        lanes,
        ..Layout::default()
    }
}

fn sequence_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let count = scene.parts.len().max(1);
    let column = (width - PAD * 2.) / count as f32;
    let center = |part: usize| width - PAD - column * (part as f32 + 0.5);
    let header_width = (column - 8.).min(170.);
    let top = PAD + NOTE_ROOM;
    let mut nodes: Vec<Option<Node>> = scene
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let shape = if part.shape == Some(Shape::Actor) {
                NodeShape::Actor
            } else {
                NodeShape::Box
            };
            let node = measure.node(part, shape, header_width);
            Some(node.placed(center(index) - header_width / 2., top))
        })
        .collect();
    let header = nodes
        .iter()
        .flatten()
        .map(|node| node.rect.h)
        .fold(0., f32::max);
    // Boxes sit on the lifeline's top, whatever their height.
    for node in nodes.iter_mut().flatten() {
        if node.shape != NodeShape::Actor {
            node.rect.y = top + header - node.rect.h;
        }
    }
    let index = part_index(scene);
    let mut y = top + header + 18.;
    let mut messages = Vec::new();
    for (step_index, step) in scene.steps.iter().enumerate() {
        for (order, message) in step.messages.iter().enumerate() {
            let (Some(&from), Some(&to)) = (index.get(message.from.as_str()), index.get(message.to.as_str()))
            else {
                continue;
            };
            let (x1, x2) = (center(from), center(to));
            let font = if is_rtl(&message.text) {
                &measure.fonts.ui
            } else {
                &measure.fonts.mono
            };
            let span = (x1 - x2).abs();
            let label_width = if from == to {
                column.clamp(90., 160.)
            } else {
                (span - 10.).max(90.).min(width - PAD * 2.)
            };
            let label = measure.block(&message.text, font, MESSAGE_SIZE, SMALL_LINE + 1., label_width, TextAlign::Center);
            let middle = if from == to {
                let outward = if x1 - 40. >= PAD { -1. } else { 1. };
                x1 + outward * (label_width / 2. + 30.)
            } else {
                (x1 + x2) / 2.
            };
            let left = (middle - label_width / 2.).clamp(PAD, width - PAD - label_width);
            let label_rect = Rect {
                x: left,
                y,
                w: label_width,
                h: label.height(),
            };
            let arrow_y = y + label.height() + 5.;
            let (points, row_height) = if from == to {
                let outward = if x1 - 40. >= PAD { -1. } else { 1. };
                let side = x1 + outward * 26.;
                (
                    vec![pt(x1, arrow_y - 8.), pt(side, arrow_y - 8.), pt(side, arrow_y + 8.), pt(x1, arrow_y + 8.)],
                    label.height() + 30.,
                )
            } else {
                (vec![pt(x1, arrow_y), pt(x2, arrow_y)], label.height() + 20.)
            };
            messages.push(MessageRow {
                step: step_index,
                order,
                points,
                label,
                label_rect,
                reply: message.reply,
            });
            y += row_height;
        }
    }
    let bottom = y + 6.;
    let lifelines = (0..scene.parts.len())
        .map(|part| (part, center(part), top + header + 2., bottom))
        .collect();
    Layout {
        height: bottom + PAD,
        nodes,
        lifelines,
        messages,
        ..Layout::default()
    }
}

fn usecase_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let actors: Vec<usize> = (0..scene.parts.len())
        .filter(|&part| scene.parts[part].shape == Some(Shape::Actor))
        .collect();
    let cases: Vec<usize> = (0..scene.parts.len())
        .filter(|&part| scene.parts[part].shape != Some(Shape::Actor))
        .collect();
    let (right, left): (Vec<(usize, usize)>, Vec<(usize, usize)>) =
        actors.iter().copied().enumerate().partition(|(order, _)| order % 2 == 0);
    let left_edge = PAD + if left.is_empty() { 0. } else { ACTOR_COLUMN };
    let right_edge = width - PAD - ACTOR_COLUMN;
    let system = scene.groups.first().map(|group| {
        measure.single(&group.label, &measure.fonts.bold, MESSAGE_SIZE, SMALL_LINE + 2., right_edge - left_edge - 16., TextAlign::Right)
    });
    let mut y = PAD + NOTE_ROOM + system.as_ref().map_or(0., |label| label.height() + 4.);
    let ellipse_width = (right_edge - left_edge - 24.).clamp(100., 260.);
    let middle = (left_edge + right_edge) / 2.;
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    // Links between use cases need room for their label.
    let is_case = |id: &str| cases.iter().any(|&case| scene.parts[case].id == id);
    let case_gap = if scene.links.iter().any(|link| is_case(link.from()) && is_case(link.to())) {
        30.
    } else {
        12.
    };
    for &case in &cases {
        let node = measure.node(&scene.parts[case], NodeShape::Ellipse, ellipse_width);
        let height = node.rect.h;
        nodes[case] = Some(node.placed(middle - ellipse_width / 2., y));
        y += height + case_gap;
    }
    let boundary_bottom = y - case_gap + 10.;
    let boundary = Rect {
        x: left_edge,
        y: PAD,
        w: right_edge - left_edge,
        h: boundary_bottom - PAD,
    };
    let index = part_index(scene);
    let mut bottom = boundary_bottom;
    for (column, x) in [(right, width - PAD - ACTOR_COLUMN + 4.), (left, PAD + 4.)] {
        let mut placed: Vec<(usize, Node, f32)> = column
            .iter()
            .map(|&(order, actor)| {
                let node = measure.node(&scene.parts[actor], NodeShape::Actor, ACTOR_COLUMN - 8.);
                let linked: Vec<f32> = scene
                    .links
                    .iter()
                    .filter_map(|link| {
                        let other = if index.get(link.from()) == Some(&actor) {
                            link.to()
                        } else if index.get(link.to()) == Some(&actor) {
                            link.from()
                        } else {
                            return None;
                        };
                        Some(nodes[*index.get(other)?].as_ref()?.rect.cy())
                    })
                    .collect();
                let wanted = if linked.is_empty() {
                    PAD + order as f32 * 80.
                } else {
                    linked.iter().sum::<f32>() / linked.len() as f32 - FIGURE * 0.55
                };
                (actor, node, wanted)
            })
            .collect();
        placed.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut next_free = PAD;
        for (actor, node, wanted) in placed {
            let top = wanted.max(next_free);
            next_free = top + node.rect.h + 12.;
            bottom = bottom.max(top + node.rect.h);
            nodes[actor] = Some(node.placed(x, top));
        }
    }
    Layout {
        height: bottom + PAD,
        edges: link_edges(scene, &nodes, width),
        nodes,
        boundary: Some((boundary, system)),
        ..Layout::default()
    }
}


/// Code: lines in an editor. A line that replaces another through a morph
/// takes the old line's place.
fn code_layout(scene: &Scene, measure: &Measure, width: f32, shape: NodeShape) -> Layout {
    let timeline = Timeline::new(scene);
    let top = PAD + NOTE_ROOM + 6.;
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    let mut row = 0;
    for (index, part) in scene.parts.iter().enumerate() {
        let y = match timeline.morph_into[index] {
            Some((_, from)) if from < index => nodes[from].as_ref().map_or(top, |node: &Node| node.rect.y),
            _ => {
                let y = top + row as f32 * CODE_LINE;
                row += 1;
                y
            }
        };
        let node = measure.node(part, shape, width - PAD * 2.);
        nodes[index] = Some(node.placed(PAD, y));
    }
    let bottom = top + row as f32 * CODE_LINE;
    Layout {
        height: bottom + 6. + PAD,
        nodes,
        panel: Some(Rect {
            x: PAD,
            y: top - 6.,
            w: width - PAD * 2.,
            h: bottom - top + 12.,
        }),
        ..Layout::default()
    }
}

/// A plot curve's color: its idea color, or the next in a fixed order.
fn curve_color(scene: &Scene, part: usize) -> Hsla {
    const ORDER: [&str; 6] = ["blue", "orange", "green", "purple", "pink", "teal"];
    scene.parts[part]
        .color
        .as_deref()
        .and_then(idea_color)
        .or_else(|| idea_color(ORDER[part % ORDER.len()]))
        .unwrap_or_default()
}

fn branch_color(scene: &Scene, branch: usize) -> Hsla {
    const ORDER: [&str; 4] = ["blue", "green", "orange", "purple"];
    idea_color(ORDER[branch % ORDER.len()]).unwrap_or_default()
        .opacity(if scene.groups.is_empty() { 0.8 } else { 1. })
}

/// Git: one commit a row, oldest at the top, each branch a column on the
/// right with the messages to its left.
fn git_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let branches = scene.groups.len().max(1);
    let column = |branch: usize| width - PAD - 10. - branch as f32 * BRANCH_GAP;
    let text_right = column(branches - 1) - 16.;
    let branch_of: Vec<usize> = scene
        .parts
        .iter()
        .map(|part| {
            part.group
                .as_ref()
                .and_then(|group| scene.groups.iter().position(|branch| branch.id == *group))
                .unwrap_or(0)
        })
        .collect();
    let rank = ranks(scene);
    let mut order: Vec<usize> = (0..scene.parts.len()).collect();
    order.sort_by_key(|&part| (rank[part], part));
    // Branch names as colored tags across the top.
    let mut tags = Vec::new();
    let mut tag_right = width - PAD;
    for (branch, group) in scene.groups.iter().enumerate() {
        let name_width = measure.width(&group.label, &measure.fonts.mono_bold, SMALL_SIZE) + 14.;
        let name_rect = Rect { x: tag_right - name_width, y: PAD, w: name_width, h: 18. };
        tag_right -= name_width + 6.;
        tags.push(Branch {
            name: TextBlock {
                lines: vec![group.label.clone().into()],
                font: measure.fonts.mono_bold.clone(),
                size: SMALL_SIZE,
                line_height: 18.,
                align: TextAlign::Center,
            },
            name_rect,
            color: branch_color(scene, branch),
            line: None,
        });
    }
    let mut y = PAD + 18. + NOTE_ROOM + 8.;
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    for part in order {
        let mut node = measure.node(&scene.parts[part], NodeShape::Commit, text_right - PAD);
        node.rect.w = width - PAD * 2.;
        node.header = column(branch_of[part]) - PAD;
        let height = node.rect.h;
        nodes[part] = Some(node.placed(PAD, y));
        y += height + 6.;
    }
    for (branch, tag) in tags.iter_mut().enumerate() {
        let rows: Vec<f32> = nodes
            .iter()
            .enumerate()
            .filter(|(part, _)| branch_of[*part] == branch)
            .filter_map(|(_, node)| Some(node.as_ref()?.rect.cy()))
            .collect();
        if let (Some(first), Some(last)) = (rows.iter().copied().reduce(f32::min), rows.iter().copied().reduce(f32::max)) {
            tag.line = Some((pt(column(branch), first), pt(column(branch), last)));
        }
    }
    let index = part_index(scene);
    let center = |node: &Node| pt(node.rect.x + node.header, node.rect.cy());
    let edges = scene
        .links
        .iter()
        .filter_map(|link| {
            let (from, to) = (*index.get(link.from())?, *index.get(link.to())?);
            let (a, b) = (center(nodes[from].as_ref()?), center(nodes[to].as_ref()?));
            let reach = (b.y - a.y) * 0.5;
            let points = if (a.x - b.x).abs() < 1. {
                vec![a, b]
            } else {
                cubic(a, pt(a.x, a.y + reach), pt(b.x, b.y - reach), b)
            };
            Some(Edge {
                from,
                to,
                points,
                label: None,
                style: LinkStyle::Solid,
                arrow: false,
                color: Some(branch_color(scene, branch_of[from])),
            })
        })
        .collect();
    Layout {
        height: y - 6. + PAD,
        nodes,
        edges,
        branches: tags,
        ..Layout::default()
    }
}

/// Journey: stops down a track on the right; something travels along it.
fn journey_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let track = width - PAD - 12.;
    let mut y = PAD + NOTE_ROOM;
    let nodes = scene
        .parts
        .iter()
        .map(|part| {
            let node = measure.node(part, NodeShape::Layer, track - 26. - PAD).placed(PAD, y);
            y += node.rect.h + 22.;
            Some(node)
        })
        .collect();
    Layout {
        height: y - 22. + PAD,
        nodes,
        track: Some(track),
        ..Layout::default()
    }
}

fn timeline_bounds(scene: &Scene) -> (f64, f64) {
    let starts = scene.parts.iter().filter_map(|part| part.start);
    let ends = scene
        .parts
        .iter()
        .filter_map(|part| part.end)
        .chain(scene.steps.iter().flat_map(|step| step.values.values().copied()));
    let first = starts.fold(f64::INFINITY, f64::min);
    let last = ends.fold(f64::NEG_INFINITY, f64::max);
    if first.is_finite() && last.is_finite() && last > first {
        (first, last)
    } else {
        (0., 1.)
    }
}

/// Timeline: a task a row, as a bar from its start to its end. Time runs
/// right to left, the way the names read.
fn timeline_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let mut layout = stack_layout(scene, measure, width, NodeShape::Span, 6.);
    let (first, last) = timeline_bounds(scene);
    let axis_y = layout.height - PAD + 8.;
    layout.axis = Some(Axis {
        right: width - PAD - (width - PAD * 2.) * BAR_LABEL - 8.,
        left: PAD + 4.,
        y: axis_y,
        first,
        last,
    });
    layout.height = axis_y + 22. + PAD;
    layout
}

/// Plot: curves over shared axes, with a legend of the curves under them.
fn plot_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let all: Vec<[f64; 2]> = scene.parts.iter().flat_map(|part| part.points.iter().copied()).collect();
    let fold = |pick: fn(&[f64; 2]) -> f64| {
        all.iter().map(pick).fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| (low.min(value), high.max(value)))
    };
    let (mut x_low, mut x_high) = fold(|point| point[0]);
    let (mut y_low, mut y_high) = fold(|point| point[1]);
    if !x_low.is_finite() || x_high <= x_low {
        (x_low, x_high) = (0., 1.);
    }
    if !y_low.is_finite() || y_high <= y_low {
        (y_low, y_high) = (0., 1.);
    }
    // Start at zero when everything is above it, so sizes read truly.
    if y_low > 0. {
        y_low = 0.;
    }
    // Round the top so the gridlines land on round numbers.
    let y_step = nice_step((y_high - y_low) * 1.05 / 4.);
    let y_ticks = ((y_high * 1.02 - y_low) / y_step).ceil().max(1.) as usize;
    y_high = y_low + y_step * y_ticks as f64;
    let top = PAD + NOTE_ROOM + 16.;
    let rect = Rect {
        x: PAD + 40.,
        y: top,
        w: width - PAD * 2. - 48.,
        h: (width * 0.45).clamp(140., 220.),
    };
    let mut y = rect.bottom() + 46.;
    let mut x = width - PAD;
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    for (index, part) in scene.parts.iter().enumerate() {
        let label_width = measure.width(&part.label, &measure.fonts.bold, MESSAGE_SIZE).min(width * 0.6) + 30.;
        if x - label_width < PAD {
            x = width - PAD;
            y += 26.;
        }
        let node = measure.node(part, NodeShape::Legend, label_width).placed(x - label_width, y);
        x -= label_width + 10.;
        nodes[index] = Some(node);
    }
    Layout {
        height: y + 22. + PAD,
        nodes,
        plot: Some(PlotArea {
            rect,
            x: (x_low, x_high),
            y: (y_low, y_high),
            y_ticks,
        }),
        ..Layout::default()
    }
}

/// Tree: folders or choices, each child indented under its parent.
fn tree_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let index = part_index(scene);
    let mut parent: Vec<Option<usize>> = vec![None; scene.parts.len()];
    for link in &scene.links {
        if let (Some(&from), Some(&to)) = (index.get(link.from()), index.get(link.to()))
            && parent[to].is_none()
            && from != to
        {
            parent[to] = Some(from);
        }
    }
    let mut order = Vec::new();
    let mut depth = vec![0usize; scene.parts.len()];
    fn visit(part: usize, level: usize, parent: &[Option<usize>], order: &mut Vec<usize>, depth: &mut [usize]) {
        if order.contains(&part) || level > 8 {
            return;
        }
        order.push(part);
        depth[part] = level;
        for child in (0..parent.len()).filter(|&child| parent[child] == Some(part)) {
            visit(child, level + 1, parent, order, depth);
        }
    }
    for root in (0..scene.parts.len()).filter(|&part| parent[part].is_none()) {
        visit(root, 0, &parent, &mut order, &mut depth);
    }
    for part in 0..scene.parts.len() {
        visit(part, 0, &parent, &mut order, &mut depth);
    }
    let indent = 22.;
    let mut y = PAD + NOTE_ROOM;
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    for &part in &order {
        let inset = depth[part].min(5) as f32 * indent;
        let node = measure
            .node(&scene.parts[part], NodeShape::Layer, width - PAD * 2. - inset)
            .placed(PAD, y);
        y += node.rect.h + 6.;
        nodes[part] = Some(node);
    }
    let edges = (0..scene.parts.len())
        .filter_map(|child| {
            let from = parent[child]?;
            let (a, b) = (nodes[from].as_ref()?.rect, nodes[child].as_ref()?.rect);
            let x = a.right() - indent / 2.;
            Some(Edge {
                from,
                to: child,
                points: vec![pt(x, a.bottom()), pt(x, b.cy()), pt(b.right(), b.cy())],
                label: None,
                style: LinkStyle::Solid,
                arrow: false,
                color: None,
            })
        })
        .collect();
    Layout {
        height: y - 6. + PAD,
        nodes,
        edges,
        ..Layout::default()
    }
}

fn stack_layout(scene: &Scene, measure: &Measure, width: f32, shape: NodeShape, gap: f32) -> Layout {
    let mut y = PAD + NOTE_ROOM;
    let nodes = scene
        .parts
        .iter()
        .map(|part| {
            let node = measure.node(part, shape, width - PAD * 2.).placed(PAD, y);
            y += node.rect.h + gap;
            Some(node)
        })
        .collect();
    Layout {
        height: y - gap + PAD,
        nodes,
        ..Layout::default()
    }
}

fn steps_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let rail = width - PAD - 9.;
    let box_width = rail - 18. - PAD;
    let mut y = PAD + NOTE_ROOM;
    let nodes = scene
        .parts
        .iter()
        .map(|part| {
            let node = measure.node(part, NodeShape::Step, box_width).placed(PAD, y);
            y += node.rect.h + GAP;
            Some(node)
        })
        .collect();
    Layout {
        height: y - GAP + PAD,
        nodes,
        rail: Some(rail),
        ..Layout::default()
    }
}

fn compare_layout(scene: &Scene, measure: &Measure, width: f32) -> Layout {
    let column = (width - PAD * 2. - 30.) / 2.;
    let top = PAD + 22. + NOTE_ROOM;
    let mut nodes: Vec<Option<Node>> = vec![None; scene.parts.len()];
    let mut bottom = top;
    let mut tallest_first = 0f32;
    // Before on the right, where reading starts; after on the left.
    for (side, x) in [(Side::Before, width - PAD - column), (Side::After, PAD)] {
        let mut y = top;
        for (index, part) in scene.parts.iter().enumerate() {
            if part.side != Some(side) {
                continue;
            }
            let node = measure.node(part, NodeShape::Box, column).placed(x, y);
            if y == top {
                tallest_first = tallest_first.max(node.rect.h);
            }
            y += node.rect.h + GAP;
            nodes[index] = Some(node);
        }
        bottom = bottom.max(y - GAP);
    }
    let headings = vec![
        (Rect { x: width - PAD - column, y: PAD, w: column, h: 20. }, SharedString::from("قبل")),
        (Rect { x: PAD, y: PAD, w: column, h: 20. }, SharedString::from("بعد")),
    ];
    Layout {
        height: bottom + PAD,
        nodes,
        headings,
        compare_arrow: Some(pt(width / 2., top + tallest_first / 2.)),
        ..Layout::default()
    }
}

/// The parts a step talks about.
pub(crate) fn mentions(step: &Step) -> Vec<&str> {
    let mut ids: Vec<&str> = step.focus.iter().map(String::as_str).collect();
    ids.extend(step.mark.keys().map(String::as_str));
    if let Some([from, to]) = &step.moves {
        ids.push(from);
        ids.push(to);
    }
    if let Some(note) = &step.note {
        ids.push(&note.part);
    }
    for message in &step.messages {
        ids.push(&message.from);
        ids.push(&message.to);
    }
    ids.extend(step.zoom.iter().map(String::as_str));
    if let Some(morph) = &step.morph {
        ids.push(&morph.from);
        ids.push(&morph.to);
    }
    if let Some(count) = &step.count {
        ids.push(&count.part);
    }
    ids.extend(step.values.keys().map(String::as_str));
    ids.extend(step.shift.keys().map(String::as_str));
    ids.extend(step.fade.iter().map(String::as_str));
    ids
}

/// When each part first shows up, and its place among the parts that show
/// up with it, so they pop in one after another.
pub(crate) struct Timeline {
    first: Vec<Option<usize>>,
    stagger: Vec<usize>,
    /// For a part that another part turns into: that step and the part.
    morph_into: Vec<Option<(usize, usize)>>,
    /// For a part that turns into another: the step it goes away.
    gone_at: Vec<Option<usize>>,
}

impl Timeline {
    pub(crate) fn new(scene: &Scene) -> Self {
        // In these kinds the whole picture matters from the start: every
        // line, item, folder, stop or task shows at once, and only a part a
        // morph brings in waits for its step.
        let whole = matches!(
            scene.kind,
            Kind::Code
                | Kind::Checklist
                | Kind::Tree
                | Kind::Journey
                | Kind::Timeline
                | Kind::Data
                | Kind::Stack
        );
        let morph_targets: Vec<&str> = scene
            .steps
            .iter()
            .filter_map(|step| step.morph.as_ref().map(|morph| morph.to.as_str()))
            .collect();
        let first: Vec<Option<usize>> = scene
            .parts
            .iter()
            .map(|part| {
                if whole && !morph_targets.contains(&part.id.as_str()) {
                    return None;
                }
                scene
                    .steps
                    .iter()
                    .position(|step| mentions(step).contains(&part.id.as_str()))
            })
            .collect();
        let mut counts: HashMap<Option<usize>, usize> = HashMap::new();
        let mut stagger: Vec<usize> = first
            .iter()
            .map(|first| {
                let count = counts.entry(*first).or_default();
                *count += 1;
                *count - 1
            })
            .collect();
        // A stack builds up from the bottom: the entry point first, the
        // frame that crashed last.
        if scene.kind == Kind::Stack {
            let total = stagger.len();
            for (index, order) in stagger.iter_mut().enumerate() {
                *order = (total - 1 - index) * 2;
            }
        }
        let index = part_index(scene);
        let mut morph_into = vec![None; scene.parts.len()];
        let mut gone_at = vec![None; scene.parts.len()];
        for (step_index, step) in scene.steps.iter().enumerate() {
            if let Some(morph) = &step.morph
                && let (Some(&from), Some(&to)) = (index.get(morph.from.as_str()), index.get(morph.to.as_str()))
                && from != to
            {
                morph_into[to] = Some((step_index, from));
                gone_at[from].get_or_insert(step_index);
            }
            for id in &step.fade {
                if let Some(&part) = index.get(id.as_str()) {
                    gone_at[part].get_or_insert(step_index);
                }
            }
        }
        Self {
            first,
            stagger,
            morph_into,
            gone_at,
        }
    }

    /// Whether a part has turned into another by this step.
    pub(crate) fn gone(&self, part: usize, index: usize) -> bool {
        self.gone_at
            .get(part)
            .copied()
            .flatten()
            .is_some_and(|step| step <= index)
    }

    /// Whether a part waits, unseen, for the step another part turns into
    /// it.
    pub(crate) fn unborn(&self, part: usize, index: usize) -> bool {
        self.morph_into
            .get(part)
            .copied()
            .flatten()
            .is_some_and(|(step, _)| index < step)
    }

    /// The step a part fades away in, if it fades rather than morphs.
    fn fades_at(&self, scene: &Scene, part: usize) -> Option<usize> {
        let id = scene.parts.get(part)?.id.as_str();
        scene.steps.iter().position(|step| step.fade.iter().any(|fade| fade == id))
    }

    /// The part this one is turning into it right now.
    fn morphing_from(&self, part: usize, index: usize) -> Option<usize> {
        self.morph_into
            .get(part)
            .copied()
            .flatten()
            .and_then(|(step, from)| (step == index).then_some(from))
    }

    /// How far a part's label has written itself in, slower than the part
    /// pops in.
    fn written(&self, part: usize, index: usize, elapsed: f32) -> f32 {
        let stagger = self.stagger.get(part).copied().unwrap_or_default() as f32;
        match self.first.get(part).copied().flatten() {
            None if index == 0 => progress(elapsed, 160. + stagger * 70., 700.),
            Some(first) if index == first => progress(elapsed, 220. + stagger * 90., 700.),
            Some(first) if index < first => 0.,
            _ => 1.,
        }
    }

    /// 0 while a part waits for its step, 1 once it's in.
    pub(crate) fn appear(&self, part: usize, index: usize, elapsed: f32) -> f32 {
        let stagger = self.stagger.get(part).copied().unwrap_or_default() as f32;
        match self.first.get(part).copied().flatten() {
            None if index == 0 => progress(elapsed, 60. + stagger * 70., 420.),
            None => 1.,
            Some(first) if index < first => 0.,
            Some(first) if index == first => progress(elapsed, 120. + stagger * 90., 420.),
            Some(_) => 1.,
        }
    }

    /// Whether a part was already on screen before this step.
    fn settled(&self, part: usize, index: usize) -> bool {
        match self.first.get(part).copied().flatten() {
            None => index > 0,
            Some(first) => index > first,
        }
    }
}

pub(crate) fn marks_until(scene: &Scene, index: Option<usize>) -> HashMap<&str, Mark> {
    let mut marks = HashMap::new();
    let Some(index) = index else {
        return marks;
    };
    for step in scene.steps.iter().take(index + 1) {
        for (id, mark) in &step.mark {
            marks.insert(id.as_str(), *mark);
        }
    }
    marks
}

/// A chart bar's value at a step.
fn value_at(scene: &Scene, part: usize, index: usize) -> f64 {
    let id = scene.parts[part].id.as_str();
    scene
        .steps
        .iter()
        .take(index + 1)
        .rev()
        .find_map(|step| step.values.get(id).copied())
        .or(scene.parts[part].value)
        .unwrap_or_default()
}

fn chart_values(scene: &Scene) -> Vec<f64> {
    scene
        .parts
        .iter()
        .filter_map(|part| part.value)
        .chain(scene.steps.iter().flat_map(|step| step.values.values().copied()))
        .collect()
}

/// Where the camera looks at a step: the zoom's parts filling the view, or
/// the whole diagram. Returns the scale and the shift after scaling.
fn camera(scene: &Scene, layout: &Layout, index: Option<usize>) -> (f32, Pt) {
    let whole = (1., pt(0., 0.));
    let Some(step) = index.and_then(|index| scene.steps.get(index)) else {
        return whole;
    };
    let ids = part_index(scene);
    let rects: Vec<Rect> = step
        .zoom
        .iter()
        .filter_map(|id| {
            let part = *ids.get(id.as_str())?;
            if let Some(stage) = layout.stage {
                return Some(canvas_rect(scene, stage, part, index));
            }
            layout.nodes.get(part)?.as_ref().map(|node| node.rect)
        })
        .collect();
    let Some(first) = rects.first() else {
        return whole;
    };
    let (mut left, mut top, mut right, mut bottom) = (first.x, first.y, first.right(), first.bottom());
    for rect in &rects {
        left = left.min(rect.x);
        top = top.min(rect.y);
        right = right.max(rect.right());
        bottom = bottom.max(rect.bottom());
    }
    let margin = 22.;
    let (width, height) = (layout.width, layout.height);
    let scale = (width / (right - left + margin * 2.))
        .min(height / (bottom - top + margin * 2.))
        .clamp(1., MOST_ZOOM);
    let center = pt((left + right) / 2., (top + bottom) / 2.);
    let shift = pt(
        (width / 2. - center.x * scale).clamp(width - width * scale, 0.),
        (height / 2. - center.y * scale).clamp(height - height * scale, 0.),
    );
    (scale, shift)
}

/// The diagram element: lays the scene out at the width it gets and paints
/// the current step, `elapsed` into it.
pub(crate) struct Diagram {
    scene: Rc<Scene>,
    index: usize,
    elapsed: Duration,
    animate: bool,
    thumbnail: bool,
    magnification: f32,
    palette: Palette,
    fonts: Fonts,
}

impl Diagram {
    pub(crate) fn magnify(mut self, scale: f32) -> Self {
        self.magnification = scale;
        self
    }

    pub(crate) fn thumbnail(scene: Rc<Scene>, window: &Window, cx: &App) -> Self {
        let last = scene.steps.len().saturating_sub(1);
        let mut diagram = Self::new(scene, last, Duration::from_secs(60), false, window, cx);
        diagram.thumbnail = true;
        diagram
    }

    pub(crate) fn new(
        scene: Rc<Scene>,
        index: usize,
        elapsed: Duration,
        animate: bool,
        window: &Window,
        cx: &App,
    ) -> Self {
        Self {
            index: index.min(scene.steps.len().saturating_sub(1)),
            scene,
            elapsed,
            animate,
            thumbnail: false,
            magnification: 1.,
            palette: Palette::new(cx),
            fonts: Fonts::new(window, cx),
        }
    }
}

impl Element for Diagram {
    type RequestLayoutState = Rc<RefCell<Layout>>;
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
        let state = Rc::new(RefCell::new(Layout::default()));
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout_id = window.request_measured_layout(style, {
            let state = state.clone();
            let scene = self.scene.clone();
            let fonts = self.fonts.clone();
            let thumbnail = self.thumbnail;
            let zoom = self.magnification;
            move |known: Size<Option<Pixels>>, available: Size<AvailableSpace>, window, _| {
                let width = known
                    .width
                    .or(match available.width {
                        AvailableSpace::Definite(width) => Some(width),
                        _ => None,
                    })
                    .map_or(360., Pixels::as_f32);
                if thumbnail {
                    return size(px(width), px(44.));
                }
                let layout = layout(&scene, width / zoom, window, &fonts);
                let height = layout.height * zoom;
                *state.borrow_mut() = layout;
                size(px(width), px(height))
            }
        });
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let width = if self.thumbnail {
            320.
        } else {
            bounds.size.width.as_f32() / self.magnification
        };
        if (state.borrow().width - width).abs() > 0.5 {
            *state.borrow_mut() = layout(&self.scene, width, window, &self.fonts);
        }
        let layout = state.borrow();
        let elapsed = self.elapsed.as_secs_f32() * 1000.;
        let (from_scale, from_shift) = camera(&self.scene, &layout, self.index.checked_sub(1));
        let (to_scale, to_shift) = camera(&self.scene, &layout, Some(self.index));
        let moved = ease_in_out(progress(elapsed, 0., 800.));
        let (scale, shift) = if self.thumbnail {
            let scale = (bounds.size.width.as_f32() / width)
                .min(bounds.size.height.as_f32() / layout.height.max(1.));
            (
                scale,
                pt(
                    (bounds.size.width.as_f32() - width * scale) / 2.,
                    (bounds.size.height.as_f32() - layout.height * scale) / 2.,
                ),
            )
        } else {
            (
                lerp(from_scale, to_scale, moved),
                pt(
                    lerp(from_shift.x, to_shift.x, moved),
                    lerp(from_shift.y, to_shift.y, moved),
                ),
            )
        };
        let painter = Painter {
            origin: pt(bounds.origin.x.as_f32(), bounds.origin.y.as_f32()),
            scale: scale * self.magnification,
            shift: pt(shift.x * self.magnification, shift.y * self.magnification),
            palette: self.palette,
            scene: &self.scene,
            index: self.index,
            elapsed: self.elapsed.as_secs_f32() * 1000.,
            timeline: Timeline::new(&self.scene),
        };
        painter.paint(&layout, window, cx);
        if self.animate && self.elapsed < settle_time(&self.scene, self.index) {
            window.request_animation_frame();
        }
    }
}

/// How long the step's animations run, longer for steps with messages that
/// fly one after another.
pub(crate) fn settle_time(scene: &Scene, index: usize) -> Duration {
    let messages = scene.steps.get(index).map_or(0, |step| step.messages.len()) as u32;
    SETTLE.max(Duration::from_millis(400 + 900 * messages as u64 + 900))
}

struct Painter<'a> {
    origin: Pt,
    /// The camera: everything is scaled by this, then moved by `shift`.
    scale: f32,
    shift: Pt,
    palette: Palette,
    scene: &'a Scene,
    index: usize,
    elapsed: f32,
    timeline: Timeline,
}

impl Painter<'_> {
    fn at(&self, point: Pt) -> gpui::Point<Pixels> {
        gpui::point(
            px(self.origin.x + self.shift.x + point.x * self.scale),
            px(self.origin.y + self.shift.y + point.y * self.scale),
        )
    }

    fn bounds(&self, rect: Rect) -> Bounds<Pixels> {
        Bounds::new(
            self.at(pt(rect.x, rect.y)),
            size(px(rect.w * self.scale), px(rect.h * self.scale)),
        )
    }

    fn rect(&self, window: &mut Window, rect: Rect, radius: f32, fill: Hsla, border: Hsla, border_width: f32, dashed: bool) {
        window.paint_quad(quad(
            self.bounds(rect),
            px(radius.min(rect.h / 2.).min(rect.w / 2.) * self.scale),
            fill,
            px(border_width * self.scale),
            border,
            if dashed { BorderStyle::Dashed } else { BorderStyle::Solid },
        ));
    }

    fn circle(&self, window: &mut Window, center: Pt, radius: f32, fill: Hsla) {
        let rect = Rect {
            x: center.x - radius,
            y: center.y - radius,
            w: radius * 2.,
            h: radius * 2.,
        };
        self.rect(window, rect, radius, fill, gpui::transparent_black(), 0., false);
    }

    fn stroke(&self, window: &mut Window, points: &[Pt], width: f32, color: Hsla, dash: bool) {
        if points.len() < 2 || color.a <= 0. {
            return;
        }
        let mut builder = PathBuilder::stroke(px(width * self.scale));
        if dash {
            builder = builder.dash_array(&[px(5. * self.scale), px(4. * self.scale)]);
        }
        builder.move_to(self.at(points[0]));
        for point in &points[1..] {
            builder.line_to(self.at(*point));
        }
        match builder.build() {
            Ok(path) => window.paint_path(path, color),
            Err(error) => log::debug!("drawing a diagram line: {error:#}"),
        }
    }

    fn polygon(&self, window: &mut Window, points: &[Pt], color: Hsla) {
        if points.len() < 3 || color.a <= 0. {
            return;
        }
        let mut builder = PathBuilder::fill();
        let points: Vec<_> = points.iter().map(|point| self.at(*point)).collect();
        builder.add_polygon(&points, true);
        match builder.build() {
            Ok(path) => window.paint_path(path, color),
            Err(error) => log::debug!("drawing a diagram shape: {error:#}"),
        }
    }

    fn ellipse(&self, rect: Rect) -> Vec<Pt> {
        (0..=48)
            .map(|index| {
                let angle = index as f32 / 48. * std::f32::consts::TAU;
                pt(rect.cx() + rect.w / 2. * angle.cos(), rect.cy() + rect.h / 2. * angle.sin())
            })
            .collect()
    }

    fn text(&self, window: &mut Window, cx: &mut App, block: &TextBlock, x: f32, y: f32, width: f32, color: Hsla) {
        self.written_text(window, cx, block, x, y, width, color, 1.);
    }

    /// Text that writes itself in, in its reading direction, as `written`
    /// goes from 0 to 1.
    fn written_text(
        &self,
        window: &mut Window,
        cx: &mut App,
        block: &TextBlock,
        x: f32,
        y: f32,
        width: f32,
        color: Hsla,
        written: f32,
    ) {
        if color.a <= 0.01 || written <= 0. {
            return;
        }
        let paint = |window: &mut Window, cx: &mut App| {
            for (line_index, line) in block.lines.iter().enumerate() {
                let shaped = shape_text(window, line, &block.font, block.size * self.scale, color);
                let origin = self.at(pt(x, y + block.line_height * line_index as f32));
                if let Err(error) = shaped.paint(
                    origin,
                    px(block.line_height * self.scale),
                    block.align,
                    Some(px(width * self.scale)),
                    window,
                    cx,
                ) {
                    log::debug!("painting diagram text: {error:#}");
                }
            }
        };
        if written >= 1. {
            paint(window, cx);
            return;
        }
        let shown = width * ease_out(written);
        let rtl = block.lines.iter().any(|line| is_rtl(line));
        let mask = Rect {
            x: if rtl { x + width - shown } else { x },
            y: y - 4.,
            w: shown,
            h: block.height() + 8.,
        };
        window.with_content_mask(
            Some(gpui::ContentMask {
                bounds: self.bounds(mask),
            }),
            |window| paint(window, cx),
        );
    }

    fn arrowhead(&self, window: &mut Window, tip: Pt, from: Pt, size: f32, color: Hsla, style: LinkStyle, open: bool) {
        let angle = (tip.y - from.y).atan2(tip.x - from.x);
        let wing = |turn: f32| pt(tip.x - size * (angle + turn).cos(), tip.y - size * (angle + turn).sin());
        match style {
            LinkStyle::Extends => {
                let points = [tip, wing(0.5), wing(-0.5), tip];
                self.polygon(window, &points, self.palette.stage);
                self.stroke(window, &points, 1.4, color, false);
            }
            _ if open => self.stroke(window, &[wing(0.5), tip, wing(-0.5)], 1.5, color, false),
            _ => self.polygon(window, &[tip, wing(0.45), wing(-0.45)], color),
        }
    }

    fn paint_illustration(
        &self,
        art: &yonder_visuals::Illustration,
        width: f32,
        window: &mut Window,
    ) {
        let unit = width / 320.;
        let fraction = ease_in_out(progress(self.elapsed, 0., 800.));
        for layer in &art.layers {
            let frame = layer.frame(self.index, fraction);
            if frame.opacity <= 0. {
                continue;
            }
            let [ox, oy] = layer.origin;
            let (sin, cos) = frame.rotation.to_radians().sin_cos();
            let at = |x: f32, y: f32| {
                let x = (x - ox) * frame.scale;
                let y = (y - oy) * frame.scale;
                self.at(pt(
                    (ox + frame.offset[0] + x * cos - y * sin) * unit,
                    (oy + frame.offset[1] + x * sin + y * cos) * unit,
                ))
            };
            for shape in &layer.paths {
                let Some([x, y]) = shape.points.first().map(Vec::as_slice) else {
                    continue;
                };
                for (color, fill) in [(&shape.fill, true), (&shape.stroke, false)] {
                    let Some(hex) = color.as_deref().and_then(|code| code.strip_prefix('#')) else {
                        continue;
                    };
                    let Ok(rgb) = u32::from_str_radix(hex, 16) else {
                        continue;
                    };
                    let mut builder = if fill {
                        PathBuilder::fill()
                    } else {
                        PathBuilder::stroke(px(shape.width * frame.scale * unit * self.scale))
                    };
                    builder.move_to(at(*x, *y));
                    for segment in shape.points.iter().skip(1) {
                        match *segment.as_slice() {
                            [x, y] => builder.line_to(at(x, y)),
                            [a, b, x, y] => builder.curve_to(at(x, y), at(a, b)),
                            [a, b, c, d, x, y] => {
                                builder.cubic_bezier_to(at(x, y), at(a, b), at(c, d))
                            }
                            _ => continue,
                        }
                    }
                    if shape.fill.is_some() {
                        builder.close();
                    }
                    match builder.build() {
                        Ok(path) => window
                            .paint_path(path, Hsla::from(gpui::rgb(rgb)).opacity(frame.opacity)),
                        Err(error) => log::debug!("drawing illustration: {error:#}"),
                    }
                }
            }
        }
    }

    fn paint(&self, layout: &Layout, window: &mut Window, cx: &mut App) {
        if let Some(art) = &self.scene.illustration {
            self.paint_illustration(art, layout.width, window);
            return;
        }
        self.paint_frames(layout, window, cx);
        self.paint_plot(layout, window, cx);
        self.paint_canvas(layout, window, cx);
        for edge in &layout.edges {
            self.paint_edge(edge, window, cx);
        }
        self.paint_messages(layout, window, cx);
        self.paint_rail(layout, window);
        for (part, node) in layout.nodes.iter().enumerate() {
            if let Some(node) = node {
                self.paint_node(part, node, layout, window, cx);
            }
        }
        self.paint_move(layout, window, cx);
    }

    /// Lanes, the use case boundary, lifelines, headings: what the parts sit
    /// in.
    fn paint_frames(&self, layout: &Layout, window: &mut Window, cx: &mut App) {
        let palette = self.palette;
        let intro = ease_out(if self.index == 0 { progress(self.elapsed, 0., 350.) } else { 1. });
        if let Some(panel) = layout.panel {
            self.rect(window, panel, 8., palette.surface.opacity(intro), palette.faint.opacity(intro), 1., false);
            if self.scene.kind == Kind::Code {
                let gutter = Rect { w: CODE_GUTTER, ..panel };
                self.rect(window, gutter, 8., palette.lane.opacity(0.5 * intro), gpui::transparent_black(), 0., false);
            }
        }
        if let Some(track) = layout.track {
            let stops: Vec<(usize, f32)> = layout
                .nodes
                .iter()
                .enumerate()
                .filter_map(|(part, node)| Some((part, node.as_ref()?.rect.cy())))
                .collect();
            if let (Some(first), Some(last)) = (stops.first(), stops.last()) {
                let grown = first.1 + (last.1 - first.1) * intro;
                self.stroke(window, &[pt(track, first.1), pt(track, grown)], 3., palette.faint, false);
            }
            let marks = marks_until(self.scene, Some(self.index));
            for (part, y) in stops {
                let appear = self.timeline.appear(part, self.index, self.elapsed);
                if let Some(node) = &layout.nodes[part] {
                    self.stroke(window, &[pt(node.rect.right(), y), pt(track - 6., y)], 1.2, palette.faint.opacity(0.3 + 0.7 * appear), false);
                }
                let color = match marks.get(self.scene.parts[part].id.as_str()) {
                    Some(mark) if *mark != Mark::Plain => palette.mark(*mark).1,
                    _ if appear > 0. => palette.text,
                    _ => palette.border,
                };
                self.circle(window, pt(track, y), 7., palette.stage);
                self.circle(window, pt(track, y), 4. + 1.5 * ease_out_back(appear), color);
            }
        }
        for branch in &layout.branches {
            if let Some((top, bottom)) = branch.line {
                self.stroke(window, &[top, pt(bottom.x, top.y + (bottom.y - top.y) * intro)], 1.2, branch.color.opacity(0.25), false);
            }
            self.rect(window, branch.name_rect, 9., branch.color.opacity(0.15 * intro), branch.color.opacity(intro), 1., false);
            self.text(window, cx, &branch.name, branch.name_rect.x, branch.name_rect.y, branch.name_rect.w, branch.color.opacity(intro));
        }
        if let Some(axis) = layout.axis {
            self.stroke(window, &[pt(axis.left, axis.y), pt(axis.right, axis.y)], 1., palette.border.opacity(intro), false);
            let fraction = has_fraction(&[axis.first, axis.last]);
            for tick in 0..=4 {
                let time = axis.first + (axis.last - axis.first) * tick as f64 / 4.;
                let x = axis.x(time);
                self.stroke(window, &[pt(x, axis.y - 3.), pt(x, axis.y + 3.)], 1., palette.border.opacity(intro), false);
                let label = TextBlock {
                    lines: vec![format_number(time, fraction).into()],
                    font: self.fonts_small(window),
                    size: SMALL_SIZE,
                    line_height: 16.,
                    align: TextAlign::Center,
                };
                self.text(window, cx, &label, x - 24., axis.y + 4., 48., palette.muted.opacity(intro));
            }
        }
        for (index, lane) in layout.lanes.iter().enumerate() {
            let fill = if index % 2 == 0 { palette.lane.opacity(0.55 * intro) } else { gpui::transparent_black() };
            self.rect(window, lane.rect, 0., fill, gpui::transparent_black(), 0., false);
            let header = Rect { h: lane.label.line_height, ..lane.rect };
            self.rect(window, header, 6., palette.lane.opacity(intro), gpui::transparent_black(), 0., false);
            self.text(window, cx, &lane.label, lane.rect.x, lane.rect.y, lane.rect.w, palette.muted.opacity(intro));
            if index > 0 {
                let x = lane.rect.right();
                self.stroke(window, &[pt(x, lane.rect.y), pt(x, lane.rect.bottom())], 1., palette.faint.opacity(intro), true);
            }
        }
        if let Some((rect, label)) = &layout.boundary {
            self.rect(window, *rect, 12., palette.lane.opacity(0.35 * intro), palette.border.opacity(intro), 1.2, false);
            if let Some(label) = label {
                self.text(window, cx, label, rect.x + 8., rect.y + 6., rect.w - 16., palette.muted.opacity(intro));
            }
        }
        for &(part, x, top, bottom) in &layout.lifelines {
            let appear = self.timeline.appear(part, self.index, self.elapsed);
            let grown = top + (bottom - top) * ease_out(appear.max(0.)).max(if appear > 0. { 0. } else { 1. });
            self.stroke(window, &[pt(x, top), pt(x, grown)], 1.2, palette.border.opacity(0.35 + 0.65 * appear), true);
        }
        for (rect, heading) in &layout.headings {
            let block = TextBlock {
                lines: vec![heading.clone()],
                font: window.text_style().font(),
                size: SMALL_SIZE + 1.,
                line_height: rect.h,
                align: TextAlign::Right,
            };
            self.text(window, cx, &block, rect.x, rect.y, rect.w, palette.muted);
        }
        if let Some(center) = layout.compare_arrow {
            let after = self
                .scene
                .parts
                .iter()
                .enumerate()
                .filter(|(_, part)| part.side == Some(Side::After))
                .map(|(index, _)| self.timeline.appear(index, self.index, self.elapsed))
                .fold(0., f32::max);
            let shift = (1. - ease_out(after)) * 8.;
            let color = palette.accent.opacity(0.3 + 0.7 * after);
            let tip = pt(center.x - 9. + shift, center.y);
            self.stroke(window, &[pt(center.x + 9. + shift, center.y), tip], 2., color, false);
            self.arrowhead(window, tip, pt(center.x + 9. + shift, center.y), 7., color, LinkStyle::Solid, false);
        }
        if let Some(start) = layout.start {
            let target = layout.nodes.iter().flatten().min_by(|a, b| a.rect.y.total_cmp(&b.rect.y));
            self.circle(window, start, 6., palette.text.opacity(intro));
            if let Some(target) = target {
                let end = pt(start.x, target.rect.y - 2.);
                let line = trim(&[pt(start.x, start.y + 6.), end], intro);
                self.stroke(window, &line, 1.5, palette.muted, false);
                if intro >= 1. {
                    self.arrowhead(window, end, pt(start.x, start.y), 7., palette.muted, LinkStyle::Solid, false);
                }
            }
        }
    }

    fn current_move(&self) -> Option<(&str, &str)> {
        let step = self.scene.steps.get(self.index)?;
        step.moves.as_ref().map(|[from, to]| (from.as_str(), to.as_str()))
    }

    fn paint_edge(&self, edge: &Edge, window: &mut Window, cx: &mut App) {
        let palette = self.palette;
        let timeline = &self.timeline;
        if [edge.from, edge.to]
            .iter()
            .any(|&part| timeline.gone(part, self.index) || timeline.unborn(part, self.index))
        {
            return;
        }
        let shown = self
            .timeline
            .appear(edge.from, self.index, self.elapsed)
            .min(self.timeline.appear(edge.to, self.index, self.elapsed));
        if shown <= 0. {
            return;
        }
        let settled = self.timeline.settled(edge.from, self.index) && self.timeline.settled(edge.to, self.index);
        let drawn = if settled { 1. } else { ease_in_out(progress(self.elapsed, 420., 520.)) };
        if drawn <= 0. {
            return;
        }
        let ids = (&self.scene.parts[edge.from].id, &self.scene.parts[edge.to].id);
        let moving = self.current_move().is_some_and(|(from, to)| {
            (from == ids.0 && to == ids.1) || (from == ids.1 && to == ids.0)
        });
        let color = if moving {
            palette.accent
        } else {
            edge.color.unwrap_or(palette.muted.opacity(0.75))
        };
        let width = if moving {
            2.
        } else if edge.color.is_some() {
            2.4
        } else {
            1.4
        };
        let dashed = edge.style == LinkStyle::Dashed;
        let points = trim(&edge.points, drawn);
        self.stroke(window, &points, width, color, dashed);
        if let (Some(&tip), Some(&before)) = (points.last(), points.iter().rev().nth(2).or(points.first())) {
            if edge.arrow && edge.style != LinkStyle::Has {
                let size = if edge.style == LinkStyle::Extends { 11. } else { 7. };
                self.arrowhead(window, tip, before, size, color, edge.style, dashed);
            }
        }
        if edge.style == LinkStyle::Has
            && let (Some(&start), Some(&next)) = (edge.points.first(), edge.points.get(3))
        {
            let angle = (next.y - start.y).atan2(next.x - start.x);
            let along = |distance: f32, turn: f32, reach: f32| {
                pt(
                    start.x + distance * angle.cos() + reach * (angle + turn).cos(),
                    start.y + distance * angle.sin() + reach * (angle + turn).sin(),
                )
            };
            let diamond = [start, along(6., FRAC_PI_2, 4.5), along(12., 0., 0.), along(6., -FRAC_PI_2, 4.5)];
            self.polygon(window, &diamond, color);
            if let Some(&tip) = points.last()
                && drawn >= 1.
            {
                let before = points.iter().rev().nth(2).copied().unwrap_or(start);
                self.arrowhead(window, tip, before, 7., color, LinkStyle::Solid, true);
            }
        }
        if let Some(label) = &edge.label {
            let alpha = if settled { 1. } else { progress(self.elapsed, 820., 260.) };
            if alpha > 0. {
                let middle = point_along(&edge.points, 0.5);
                let shaped = shape_text(window, label, &self.fonts_small(window), SMALL_SIZE, palette.muted);
                let label_width = shaped.width.as_f32() + 10.;
                let rect = Rect { x: middle.x - label_width / 2., y: middle.y - 9., w: label_width, h: 18. };
                self.rect(window, rect, 9., palette.stage.opacity(alpha), palette.faint.opacity(alpha), 1., false);
                let block = TextBlock {
                    lines: vec![label.clone()],
                    font: self.fonts_small(window),
                    size: SMALL_SIZE,
                    line_height: 18.,
                    align: TextAlign::Center,
                };
                self.text(window, cx, &block, rect.x, rect.y, rect.w, palette.muted.opacity(alpha));
            }
        }
    }

    fn fonts_small(&self, window: &Window) -> Font {
        window.text_style().font()
    }

    fn paint_messages(&self, layout: &Layout, window: &mut Window, cx: &mut App) {
        let palette = self.palette;
        for message in &layout.messages {
            if message.step > self.index {
                continue;
            }
            let current = message.step == self.index;
            let start = 250. + message.order as f32 * 900.;
            let drawn = if current { ease_in_out(progress(self.elapsed, start, 560.)) } else { 1. };
            if drawn <= 0. {
                continue;
            }
            let color = if current { palette.accent } else { palette.muted.opacity(0.8) };
            let points = trim(&message.points, drawn);
            self.stroke(window, &points, if current { 1.8 } else { 1.3 }, color, message.reply);
            if let (Some(&tip), Some(&before)) = (points.last(), points.iter().rev().nth(1)) {
                self.arrowhead(window, tip, before, 7., color, LinkStyle::Solid, message.reply);
                if current && drawn < 1. {
                    self.circle(window, tip, 7., palette.accent.opacity(0.25));
                    self.circle(window, tip, 3.5, palette.accent);
                }
            }
            let alpha = if current { progress(self.elapsed, start + 300., 300.) } else { 1. };
            let text_color = if current { palette.text } else { palette.muted };
            let rise = (1. - ease_out(alpha)) * 5.;
            self.text(
                window,
                cx,
                &message.label,
                message.label_rect.x,
                message.label_rect.y + rise,
                message.label_rect.w,
                text_color.opacity(alpha),
            );
        }
    }

    /// The steps kind's rail: a line down the right that fills up to the
    /// furthest part the steps have reached.
    fn paint_rail(&self, layout: &Layout, window: &mut Window) {
        let Some(x) = layout.rail else {
            return;
        };
        let palette = self.palette;
        let centers: Vec<(usize, f32)> = layout
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(part, node)| Some((part, node.as_ref()?.rect.cy())))
            .collect();
        let (Some(first), Some(last)) = (centers.first(), centers.last()) else {
            return;
        };
        self.stroke(window, &[pt(x, first.1), pt(x, last.1)], 2., palette.faint, false);
        let reached = |index: usize| {
            centers
                .iter()
                .filter(|(part, _)| match self.timeline.first[*part] {
                    Some(step) => step <= index,
                    None => false,
                })
                .map(|(_, y)| *y)
                .fold(first.1, f32::max)
        };
        let before = if self.index == 0 { first.1 } else { reached(self.index - 1) };
        let now = reached(self.index);
        let filled = before + (now - before) * ease_in_out(progress(self.elapsed, 200., 700.));
        self.stroke(window, &[pt(x, first.1), pt(x, filled)], 2.5, palette.accent, false);
        let marks = marks_until(self.scene, Some(self.index));
        for (part, y) in &centers {
            let appear = self.timeline.appear(*part, self.index, self.elapsed);
            let color = match marks.get(self.scene.parts[*part].id.as_str()) {
                Some(Mark::Good) => palette.success,
                Some(Mark::Problem) => palette.error,
                Some(Mark::New) => palette.info,
                _ if appear > 0. => palette.accent,
                _ => palette.border,
            };
            let radius = 4. + 2.5 * ease_out_back(appear);
            self.circle(window, pt(x, *y), radius + 2., palette.stage);
            self.circle(window, pt(x, *y), radius, color);
        }
    }

    /// A part's fill, border and label color at a step: its mark tints it,
    /// its idea color outlines it and colors its name.
    fn colors(&self, part: usize, index: Option<usize>) -> (Hsla, Hsla, Hsla) {
        let palette = self.palette;
        let id = self.scene.parts[part].id.as_str();
        let mark = marks_until(self.scene, index).get(id).copied().unwrap_or(Mark::Plain);
        let (fill, border) = palette.mark(mark);
        match self.scene.parts[part].color.as_deref().and_then(idea_color) {
            Some(idea) if mark == Mark::Plain => (idea.opacity(0.12), idea.opacity(0.9), idea),
            Some(idea) => (fill, border, idea),
            None => (fill, border, palette.text),
        }
    }

    fn paint_node(&self, part: usize, node: &Node, layout: &Layout, window: &mut Window, cx: &mut App) {
        let timeline = &self.timeline;
        if timeline.gone(part, self.index) || timeline.unborn(part, self.index) {
            return;
        }
        let palette = self.palette;
        let id = self.scene.parts[part].id.as_str();
        let step = &self.scene.steps[self.index];
        let focus = mentions(step).contains(&id);
        let blend = ease_out(progress(self.elapsed, 200., 450.));
        let (fill_before, border_before, label_before) = self.colors(part, self.index.checked_sub(1));
        let (fill_now, border_now, label_now) = self.colors(part, Some(self.index));
        let mut fill = mix(fill_before, fill_now, blend);
        let mut border = mix(border_before, border_now, blend);
        let mut label_color = mix(label_before, label_now, blend);
        let idea = self.scene.parts[part].color.as_deref().and_then(idea_color);
        let highlight = idea.unwrap_or(palette.accent);

        // Another part turning into this one: the shape slides and resizes
        // from the old part to this one while the names cross-fade.
        let morph = timeline
            .morphing_from(part, self.index)
            .and_then(|from| Some((from, layout.nodes.get(from)?.as_ref()?)));
        let (rect, alpha, ghost, written) = match morph {
            Some((from, from_node)) => {
                let t = ease_in_out(progress(self.elapsed, 250., 950.));
                let (from_fill, from_border, _) = self.colors(from, Some(self.index));
                fill = mix(from_fill, fill_now, t);
                border = mix(from_border, border_now, t);
                (lerp_rect(from_node.rect, node.rect, t), 1., false, 1.)
            }
            None => {
                let appear = timeline.appear(part, self.index, self.elapsed);
                let ghost = appear <= 0.;
                let alpha = if ghost { 0.22 } else { appear.min(1.) };
                let scale = if ghost { 1. } else { 0.9 + 0.1 * ease_out_back(appear) };
                let mut rect = node.rect.scaled(scale);
                rect.y += if ghost { 0. } else { (1. - ease_out(appear)) * 8. };
                let written = if ghost { 1. } else { timeline.written(part, self.index, self.elapsed) };
                (rect, alpha, ghost, written)
            }
        };
        if focus && !ghost {
            border = mix(border, highlight, ease_out(progress(self.elapsed, 100., 300.)));
        }
        // A part marked a problem in this step shakes as it turns red.
        let mut rect = rect;
        if step.mark.get(id) == Some(&Mark::Problem) && !ghost {
            let shaking = 1. - progress(self.elapsed, 250., 650.);
            if shaking < 1. && shaking > 0. {
                rect.x += (self.elapsed / 28.).sin() * 4. * shaking;
            }
        }
        fill = fill.opacity(alpha);
        border = border.opacity(alpha);
        label_color = label_color.opacity(alpha);
        let border_width = if focus && !ghost { 2. } else { 1.2 };
        let muted = palette.muted.opacity(alpha);

        if focus && !ghost && node.shape != NodeShape::Actor {
            // Two rings ripple out from a part as the voice reaches it.
            for ring in 0..2 {
                let phase = (self.elapsed - 300. - ring as f32 * 450.) / 900.;
                if (0. ..1.).contains(&phase) {
                    let grown = rect.dilate(3. + phase * 9.);
                    let color = highlight.opacity((1. - phase) * 0.55);
                    if node.shape == NodeShape::Ellipse {
                        self.stroke(window, &self.ellipse(grown), 1.5, color, false);
                    } else {
                        self.rect(window, grown, node_radius(node.shape, grown) + 3., gpui::transparent_black(), color, 1.5, false);
                    }
                }
            }
        }

        match morph {
            Some((_, from_node)) => {
                let t = ease_in_out(progress(self.elapsed, 250., 950.));
                self.paint_frame(part, node, rect, fill, border, border_width, false, label_color, focus, window);
                let old = (1. - t * 2.).clamp(0., 1.);
                let new = (t * 2. - 1.).clamp(0., 1.);
                let old_label = self.colors(self.timeline.morphing_from(part, self.index).unwrap_or(part), Some(self.index)).2;
                self.paint_content(part, from_node, rect, old_label.opacity(old), palette.muted.opacity(old), 1., window, cx);
                self.paint_content(part, node, rect, label_color.opacity(new), palette.muted.opacity(new), 1., window, cx);
            }
            None => {
                self.paint_frame(part, node, rect, fill, border, border_width, ghost, label_color, focus, window);
                self.paint_content(part, node, rect, label_color, muted, written, window, cx);
            }
        }
        self.paint_note(part, rect, window, cx);
    }

    /// The part's shape: box, pill, ellipse, stick figure or bar.
    #[allow(clippy::too_many_arguments)]
    fn paint_frame(
        &self,
        part: usize,
        node: &Node,
        rect: Rect,
        fill: Hsla,
        border: Hsla,
        border_width: f32,
        dashed: bool,
        label_color: Hsla,
        focus: bool,
        window: &mut Window,
    ) {
        let palette = self.palette;
        match node.shape {
            NodeShape::Actor => {
                let head = pt(rect.cx(), rect.y + 8.);
                let color = if focus { border } else { label_color };
                let wave = if focus {
                    (self.elapsed / 180.).sin() * 3. * (1. - progress(self.elapsed, 1200., 400.))
                } else {
                    0.
                };
                self.stroke(window, &self.ellipse(Rect { x: head.x - 7., y: head.y - 7., w: 14., h: 14. }), 1.6, color, false);
                let neck = rect.y + 15.;
                let hip = rect.y + 30.;
                self.stroke(window, &[pt(head.x, neck), pt(head.x, hip)], 1.6, color, false);
                self.stroke(window, &[pt(head.x - 11., neck + 6. - wave), pt(head.x, neck + 4.), pt(head.x + 11., neck + 6. + wave)], 1.6, color, false);
                self.stroke(window, &[pt(head.x - 9., rect.y + FIGURE - 2.), pt(head.x, hip), pt(head.x + 9., rect.y + FIGURE - 2.)], 1.6, color, false);
            }
            NodeShape::Ellipse => {
                let outline = self.ellipse(rect);
                self.polygon(window, &outline, palette.stage.opacity(fill.a.max(border.a)));
                self.polygon(window, &outline, fill);
                self.stroke(window, &outline, border_width, border, dashed);
            }
            NodeShape::Bar | NodeShape::Span | NodeShape::Legend => {}
            NodeShape::CodeLine | NodeShape::Field => {
                // Lines sit flat in the editor; only marked or spoken-about
                // lines get a tint and a bar at their start.
                let plain = border.a > 0. && fill == palette.surface.opacity(fill.a);
                if !plain || focus {
                    self.rect(window, rect, 3., fill, gpui::transparent_black(), 0., false);
                    let bar = Rect { w: 3., ..rect };
                    self.rect(window, bar, 1.5, border, gpui::transparent_black(), 0., false);
                }
            }
            NodeShape::Commit => {
                let id = self.scene.parts[part].id.as_str();
                let marked = marks_until(self.scene, Some(self.index)).get(id).copied().unwrap_or(Mark::Plain);
                let branch = self.scene.parts[part]
                    .group
                    .as_ref()
                    .and_then(|group| self.scene.groups.iter().position(|branch| branch.id == *group))
                    .unwrap_or(0);
                let color = match marked {
                    Mark::Plain => branch_color(self.scene, branch),
                    mark => palette.mark(mark).1,
                }
                .opacity(border.a.max(fill.a));
                let center = pt(rect.x + node.header * rect.w / node.rect.w.max(1.), rect.cy());
                self.circle(window, center, 8.5, palette.stage.opacity(color.a));
                self.circle(window, center, 7., color);
                if focus {
                    self.stroke(window, &self.ellipse(Rect { x: center.x - 11., y: center.y - 11., w: 22., h: 22. }), 1.5, border, false);
                }
            }
            NodeShape::Check => {
                self.rect(window, rect, 8., palette.stage.opacity(border.a), gpui::transparent_black(), 0., false);
                self.rect(window, rect, 8., fill, border, border_width, dashed);
                let id = self.scene.parts[part].id.as_str();
                let box_rect = Rect {
                    x: rect.right() - BOX_PAD_X - CHECK_BOX,
                    y: rect.cy() - CHECK_BOX / 2.,
                    w: CHECK_BOX,
                    h: CHECK_BOX,
                };
                let marked = marks_until(self.scene, Some(self.index)).get(id).copied();
                let marked_now = self.scene.steps[self.index].mark.contains_key(id);
                let drawn = if marked_now { ease_out(progress(self.elapsed, 300., 450.)) } else { 1. };
                let alpha = border.a;
                match marked {
                    Some(Mark::Good) => {
                        self.rect(window, box_rect, 4., palette.success.opacity(alpha * drawn), palette.success.opacity(alpha), 1.5, false);
                        let tick = [
                            pt(box_rect.x + 4., box_rect.cy()),
                            pt(box_rect.x + 7.5, box_rect.bottom() - 4.5),
                            pt(box_rect.right() - 3.5, box_rect.y + 4.5),
                        ];
                        self.stroke(window, &trim(&tick, drawn), 2.2, palette.stage.opacity(alpha), false);
                    }
                    Some(Mark::Problem) => {
                        self.rect(window, box_rect, 4., palette.error.opacity(alpha * drawn), palette.error.opacity(alpha), 1.5, false);
                        let inner = box_rect.dilate(-4.5);
                        self.stroke(window, &trim(&[pt(inner.x, inner.y), pt(inner.right(), inner.bottom())], drawn), 2.2, palette.stage.opacity(alpha), false);
                        self.stroke(window, &trim(&[pt(inner.right(), inner.y), pt(inner.x, inner.bottom())], drawn), 2.2, palette.stage.opacity(alpha), false);
                    }
                    Some(Mark::New) => {
                        self.rect(window, box_rect, 4., palette.info.opacity(0.15 * alpha), palette.info.opacity(alpha), 2., false);
                    }
                    _ => self.rect(window, box_rect, 4., gpui::transparent_black(), palette.muted.opacity(alpha), 1.5, false),
                }
            }
            _ => {
                let radius = node_radius(node.shape, rect);
                self.rect(window, rect, radius, palette.stage.opacity(border.a), gpui::transparent_black(), 0., false);
                self.rect(window, rect, radius, fill, border, border_width, dashed);
            }
        }
    }

    /// What's written in a part.
    #[allow(clippy::too_many_arguments)]
    fn paint_content(
        &self,
        part: usize,
        node: &Node,
        rect: Rect,
        label_color: Hsla,
        muted: Hsla,
        written: f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        let palette = self.palette;
        match node.shape {
            NodeShape::Actor => {
                self.written_text(window, cx, &node.label, rect.x, rect.y + FIGURE + 4., rect.w, label_color, written);
                if let Some(term) = &node.term {
                    self.written_text(window, cx, term, rect.x, rect.y + FIGURE + 4. + node.label.height(), rect.w, muted, written);
                }
            }
            NodeShape::Ellipse => {
                let term_height = node.term.as_ref().map_or(0., TextBlock::height);
                let top = rect.cy() - (node.label.height() + term_height) / 2.;
                let inner = rect.w * 0.74;
                self.written_text(window, cx, &node.label, rect.cx() - inner / 2., top, inner, label_color, written);
                if let Some(term) = &node.term {
                    self.written_text(window, cx, term, rect.cx() - inner / 2., top + node.label.height(), inner, muted, written);
                }
            }
            NodeShape::File => {
                let badge_width = node.header;
                if let Some(term) = &node.term {
                    let change = self.scene.parts[part].term.as_deref().unwrap_or_default().to_lowercase();
                    let badge_color = match change.as_str() {
                        "added" | "new" | "created" => palette.success,
                        "deleted" | "removed" => palette.error,
                        _ => palette.info,
                    };
                    let alpha = label_color.a;
                    let badge = Rect { x: rect.right() - BOX_PAD_X - badge_width, y: rect.cy() - 9., w: badge_width, h: 18. };
                    self.rect(window, badge, 9., badge_color.opacity(0.15 * alpha), badge_color.opacity(alpha), 1., false);
                    self.text(window, cx, term, badge.x, badge.y + 1.5, badge.w, badge_color.opacity(alpha));
                }
                let inner = rect.w - BOX_PAD_X * 2. - badge_width - 8.;
                self.written_text(window, cx, &node.label, rect.x + BOX_PAD_X, rect.cy() - LINE / 2., inner, label_color, written);
            }
            NodeShape::Bar => self.paint_bar(part, node, rect, label_color, muted, written, window, cx),
            NodeShape::Span => self.paint_span(part, node, rect, label_color, muted, written, window, cx),
            NodeShape::Field => {
                self.written_text(window, cx, &node.label, rect.x + BOX_PAD_X, rect.y, node.header - BOX_PAD_X, muted, written);
                if let Some(value) = &node.term {
                    let color = if label_color == palette.text.opacity(label_color.a) {
                        palette.accent.opacity(label_color.a)
                    } else {
                        label_color
                    };
                    self.written_text(window, cx, value, rect.x + node.header, rect.y, rect.w - node.header - BOX_PAD_X, color, written);
                }
            }
            NodeShape::Frame => {
                let inner = rect.w - BOX_PAD_X * 2.;
                let content = node.label.height() + node.term.as_ref().map_or(0., TextBlock::height);
                let top = rect.cy() - content / 2.;
                self.written_text(window, cx, &node.label, rect.x + BOX_PAD_X, top, inner, label_color, written);
                if let Some(term) = &node.term {
                    self.written_text(window, cx, term, rect.x + BOX_PAD_X, top + node.label.height(), inner, muted, written);
                }
            }
            NodeShape::Legend => {
                let color = curve_color(self.scene, part);
                self.circle(window, pt(rect.right() - 7., rect.cy()), 5., color.opacity(label_color.a));
                self.written_text(window, cx, &node.label, rect.x, rect.y, rect.w - 18., label_color, written);
            }
            NodeShape::CodeLine => {
                let number = self.scene.parts[part]
                    .line
                    .map(|line| line.to_string())
                    .unwrap_or_default();
                let gutter = TextBlock {
                    lines: vec![number.into()],
                    font: node.label.font.clone(),
                    size: SMALL_SIZE,
                    line_height: CODE_LINE,
                    align: TextAlign::Right,
                };
                self.text(window, cx, &gutter, rect.x, rect.y, CODE_GUTTER - 8., muted.opacity(0.7));
                let code = if label_color == palette.text.opacity(label_color.a) {
                    palette.text.opacity(label_color.a)
                } else {
                    label_color
                };
                self.written_text(window, cx, &node.label, rect.x + CODE_GUTTER, rect.y, rect.w - CODE_GUTTER - BOX_PAD_X, code, written);
            }
            NodeShape::Commit => {
                // Messages end left of the leftmost branch column.
                let branches = self.scene.groups.len().max(1) as f32;
                let width = rect.right() - 10. - (branches - 1.) * BRANCH_GAP - 16. - rect.x;
                let content = node.label.height() + node.term.as_ref().map_or(0., TextBlock::height);
                let top = rect.cy() - content / 2.;
                self.written_text(window, cx, &node.label, rect.x, top, width, label_color, written);
                if let Some(term) = &node.term {
                    self.written_text(window, cx, term, rect.x, top + node.label.height(), width, muted, written);
                }
            }
            NodeShape::Check => {
                let inner = rect.w - BOX_PAD_X * 2. - CHECK_BOX - 10.;
                let content = node.label.height() + node.term.as_ref().map_or(0., TextBlock::height);
                let top = rect.cy() - content / 2.;
                self.written_text(window, cx, &node.label, rect.x + BOX_PAD_X, top, inner, label_color, written);
                if let Some(term) = &node.term {
                    self.written_text(window, cx, term, rect.x + BOX_PAD_X, top + node.label.height(), inner, muted, written);
                }
            }
            NodeShape::Class => {
                let inner = rect.w - BOX_PAD_X * 2.;
                let mut y = rect.y + BOX_PAD_Y;
                if let Some(term) = &node.term {
                    self.written_text(window, cx, term, rect.x + BOX_PAD_X, y, inner, label_color, written);
                    y += LINE;
                    self.written_text(window, cx, &node.label, rect.x + BOX_PAD_X, y, inner, muted, written);
                } else {
                    self.written_text(window, cx, &node.label, rect.x + BOX_PAD_X, y, inner, label_color, written);
                }
                if let Some(fields) = &node.fields {
                    let divider = rect.y + node.header;
                    self.stroke(window, &[pt(rect.x, divider), pt(rect.right(), divider)], 1., muted.opacity(0.6), false);
                    self.written_text(window, cx, fields, rect.x + BOX_PAD_X, divider + 5., inner, palette.text.opacity(label_color.a * 0.9), written);
                }
            }
            _ => {
                let pad = if node.shape == NodeShape::Pill { 16. } else { BOX_PAD_X };
                let inner = rect.w - pad * 2.;
                let content = node.label.height() + node.term.as_ref().map_or(0., TextBlock::height);
                let top = rect.cy() - content / 2.;
                self.written_text(window, cx, &node.label, rect.x + pad, top, inner, label_color, written);
                if let Some(term) = &node.term {
                    self.written_text(window, cx, term, rect.x + pad, top + node.label.height(), inner, muted, written);
                }
            }
        }
    }

    /// A chart row: the name on the right and a bar growing leftward from
    /// it to its value, which counts along with it.
    #[allow(clippy::too_many_arguments)]
    fn paint_bar(
        &self,
        part: usize,
        node: &Node,
        rect: Rect,
        label_color: Hsla,
        muted: Hsla,
        written: f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        let palette = self.palette;
        let label_width = rect.w * BAR_LABEL;
        let label_x = rect.right() - label_width;
        let content = node.label.height() + node.term.as_ref().map_or(0., TextBlock::height);
        let top = rect.cy() - content / 2.;
        self.written_text(window, cx, &node.label, label_x, top, label_width - 6., label_color, written);
        if let Some(term) = &node.term {
            self.written_text(window, cx, term, label_x, top + node.label.height(), label_width - 6., muted, written);
        }
        let values = chart_values(self.scene);
        let most = values.iter().copied().fold(0., f64::max).max(f64::EPSILON);
        let fraction = has_fraction(&values);
        let appear = self.timeline.appear(part, self.index, self.elapsed);
        let before = if self.timeline.settled(part, self.index) {
            value_at(self.scene, part, self.index - 1)
        } else {
            0.
        };
        let now = value_at(self.scene, part, self.index);
        let grow = ease_in_out(progress(self.elapsed, 250., 1000.));
        let value = before + (now - before) * grow as f64;
        let track = label_x - 8. - (rect.x + BAR_NUMBER);
        let length = (track * (value / most) as f32).max(2.);
        let end = label_x - 8.;
        let id = self.scene.parts[part].id.as_str();
        let color = match marks_until(self.scene, Some(self.index)).get(id) {
            Some(Mark::Problem) => palette.error,
            Some(Mark::Good) => palette.success,
            _ => self.scene.parts[part].color.as_deref().and_then(idea_color).unwrap_or(palette.accent),
        };
        let alpha = appear.max(if appear <= 0. { 0.22 } else { 0. });
        let bar = Rect { x: end - length, y: rect.cy() - 9., w: length, h: 18. };
        self.rect(window, Rect { x: end - track, w: track, ..bar }, 4., palette.faint.opacity(0.35 * alpha), gpui::transparent_black(), 0., false);
        self.rect(window, bar, 4., color.opacity(0.85 * alpha), gpui::transparent_black(), 0., false);
        let number = TextBlock {
            lines: vec![format_number(value, fraction).into()],
            font: self.fonts_small(window),
            size: MESSAGE_SIZE,
            line_height: 18.,
            align: TextAlign::Right,
        };
        self.text(window, cx, &number, bar.x - BAR_NUMBER, bar.y, BAR_NUMBER - 6., palette.text.opacity(alpha));
    }

    /// The plot's axes and its curves. Curves draw themselves from left to
    /// right, bend into their new shape through a morph, and the one the
    /// step talks about is thicker with a dot running along it.
    fn paint_plot(&self, layout: &Layout, window: &mut Window, cx: &mut App) {
        let Some(plot) = layout.plot else {
            return;
        };
        let palette = self.palette;
        let intro = ease_out(if self.index == 0 { progress(self.elapsed, 0., 350.) } else { 1. });
        let rect = plot.rect;
        self.stroke(window, &[pt(rect.x, rect.y), pt(rect.x, rect.bottom()), pt(rect.right(), rect.bottom())], 1.2, palette.border.opacity(intro), false);
        let font = self.fonts_small(window);
        let fraction = |low: f64, high: f64| has_fraction(&[low, high]) || (high - low) < 4.;
        for tick in 0..=4 {
            let share = tick as f32 / 4.;
            let x_value = plot.x.0 + (plot.x.1 - plot.x.0) * share as f64;
            let x = rect.x + rect.w * share;
            let x_label = TextBlock {
                lines: vec![format_number(x_value, fraction(plot.x.0, plot.x.1)).into()],
                font: font.clone(),
                size: SMALL_SIZE,
                line_height: 16.,
                align: TextAlign::Center,
            };
            self.text(window, cx, &x_label, x - 24., rect.bottom() + 4., 48., palette.muted.opacity(intro));
        }
        for tick in 0..=plot.y_ticks {
            let share = tick as f32 / plot.y_ticks as f32;
            let y_value = plot.y.0 + (plot.y.1 - plot.y.0) * share as f64;
            let y = rect.bottom() - rect.h * share;
            if tick > 0 {
                self.stroke(window, &[pt(rect.x, y), pt(rect.right(), y)], 1., palette.faint.opacity(0.35 * intro), true);
            }
            let y_label = TextBlock {
                lines: vec![format_number(y_value, fraction(plot.y.0, plot.y.1)).into()],
                font: font.clone(),
                size: SMALL_SIZE,
                line_height: 16.,
                align: TextAlign::Right,
            };
            self.text(window, cx, &y_label, rect.x - 44., y - 8., 38., palette.muted.opacity(intro));
        }
        if let Some(axes) = &self.scene.axes {
            let axis_label = |text: &str, align: TextAlign| TextBlock {
                lines: vec![text.to_owned().into()],
                font: font.clone(),
                size: SMALL_SIZE,
                line_height: 16.,
                align,
            };
            if let Some(x) = &axes.x {
                self.text(window, cx, &axis_label(x, TextAlign::Right), rect.x, rect.bottom() + 18., rect.w, palette.muted.opacity(intro));
            }
            if let Some(y) = &axes.y {
                self.text(window, cx, &axis_label(y, TextAlign::Left), rect.x - 36., rect.y - 18., rect.w, palette.muted.opacity(intro));
            }
        }
        let named = mentions(&self.scene.steps[self.index]);
        for (part, curve) in self.scene.parts.iter().enumerate() {
            let timeline = &self.timeline;
            if curve.points.len() < 2 || timeline.gone(part, self.index) || timeline.unborn(part, self.index) {
                continue;
            }
            let morph = timeline.morphing_from(part, self.index).filter(|&from| self.scene.parts[from].points.len() >= 2);
            let (points, drawn) = match morph {
                Some(from) => {
                    let t = ease_in_out(progress(self.elapsed, 250., 1000.)) as f64;
                    let old = resample(&self.scene.parts[from].points, 48);
                    let new = resample(&curve.points, 48);
                    let blend = old
                        .iter()
                        .zip(&new)
                        .map(|(a, b)| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
                        .collect::<Vec<_>>();
                    (blend, 1.)
                }
                None => {
                    let appear = timeline.appear(part, self.index, self.elapsed);
                    if appear <= 0. {
                        continue;
                    }
                    let drawn = if timeline.settled(part, self.index) {
                        1.
                    } else {
                        ease_in_out(progress(self.elapsed, 200., 1100.))
                    };
                    (resample(&curve.points, 48), drawn)
                }
            };
            let line: Vec<Pt> = points.iter().map(|&point| plot.at(point)).collect();
            let focus = named.contains(&curve.id.as_str());
            let marked = marks_until(self.scene, Some(self.index)).get(curve.id.as_str()).copied();
            let color = match marked {
                Some(Mark::Problem) => palette.error,
                Some(Mark::Good) => palette.success,
                _ => curve_color(self.scene, part),
            };
            let shown = trim(&line, drawn);
            self.stroke(window, &shown, if focus { 3. } else { 2. }, color, false);
            if let Some(&tip) = shown.last()
                && drawn < 1.
            {
                self.circle(window, tip, 4.5, color);
            }
            if focus && drawn >= 1. {
                let lap = ((self.elapsed - 1300.) / 1600.).max(0.);
                if lap < 2. {
                    let point = point_along(&line, ease_in_out(lap.fract()));
                    self.circle(window, point, 9., color.opacity(0.25));
                    self.circle(window, point, 4.5, color);
                }
            }
        }
    }


    /// The canvas: each object draws itself in, glides where a step shifts
    /// it, morphs outline into outline, and pulses when a step names it.
    fn paint_canvas(&self, layout: &Layout, window: &mut Window, cx: &mut App) {
        let Some(stage) = layout.stage else {
            return;
        };
        let palette = self.palette;
        let timeline = &self.timeline;
        let step = &self.scene.steps[self.index];
        let named = mentions(step);
        let glide = ease_in_out(progress(self.elapsed, 200., 900.)) as f64;
        let center_now = |part: usize| {
            let before = canvas_center(self.scene, part, self.index.checked_sub(1));
            let after = canvas_center(self.scene, part, Some(self.index));
            [before[0] + (after[0] - before[0]) * glide, before[1] + (after[1] - before[1]) * glide]
        };
        let color_of = |part: usize| {
            let id = self.scene.parts[part].id.as_str();
            match marks_until(self.scene, Some(self.index)).get(id) {
                Some(Mark::Problem) => palette.error,
                Some(Mark::Good) => palette.success,
                Some(Mark::New) => palette.info,
                _ => self.scene.parts[part].color.as_deref().and_then(idea_color).unwrap_or(palette.text),
            }
        };
        for (part, object) in self.scene.parts.iter().enumerate() {
            if timeline.unborn(part, self.index) {
                continue;
            }
            // Fading away in this step, or gone already.
            let mut alpha = 1.;
            if timeline.gone(part, self.index) {
                match timeline.fades_at(self.scene, part) {
                    Some(step) if step == self.index => alpha = 1. - ease_out(progress(self.elapsed, 200., 700.)),
                    _ => continue,
                }
            }
            let morph = timeline.morphing_from(part, self.index);
            let appear = timeline.appear(part, self.index, self.elapsed);
            if morph.is_none() && appear <= 0. {
                continue;
            }
            let drawn = if morph.is_some() || timeline.settled(part, self.index) {
                1.
            } else {
                ease_in_out(progress(self.elapsed, 120. + timeline.stagger.get(part).copied().unwrap_or(0) as f32 * 90., 900.))
            };
            let mut color = color_of(part);
            let center = center_now(part);
            // Indicate: the object swells a little and back when named.
            let focus = named.contains(&object.id.as_str()) && morph.is_none();
            let swell = if focus {
                1. + 0.12 * (std::f32::consts::PI * progress(self.elapsed, 300., 600.)).sin()
            } else {
                1.
            };
            let middle = stage.at(center);
            let scale_about = |point: Pt| pt(middle.x + (point.x - middle.x) * swell, middle.y + (point.y - middle.y) * swell);
            let morph_t = ease_in_out(progress(self.elapsed, 250., 1000.));
            if let Some(from) = morph {
                color = mix(color_of(from), color, morph_t);
            }
            let outline = canvas_outline(object, center).map(|(points, closed)| {
                let points: Vec<Pt> = points.iter().map(|point| scale_about(stage.at(*point))).collect();
                (points, closed)
            });
            if let Some((points, closed)) = &outline {
                let count = 96;
                let mut shape = resample_path(points, count, *closed);
                if let Some(from) = morph {
                    let source = canvas_center(self.scene, from, self.index.checked_sub(1));
                    if let Some((old, old_closed)) = canvas_outline(&self.scene.parts[from], source) {
                        let old: Vec<Pt> = old.iter().map(|point| stage.at(*point)).collect();
                        let old = resample_path(&old, count, old_closed);
                        shape = old
                            .iter()
                            .zip(&shape)
                            .map(|(a, b)| pt(lerp(a.x, b.x, morph_t), lerp(a.y, b.y, morph_t)))
                            .collect();
                    }
                }
                let dot = object.draw.as_deref() == Some("dot");
                if *closed && drawn > 0.6 {
                    let fill = ((drawn - 0.6) / 0.4).min(1.) * alpha;
                    self.polygon(window, &shape, color.opacity(if dot { fill } else { 0.18 * fill }));
                }
                let visible = trim(&shape, drawn);
                self.stroke(window, &visible, if focus { 3.2 } else { 2.4 }, color.opacity(alpha), false);
                if object.draw.as_deref() == Some("arrow")
                    && let (Some(&tip), Some(&before)) = (visible.last(), visible.iter().rev().nth(3).or(visible.first()))
                    && drawn > 0.2
                {
                    self.arrowhead(window, tip, before, 11., color.opacity(alpha), LinkStyle::Solid, false);
                }
            }
            // The object's words: text objects are only words; shapes carry
            // theirs inside.
            let counted = self.scene.steps.iter().take(self.index + 1).enumerate().rev().find_map(|(at, step)| {
                step.count.as_ref().filter(|count| count.part == object.id).map(|count| (at, count))
            });
            let words = match counted {
                Some((at, count)) => {
                    let rolled = if at == self.index { ease_out(progress(self.elapsed, 400., 1300.)) as f64 } else { 1. };
                    let number = format_number(count.from + (count.to - count.from) * rolled, has_fraction(&[count.from, count.to]));
                    match &count.unit {
                        Some(unit) => format!("{number} {unit}"),
                        None => number,
                    }
                }
                None => object.label.clone(),
            };
            if words.trim().is_empty() || matches!(object.draw.as_deref(), Some("line" | "arrow" | "curve" | "dot")) && object.label.trim().is_empty() {
                continue;
            }
            let is_text = object.draw.as_deref().is_none_or(|draw| draw == "text");
            let letters = if is_text {
                object.size.map(|[_, height]| height).filter(|height| *height > 0.).unwrap_or(0.45)
            } else {
                0.34
            };
            let mut size = (letters as f32 * stage.unit * swell).clamp(10., 40.);
            // Words inside a shape shrink to fit it.
            let room = match object.draw.as_deref() {
                Some("box") => object.size.map(|[width, _]| width).filter(|width| *width > 0.).unwrap_or(2.) as f32 * stage.unit * 0.88,
                Some("circle") => object.size.map(|[width, _]| width).filter(|width| *width > 0.).unwrap_or(1.2) as f32 * stage.unit * 0.8,
                _ => stage.rect.w * 0.9,
            } * swell;
            let font = Font {
                weight: FontWeight::SEMIBOLD,
                ..window.text_style().font()
            };
            let natural = shape_text(window, &words, &font, size, palette.text).width.as_f32();
            if natural > room {
                size = (size * room / natural).max(7.);
            }
            let block = TextBlock {
                lines: vec![words.into()],
                font,
                size,
                line_height: size * 1.4,
                align: TextAlign::Center,
            };
            let label_at = match object.draw.as_deref() {
                Some("line" | "arrow" | "curve") => {
                    let path = outline.as_ref().map(|(points, _)| point_along(points, 0.5)).unwrap_or(middle);
                    pt(path.x, path.y - size * 1.2)
                }
                Some("dot") => pt(middle.x, middle.y - size * 1.3),
                _ => middle,
            };
            let text_color = if is_text { color } else { palette.text };
            let written = if is_text && morph.is_none() { drawn } else { ((drawn - 0.5) / 0.5).clamp(0., 1.) };
            let width = stage.rect.w;
            let text_alpha = match morph {
                Some(_) => ((morph_t - 0.5) * 2.).clamp(0., 1.),
                None => 1.,
            } * alpha;
            self.written_text(window, cx, &block, label_at.x - width / 2., label_at.y - block.line_height / 2., width, text_color.opacity(text_alpha), written.max(if morph.is_some() { 1. } else { 0. }));
            if let Some(from) = morph
                && morph_t < 0.5
            {
                let old = &self.scene.parts[from];
                let old_center = stage.at(canvas_center(self.scene, from, self.index.checked_sub(1)));
                let moved = pt(lerp(old_center.x, label_at.x, morph_t), lerp(old_center.y, label_at.y, morph_t));
                let old_block = TextBlock { lines: vec![old.label.clone().into()], ..block.clone() };
                self.text(window, cx, &old_block, moved.x - width / 2., moved.y - block.line_height / 2., width, color_of(from).opacity(1. - morph_t * 2.));
            }
        }
    }

    /// A timeline task: its name on the right and a bar on the time axis
    /// that grows from its start to its end.
    #[allow(clippy::too_many_arguments)]
    fn paint_span(
        &self,
        part: usize,
        node: &Node,
        rect: Rect,
        label_color: Hsla,
        muted: Hsla,
        written: f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        let palette = self.palette;
        let label_width = rect.w * BAR_LABEL;
        let label_x = rect.right() - label_width;
        let content = node.label.height() + node.term.as_ref().map_or(0., TextBlock::height);
        let top = rect.cy() - content / 2.;
        self.written_text(window, cx, &node.label, label_x, top, label_width - 6., label_color, written);
        if let Some(term) = &node.term {
            self.written_text(window, cx, term, label_x, top + node.label.height(), label_width - 6., muted, written);
        }
        let (first, last) = timeline_bounds(self.scene);
        let axis = Axis {
            right: label_x - 8.,
            left: rect.x + 4.,
            y: 0.,
            first,
            last,
        };
        let id = self.scene.parts[part].id.as_str();
        let start = self.scene.parts[part].start.unwrap_or(first);
        let end_at = |index: usize| {
            self.scene
                .steps
                .iter()
                .take(index + 1)
                .rev()
                .find_map(|step| step.values.get(id).copied())
                .or(self.scene.parts[part].end)
                .unwrap_or(start)
        };
        let appear = self.timeline.appear(part, self.index, self.elapsed);
        let before = if self.timeline.settled(part, self.index) {
            end_at(self.index - 1)
        } else {
            start
        };
        let now = end_at(self.index);
        let grow = ease_in_out(progress(self.elapsed, 250., 1000.)) as f64;
        let end = before + (now - before) * grow;
        let (from_x, to_x) = (axis.x(start), axis.x(end));
        let color = match marks_until(self.scene, Some(self.index)).get(id) {
            Some(Mark::Problem) => palette.error,
            Some(Mark::Good) => palette.success,
            _ => self.scene.parts[part].color.as_deref().and_then(idea_color).unwrap_or(palette.accent),
        };
        let alpha = appear.max(if appear <= 0. { 0.22 } else { 0. });
        let bar = Rect { x: to_x, y: rect.cy() - 8., w: (from_x - to_x).max(3.), h: 16. };
        self.rect(window, bar, 4., color.opacity(0.85 * alpha), gpui::transparent_black(), 0., false);
        let duration = TextBlock {
            lines: vec![format_number(end - start, has_fraction(&[start, now])).into()],
            font: self.fonts_small(window),
            size: SMALL_SIZE,
            line_height: 16.,
            align: TextAlign::Right,
        };
        if bar.x - 44. >= rect.x {
            self.text(window, cx, &duration, bar.x - 44., bar.y, 40., palette.muted.opacity(alpha));
        }
    }

    /// A note badge sits on the part's top edge and pops in with its step.
    fn paint_note(&self, part: usize, rect: Rect, window: &mut Window, cx: &mut App) {
        let id = self.scene.parts[part].id.as_str();
        let mut note: Option<(String, usize)> = None;
        for (index, step) in self.scene.steps.iter().enumerate().take(self.index + 1) {
            if let Some(step_note) = &step.note
                && step_note.part == id
            {
                note = Some((step_note.text.clone(), index));
            }
            if let Some(count) = &step.count
                && count.part == id
            {
                // The number rolls from where it was to where it ends up.
                let rolled = if index == self.index {
                    ease_out(progress(self.elapsed, 450., 1300.)) as f64
                } else {
                    1.
                };
                let value = count.from + (count.to - count.from) * rolled;
                let number = format_number(value, has_fraction(&[count.from, count.to]));
                let text = match &count.unit {
                    Some(unit) => format!("{number} {unit}"),
                    None => number,
                };
                note = Some((text, index));
            }
        }
        let Some((text, index)) = note else {
            return;
        };
        let text = text.as_str();
        let pop = if index == self.index { progress(self.elapsed, 450., 420.) } else { 1. };
        if pop <= 0. {
            return;
        }
        let marks = marks_until(self.scene, Some(self.index));
        let color = match marks.get(id) {
            Some(Mark::Problem) => self.palette.error,
            Some(Mark::Good) => self.palette.success,
            _ => self.palette.accent,
        };
        let font = Font {
            weight: FontWeight::BOLD,
            ..window.text_style().font()
        };
        let text_width = shape_text(window, text, &font, SMALL_SIZE, color).width.as_f32();
        let badge = Rect {
            x: rect.right() - text_width - 26.,
            y: rect.y - 10.,
            w: text_width + 14.,
            h: 19.,
        }
        .scaled(ease_out_back(pop));
        self.rect(window, badge, 10., self.palette.stage, color, 1.2, false);
        let block = TextBlock {
            lines: vec![SharedString::from(text.to_owned())],
            font,
            size: SMALL_SIZE,
            line_height: badge.h,
            align: TextAlign::Center,
        };
        self.text(window, cx, &block, badge.x, badge.y, badge.w, color.opacity(pop));
    }

    /// The dot that carries something along a link, twice, then rests.
    /// What the dot carries, on a tag beside it.
    fn paint_carry(&self, point: Pt, alpha: f32, window: &mut Window, cx: &mut App) {
        let Some(carry) = self.scene.steps.get(self.index).and_then(|step| step.carry.as_deref()) else {
            return;
        };
        let font = Font {
            weight: FontWeight::SEMIBOLD,
            ..window.text_style().font()
        };
        let width = shape_text(window, carry, &font, SMALL_SIZE, self.palette.text).width.as_f32() + 14.;
        let tag = Rect { x: point.x - width - 12., y: point.y - 10., w: width, h: 20. };
        self.rect(window, tag, 10., self.palette.stage.opacity(alpha), self.palette.accent.opacity(alpha), 1.2, false);
        let block = TextBlock {
            lines: vec![carry.to_owned().into()],
            font,
            size: SMALL_SIZE,
            line_height: 20.,
            align: TextAlign::Center,
        };
        self.text(window, cx, &block, tag.x, tag.y, tag.w, self.palette.text.opacity(alpha));
    }

    fn paint_move(&self, layout: &Layout, window: &mut Window, cx: &mut App) {
        let Some((from, to)) = self.current_move() else {
            return;
        };
        let index = part_index(self.scene);
        let (Some(&from), Some(&to)) = (index.get(from), index.get(to)) else {
            return;
        };
        let on_canvas = layout.stage.map(|stage| {
            let start = stage.at(canvas_center(self.scene, from, Some(self.index)));
            match canvas_outline(&self.scene.parts[to], canvas_center(self.scene, to, Some(self.index))) {
                Some((points, false)) => points.iter().map(|point| stage.at(*point)).collect(),
                _ => vec![start, stage.at(canvas_center(self.scene, to, Some(self.index)))],
            }
        });
        let on_track = on_canvas.or_else(|| layout.track.and_then(|track| {
            let a = layout.nodes.get(from)?.as_ref()?;
            let b = layout.nodes.get(to)?.as_ref()?;
            Some(vec![pt(track, a.rect.cy()), pt(track, b.rect.cy())])
        }));
        let path = on_track.or_else(|| layout
            .edges
            .iter()
            .find_map(|edge| {
                if edge.from == from && edge.to == to {
                    Some(edge.points.clone())
                } else if edge.from == to && edge.to == from {
                    Some(edge.points.iter().rev().copied().collect())
                } else {
                    None
                }
            })
            .or_else(|| {
                let a = layout.nodes.get(from)?.as_ref()?;
                let b = layout.nodes.get(to)?.as_ref()?;
                Some(vec![a.rect.center(), b.rect.center()])
            }));
        let Some(path) = path else {
            return;
        };
        let lap = 1300.;
        let time = self.elapsed - 900.;
        if time < 0. {
            return;
        }
        let laps = time / lap;
        let accent = self.palette.accent;
        if laps < 2. {
            let along = ease_in_out(laps.fract());
            for trail in (1..=6).rev() {
                let behind = (along - trail as f32 * 0.03).max(0.);
                let point = point_along(&path, behind);
                self.circle(window, point, 5. - trail as f32 * 0.6, accent.opacity(0.45 - trail as f32 * 0.06));
            }
            let point = point_along(&path, along);
            self.circle(window, point, 10., accent.opacity(0.22));
            self.circle(window, point, 5.5, accent);
            self.paint_carry(point, 1., window, cx);
        } else {
            let fade = 1. - progress(time, lap * 2., 400.);
            if fade > 0. {
                let point = point_along(&path, 1.);
                self.circle(window, point, 5.5 + (1. - fade) * 6., accent.opacity(fade * 0.8));
                self.paint_carry(point, fade, window, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming_a_line_keeps_the_start() {
        let line = [pt(0., 0.), pt(10., 0.), pt(10., 10.)];
        assert_eq!(trim(&line, 0.25), vec![pt(0., 0.), pt(5., 0.)]);
        assert_eq!(trim(&line, 0.75).last(), Some(&pt(10., 5.)));
        assert_eq!(trim(&line, 1.).len(), 3);
    }

    #[test]
    fn plot_steps_are_round() {
        assert_eq!(nice_step(107.), 150.);
        assert!((nice_step(0.27) - 0.3).abs() < 1e-9);
        assert_eq!(nice_step(7.), 8.);
        assert_eq!(nice_step(20.), 20.);
    }

    #[test]
    fn eases_start_and_end_where_they_should() {
        for ease in [ease_out, ease_in_out, ease_out_back] {
            assert!(ease(0.).abs() < 1e-4);
            assert!((ease(1.) - 1.).abs() < 1e-4);
        }
        assert!(ease_out_back(0.7) > 1., "pops past its size before settling");
    }
}
