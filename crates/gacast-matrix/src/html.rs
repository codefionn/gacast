//! The safe HTML subset of `formatted_body` (`org.matrix.custom.html`), turned into core's
//! rich-text model.
//!
//! The spec's subset is read: b/strong, i/em, u, s/del, code, pre, a, blockquote, ul/ol/li,
//! h1-h6, p, br, and span with `data-mx-spoiler`. `mx-reply` is dropped whole. Any other tag
//! falls back to its text, except the ones whose content is never text (script, style). Links
//! keep their target only for http, https and mailto (matrix.to links are https); any other
//! link is its text. An inline image is its alt text. A `matrix.to` link to a user, a room
//! alias or a room id is a pill: its span carries the mention target, and `@room` in a message
//! whose `m.mentions` mentions the room becomes one too ([`mark_everyone`]).

use gacast_core::{MentionTarget, RichBlock, RichBody, RichSpan, RichStyle, TextKind};
use matrix_sdk::ruma::html::{Html, NodeData, NodeRef};

/// The rich body of a message of `kind` with the plain `body`, and `html` when the sender gave
/// a formatted body. Without one, or when the HTML holds no words, the plain body is used.
pub(crate) fn rich_body(kind: TextKind, body: &str, html: Option<&str>) -> RichBody {
    let blocks = html.map(parse).unwrap_or_default();
    if blocks.is_empty() {
        return RichBody::plain(kind, body);
    }
    RichBody {
        kind,
        plain: body.to_owned(),
        blocks,
    }
}

/// The blocks of `html`.
pub(crate) fn parse(html: &str) -> Vec<RichBlock> {
    let doc = Html::parse(html);
    let mut walker = Walker::default();
    let ctx = Ctx::default();
    for child in doc.children() {
        walker.node(&child, &ctx);
    }
    walker.flush(&ctx);
    walker.blocks
}

/// Marks each `@room` in the words of `rich` as a pill of everyone. Words in a link, in a
/// pill already or in code stay as they are; `@roomy` is a different word.
pub(crate) fn mark_everyone(rich: &mut RichBody) {
    for block in &mut rich.blocks {
        let spans = match block {
            RichBlock::Paragraph(spans)
            | RichBlock::Heading { spans, .. }
            | RichBlock::ListItem { spans, .. }
            | RichBlock::Quote(spans) => spans,
            RichBlock::Code(_) => continue,
        };
        let mut out = Vec::with_capacity(spans.len());
        for span in spans.drain(..) {
            if span.link.is_some() || span.mention.is_some() || span.style.code {
                out.push(span);
                continue;
            }
            let mut pills = Vec::new();
            crate::mention::add_everyone(&span.text, &mut pills);
            let mut at = 0;
            for pill in pills {
                if pill.start > at {
                    out.push(RichSpan {
                        text: span.text[at..pill.start].to_owned(),
                        ..span.clone()
                    });
                }
                out.push(RichSpan {
                    text: span.text[pill.start..pill.end].to_owned(),
                    mention: Some(MentionTarget::Everyone),
                    ..span.clone()
                });
                at = pill.end;
            }
            if at == 0 {
                out.push(span);
            } else if at < span.text.len() {
                out.push(RichSpan {
                    text: span.text[at..].to_owned(),
                    ..span
                });
            }
        }
        *spans = out;
    }
}

/// Whether a link target may be opened.
pub(crate) fn safe_link(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme) && lower.len() > scheme.len())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Container {
    Paragraph,
    Quote,
    Heading(u8),
    Item { depth: u8, number: Option<u32> },
}

#[derive(Clone)]
struct Ctx {
    style: RichStyle,
    link: Option<String>,
    mention: Option<MentionTarget>,
    spoiler: Option<u16>,
    container: Container,
    /// How deep the lists around this node go.
    lists: u8,
}

impl Default for Ctx {
    fn default() -> Self {
        Ctx {
            style: RichStyle::default(),
            link: None,
            mention: None,
            spoiler: None,
            container: Container::Paragraph,
            lists: 0,
        }
    }
}

#[derive(Default)]
struct Walker {
    blocks: Vec<RichBlock>,
    spans: Vec<RichSpan>,
    spoilers: u16,
    /// The list item whose marker was given already, so a second block in it has none.
    marked: bool,
}

fn attr(node: &NodeRef, name: &str) -> Option<String> {
    let element = node.as_element()?;
    element
        .attrs
        .borrow()
        .iter()
        .find(|a| a.name.local.as_ref() == name)
        .map(|a| a.value.to_string())
}

/// All the text under `node`, verbatim.
fn text_of(node: &NodeRef, out: &mut String) {
    match node.data() {
        NodeData::Text(text) => out.push_str(&text.borrow()),
        NodeData::Element(e) if e.name.local.as_ref() == "br" => out.push('\n'),
        _ => {
            for child in node.children() {
                text_of(&child, out);
            }
        }
    }
}

impl Walker {
    fn node(&mut self, node: &NodeRef, ctx: &Ctx) {
        match node.data() {
            NodeData::Text(text) => self.text(&text.borrow(), ctx),
            NodeData::Element(element) => {
                let tag = element.name.local.as_ref().to_ascii_lowercase();
                self.element(node, &tag, ctx);
            }
            NodeData::Document | NodeData::Other => {}
        }
    }

    fn children(&mut self, node: &NodeRef, ctx: &Ctx) {
        for child in node.children() {
            self.node(&child, ctx);
        }
    }

    fn element(&mut self, node: &NodeRef, tag: &str, ctx: &Ctx) {
        let mut inner = ctx.clone();
        match tag {
            "mx-reply" | "script" | "style" | "head" | "title" | "template" => {}
            "b" | "strong" => {
                inner.style.bold = true;
                self.children(node, &inner);
            }
            "i" | "em" => {
                inner.style.italic = true;
                self.children(node, &inner);
            }
            "u" => {
                inner.style.underline = true;
                self.children(node, &inner);
            }
            "s" | "del" | "strike" => {
                inner.style.strike = true;
                self.children(node, &inner);
            }
            "code" => {
                inner.style.code = true;
                self.children(node, &inner);
            }
            "a" => {
                inner.link = attr(node, "href")
                    .map(|h| h.trim().to_owned())
                    .filter(|h| safe_link(h));
                inner.mention = inner.link.as_deref().and_then(crate::mention::target_of);
                self.children(node, &inner);
            }
            "span" if attr(node, "data-mx-spoiler").is_some() => {
                if inner.spoiler.is_none() {
                    inner.spoiler = Some(self.spoilers);
                    self.spoilers = self.spoilers.saturating_add(1);
                }
                self.children(node, &inner);
            }
            "img" => {
                if let Some(alt) = attr(node, "alt").filter(|a| !a.trim().is_empty()) {
                    self.text(&alt, ctx);
                }
            }
            "br" => {
                if matches!(ctx.container, Container::Item { .. }) {
                    self.text(" ", ctx);
                } else {
                    self.flush(ctx);
                }
            }
            "p" | "div" => {
                self.flush(ctx);
                self.children(node, ctx);
                self.flush(ctx);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(ctx);
                let level = tag[1..].parse().unwrap_or(1);
                inner.container = Container::Heading(level);
                self.children(node, &inner);
                self.flush(&inner);
            }
            "blockquote" => {
                self.flush(ctx);
                inner.container = Container::Quote;
                self.children(node, &inner);
                self.flush(&inner);
            }
            "pre" => {
                self.flush(ctx);
                let mut code = String::new();
                text_of(node, &mut code);
                let code = code.trim_end_matches('\n').to_owned();
                if !code.trim().is_empty() {
                    self.blocks.push(RichBlock::Code(code));
                }
            }
            "ul" | "ol" => {
                self.flush(ctx);
                let ordered = tag == "ol";
                let mut number = attr(node, "start")
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(1);
                let depth = ctx.lists;
                inner.lists = ctx.lists.saturating_add(1);
                for child in node.children() {
                    let is_item = child
                        .as_element()
                        .is_some_and(|e| e.name.local.as_ref().eq_ignore_ascii_case("li"));
                    if is_item {
                        let mut item = inner.clone();
                        item.container = Container::Item {
                            depth,
                            number: ordered.then_some(number),
                        };
                        number = number.saturating_add(1);
                        self.marked = false;
                        self.children(&child, &item);
                        self.flush(&item);
                    } else {
                        self.node(&child, &inner);
                    }
                }
            }
            // An unknown tag, or `li` outside a list: its words stay.
            _ => self.children(node, ctx),
        }
    }

    fn text(&mut self, text: &str, ctx: &Ctx) {
        // Runs of white space are one space, as in HTML. A block starts with no space.
        let mut collapsed = String::with_capacity(text.len());
        let mut space = self.spans.last().is_none_or(|s| s.text.ends_with(' '));
        for c in text.chars() {
            if c.is_whitespace() {
                if !space {
                    collapsed.push(' ');
                    space = true;
                }
            } else {
                collapsed.push(c);
                space = false;
            }
        }
        if collapsed.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.style == ctx.style
            && last.link == ctx.link
            && last.mention == ctx.mention
            && last.spoiler == ctx.spoiler
        {
            last.text.push_str(&collapsed);
            return;
        }
        self.spans.push(RichSpan {
            text: collapsed,
            style: ctx.style,
            link: ctx.link.clone(),
            spoiler: ctx.spoiler,
            mention: ctx.mention.clone(),
        });
    }

    /// Ends the block the spans so far belong to.
    fn flush(&mut self, ctx: &Ctx) {
        let mut spans = std::mem::take(&mut self.spans);
        if let Some(last) = spans.last_mut() {
            let trimmed = last.text.trim_end().len();
            last.text.truncate(trimmed);
        }
        spans.retain(|s| !s.text.is_empty());
        if spans.is_empty() {
            return;
        }
        self.blocks.push(match ctx.container {
            Container::Paragraph => RichBlock::Paragraph(spans),
            Container::Quote => RichBlock::Quote(spans),
            Container::Heading(level) => RichBlock::Heading {
                level: level.clamp(1, 6),
                spans,
            },
            Container::Item { depth, number } => {
                // A second block of one item goes on without a marker, a level deeper.
                let first = !self.marked;
                self.marked = true;
                if first {
                    RichBlock::ListItem {
                        depth,
                        number,
                        spans,
                    }
                } else {
                    RichBlock::Paragraph(spans)
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{mark_everyone, parse, rich_body, safe_link};
    use gacast_core::{MentionTarget, RichBlock, RichSpan, RichStyle, TextKind, UserId};

    fn style(f: impl FnOnce(&mut RichStyle)) -> RichStyle {
        let mut s = RichStyle::default();
        f(&mut s);
        s
    }

    fn one_paragraph(html: &str) -> Vec<RichSpan> {
        let blocks = parse(html);
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        match blocks.into_iter().next() {
            Some(RichBlock::Paragraph(spans)) => spans,
            other => panic!("not a paragraph: {other:?}"),
        }
    }

    #[test]
    fn each_inline_tag_has_its_style() {
        let cases: [(&str, RichStyle); 9] = [
            ("b", style(|s| s.bold = true)),
            ("strong", style(|s| s.bold = true)),
            ("i", style(|s| s.italic = true)),
            ("em", style(|s| s.italic = true)),
            ("u", style(|s| s.underline = true)),
            ("s", style(|s| s.strike = true)),
            ("del", style(|s| s.strike = true)),
            ("code", style(|s| s.code = true)),
            ("span", RichStyle::default()),
        ];
        for (tag, want) in cases {
            let spans = one_paragraph(&format!("a <{tag}>x</{tag}>"));
            let words: String = spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(words, "a x", "{tag}");
            assert_eq!(spans.last().unwrap().style, want, "{tag}");
        }
    }

    #[test]
    fn nested_styles_compose() {
        let spans = one_paragraph("<b>bold <i>both</i></b>");
        assert_eq!(
            spans,
            vec![
                RichSpan::styled("bold ", style(|s| s.bold = true)),
                RichSpan::styled(
                    "both",
                    style(|s| {
                        s.bold = true;
                        s.italic = true;
                    })
                ),
            ]
        );
    }

    #[test]
    fn block_tags_become_blocks() {
        let blocks = parse(
            "<h2>Title</h2><p>one</p><p>two<br>three</p><blockquote>said</blockquote>\
             <pre><code>let x = 1;\n  y\n</code></pre>",
        );
        assert_eq!(
            blocks,
            vec![
                RichBlock::Heading {
                    level: 2,
                    spans: vec![RichSpan::plain("Title")]
                },
                RichBlock::Paragraph(vec![RichSpan::plain("one")]),
                RichBlock::Paragraph(vec![RichSpan::plain("two")]),
                RichBlock::Paragraph(vec![RichSpan::plain("three")]),
                RichBlock::Quote(vec![RichSpan::plain("said")]),
                RichBlock::Code("let x = 1;\n  y".into()),
            ]
        );
    }

    #[test]
    fn every_heading_level() {
        for level in 1..=6u8 {
            assert_eq!(
                parse(&format!("<h{level}>x</h{level}>")),
                vec![RichBlock::Heading {
                    level,
                    spans: vec![RichSpan::plain("x")]
                }]
            );
        }
    }

    #[test]
    fn lists_number_and_nest() {
        let blocks = parse("<ol start=\"3\"><li>a</li><li>b<ul><li>c</li></ul></li></ol>");
        assert_eq!(
            blocks,
            vec![
                RichBlock::ListItem {
                    depth: 0,
                    number: Some(3),
                    spans: vec![RichSpan::plain("a")]
                },
                RichBlock::ListItem {
                    depth: 0,
                    number: Some(4),
                    spans: vec![RichSpan::plain("b")]
                },
                RichBlock::ListItem {
                    depth: 1,
                    number: None,
                    spans: vec![RichSpan::plain("c")]
                },
            ]
        );
    }

    #[test]
    fn spoilers_are_numbered_and_keep_their_style() {
        let spans = one_paragraph(
            "<span data-mx-spoiler>dies</span> and \
             <span data-mx-spoiler=\"plot\"><b>lives</b></span>",
        );
        assert_eq!(spans[0].spoiler, Some(0));
        assert_eq!(spans[0].text, "dies");
        assert_eq!(spans[1].spoiler, None);
        assert_eq!(spans[2].spoiler, Some(1));
        assert!(spans[2].style.bold);
    }

    #[test]
    fn mx_reply_is_stripped() {
        let spans = one_paragraph(
            "<mx-reply><blockquote><a href=\"https://matrix.to/#/!r\">In reply to</a> \
             old</blockquote></mx-reply>new",
        );
        assert_eq!(spans, vec![RichSpan::plain("new")]);
    }

    #[test]
    fn links_keep_safe_targets_only() {
        let spans = one_paragraph(
            "<a href=\"https://matrix.to/#/@a:x\">a</a> <a href=\"mailto:a@x\">m</a> \
             <a href=\"javascript:alert(1)\">j</a> <a href=\"data:text/html,x\">d</a> \
             <a href=\"HTTP://x\">h</a>",
        );
        let links: Vec<_> = spans
            .iter()
            .filter(|s| s.text.trim().len() == 1)
            .map(|s| (s.text.as_str(), s.link.as_deref()))
            .collect();
        assert_eq!(
            links,
            vec![
                ("a", Some("https://matrix.to/#/@a:x")),
                ("m", Some("mailto:a@x")),
                ("h", Some("HTTP://x")),
            ]
        );
        let words: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(words, "a m j d h");
        assert!(!safe_link("javascript:x"));
        assert!(!safe_link("https://"));
        assert!(!safe_link("mxc://x/y"));
    }

    #[test]
    fn malicious_input_is_only_text() {
        let blocks = parse(
            "<script>alert(1)</script><style>p{}</style><iframe src=\"https://x\">in</iframe>\
             <img src=\"x\" onerror=\"alert(1)\" alt=\"cat\"><b onclick=\"x()\">b</b>\
             <font color=\"red\">f</font><unknown>u</unknown><!-- c --></b></i><p",
        );
        let words: String = blocks.iter().map(RichBlock::words).collect();
        assert_eq!(words, "incatbfu");
        assert!(
            blocks
                .iter()
                .flat_map(RichBlock::spans)
                .all(|s| s.link.is_none())
        );
    }

    #[test]
    fn unclosed_and_deep_nesting_do_not_break() {
        let deep = "<b>".repeat(500) + "x";
        assert_eq!(one_paragraph(&deep)[0].text, "x");
        assert_eq!(one_paragraph("<i>open")[0].text, "open");
    }

    #[test]
    fn no_html_or_empty_html_is_the_plain_body() {
        let plain = rich_body(TextKind::Notice, "hi", None);
        assert_eq!(
            plain.blocks,
            vec![RichBlock::Paragraph(vec![RichSpan::plain("hi")])]
        );
        let empty = rich_body(TextKind::Text, "hi", Some("<mx-reply>x</mx-reply>"));
        assert_eq!(empty.plain, "hi");
        assert_eq!(empty.blocks.len(), 1);
        let rich = rich_body(TextKind::Emote, "*waves*", Some("<em>waves</em>"));
        assert_eq!(rich.kind, TextKind::Emote);
        assert_eq!(rich.plain, "*waves*");
        assert!(matches!(&rich.blocks[0], RichBlock::Paragraph(s) if s[0].style.italic));
    }

    #[test]
    fn hrefs_are_stored_trimmed() {
        let spans = one_paragraph("<a href=\"  https://x.org/a \n\">x</a>");
        assert_eq!(spans[0].link.as_deref(), Some("https://x.org/a"));
    }

    #[test]
    fn matrix_to_links_are_mention_spans() {
        let spans = one_paragraph(
            "hi <a href=\" https://matrix.to/#/@alice:x \">Alice</a>, see \
             <a href=\"https://matrix.to/#/%23rust:x\">#rust:x</a> and \
             <a href=\"https://matrix.to/#/!r:x?via=x\">that</a> \
             <a href=\"https://example.org\">site</a>",
        );
        let pills: Vec<_> = spans
            .iter()
            .map(|s| (s.text.as_str(), s.mention.clone()))
            .filter(|(_, m)| m.is_some())
            .collect();
        assert_eq!(
            pills,
            vec![
                (
                    "Alice",
                    Some(MentionTarget::User(UserId::new("@alice:x").unwrap()))
                ),
                ("#rust:x", Some(MentionTarget::Room("#rust:x".into()))),
                ("that", Some(MentionTarget::Room("!r:x".into()))),
            ]
        );
        // The pill keeps its link, so a click can still open it.
        assert_eq!(
            spans[1].link.as_deref(),
            Some("https://matrix.to/#/@alice:x")
        );
    }

    #[test]
    fn at_room_is_a_pill_only_when_marked() {
        let mut rich = rich_body(
            TextKind::Text,
            "@room look, <b>@room</b> @roomy",
            Some("@room look, <b>@room</b> @roomy <code>@room</code>"),
        );
        assert!(rich.mention_targets().next().is_none());
        mark_everyone(&mut rich);
        let RichBlock::Paragraph(spans) = &rich.blocks[0] else {
            panic!("paragraph")
        };
        let pills: Vec<_> = spans
            .iter()
            .filter(|s| s.mention == Some(MentionTarget::Everyone))
            .map(|s| (s.text.as_str(), s.style.bold))
            .collect();
        assert_eq!(pills, [("@room", false), ("@room", true)]);
        assert_eq!(rich.words(), "@room look, @room @roomy @room");
    }
}
