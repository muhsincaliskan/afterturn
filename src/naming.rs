//! File names for new records, readable in a file list or an editor's graph.
//!
//! The name only has to be unique and stay the same: references and IDs use it,
//! so a record keeps its name when its title changes.

const MAX_WORDS: usize = 60;

/// A new record's file name without `.md`: its title in plain letters and a random end.
pub fn record_name(title: &str) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    match slug(title) {
        words if words.is_empty() => id,
        words => format!("{words}-{}", &id[..8]),
    }
}

/// Lowercase ASCII words joined by hyphens. Empty when the text has none.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for word in plain(text)
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        let room = MAX_WORDS.saturating_sub(out.len() + usize::from(!out.is_empty()));
        if word.len() > room {
            if out.is_empty() {
                out.push_str(&word[..room]);
            }
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(word);
    }
    out
}

/// Accented Latin letters without their marks. Git and file systems disagree
/// on how to store those, so names avoid them.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' | 'ć' | 'č' => out.push('c'),
            'ď' | 'đ' => out.push('d'),
            'è'..='ë' | 'ē' | 'ę' | 'ě' => out.push('e'),
            'ğ' => out.push('g'),
            'ì'..='ï' | 'ī' | 'ı' => out.push('i'),
            'ł' => out.push('l'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
            'œ' => out.push_str("oe"),
            'ř' => out.push('r'),
            'ś' | 'ş' | 'š' | 'ș' => out.push('s'),
            'ß' => out.push_str("ss"),
            'ţ' | 'ť' | 'ț' => out.push('t'),
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            // Marks that stand apart from their letter, as in a decomposed "ö".
            '\u{300}'..='\u{36f}' => {}
            // An apostrophe does not split a word.
            '\'' | '’' => {}
            other => out.push(other),
        }
    }
    out
}

/// A Markdown link from one record folder to a record in another.
pub fn link_between(path: &str, title: &str) -> String {
    let title: Vec<_> = title.split_whitespace().collect();
    let mut text = String::new();
    for c in title.join(" ").chars() {
        if matches!(c, '\\' | '[' | ']') {
            text.push('\\');
        }
        text.push(c);
    }
    let path = path
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29");
    format!("[{text}](../{path})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_like_the_title_and_never_collide() {
        assert_eq!(
            slug("Ödeme İsteğini Iğdır'da yeniden dene!"),
            "odeme-istegini-igdirda-yeniden-dene"
        );
        assert_eq!(slug("../a/b: c?"), "a-b-c");
        assert_eq!(slug("o\u{308}deme"), "odeme");
        assert_eq!(slug("記憶"), "");
        assert_eq!(slug(&"x".repeat(200)).len(), MAX_WORDS);
        let long = slug(&"word ".repeat(50));
        assert!(long.len() <= MAX_WORDS && long.ends_with("word"), "{long}");
        assert_ne!(record_name("Same"), record_name("Same"));
        assert_eq!(record_name("記憶").len(), 32);
    }

    #[test]
    fn links_survive_spaces_and_brackets() {
        assert_eq!(
            link_between("notes/My note (2).md", "A [b]\nc"),
            r"[A \[b\] c](../notes/My%20note%20%282%29.md)"
        );
    }
}
