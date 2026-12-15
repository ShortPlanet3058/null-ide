//! Reading views: the Markdown preview, SVG and notebooks drawn, the hex view.

use super::*;

/// What a file shows instead of its text, or beside it: the PDF, the picture and the bytes (hex), the SVG drawn, and the Markdown preview's place and links.
pub(super) struct Views {
    /// A PDF's pages, once shown (see `pdf_view`).
    pub(super) pdf: Option<Entity<crate::pdf_view::PdfView>>,
    /// A file that isn't text, as its bytes (the first `HEX_LIMIT` of them), to show in hex.
    pub(super) binary: Option<std::sync::Arc<Vec<u8>>>,
    /// A picture on a server, as read from there (gpui shows only this computer's files).
    pub(super) server_image: Option<gpui::ImageSource>,
    pub(super) hex_scroll: gpui::UniformListScrollHandle,
    /// The SVG drawn (and its size in points), for the revision and screen scale it's of.
    pub(super) svg_image: Option<(u64, f32, Option<crate::svg_image::Drawn>)>,
    /// Drawing it again for a newer text, in the background, and for which.
    pub(super) svg_task: Option<(u64, f32, Task<()>)>,
    pub(super) followed_line: Option<usize>,
    /// The preview was scrolled by hand: its source beside it follows (once).
    pub(super) preview_scrolled: bool,
    /// The preview's links as last drawn (each one's block and address), and the one the
    /// keys are on.
    pub(super) preview_links: Vec<(usize, String)>,
    pub(super) preview_link: Option<usize>,
}

impl Editor {
    /// Whether the code font joins characters (`->`, `!=`) here: as the setting says, but
    /// never in prose, where a table's `|:-:|` or a note's `-->` would show as another symbol.
    pub fn ligatures(&self, cx: &App) -> bool {
        cx.global::<Settings>().ligatures && !self.is_prose()
    }

    /// The lines of the paragraph the caret is in, when the others fade (Settings, prose
    /// only): up to the blank lines around it.
    pub fn focused_paragraph(&self, cx: &App) -> Option<Range<usize>> {
        const FURTHEST: usize = 500;
        if !cx.global::<Settings>().dim_paragraphs || !self.is_prose() {
            return None;
        }
        let blank = |line: usize| self.buffer.line_text(line).trim().is_empty();
        let caret = self.caret_point().0;
        if blank(caret) {
            return Some(caret..caret + 1);
        }
        let mut start = caret;
        while start > 0 && caret - start < FURTHEST && !blank(start - 1) {
            start -= 1;
        }
        let mut end = caret + 1;
        while end < self.buffer.len_lines() && end - caret < FURTHEST && !blank(end) {
            end += 1;
        }
        Some(start..end)
    }

    /// Whether the gutter shows line numbers here, as Settings say.
    pub fn shows_line_numbers(&self, cx: &App) -> bool {
        match cx.global::<Settings>().line_numbers {
            crate::settings::LineNumbers::Shown => true,
            crate::settings::LineNumbers::InCode => !self.is_prose(),
            crate::settings::LineNumbers::Hidden => false,
        }
    }

    /// Prose: Markdown, or a text file (no language of its own). It wraps by its own setting.
    pub fn is_prose(&self) -> bool {
        if self.is_markdown() {
            return true;
        }
        let extension = self.path.as_ref().and_then(|p| p.extension()).and_then(|e| e.to_str());
        self.language().is_none() && matches!(extension, Some("txt" | "text" | "rst" | "adoc" | "org"))
    }

    /// Whether long lines wrap here: prose by its setting, code by the other.
    pub fn wraps(&self, cx: &App) -> bool {
        let settings = cx.global::<Settings>();
        if self.is_prose() { settings.wrap_prose } else { settings.word_wrap_for(self.language_name()) }
    }

    /// Whether the file has a reading view here (⌘⇧V).
    pub fn has_preview(&self) -> bool {
        self.is_markdown() || self.is_svg() || self.is_notebook()
    }

    pub fn is_markdown(&self) -> bool {
        self.language().is_some_and(|l| l.name == "Markdown")
    }

    /// ⌘⇧V: Markdown as it reads, or back to its source. A web page: in the browser.
    pub fn toggle_markdown_preview(&mut self, _: &ToggleMarkdownPreview, window: &mut Window, cx: &mut Context<Self>) {
        if self.path().is_some_and(is_web_page) && !self.reading {
            window.dispatch_action(Box::new(crate::workspace::PreviewInBrowser), cx);
            return;
        }
        if !self.has_preview() && !self.reading {
            let at = self.selection.head;
            return self.show_notice(at, "The preview is for Markdown, SVG, notebook and web pages.".into(), cx);
        }
        self.reading = !self.reading;
        self.views.preview_link = None;
        self.close_completion(cx);
        self.close_hover(cx);
        window.focus(&self.focus_handle);
        cx.notify();
    }

    /// The preview scrolled by `by` pixels down (up when negative), within its ends.
    fn scroll_reading(&mut self, by: Option<f32>, cx: &mut Context<Self>) {
        let Some(by) = by else { return };
        let max = f32::from(self.reading_scroll.max_offset().height);
        let now = -f32::from(self.reading_scroll.offset().y);
        let to = (now + by).clamp(0., max.max(0.));
        self.reading_scroll.set_offset(gpui::point(px(0.), px(-to)));
        self.views.preview_scrolled = true;
        cx.notify();
    }

    /// A page of the preview down (or up), keeping a line of the last in sight.
    fn scroll_reading_page(&mut self, pages: f32, cx: &mut Context<Self>) {
        let height = f32::from(self.reading_scroll.bounds().size.height);
        self.scroll_reading(Some(pages * (height - 48.).max(48.)), cx);
    }

    /// The source's first line on screen, for a preview beside it to follow.
    pub fn top_line(&self) -> usize {
        let row = (self.scroll.target_y / f32::from(self.line_height())).max(0.) as usize;
        self.wrap.line_of_row(row)
    }

    /// In the preview: scrolls to the block the source shows at its top, when that changes.
    pub fn follow_source_line(&mut self, line: usize, cx: &mut Context<Self>) {
        if !self.reading || self.views.followed_line == Some(line) {
            return;
        }
        self.views.followed_line = Some(line);
        let Some((_, blocks)) = &self.markdown else { return };
        let ix = blocks.iter().rposition(|(start, _)| *start <= line).unwrap_or(0);
        if line == 0 {
            self.reading_scroll.set_offset(gpui::point(px(0.), px(0.)));
        } else {
            self.reading_scroll.scroll_to_top_of_item(ix);
        }
        cx.notify();
    }

    /// In the preview, scrolled by hand since last asked: the source line of the block at
    /// its top (taken as followed already, so the source following it back stays put).
    pub fn take_preview_scroll(&mut self) -> Option<usize> {
        if !std::mem::take(&mut self.views.preview_scrolled) || !self.reading {
            return None;
        }
        let (_, blocks) = self.markdown.as_ref()?;
        let line = if self.reading_scroll.offset().y >= px(0.) {
            0
        } else {
            // Partway down a long block (a code block, a long list): as far down its lines.
            let ix = self.reading_scroll.top_item();
            let start = blocks.get(ix)?.0;
            let end = blocks.get(ix + 1).map_or(self.buffer.len_lines(), |(next, _)| *next).max(start + 1);
            let top = self.reading_scroll.bounds().top() - self.reading_scroll.offset().y;
            let through = self
                .reading_scroll
                .bounds_for_item(ix)
                .map_or(0., |block| f32::from(top - block.top()) / f32::from(block.size.height).max(1.));
            start + ((end - start) as f32 * through.clamp(0., 1.)) as usize
        };
        self.views.followed_line = Some(line);
        Some(line)
    }

    /// Scrolls so `line` is the first one on screen (a preview beside it was scrolled).
    pub fn show_line_at_top(&mut self, line: usize, cx: &mut Context<Self>) {
        if self.top_line() == line {
            return;
        }
        self.scroll.target_y = self.wrap.first_row(line) as f32 * f32::from(self.line_height());
        cx.notify();
    }

    /// In the preview: to the heading whose anchor is `anchor` (a `#section` link).
    /// Tab or Shift+Tab in the preview: the next (or last) link lit, brought into sight.
    fn step_preview_link(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.views.preview_links.len();
        if count == 0 {
            return;
        }
        let next = match self.views.preview_link {
            None if by < 0 => count - 1,
            None => 0,
            Some(at) => (at as isize + by).rem_euclid(count as isize) as usize,
        };
        self.views.preview_link = Some(next);
        let block = self.views.preview_links[next].0;
        // Scrolled to only when it's out of sight (or nearly).
        let shown = self.reading_scroll.bounds();
        let seen = self
            .reading_scroll
            .bounds_for_item(block)
            .is_some_and(|b| b.top() >= shown.top() && b.top() + px(24.) <= shown.bottom());
        if !seen {
            self.reading_scroll.scroll_to_top_of_item(block);
        }
        cx.notify();
    }

    /// Return in the preview: the lit link followed, as a click would.
    fn open_preview_link(&mut self, cx: &mut Context<Self>) {
        let Some((_, url)) = self.views.preview_link.and_then(|i| self.views.preview_links.get(i)).cloned() else {
            return;
        };
        let base = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_default();
        match crate::markdown::view::follow(&url, &base) {
            Some(crate::markdown::view::Follow::Web(url)) => cx.open_url(&url),
            Some(crate::markdown::view::Follow::File(path)) => {
                cx.emit(EditorEvent::GoTo { path, range: Default::default() })
            }
            Some(crate::markdown::view::Follow::Heading(anchor)) => self.scroll_preview_to(&anchor, cx),
            None => {}
        }
    }

    fn scroll_preview_to(&mut self, anchor: &str, cx: &mut Context<Self>) {
        let Some((_, blocks)) = &self.markdown else { return };
        // Numbered as anchors are: a second "Install" is #install-1.
        let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let found = blocks.iter().position(|(_, block)| {
            let crate::markdown::view::Block::Heading(_, text) = block else { return false };
            let base = crate::markdown::view::slug(&crate::markdown::view::plain_text(text));
            let n = seen.entry(base.clone()).or_insert(0);
            let numbered = if *n == 0 { base } else { format!("{base}-{n}") };
            *n += 1;
            numbered == anchor
        });
        if let Some(ix) = found {
            self.reading_scroll.scroll_to_top_of_item(ix);
            cx.notify();
        }
    }

    /// The preview: the document drawn as it reads, in a column, scrolling.
    /// Sent to a place in the text (a search's match, a definition): a notebook shows its
    /// text, where the place is, not its cells from the top.
    pub(super) fn show_text_for_place(&mut self) {
        if self.reading && self.is_notebook() {
            self.reading = false;
        }
    }

    /// A Jupyter notebook (`.ipynb`): its JSON read as cells in the preview.
    pub fn is_notebook(&self) -> bool {
        self.path.as_deref().is_some_and(is_notebook_path)
    }

    /// An SVG file: drawn by its name, whatever language it's shown in.
    pub fn is_svg(&self) -> bool {
        self.path.as_ref().and_then(|p| p.extension()).is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    }

    /// ⌘⇧V on an SVG: the drawing its text makes now (unsaved edits too), on a light card
    /// so black strokes show on a dark theme; ⎋ or ⌘⇧V goes back to the text.
    pub(super) fn render_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let revision = self.buffer.revision();
        let scale = window.scale_factor();
        let current = self.views.svg_image.as_ref().is_some_and(|(r, s, _)| *r == revision && *s == scale);
        let asked = self.views.svg_task.as_ref().is_some_and(|(r, s, _)| *r == revision && *s == scale);
        // A newer text: drawn again in the background once typing pauses, the drawing
        // before it shown meanwhile (and its place on the GPU let go once replaced).
        if !current && !asked {
            let bytes = self.buffer.to_string().into_bytes();
            let dir = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
            let first = self.views.svg_image.is_none();
            let task = cx.spawn_in(window, async move |this, cx| {
                if !first {
                    cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
                }
                let drawn = cx
                    .background_executor()
                    .spawn(async move { crate::svg_image::draw(&bytes, scale, dir.as_deref()) })
                    .await;
                this.update_in(cx, |this, window, cx| {
                    if let Some((_, _, Some((old, _)))) = this.views.svg_image.replace((revision, scale, drawn)) {
                        window.drop_image(old).ok();
                    }
                    this.views.svg_task = None;
                    cx.notify();
                })
                .ok();
            });
            self.views.svg_task = Some((revision, scale, task));
        }
        let drawn = self.views.svg_image.as_ref().and_then(|(_, _, drawn)| drawn.clone());
        let drawing = self.views.svg_image.is_none();
        let theme = cx.global::<Theme>();
        let (muted, hairline) = (theme.muted, theme.hairline);
        let mut context = KeyContext::new_with_defaults();
        context.add("Editor");
        context.add("MarkdownPreview");
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::toggle_markdown_preview))
            .on_action(cx.listener(Self::save))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(32.))
            .font_family(cx.global::<Fonts>().ui.clone())
            .child(
                div()
                    .max_w_full()
                    .max_h_full()
                    .p(px(24.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(hairline)
                    .bg(gpui::white())
                    .child(match drawn {
                        // At its own size in points (drawn at the screen's scale: sharp), smaller
                        // to fit.
                        Some((image, (width, height))) => gpui::img(gpui::ImageSource::Render(image))
                            .w(px(width))
                            .h(px(height))
                            .max_w_full()
                            .max_h_full()
                            .object_fit(gpui::ObjectFit::Contain)
                            .into_any_element(),
                        None => div()
                            .text_size(px(crate::ui::T_MD))
                            .text_color(muted)
                            .child(crate::i18n::t(if drawing { "Drawing…" } else { "This SVG doesn't draw yet" }))
                            .into_any_element(),
                    }),
            )
            .into_any_element()
    }

    /// The formulas and diagrams the preview asked for: drawn in the background, shown when
    /// they are; those no longer kept, let go of on the GPU.
    pub(super) fn draw_what_was_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for image in crate::svg_image::take_let_go() {
            window.drop_image(image).ok();
        }
        for (key, job) in crate::svg_image::take_waiting() {
            cx.spawn(async move |this, cx| {
                let drawn = cx.background_executor().spawn(async move { crate::svg_image::make(job) }).await;
                crate::svg_image::finish(key, drawn);
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
    }

    pub(super) fn render_reading(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let revision = self.buffer.revision();
        let blocks = match &self.markdown {
            Some((r, blocks)) if *r == revision => blocks.clone(),
            _ => {
                let text = self.buffer.to_string();
                // A notebook: its cells as Markdown (or a line saying it isn't one), as
                // written in so far.
                let text = if self.is_notebook() {
                    let json = match &self.notebook {
                        Some(json) => crate::notebook::with_cells(json, &text).unwrap_or(text),
                        None => text,
                    };
                    crate::notebook::to_markdown(&json)
                        .unwrap_or_else(|| "*This file doesn't read as a notebook.*".to_string())
                } else {
                    text
                };
                let blocks = Rc::new(crate::markdown::view::parse_located(&text));
                self.markdown = Some((revision, blocks.clone()));
                blocks
            }
        };
        let theme = cx.global::<Theme>().clone();
        let fonts = cx.global::<Fonts>();
        let this = cx.entity().downgrade();
        // How many boxes are drawn, for a click to check it finds as many in the text.
        let drawn = Rc::new(std::cell::Cell::new(0));
        let tick = {
            let (this, drawn) = (this.clone(), drawn.clone());
            Rc::new(move |task: usize, _: &mut Window, cx: &mut App| {
                this.update(cx, |editor, cx| editor.tick_task(task, drawn.get(), cx)).ok();
            }) as crate::markdown::view::Ticker
        };
        let style = crate::markdown::view::Style {
            theme: theme.clone(),
            ui_font: fonts.ui.clone(),
            code_font: fonts.code.clone(),
            code_features: crate::fonts::code_features(cx.global::<Settings>().ligatures),
            base: self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_default(),
            open: Rc::new(move |target, _, cx| match target {
                crate::markdown::view::Follow::Web(url) => cx.open_url(&url),
                crate::markdown::view::Follow::File(path) => {
                    this.update(cx, |_, cx| cx.emit(EditorEvent::GoTo { path, range: Default::default() })).ok();
                }
                crate::markdown::view::Follow::Heading(anchor) => {
                    this.update(cx, |editor, cx| editor.scroll_preview_to(&anchor, cx)).ok();
                }
            }),
            tick: Some(tick),
            tasks: Default::default(),
            links: Default::default(),
            block: Default::default(),
            lit_link: self.views.preview_link,
            code_actions: None,
        };
        let mut context = KeyContext::new_with_defaults();
        context.add("Editor");
        context.add("MarkdownPreview");
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .size_full()
            .on_action(cx.listener(Self::toggle_markdown_preview))
            .on_action(cx.listener(Self::save))
            // Read with the keys, as a page is: arrows a little, a page (Space too), the ends.
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.scroll_reading(Some(48.), cx)))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.scroll_reading(Some(-48.), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll_reading_page(1., cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll_reading_page(-1., cx)))
            .on_action(cx.listener(|this, _: &MoveDocStart, _, cx| this.scroll_reading(Some(f32::MIN), cx)))
            .on_action(cx.listener(|this, _: &MoveDocEnd, _, cx| this.scroll_reading(Some(f32::MAX), cx)))
            .on_action(cx.listener(|this, _: &MoveLineStart, _, cx| this.scroll_reading(Some(f32::MIN), cx)))
            .on_action(cx.listener(|this, _: &MoveLineEnd, _, cx| this.scroll_reading(Some(f32::MAX), cx)))
            .on_action(cx.listener(|this, _: &NextLink, _, cx| this.step_preview_link(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousLink, _, cx| this.step_preview_link(-1, cx)))
            .on_action(cx.listener(|this, _: &OpenLink, _, cx| this.open_preview_link(cx)))
            .child(
                // Each block a child of the scroller, so the preview can scroll to one.
                div()
                    .id("markdown-preview")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.reading_scroll)
                    .debug_selector(|| "markdown-preview".into())
                    .on_scroll_wheel(cx.listener(|this, _: &ScrollWheelEvent, _, cx| {
                        this.views.preview_scrolled = true;
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .py(px(28.))
                    .font_family(style.ui_font.clone())
                    .text_size(px(15.))
                    .line_height(px(24.))
                    .text_color(theme.foreground)
                    .children(
                        {
                            let rendered = crate::markdown::view::render_blocks(&blocks, &style);
                            drawn.set(style.tasks.get());
                            self.views.preview_links = style.links.take();
                            if self.views.preview_link.is_some_and(|i| i >= self.views.preview_links.len()) {
                                self.views.preview_link = None;
                            }
                            rendered
                        }
                        .into_iter()
                        .map(|block| {
                            div()
                                .w_full()
                                .flex_none()
                                .flex()
                                .justify_center()
                                .px(px(32.))
                                .child(div().w_full().max_w(px(760.)).flex().flex_col().child(block))
                        }),
                    ),
            )
            .into_any_element()
    }

    /// A file that isn't text: its bytes read, for the hex view (none for anything else).
    pub(super) fn read_bytes(&mut self) {
        self.views.binary = match (&self.preview, &self.path) {
            (Some(crate::preview::Preview::NotText { .. }), Some(path)) => {
                crate::project_fs::read_head(path, HEX_LIMIT).ok().map(std::sync::Arc::new)
            }
            _ => None,
        };
        self.views.server_image = match (&self.preview, &self.path) {
            (Some(crate::preview::Preview::Image { .. }), Some(path)) if crate::remote::is_remote(path) => {
                server_image(path)
            }
            _ => None,
        };
    }

    /// A file that isn't text, as its bytes: sixteen to a row, the offset before them and
    /// the characters they'd be after. Read only.
    fn render_hex(
        &self,
        bytes: std::sync::Arc<Vec<u8>>,
        preview: &crate::preview::Preview,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let code = cx.global::<Fonts>().code.clone();
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let commands = crate::palette::shortcut(&crate::workspace::ShowCommands, cx).unwrap_or_else(|| "⌘K".into());
        let total = preview.summary();
        let cut = match preview {
            crate::preview::Preview::NotText { bytes: all } if *all > bytes.len() as u64 => {
                format!(" · the first {} shown", crate::preview::file_size(bytes.len() as u64))
            }
            _ => String::new(),
        };
        let rows = bytes.len().div_ceil(HEX_ROW);
        let digits = format!("{:x}", bytes.len().max(1)).len().max(8);
        let list = gpui::uniform_list("hex", rows, {
            let theme = theme.clone();
            move |range: Range<usize>, _: &mut Window, _: &mut App| {
                range
                    .map(|row| {
                        let (offset, hex, chars) = hex_row(&bytes, row, digits);
                        div()
                            .flex()
                            .gap(px(24.))
                            .px(px(24.))
                            .h(px(20.))
                            .items_center()
                            .whitespace_nowrap()
                            .child(div().text_color(theme.faint).child(offset))
                            .child(div().text_color(theme.foreground).child(hex))
                            .child(div().text_color(theme.muted).child(chars))
                            .into_any_element()
                    })
                    .collect()
            }
        })
        .track_scroll(self.views.hex_scroll.clone())
        .flex_1()
        .min_h_0()
        // Never joined: "...." and "<=" are bytes, one column each.
        .code_font_as(code, crate::fonts::code_features(false))
        .text_size(px(13.));
        div()
            .key_context("Preview")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, a: &ReopenWithEncoding, _, cx| this.reopen_with(a.encoding, cx)))
            .size_full()
            .flex()
            .flex_col()
            .font_family(cx.global::<Fonts>().ui.clone())
            .child(
                div()
                    .px(px(24.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .text_size(px(crate::ui::T_SM))
                    .text_color(theme.faint)
                    .child(crate::i18n::t_with("{name} isn't text: its bytes, {total}{cut}. Text in another encoding? {commands}, “Encoding: Reopen as…”", &[("name", &name.to_string()), ("total", &total.to_string()), ("cut", &cut.to_string()), ("commands", &commands.to_string())])),
            )
            .child(list)
            .into_any_element()
    }

    /// An image at its own size (smaller if it doesn't fit), a file that isn't text in hex,
    /// or a line saying it couldn't be read.
    pub(super) fn render_preview(&self, preview: &crate::preview::Preview, cx: &Context<Self>) -> AnyElement {
        if let (crate::preview::Preview::NotText { .. }, Some(bytes)) = (preview, &self.views.binary) {
            return self.render_hex(bytes.clone(), preview, cx);
        }
        use gpui::{ObjectFit, StyledImage, img};
        let theme = cx.global::<Theme>();
        let (muted, faint) = (theme.muted, theme.faint);
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let commands = crate::palette::shortcut(&crate::workspace::ShowCommands, cx).unwrap_or_else(|| "⌘K".into());
        let note = move |text: String| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .text_size(px(crate::ui::T_MD))
                .text_color(muted)
                .child(text)
        };
        let content = match (preview, &self.path) {
            (crate::preview::Preview::Image { .. }, Some(path)) => {
                let name = name.clone().unwrap_or_default();
                img(self.views.server_image.clone().unwrap_or_else(|| path.clone().into()))
                    .size_full()
                    .object_fit(ObjectFit::ScaleDown)
                    .with_fallback(move || {
                        note(crate::i18n::t_with("Couldn't show {name}", &[("name", &name.to_string())]))
                            .into_any_element()
                    })
                    .into_any_element()
            }
            (crate::preview::Preview::Unreadable { .. }, _) => note(crate::i18n::t_with(
                "Couldn't read {0}",
                &[("0", &(name.unwrap_or_else(|| "this file".into())).to_string())],
            ))
            .child(div().text_size(px(crate::ui::T_SM)).text_color(faint).child(preview.summary()))
            .into_any_element(),
            // Text in another encoding, maybe (UTF-16 without its mark): ⌘K says how.
            _ => note(crate::i18n::t_with(
                "{0} isn't text",
                &[("0", &(name.unwrap_or_else(|| "This file".into())).to_string())],
            ))
            .child(div().text_size(px(crate::ui::T_SM)).text_color(faint).child(preview.summary()))
            .child(div().text_size(px(crate::ui::T_SM)).text_color(faint).child(crate::i18n::t_with(
                "If it's text in another encoding: {commands}, “Encoding: Reopen as…”",
                &[("commands", &commands.to_string())],
            )))
            .into_any_element(),
        };
        div()
            .key_context("Preview")
            .track_focus(&self.focus_handle)
            // Read as text in the encoding it's in, if it's text after all.
            .on_action(cx.listener(|this, a: &ReopenWithEncoding, _, cx| this.reopen_with(a.encoding, cx)))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(32.))
            .font_family(cx.global::<Fonts>().ui.clone())
            .child(content)
            .into_any_element()
    }
}
