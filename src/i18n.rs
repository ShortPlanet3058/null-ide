//! Null's interface in another language, from a language pack (an extension bringing
//! `"translations"`). Text is looked up by its English wording, as written in the code:
//! what a pack doesn't translate stays in English, so a pack can cover the interface a
//! piece at a time. Text made of parts (`Installed {id}.`) is looked up as its template,
//! the parts put in after ([`t_with`]).

use gpui::SharedString;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

type Table = HashMap<String, SharedString>;

/// The language in use: its words, by their English ones (none: English).
static TABLE: RwLock<Option<Arc<Table>>> = RwLock::new(None);

fn table() -> Option<Arc<Table>> {
    TABLE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// `text` in the interface's language (as it is, when not translated).
pub fn t(text: impl Into<SharedString>) -> SharedString {
    let text = text.into();
    match table() {
        Some(table) => table.get(text.as_ref()).cloned().unwrap_or(text),
        None => text,
    }
}

/// `shown` (English) looked up by `key` instead: for a word that's said differently in
/// another sense ("Tabs" for indenting, not the tabs at the top).
pub fn t_as(shown: &str, key: &str) -> SharedString {
    match table().and_then(|table| table.get(key).cloned()) {
        Some(said) => said,
        None => shown.to_string().into(),
    }
}

/// `template` translated, then each `{name}` in it replaced by its part. A part that's a
/// sentence the language has (an error said deeper down: "Not on a branch.") is put in
/// translated too; a name (one word: a file, a branch) never is.
pub fn t_with(template: &str, parts: &[(&str, &str)]) -> String {
    let table = table();
    let template = t(template.to_string());
    // One pass over the template: a part holding `{x}` itself is left as it is.
    let mut text = String::with_capacity(template.len());
    let mut rest = template.as_ref();
    while let Some(open) = rest.find('{') {
        text.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after
            .find('}')
            .and_then(|close| parts.iter().find(|(name, _)| *name == &after[..close]).map(|(_, part)| (close, part)))
        {
            Some((close, part)) => {
                match table.as_ref().and_then(|table| table.get(*part)).filter(|_| part.contains(' ')) {
                    Some(said) => text.push_str(said),
                    None => text.push_str(part),
                }
                rest = &after[close + 1..];
            }
            None => {
                text.push('{');
                rest = after;
            }
        }
    }
    text.push_str(rest);
    text
}

/// Whether text is shown in a language other than English.
pub fn translated() -> bool {
    table().is_some()
}

/// The words of a pack's file: English → translation. Entries left empty aren't used
/// (still to translate); what isn't text is said.
pub fn read(text: &str) -> Result<(Table, Vec<String>), String> {
    let value: serde_json::Value =
        serde_json::from_str(&crate::snippets::without_comments(text)).map_err(|e| format!("it can't be read: {e}"))?;
    let serde_json::Value::Object(entries) = value else {
        return Err("it isn't a list of \"English\": \"translation\" pairs".into());
    };
    let mut table = Table::new();
    let mut problems = Vec::new();
    for (english, translation) in entries {
        match translation {
            serde_json::Value::String(s) if s.is_empty() => {}
            serde_json::Value::String(s) => {
                table.insert(english, s.into());
            }
            _ => problems.push(format!("\"{english}\" isn't given as text")),
        }
    }
    Ok((table, problems))
}

/// Shows the interface in `language` (a pack's code, `fr`), or English: `None`, or a
/// language no pack in use brings.
pub fn use_language(language: Option<&str>) {
    let found = language.and_then(|code| {
        crate::extensions::translations().into_iter().find(|(c, _, _)| c == code).map(|(_, _, file)| file)
    });
    let table = found
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| read(&text).ok())
        .map(|(table, _)| Arc::new(table));
    *TABLE.write().unwrap_or_else(|e| e.into_inner()) = table;
}

/// Uses `table` as the language (tests).
#[cfg(test)]
pub fn use_table_for_test(table: Option<Vec<(&str, &str)>>) {
    let table = table.map(|pairs| {
        Arc::new(pairs.into_iter().map(|(a, b)| (a.to_string(), SharedString::from(b.to_string()))).collect())
    });
    *TABLE.write().unwrap_or_else(|e| e.into_inner()) = table;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_s_words_are_read() {
        let (table, problems) = read(
            r#"{ "Open": "Ouvrir", // a note
                      "Close": "", "Count": 3 }"#,
        )
        .unwrap();
        assert_eq!(table.get("Open").map(|s| s.as_ref()), Some("Ouvrir"));
        // Left empty: still to translate, so English.
        assert!(!table.contains_key("Close"));
        assert_eq!(problems, ["\"Count\" isn't given as text"]);
        assert!(read("[1, 2]").is_err());
    }

    #[test]
    fn templates_get_their_parts_after() {
        // (The table is the process's, shared with tests drawing views: words no view has.)
        use_table_for_test(Some(vec![("Got {n} zorbs.", "{n} zorbs reçus."), ("Zorb", "Zorbe")]));
        assert_eq!(t("Zorb").as_ref(), "Zorbe");
        assert_eq!(t("Not there").as_ref(), "Not there");
        assert_eq!(t_as("Zorb", "Zorb (a sense of it)").as_ref(), "Zorb");
        assert_eq!(t_with("Got {n} zorbs.", &[("n", "3")]), "3 zorbs reçus.");
        // A part with braces in it stays as it is; braces naming nothing too.
        assert_eq!(t_with("Saved {0} as {1}", &[("0", "{1}.txt"), ("1", "UTF-8")]), "Saved {1}.txt as UTF-8");
        assert_eq!(t_with("Set {x} {0}", &[("0", "a")]), "Set {x} a");
        // A sentence said deeper down, translated in its place; a name, never.
        use_table_for_test(Some(vec![
            ("Got {n} zorbs.", "{n} zorbs reçus."),
            ("Zorb", "Zorbe"),
            ("Zorbs ran out.", "Plus de zorbs."),
        ]));
        assert_eq!(t_with("Got {n} zorbs.", &[("n", "Zorbs ran out.")]), "Plus de zorbs. zorbs reçus.");
        assert_eq!(t_with("Got {n} zorbs.", &[("n", "Zorb")]), "Zorb zorbs reçus.");
        use_table_for_test(None);
        assert_eq!(t("Zorb").as_ref(), "Zorb");
    }
}
