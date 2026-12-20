//! File names from the Windows Search index. The query text and what to show while waiting are pure;
//! `index` talks to the index.

mod index;

pub use index::Index;

/// The index is asked from this many characters on.
const SHORTEST: usize = 3;
const WORDS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    pub path: String,
    pub folder: bool,
}

impl FileHit {
    pub fn name(&self) -> String {
        self.path.rsplit('\\').find(|s| !s.is_empty()).unwrap_or(&self.path).to_string()
    }
    /// The folder it is in.
    pub fn folder_path(&self) -> &str {
        match self.path.trim_end_matches('\\').rsplit_once('\\') {
            // "C:" alone would mean the current directory on C.
            Some((folder, _)) if folder.ends_with(':') => &self.path[..folder.len() + 1],
            Some((folder, _)) => folder,
            None => &self.path,
        }
    }
}

/// Whether `text`, a plain search, is worth asking the index about.
pub fn wanted(text: &str) -> bool {
    let text = text.trim();
    text.chars().count() >= SHORTEST
        && crate::calc::evaluate(text).is_none()
        && !text.to_lowercase().starts_with("http")
}

/// Every word of `text` must be in the file name. Quotes and `LIKE` wildcards are taken literally.
pub fn sql(text: &str) -> Option<String> {
    let words: Vec<String> = text.split_whitespace().take(WORDS).map(escape).collect();
    if words.is_empty() {
        return None;
    }
    let names: Vec<String> = words.iter().map(|w| format!("System.FileName LIKE '%{w}%'")).collect();
    Some(format!(
        "SELECT TOP 20 System.ItemUrl, System.ItemType FROM SystemIndex WHERE SCOPE='file:' \
         AND {} AND System.ItemType <> '.lnk' ORDER BY System.DateModified DESC",
        names.join(" AND ")
    ))
}

fn escape(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.chars().filter(|c| !c.is_control()) {
        match c {
            '\'' => out.push_str("''"),
            '%' | '_' | '[' => out.extend(['[', c, ']']),
            _ => out.push(c),
        }
    }
    out
}

/// `file:C:/a/b` as the index writes it, back to a path.
fn path_of(url: &str) -> Option<String> {
    let path = url.strip_prefix("file:")?.replace('/', r"\");
    (!path.is_empty()).then_some(path)
}

fn matches(file: &FileHit, text: &str) -> bool {
    let name = file.name().to_lowercase();
    text.split_whitespace().all(|word| name.contains(&word.to_lowercase()))
}

/// Names that start with the query first; the index's order, newest first, otherwise.
pub fn order(hits: &mut [FileHit], text: &str) {
    let text = text.trim().to_lowercase();
    hits.sort_by_key(|f| !f.name().to_lowercase().starts_with(&text));
}

/// The last answer, and what it can say about a newer query.
#[derive(Default)]
pub struct Found {
    query: Option<String>,
    hits: Vec<FileHit>,
}

impl Found {
    pub fn answer(&mut self, query: &str, hits: Vec<FileHit>) {
        self.query = Some(query.into());
        self.hits = hits;
    }

    /// What to show for `text` now, and whether that is nothing only because the answer is not in yet.
    pub fn view(&self, text: &str) -> (Vec<FileHit>, bool) {
        if !wanted(text) {
            return (Vec::new(), false);
        }
        let Some(query) = &self.query else { return (Vec::new(), true) };
        if query == text {
            return (self.hits.clone(), false);
        }
        // Until the answer is in, the old rows that still fit stay, so the panel does not jump.
        let kept: Vec<FileHit> = self.hits.iter().filter(|f| matches(f, text)).cloned().collect();
        // Nothing for a shorter query means nothing for a longer one.
        let still_nothing = self.hits.is_empty() && text.starts_with(query.as_str());
        let waiting = kept.is_empty() && !still_nothing;
        (kept, waiting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileHit {
        FileHit { path: path.into(), folder: false }
    }

    #[test]
    fn quotes_and_wildcards_are_literal() {
        let clause = |q: &str| sql(q).unwrap();
        assert!(clause("a' OR '1'='1").contains(
            "System.FileName LIKE '%a''%' AND System.FileName LIKE '%OR%' AND System.FileName LIKE '%''1''=''1%'"
        ));
        assert!(clause("100%_").contains("LIKE '%100[%][_]%'"));
        assert!(clause("[a]").contains("LIKE '%[[]a]%'"));
        // Whatever is typed, quotes stay balanced, so the text cannot leave its string.
        for nasty in ["'", "''", "x'; DROP --", "%' ) OR 1=1 --", "\\'"] {
            assert_eq!(clause(nasty).matches('\'').count() % 2, 0, "{nasty}");
        }
        assert_eq!(sql("   "), None);
    }

    #[test]
    fn three_characters_and_not_a_sum() {
        assert!(wanted("abc") && wanted("猫と犬") && wanted("notes.txt"));
        for text in ["ab", "  ab ", "1+1", "sqrt(4)", "https://x.com"] {
            assert!(!wanted(text), "{text}");
        }
    }

    #[test]
    fn names_and_folders() {
        assert_eq!(path_of("file:C:/a b/c#d.txt").as_deref(), Some(r"C:\a b\c#d.txt"));
        assert_eq!(path_of("mapi://x"), None);
        let f = file(r"C:\a\b.txt");
        assert_eq!((f.name().as_str(), f.folder_path()), ("b.txt", r"C:\a"));
        assert_eq!(file(r"C:\b").folder_path(), r"C:\");
    }

    #[test]
    fn names_starting_with_the_query_lead() {
        let mut hits = vec![file(r"C:\my report"), file(r"C:\report 1"), file(r"C:\old report"), file(r"C:\Report 2")];
        order(&mut hits, "rep");
        assert_eq!(
            hits.iter().map(FileHit::name).collect::<Vec<_>>(),
            ["report 1", "Report 2", "my report", "old report"]
        );
    }

    #[test]
    fn what_shows_while_the_answer_is_coming() {
        let mut found = Found::default();
        assert_eq!(found.view("re"), (vec![], false), "too short to ask");
        assert_eq!(found.view("rep"), (vec![], true));
        found.answer("rep", vec![file(r"C:\report.txt"), file(r"C:\repair.txt")]);
        assert_eq!(found.view("rep").0.len(), 2);
        assert_eq!(found.view("repo"), (vec![file(r"C:\report.txt")], false), "kept while it fits");
        assert_eq!(found.view("repx"), (vec![], true));
        found.answer("zzz", vec![]);
        assert_eq!(found.view("zzzz"), (vec![], false), "a longer query cannot find more");
        assert_eq!(found.view("abc"), (vec![], true));
    }
}
