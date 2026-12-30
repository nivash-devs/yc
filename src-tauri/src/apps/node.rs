//! What a window shows, as a plain list. Windows and macOS both describe their windows like this, so the code that
//! reads the apps is the same on both.
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    Page,
    Banner,
    Grid,
    Row,
    Item,
    Button,
    Link,
    Text,
    Picture,
    Box,
    Heading,
    /// A tab, a menu entry or something to tick
    Choice,
    #[default]
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn middle(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub depth: usize,
    pub kind: Kind,
    pub name: String,
    /// The id and the classes the app itself uses, if it is made like a web page
    pub id: String,
    pub class: String,
    pub area: Area,
    /// Scrolled out of sight. Its place can be wrong then.
    pub is_hidden: bool,
}

impl Node {
    pub fn has_class(&self, class: &str) -> bool {
        self.class.split_whitespace().any(|c| c == class)
    }

    fn is_emoji(&self) -> bool {
        self.kind == Kind::Picture
            && (self.class.contains("emoji") || !self.name.is_empty() && !self.name.chars().any(char::is_alphanumeric))
            && self.name.chars().count() < 12
    }
}

/// The parts of a window from top to bottom, each one before what is in it.
#[derive(Clone, Debug, Default)]
pub struct View(pub Vec<Node>);

impl View {
    /// A part with everything in it.
    pub fn whole(&self, at: usize) -> Range<usize> {
        let depth = self.0[at].depth;
        let end = self.0[at + 1..].iter().position(|n| n.depth <= depth).map_or(self.0.len(), |n| at + 1 + n);
        at..end
    }

    /// What a part stands in.
    pub fn parent(&self, at: usize) -> Option<usize> {
        let depth = self.0[at].depth;
        self.0[..at].iter().rposition(|n| n.depth < depth)
    }

    pub fn find(&self, within: Range<usize>, is_it: impl Fn(&Node) -> bool) -> Option<usize> {
        within.into_iter().find(|i| is_it(&self.0[*i]))
    }

    /// The outermost parts that fit.
    pub fn all(&self, within: Range<usize>, is_it: impl Fn(&Node) -> bool) -> Vec<usize> {
        let mut found = Vec::new();
        let mut i = within.start;
        while i < within.end {
            if is_it(&self.0[i]) {
                found.push(i);
                i = self.whole(i).end;
            } else {
                i += 1;
            }
        }
        found
    }

    /// The parts that fit and hold no other one that fits, so a chat and not the section it is in.
    pub fn innermost(&self, within: Range<usize>, is_it: impl Fn(&Node) -> bool) -> Vec<usize> {
        let found: Vec<usize> = within.filter(|i| is_it(&self.0[*i])).collect();
        let holds = |at: usize, next: Option<&usize>| next.is_some_and(|n| self.whole(at).contains(n));
        found.iter().enumerate().filter(|(k, at)| !holds(**at, found.get(k + 1))).map(|(_, at)| *at).collect()
    }

    /// The parts that stand for text a person reads, emojis too.
    pub fn letters(&self, within: Range<usize>) -> Vec<usize> {
        within
            .filter(|i| {
                let node = &self.0[*i];
                let is_text = matches!(node.kind, Kind::Text | Kind::Heading) && !node.name.trim().is_empty();
                let is_last = |i: usize| {
                    let inside = self.whole(i);
                    !self.0[inside.start + 1..inside.end]
                        .iter()
                        .any(|n| matches!(n.kind, Kind::Text | Kind::Heading) && !n.name.trim().is_empty())
                };
                is_text && is_last(*i) || node.is_emoji()
            })
            .collect()
    }

    pub fn text(&self, within: Range<usize>) -> String {
        self.join(&self.letters(within))
    }

    /// The text of a part, or its name if there is none. Some buttons only have a name.
    pub fn named(&self, at: usize) -> String {
        let text = self.text(self.whole(at));
        if text.is_empty() { self.0[at].name.trim().to_string() } else { text }
    }

    /// Pieces of text the way they stand on the screen, side by side or under each other.
    pub fn join(&self, pieces: &[usize]) -> String {
        let mut text = String::new();
        let mut before: Option<&Node> = None;
        for node in pieces.iter().map(|i| &self.0[*i]) {
            if let Some(before) = before {
                let under = node.area.top >= before.area.bottom && node.area.left <= before.area.left;
                if under && !text.ends_with('\n') {
                    text.push('\n');
                } else if !text.ends_with(char::is_whitespace)
                    && !node.name.starts_with(|c: char| c.is_whitespace() || ",.!?:;)".contains(c))
                    && node.area.left > before.area.right + 2
                {
                    text.push(' ');
                }
            }
            text.push_str(&node.name);
            before = Some(node);
        }
        let lines = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "));
        lines.filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// The box a message is typed into, which is the last one.
    pub fn last_box(&self) -> Option<usize> {
        self.0.iter().rposition(|n| n.kind == Kind::Box && !n.area.is_empty())
    }

    pub fn page(&self) -> Area {
        let page = self.0.iter().find(|n| n.kind == Kind::Page).or(self.0.first());
        page.map(|n| n.area).unwrap_or_default()
    }
}

/// Only letters and digits, so the same title is found in two places that show it a little differently.
pub fn bare(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Whether two places show the same title. One made of emojis only has no letters to go by.
pub fn is_same_title(a: &str, b: &str) -> bool {
    let (x, y) = (bare(a), bare(b));
    let signs = |t: &str| t.chars().filter(|c| !c.is_whitespace() && *c != '\u{fe0f}').collect::<String>();
    if x.is_empty() && y.is_empty() { !signs(a).is_empty() && signs(a) == signs(b) } else { x == y }
}

#[cfg(test)]
pub mod made_up {
    use super::*;

    /// Builds a view from lines like `row#id.class 10,20 300x40 "text"`, indented by two spaces for each level.
    pub fn view(text: &str) -> View {
        let nodes = text.lines().filter(|l| !l.trim().is_empty()).map(|line| {
            let depth = (line.len() - line.trim_start().len()) / 2;
            let (head, name) = line.trim().split_once(" \"").unwrap_or((line.trim(), ""));
            let mut parts = head.split(' ');
            let what = parts.next().unwrap();
            let (what, class) = what.split_once('.').unwrap_or((what, ""));
            let (kind, id) = what.split_once('#').unwrap_or((what, ""));
            let kind = match kind {
                "page" => Kind::Page,
                "banner" => Kind::Banner,
                "grid" => Kind::Grid,
                "row" => Kind::Row,
                "item" => Kind::Item,
                "button" => Kind::Button,
                "link" => Kind::Link,
                "text" => Kind::Text,
                "img" => Kind::Picture,
                "box" => Kind::Box,
                "heading" => Kind::Heading,
                "choice" => Kind::Choice,
                _ => Kind::Other,
            };
            let numbers = |part: Option<&str>, by: char| -> (i32, i32) {
                let (a, b) = part.unwrap_or("0,0").split_once(by).unwrap_or(("0", "0"));
                (a.parse().unwrap(), b.parse().unwrap())
            };
            let (left, top) = numbers(parts.next(), ',');
            let (width, height) = numbers(parts.next(), 'x');
            Node {
                depth,
                kind,
                name: name.trim_end_matches('"').into(),
                // A dot starts a class, so one in an id is written differently
                id: id.replace('~', "."),
                class: class.replace('.', " "),
                area: Area { left, top, right: left + width, bottom: top + height },
                is_hidden: false,
            }
        });
        View(nodes.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_put_together_the_way_it_stands() {
        let view = made_up::view(
            "page 0,0 500x500
  group 0,0 100x50
    text 0,0 40x20 \"See you\"
    text 45,0 10x20 \"at\"
    img.emoji 60,0 20x20 \"\u{1f389}\"
    text 0,20 40x20 \"Bring \"
    link 40,20 40x20 \"the bag\"
      text 40,20 40x20 \"the bag\"
  text 0,60 40x20 \"other\"",
        );
        assert_eq!(view.text(view.whole(1)), "See you at \u{1f389}\nBring the bag");
        assert_eq!(view.whole(1), 1..8);
        assert_eq!((view.parent(7), view.parent(8), view.parent(0)), (Some(6), Some(0), None));
        assert_eq!(view.all(0..view.0.len(), |n| n.kind == Kind::Text).len(), 5);
    }
}
