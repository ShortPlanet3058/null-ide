//! PDF files as their pages: drawn on a thread of their own (hayro, on the CPU) as they
//! come into sight, at the zoom and the screen's sharpness, kept while near. Read only.
//!
//! Keys: arrows, Page Up/Down, Space, Home/End to move; ⌘+ ⌘− ⌘0 (Ctrl off the Mac) to
//! zoom, ⌘0 back to the page's width. ⌘ or Ctrl with the wheel zooms too.

use crate::theme::Theme;
use gpui::{
    App, Context, FocusHandle, KeyBinding, RenderImage, ScrollHandle, ScrollWheelEvent, Task, Window, actions, div,
    img, prelude::*, px,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

actions!(pdf_view, [PdfZoomIn, PdfZoomOut, PdfFitWidth, PdfDown, PdfUp, PdfPageDown, PdfPageUp, PdfStart, PdfEnd]);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("PdfView");
    cx.bind_keys([
        KeyBinding::new("secondary-=", PdfZoomIn, ctx),
        KeyBinding::new("secondary-+", PdfZoomIn, ctx),
        KeyBinding::new("secondary--", PdfZoomOut, ctx),
        KeyBinding::new("secondary-0", PdfFitWidth, ctx),
        KeyBinding::new("down", PdfDown, ctx),
        KeyBinding::new("up", PdfUp, ctx),
        KeyBinding::new("pagedown", PdfPageDown, ctx),
        KeyBinding::new("space", PdfPageDown, ctx),
        KeyBinding::new("pageup", PdfPageUp, ctx),
        KeyBinding::new("shift-space", PdfPageUp, ctx),
        KeyBinding::new("home", PdfStart, ctx),
        KeyBinding::new("end", PdfEnd, ctx),
        KeyBinding::new("secondary-up", PdfStart, ctx),
        KeyBinding::new("secondary-down", PdfEnd, ctx),
    ]);
}

/// The room between pages and around them.
const GAP: f32 = 14.;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.;
/// Pages kept drawn beyond those in sight, each way.
const KEPT: usize = 3;

pub fn is_pdf(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// What the drawing thread sends back.
enum Drawn {
    /// The pages' sizes, in points: the file is read.
    Pages(Vec<(f32, f32)>),
    Failed(String),
    Page {
        index: usize,
        scale: u32,
        image: image::RgbaImage,
    },
}

enum State {
    Reading,
    Failed(String),
    Ready,
}

pub struct PdfView {
    focus: FocusHandle,
    state: State,
    pages: Vec<(f32, f32)>,
    /// Page widths times this, in points on screen. None: the page's width fits the view.
    zoom: Option<f32>,
    /// The view's width last drawn, for fitting.
    width: f32,
    drawn: HashMap<usize, (u32, Arc<RenderImage>)>,
    asked: HashSet<(usize, u32)>,
    /// Drawings no longer needed, given back to the GPU at the next frame.
    let_go: Vec<Arc<RenderImage>>,
    ask: std::sync::mpsc::Sender<(usize, u32)>,
    scroll: ScrollHandle,
    _receive: Task<()>,
}

impl PdfView {
    /// Reads `path` on its own thread; the pages show as they're drawn. `focus` is the
    /// editor's: the keys come here while its tab is the current one.
    pub fn new(path: PathBuf, focus: FocusHandle, cx: &mut Context<Self>) -> Self {
        let (ask, asked) = std::sync::mpsc::channel::<(usize, u32)>();
        let (send, mut receive) = futures::channel::mpsc::unbounded::<Drawn>();
        std::thread::Builder::new().name("pdf".into()).spawn(move || draw_pages(path, asked, send)).ok();
        let receive = cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(drawn) = receive.next().await {
                let alive = this.update(cx, |this, cx| {
                    this.take(drawn);
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        PdfView {
            focus,
            state: State::Reading,
            pages: Vec::new(),
            zoom: None,
            width: 800.,
            drawn: HashMap::new(),
            asked: HashSet::new(),
            let_go: Vec::new(),
            ask,
            scroll: ScrollHandle::new(),
            _receive: receive,
        }
    }

    fn take(&mut self, drawn: Drawn) {
        match drawn {
            Drawn::Pages(pages) => {
                self.pages = pages;
                self.state = State::Ready;
            }
            Drawn::Failed(why) => self.state = State::Failed(why),
            Drawn::Page { index, scale, image } => {
                self.asked.remove(&(index, scale));
                let picture = Arc::new(RenderImage::new(vec![image::Frame::new(image)]));
                if let Some((_, old)) = self.drawn.insert(index, (scale, picture)) {
                    self.let_go.push(old);
                }
            }
        }
    }

    /// Points on screen per point of the page.
    fn zoom(&self) -> f32 {
        self.zoom.unwrap_or_else(|| {
            let widest = self.pages.iter().map(|p| p.0).fold(1., f32::max);
            ((self.width - 2. * GAP) / widest).clamp(MIN_ZOOM, 1.6)
        })
    }

    fn set_zoom(&mut self, zoom: Option<f32>, cx: &mut Context<Self>) {
        // The page at the top stays at the top.
        let before = self.zoom();
        self.zoom = zoom.map(|z| z.clamp(MIN_ZOOM, MAX_ZOOM));
        let after = self.zoom();
        let offset = self.scroll.offset();
        self.scroll.set_offset(gpui::point(offset.x, offset.y * (after / before)));
        cx.notify();
    }

    fn zoom_in(&mut self, _: &PdfZoomIn, _: &mut Window, cx: &mut Context<Self>) {
        let z = self.zoom();
        self.set_zoom(Some(z * 1.2), cx);
    }

    fn zoom_out(&mut self, _: &PdfZoomOut, _: &mut Window, cx: &mut Context<Self>) {
        let z = self.zoom();
        self.set_zoom(Some(z / 1.2), cx);
    }

    fn fit_width(&mut self, _: &PdfFitWidth, _: &mut Window, cx: &mut Context<Self>) {
        self.set_zoom(None, cx);
    }

    fn scroll_by(&mut self, by: f32, cx: &mut Context<Self>) {
        let max = f32::from(self.scroll.max_offset().height);
        let now = -f32::from(self.scroll.offset().y);
        let to = (now + by).clamp(0., max.max(0.));
        self.scroll.set_offset(gpui::point(px(0.), px(-to)));
        cx.notify();
    }

    fn page_height(&self) -> f32 {
        (f32::from(self.scroll.bounds().size.height) - 48.).max(48.)
    }

    /// The page at the middle of the view (from 0), and how many there are.
    fn page_in_sight(&self) -> usize {
        let middle = -f32::from(self.scroll.offset().y) + f32::from(self.scroll.bounds().size.height) / 2.;
        let zoom = self.zoom();
        let mut top = GAP;
        for (i, (_, h)) in self.pages.iter().enumerate() {
            top += h * zoom + GAP;
            if top > middle {
                return i;
            }
        }
        self.pages.len().saturating_sub(1)
    }

    /// The pages in sight, from the scroll and their heights.
    fn in_sight(&self) -> std::ops::Range<usize> {
        let top = -f32::from(self.scroll.offset().y);
        let bottom = top + f32::from(self.scroll.bounds().size.height).max(400.);
        let zoom = self.zoom();
        let (mut first, mut last) = (None, 0);
        let mut y = GAP;
        for (i, (_, h)) in self.pages.iter().enumerate() {
            let end = y + h * zoom;
            if end >= top && y <= bottom {
                first.get_or_insert(i);
                last = i;
            }
            y = end + GAP;
        }
        first.unwrap_or(0)..last + 1
    }
}

/// The drawing thread: reads the file, says its pages, then draws what's asked.
fn draw_pages(
    path: PathBuf,
    asked: std::sync::mpsc::Receiver<(usize, u32)>,
    send: futures::channel::mpsc::UnboundedSender<Drawn>,
) {
    let bytes = match crate::project_fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            send.unbounded_send(Drawn::Failed(crate::i18n::t_with("Couldn't read it: {e}", &[("e", &e.to_string())])))
                .ok();
            return;
        }
    };
    let pdf = match hayro::hayro_syntax::Pdf::new(bytes) {
        Ok(pdf) => pdf,
        Err(e) => {
            let why = match format!("{e:?}") {
                e if e.to_lowercase().contains("encrypt") => "It's protected by a password.".to_string(),
                _ => "It doesn't read as a PDF.".to_string(),
            };
            send.unbounded_send(Drawn::Failed(why)).ok();
            return;
        }
    };
    let pages = pdf.pages();
    let sizes: Vec<(f32, f32)> = pages.iter().map(|p| p.render_dimensions()).collect();
    if sizes.is_empty() {
        send.unbounded_send(Drawn::Failed("It has no pages.".into())).ok();
        return;
    }
    if send.unbounded_send(Drawn::Pages(sizes)).is_err() {
        return;
    }
    let cache = hayro::RenderCache::new();
    let settings = hayro::hayro_interpret::InterpreterSettings::default();
    let render_settings = hayro::RenderSettings::default();
    while let Ok(first) = asked.recv() {
        // The latest asks first: scrolling fast skips what's already gone by.
        let mut queue = vec![first];
        queue.extend(asked.try_iter());
        queue.reverse();
        let mut done = HashSet::new();
        for (index, scale) in queue {
            if !done.insert((index, scale)) {
                continue;
            }
            let Some(page) = pages.get(index) else { continue };
            let s = scale as f32 / 100.;
            let pixmap = hayro::render(
                page,
                &cache,
                &settings,
                &render_settings,
                &hayro::PixmapSettings {
                    x_scale: s,
                    y_scale: s,
                    bg_color: hayro::vello_cpu::color::palette::css::WHITE,
                },
            );
            let (w, h) = (pixmap.width() as u32, pixmap.height() as u32);
            // Red first, alpha in (white behind: opaque); gpui's order is blue first.
            let mut data = pixmap.data_as_u8_slice().to_vec();
            for px in data.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            let Some(image) = image::RgbaImage::from_raw(w, h, data) else { continue };
            if send.unbounded_send(Drawn::Page { index, scale, image }).is_err() {
                return;
            }
        }
    }
}

impl gpui::Focusable for PdfView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for old in self.let_go.drain(..) {
            window.drop_image(old).ok();
        }
        let theme = cx.global::<Theme>().clone();
        let seen = f32::from(self.scroll.bounds().size.width);
        if seen > 0. && (seen - self.width).abs() > 0.5 {
            self.width = seen;
        }
        let message = |text: String| {
            div()
                .track_focus(&self.focus)
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted)
                .child(text)
                .into_any_element()
        };
        match &self.state {
            State::Reading => return message(crate::i18n::t("Reading the PDF…").to_string()),
            State::Failed(why) => {
                return message(crate::i18n::t_with("Couldn't show this PDF. {why}", &[("why", &why.to_string())]));
            }
            State::Ready => {}
        }
        let zoom = self.zoom();
        // Sharp at the screen's own pixels: drawn again when that or the zoom changes.
        let scale = ((zoom * window.scale_factor()) * 100.).round() as u32;
        let sight = self.in_sight();
        let wanted = sight.start.saturating_sub(1)..(sight.end + 1).min(self.pages.len());
        for index in wanted.clone() {
            let current = self.drawn.get(&index).is_some_and(|(s, _)| *s == scale);
            if !current && self.asked.insert((index, scale)) {
                self.ask.send((index, scale)).ok();
            }
        }
        // Far ones go (drawn again if they come back).
        let keep = sight.start.saturating_sub(KEPT)..sight.end + KEPT;
        let far: Vec<usize> = self.drawn.keys().copied().filter(|i| !keep.contains(i)).collect();
        for i in far {
            if let Some((_, old)) = self.drawn.remove(&i) {
                self.let_go.push(old);
            }
        }
        let pages = self.pages.iter().enumerate().map(|(i, (w, h))| {
            div()
                .flex_none()
                .w(px(w * zoom))
                .h(px(h * zoom))
                .bg(gpui::white())
                .shadow_md()
                .children(self.drawn.get(&i).map(|(_, picture)| img(picture.clone()).size_full()))
        });
        let page_now = self.page_in_sight() + 1;
        let count = self.pages.len();
        let control = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px(px(6.))
                .rounded(px(crate::ui::R_KEY))
                .cursor_pointer()
                .hover(|s| s.bg(crate::ui::hover(&theme)).text_color(theme.foreground))
                .child(label)
        };
        let percent = (zoom * 100.).round() as u32;
        div()
            .key_context("PdfView")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::zoom_in))
            .on_action(cx.listener(Self::zoom_out))
            .on_action(cx.listener(Self::fit_width))
            .on_action(cx.listener(|this, _: &PdfDown, _, cx| this.scroll_by(48., cx)))
            .on_action(cx.listener(|this, _: &PdfUp, _, cx| this.scroll_by(-48., cx)))
            .on_action(cx.listener(|this, _: &PdfPageDown, _, cx| this.scroll_by(this.page_height(), cx)))
            .on_action(cx.listener(|this, _: &PdfPageUp, _, cx| this.scroll_by(-this.page_height(), cx)))
            .on_action(cx.listener(|this, _: &PdfStart, _, cx| this.scroll_by(f32::MIN, cx)))
            .on_action(cx.listener(|this, _: &PdfEnd, _, cx| this.scroll_by(f32::MAX, cx)))
            .size_full()
            .relative()
            .child(
                div()
                    .id("pdf-pages")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    // ⌘ (Ctrl) and the wheel: zoom, around nothing in particular.
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                        if event.modifiers.secondary() {
                            let dy = f32::from(event.delta.pixel_delta(px(16.)).y);
                            let z = this.zoom();
                            this.set_zoom(Some(z * (1. + dy / 400.)), cx);
                            cx.stop_propagation();
                        } else {
                            cx.notify();
                        }
                    }))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(GAP))
                    .py(px(GAP))
                    .children(pages),
            )
            // Where it is and how big, bottom right; − and + for the mouse.
            .child(
                div()
                    .absolute()
                    .bottom(px(10.))
                    .right(px(18.))
                    .h(px(24.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(crate::ui::R_CONTROL))
                    .border_1()
                    .border_color(theme.hairline)
                    .bg(theme.background)
                    .text_size(px(crate::ui::T_SM))
                    .text_color(theme.muted)
                    .child(div().px(px(6.)).child(crate::i18n::t_with(
                        "Page {page_now} of {count}",
                        &[("page_now", &page_now.to_string()), ("count", &count.to_string())],
                    )))
                    .child(
                        control("pdf-zoom-out", "−")
                            .on_click(cx.listener(|this, _, window, cx| this.zoom_out(&PdfZoomOut, window, cx))),
                    )
                    .child(
                        div()
                            .id("pdf-fit")
                            .min_w(px(40.))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(crate::ui::tip("Fit the page's width", Some(Box::new(PdfFitWidth))))
                            .child(format!("{percent}%"))
                            .on_click(cx.listener(|this, _, window, cx| this.fit_width(&PdfFitWidth, window, cx))),
                    )
                    .child(
                        control("pdf-zoom-in", "+")
                            .on_click(cx.listener(|this, _, window, cx| this.zoom_in(&PdfZoomIn, window, cx))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page PDF (a red square on white), written by hand.
    fn tiny_pdf() -> Vec<u8> {
        let content = b"1 0 0 rg 10 10 30 30 re f";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 50 60] /Contents 4 0 R >>".to_string(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), String::from_utf8_lossy(content)),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes(),
        );
        out
    }

    #[test]
    fn pages_are_read_then_drawn() {
        let dir = crate::tools::test_dir("pdf-view-draws");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("square.pdf");
        std::fs::write(&file, tiny_pdf()).unwrap();
        let (ask, asked) = std::sync::mpsc::channel();
        let (send, receive) = futures::channel::mpsc::unbounded();
        let thread = std::thread::spawn(move || draw_pages(file, asked, send));
        let mut receive = futures::executor::block_on_stream(receive);
        let Some(Drawn::Pages(pages)) = receive.next() else { panic!("pages first") };
        assert_eq!(pages, vec![(50., 60.)]);
        ask.send((0, 200)).unwrap();
        let Some(Drawn::Page { index: 0, scale: 200, image }) = receive.next() else { panic!("the page") };
        assert_eq!((image.width(), image.height()), (100, 120));
        // Blue first: the red square is red, the rest white.
        let at = |x, y| image.get_pixel(x, y).0;
        assert_eq!(at(50, 120 - 50), [0, 0, 255, 255], "red, as gpui reads it");
        assert_eq!(at(2, 2), [255, 255, 255, 255]);
        drop(ask);
        thread.join().unwrap();
        // Not a PDF: said so.
        let other = dir.join("not.pdf");
        std::fs::write(&other, "hello").unwrap();
        let (_ask, asked) = std::sync::mpsc::channel();
        let (send, receive) = futures::channel::mpsc::unbounded();
        draw_pages(other, asked, send);
        assert!(matches!(futures::executor::block_on_stream(receive).next(), Some(Drawn::Failed(_))));
        std::fs::remove_dir_all(&dir).ok();
    }
}
