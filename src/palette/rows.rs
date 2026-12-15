//! What each kind of palette lists for what's typed: commands and quick settings, places, branches, tasks, projects, symbols, everything Null can do.

use super::*;

impl Palette {
    /// Everything Null can do: in groups with nothing typed, the best matches when typing.
    pub(super) fn feature_rows(&mut self, query: &str) {
        let features = crate::features::ALL;
        if query.is_empty() {
            let mut last = "";
            for (i, f) in features.iter().enumerate() {
                let heading = (f.group != last).then(|| crate::i18n::t(f.group));
                last = f.group;
                self.push_under(Item::Feature(i), heading, false);
            }
            return;
        }
        let mut found: Vec<(i32, usize, Vec<usize>)> = features
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                // (In the interface's language; its English name finds it too.)
                if let Some((score, highlights)) = fuzzy::score(&crate::i18n::t(f.label), query) {
                    return Some((score + 10, i, highlights));
                }
                if let Some((score, _)) = fuzzy::score(f.label, query) {
                    return Some((score + 5, i, Vec::new()));
                }
                // Its words or its group find it too ("browser", "git").
                let words = format!("{} {} {} {}", f.group, f.hint, crate::i18n::t(f.group), crate::i18n::t(f.hint));
                fuzzy::score(&words, query).map(|(score, _)| (score - 10, i, Vec::new()))
            })
            .collect();
        found.sort_by_key(|(score, ..)| std::cmp::Reverse(*score));
        for (_, i, highlights) in found.into_iter().take(MAX_RESULTS) {
            self.push(Item::Feature(i), highlights, true);
        }
    }

    /// Places matching what's typed, by their text or their file.
    pub(super) fn location_rows(&mut self, query: &str) {
        if matches!(self.locations.first(), Some(l) if matches!(l.kind, LocationKind::Symbol(_))) {
            return self.symbol_rows(query);
        }
        // A task's changed files, then what to do with all of them.
        if matches!(self.locations.first(), Some(l) if matches!(l.kind, LocationKind::FileChange(..))) {
            for i in 0..self.locations.len() {
                if query.is_empty() || fuzzy::score(&self.locations[i].text, query).is_some() {
                    let highlights = fuzzy::score(&self.locations[i].text, query).map(|(_, h)| h).unwrap_or_default();
                    self.push(Item::Location(i), highlights, false);
                }
            }
            for i in 0..self.commands.len() {
                if query.is_empty() || fuzzy::score(&self.commands[i].label, query).is_some() {
                    self.push(Item::Command(i), Vec::new(), false);
                }
            }
            return;
        }
        // The first few hundred (typing narrows them): each row is laid out on every frame.
        const SHOWN_PLACES: usize = 500;
        for i in 0..self.locations.len() {
            if self.rows.len() >= SHOWN_PLACES {
                break;
            }
            if query.is_empty() {
                self.push(Item::Location(i), Vec::new(), false);
                continue;
            }
            let location = &self.locations[i];
            let file = self.roots.display(&location.path);
            if fuzzy::score(&format!("{} {file}", location.text), query).is_some() {
                let highlights = fuzzy::score(&location.text, query).map(|(_, h)| h).unwrap_or_default();
                self.push(Item::Location(i), highlights, false);
            }
        }
    }

    /// Branches matching what's typed, most recent first; then, unless one has that exact
    /// name, starting a new one with it.
    pub(super) fn branch_rows(&mut self, query: &str) {
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .branches
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                // Before typing, the current branch leads, to say where you are.
                if query.is_empty() {
                    return Some((b.current as i32, i, Vec::new()));
                }
                fuzzy::score(&b.name, query).map(|(score, h)| (score, i, h))
            })
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found {
            self.push(Item::Branch(i), highlights, false);
        }
        let name = crate::git::branch_name(query);
        // Not when a branch has that name already, here or on a remote (switching makes it here).
        let taken = |b: &crate::git::Branch| {
            let short = if b.remote { b.name.split_once('/').map_or(b.name.as_str(), |(_, s)| s) } else { &b.name };
            short == name
        };
        if !name.is_empty() && !self.branches.iter().any(taken) {
            self.push(Item::NewBranch, Vec::new(), false);
        }
    }

    /// Tasks matching what's typed (in order before typing: the last run first); then,
    /// unless a task is exactly that, running what's typed.
    pub(super) fn task_rows(&mut self, query: &str) {
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .tasks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                if query.is_empty() {
                    return Some((0, i, Vec::new()));
                }
                fuzzy::score(&t.label, query).map(|(score, h)| (score, i, h))
            })
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found {
            self.push(Item::RunTask(i), highlights, false);
        }
        if !query.is_empty() && !self.tasks.iter().any(|t| t.command == query) {
            self.push(Item::RunTyped, Vec::new(), false);
        }
    }

    /// Recent projects matching what's typed, by name or path; the most recent first.
    pub(super) fn project_rows(&mut self, query: &str) {
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .projects
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                if query.is_empty() {
                    return Some((0, i, Vec::new()));
                }
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                // A match in the name counts more than one across the path.
                fuzzy::score(&name, query)
                    .map(|(s, h)| (s + 10, i, h))
                    .or_else(|| fuzzy::score(&p.display().to_string(), query).map(|(s, _)| (s, i, Vec::new())))
            })
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found {
            self.push(Item::Project(i), highlights, false);
        }
    }

    /// Symbols by name: in file order before typing, best match first after.
    fn symbol_rows(&mut self, query: &str) {
        const SHOWN: usize = 300;
        if query.is_empty() {
            // A whole project's worth is too many to scroll: it starts with what's typed.
            if self.in_file {
                for i in 0..self.locations.len().min(SHOWN) {
                    self.push(Item::Location(i), Vec::new(), false);
                }
            }
            return;
        }
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .locations
            .iter()
            .enumerate()
            .filter_map(|(i, l)| fuzzy::score(&l.text, query).map(|(score, h)| (score, i, h)))
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found.into_iter().take(SHOWN) {
            self.push(Item::Location(i), highlights, false);
        }
    }

    pub(super) fn quick_rows(&mut self, query: &str) {
        let ai_ready = self.ai_ready;
        let listed = move |q: &Quick| *q != Quick::Ai || ai_ready;
        if query.is_empty() {
            for quick in Quick::ALL.into_iter().filter(listed).filter(|q| *q != Quick::AllSettings) {
                self.push(Item::Quick(quick), Vec::new(), false);
            }
            // What can be done with the open file, under its name.
            if let Some((name, actions)) = self.for_this_file.clone() {
                let mut heading =
                    Some(SharedString::from(crate::i18n::t_with("For {name}", &[("name", &name.to_string())])));
                for action in actions.iter().take(4) {
                    if let Some(i) = self.commands.iter().position(|c| c.action.name() == *action) {
                        self.push_under(Item::Command(i), heading.take(), false);
                    }
                }
            }
            // And the way into everything else.
            if let Some(i) = self.commands.iter().position(|c| c.action.name() == "workspace::ShowFeatures") {
                self.push_under(Item::Command(i), None, true);
            }
            self.push(Item::Quick(Quick::AllSettings), Vec::new(), false);
            return;
        }
        let typed = query.trim().to_lowercase();
        // What's typed names a category ("git"): its commands before others whose name has
        // the letters only strewn across it ("Go to Last Edit"), which then go below them.
        let names_a_category = typed.len() >= 3
            && !typed.contains(char::is_whitespace)
            && Category::ALL.iter().any(|k| k.label().to_lowercase().starts_with(&typed));
        let below = |highlights: &[usize]| {
            let strewn = highlights.windows(2).any(|w| w[1] != w[0] + 1);
            if names_a_category && strewn { 30 } else { 0 }
        };
        // Quick settings and commands in one list, best match first.
        let mut found: Vec<(i32, Item, Vec<usize>)> = Quick::ALL
            .into_iter()
            .filter(listed)
            .filter_map(|q| {
                // (In the interface's language; its English name finds it too.)
                fuzzy::score(&crate::i18n::t(q.label()), query)
                    .map(|(s, h)| (s + 8 - below(&h), Item::Quick(q), h))
                    .or_else(|| fuzzy::score(q.label(), query).map(|(s, _)| (s + 4, Item::Quick(q), Vec::new())))
            })
            .collect();
        for (i, c) in self.commands.iter().enumerate() {
            // A command a quick setting stands in for: its own name finds that setting
            // ("toggle sidebar" finds Sidebar), shown once.
            // (One that picks a value, typed by that value's name — "paper" — is listed as
            // itself: Enter on the row would only step to the next theme.)
            let names_its_value = picks_a_value(c.action.name())
                && Quick::ALL
                    .iter()
                    .all(|q| quick_for(c.action.name()) != Some(*q) || fuzzy::score(q.label(), query).is_none());
            if let Some(quick) = quick_for(c.action.name()).filter(listed).filter(|_| !names_its_value) {
                let also = || also_called(c.action.name()).and_then(|words| fuzzy::score(words, query));
                if let Some((score, _)) = fuzzy::score(&c.label, query).or_else(also) {
                    match found.iter_mut().find(|(_, item, _)| *item == Item::Quick(quick)) {
                        Some(entry) => entry.0 = entry.0.max(score + 8),
                        None => found.push((score + 8, Item::Quick(quick), Vec::new())),
                    }
                }
                continue;
            }
            let recent = self.recent_commands.iter().position(|&n| n == c.action.name());
            // (One "Language: …" a language: below the rest, or "go" and "r" find only them.)
            let lower = if c.label.starts_with("Language: ") { 25 } else { 0 };
            let boost = recent.map_or(0, |r| 12 - r.min(12) as i32) - lower;
            if let Some((score, highlights)) = fuzzy::score(&c.label, query) {
                found.push((score + boost + 5 - below(&highlights), Item::Command(i), highlights));
                continue;
            }
            // In another language, its English name finds it too (without marks on the words shown).
            if let Some((score, _)) = c.english.as_ref().and_then(|e| fuzzy::score(e, query)) {
                found.push((score + boost, Item::Command(i), Vec::new()));
                continue;
            }
            // The category counts too, so "lines dup" finds "Duplicate Line", and "lines"
            // lists them all (with a space between, or the category's name alone: one word's
            // letters strewn across both would find most anything).
            let prefix = format!("{} ", c.category.label());
            let names_category = typed.len() >= 3 && c.category.label().to_lowercase().starts_with(&typed);
            if (typed.contains(char::is_whitespace) || names_category)
                && let Some((score, highlights)) = fuzzy::score(&format!("{prefix}{}", c.label), query)
            {
                // (Below what its own name finds: "file" lists Go to File before the rest of
                // the File commands.)
                let highlights = highlights.into_iter().filter_map(|b| b.checked_sub(prefix.len())).collect();
                found.push((score + boost - 20, Item::Command(i), highlights));
                continue;
            }
            // Or what it's also called ("split" for moving a tab to the other side).
            if let Some((score, _)) = also_called(c.action.name()).and_then(|words| fuzzy::score(words, query)) {
                found.push((score + boost, Item::Command(i), Vec::new()));
            }
        }
        found.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
        for (_, item, highlights) in found.into_iter().take(MAX_RESULTS) {
            self.push(item, highlights, true);
        }
        // Every setting can be found from here: the rest are in Settings.
        self.push(Item::SearchSettings, Vec::new(), false);
    }
}
