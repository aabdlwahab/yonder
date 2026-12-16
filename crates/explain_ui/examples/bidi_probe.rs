//! Prints where the macOS text system places each glyph of a mixed Arabic
//! and English line, to see whether Arabic runs right to left.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use gpui::{FontRun, font, px};
    let text_system = gpui_platform::current_platform(false).text_system();
    for family in ["Geeza Pro", ".SystemUIFont", "Helvetica Neue"] {
        let Ok(font_id) = text_system.font_id(&font(family)) else {
            println!("{family}: not found");
            continue;
        };
        let text = "الـ hub كان بيقص";
        let layout = text_system.layout_line(text, px(14.), &[FontRun { len: text.len(), font_id }]);
        let mut glyphs: Vec<(f32, usize)> = layout
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| (f32::from(glyph.position.x), glyph.index)))
            .collect();
        glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let order: Vec<String> = glyphs
            .iter()
            .map(|(x, index)| format!("{x:.0}:{}", text[*index..].chars().next().unwrap_or(' ')))
            .collect();
        println!("{family} width {:?}\n  left→right: {}", layout.width, order.join(" "));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {}
