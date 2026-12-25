//! What stands on a page or around a box, the same for Windows and Mac.
use super::talk::{Line, Said};

/// With this much there is no need to look further away from the box
pub const ENOUGH: usize = 2400;
pub const ENOUGH_BELOW: usize = 900;
/// What is found is kept whole up to here, so a long mail is not cut in the middle
pub const LONGEST: usize = 14000;
pub const LONGEST_BELOW: usize = 9000;
/// How much of a page a summary is made from
const PAGE: usize = 6000;

pub enum Page {
    Text(String),
    /// An open chat, without the list of all the others next to it
    Chat(Vec<Said>),
}

/// A long page without its menus and buttons, which are only a word or two. On a short one they can be names.
pub fn main_part(text: &str) -> String {
    let long: Vec<&str> = text.lines().filter(|l| l.split_whitespace().count() > 2).collect();
    let long = long.join("\n");
    let text = if long.len() > 1500 { long } else { text.trim().to_string() };
    let count = text.chars().count();
    if count <= PAGE {
        return text;
    }
    // What a page is about stands at the start, the newest messages of a chat at the end
    let start: String = text.chars().take(PAGE / 2).collect();
    let end: String = text.chars().skip(count - PAGE / 2).collect();
    format!("{start}\n...\n{end}")
}

pub fn plain(lines: &[Line]) -> String {
    lines.iter().map(|l| format!("{}\n", l.text)).collect()
}

/// The newest text is next to the box, so what is too much goes from the far ends.
pub fn join(above: &str, below: &str) -> String {
    let skip = above.chars().count().saturating_sub(LONGEST);
    let above: String = above.chars().skip(skip).collect();
    let below: String = below.chars().take(LONGEST_BELOW).collect();
    let mut text = format!("Above the reply box:\n{}\n", above.trim());
    if above.trim().is_empty() {
        text.clear();
    }
    if !below.trim().is_empty() {
        text.push_str(&format!("\nBelow the reply box:\n{}\n", below.trim()));
    }
    text
}

/// The same for a window that was read in one go, like on a Mac.
#[cfg(any(test, target_os = "macos"))]
mod whole {
    use super::*;
    use crate::apps::node::{Kind, View};
    use crate::magic::talk;
    use std::ops::Range;

    pub fn lines(view: &View, within: Range<usize>, top: i32) -> Vec<Line> {
        let nodes = view.0[within].iter();
        let texts = nodes.filter(|n| matches!(n.kind, Kind::Text | Kind::Heading) && !n.name.trim().is_empty());
        let line = |n: &crate::apps::node::Node| Line {
            text: n.name.trim().to_string(),
            left: n.area.left,
            right: n.area.right,
            over: top - n.area.top,
        };
        texts.map(line).collect()
    }

    /// Starts at the box and goes outwards, so what is closest to it comes first. In a chat it stops where the chat
    /// ends.
    pub fn around(view: &View, at: usize) -> (String, Vec<Said>) {
        let area = view.0[at].area;
        let (mut above, mut below, mut said) = (Vec::new(), Vec::new(), Vec::new());
        let size = |lines: &[Line]| lines.iter().map(|l| l.text.len() + 1).sum::<usize>();
        let mut inner = at;
        while let Some(outer) = (0..inner).rev().find(|i| view.0[*i].depth < view.0[inner].depth) {
            if size(&above) < ENOUGH {
                above = lines(view, outer + 1..at, area.top);
            }
            if size(&below) < ENOUGH_BELOW {
                below = lines(view, view.whole(at).end..view.whole(outer).end, area.top);
            }
            said = talk::messages(&above, (area.left, area.right));
            // Around the page are only the tabs and buttons of the browser
            if !said.is_empty() || view.0[outer].kind == Kind::Page {
                break;
            }
            inner = outer;
        }
        (join(&plain(&above), &plain(&below)), said)
    }
}

#[cfg(any(test, target_os = "macos"))]
pub use whole::around;
#[cfg(target_os = "macos")]
pub use whole::lines;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::node::{Area, Kind, Node, View};

    #[test]
    fn a_box_knows_what_is_around_it() {
        let node = |depth, kind, name: &str, top| Node {
            depth,
            kind,
            name: name.into(),
            area: Area { left: 100, top, right: 600, bottom: top + 20 },
            ..Default::default()
        };
        let view = View(vec![
            node(0, Kind::Other, "tabs", 0),
            node(1, Kind::Text, "Another tab", 0),
            node(1, Kind::Page, "Mail", 40),
            node(2, Kind::Text, "The plumber comes on Tuesday at ten, can you leave the key?", 60),
            node(2, Kind::Other, "", 100),
            node(3, Kind::Box, "Message", 120),
            node(2, Kind::Text, "On Monday Tara wrote", 160),
        ]);
        let (text, said) = around(&view, 5);
        assert!(said.is_empty());
        assert_eq!(
            text,
            "Above the reply box:\nThe plumber comes on Tuesday at ten, can you leave the key?\n\n\
             Below the reply box:\nOn Monday Tara wrote\n"
        );
    }
}
