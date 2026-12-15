//! Moving through the rows, changing a quick setting in place, and doing what the chosen one says.

use super::*;

impl Palette {
    pub(super) fn selected_item(&self) -> Option<Item> {
        self.rows.get(self.selected).map(|r| r.item)
    }

    pub(super) fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.pointer_anchor = None;
        if ix < self.rows.len() && ix != self.selected {
            self.selected = ix;
            self.scroll.scroll_to_item(ix);
            self.preview(cx);
            cx.notify();
        }
    }

    pub(super) fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.select((self.selected + 1) % self.rows.len(), cx);
        }
    }

    pub(super) fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.select((self.selected + self.rows.len() - 1) % self.rows.len(), cx);
        }
    }

    fn adjust(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(Item::Quick(quick)) = self.selected_item() {
            self.adjust_quick(quick, step, cx);
        }
    }

    /// A quick setting stepped one way (`step` −1) or the other (+1): by ← → on its row, or a
    /// click on its arrows.
    pub(super) fn adjust_quick(&mut self, quick: Quick, step: isize, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>();
        let action: Box<dyn Action> = match quick {
            Quick::Theme => theme_action(next_theme(settings.theme, step)),
            Quick::TextSize if step > 0 => Box::new(crate::workspace::IncreaseFontSize),
            Quick::TextSize => Box::new(crate::workspace::DecreaseFontSize),
            Quick::LineSpacing => crate::workspace::spacing_action(settings.line_spacing.step(step)),
            _ => return,
        };
        cx.emit(PaletteEvent::Apply(action));
    }

    pub(super) fn adjust_left(&mut self, _: &AdjustLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.adjust(-1, cx);
    }

    pub(super) fn adjust_right(&mut self, _: &AdjustRight, _: &mut Window, cx: &mut Context<Self>) {
        self.adjust(1, cx);
    }

    /// ⌘⌫ in the recent projects: with something typed, as in any field; with nothing
    /// typed, the project picked leaves the list (the folder itself stays where it is).
    pub(super) fn forget_project(&mut self, _: &ForgetProject, _: &mut Window, cx: &mut Context<Self>) {
        if !self.query.is_empty() {
            return cx.propagate();
        }
        let Some(Item::Project(i)) = self.selected_item() else { return };
        let project = self.projects.remove(i);
        crate::session::forget_project(&project);
        let selected = self.selected;
        self.update_rows(cx);
        self.selected = selected.min(self.rows.len().saturating_sub(1));
        cx.notify();
    }

    /// ⌘↵: a recent project in a window of its own; anything else as ↵ does.
    pub(super) fn confirm_aside(&mut self, _: &ConfirmAside, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Item::Project(i)) = self.selected_item() {
            return cx.emit(PaletteEvent::OpenProjectInNewWindow(self.projects[i].clone()));
        }
        self.confirm_at(self.selected, cx);
    }

    pub(super) fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        self.confirm_at(self.selected, cx);
    }

    pub(super) fn line_target(&self) -> Option<usize> {
        self.query.parse().ok().filter(|&n| n > 0)
    }

    pub(super) fn confirm_at(&mut self, ix: usize, cx: &mut Context<Self>) {
        match self.kind {
            PaletteKind::Line => {
                if let Some(line) = self.line_target() {
                    cx.emit(PaletteEvent::GoToLine(line));
                }
                return;
            }
            PaletteKind::Task => {
                if !self.query.is_empty() {
                    cx.emit(PaletteEvent::StartTask(self.query.clone()));
                }
                return;
            }
            PaletteKind::Ex => {
                cx.emit(PaletteEvent::Ex(self.query.clone()));
                return;
            }
            PaletteKind::Files
            | PaletteKind::Quick
            | PaletteKind::Commands
            | PaletteKind::Features
            | PaletteKind::Tabs
            | PaletteKind::Locations
            | PaletteKind::Branch
            | PaletteKind::Run
            | PaletteKind::Projects => {}
            PaletteKind::Server => {
                let chosen = match self.rows.get(ix).map(|r| r.item) {
                    Some(Item::Server(i)) => Some(self.servers[i].clone()),
                    Some(Item::ServerTyped) => Some(self.query.trim().to_string()),
                    _ => None,
                };
                if let Some(host) = chosen.filter(|h| !h.is_empty()) {
                    cx.emit(PaletteEvent::ServerChosen(host));
                }
                return;
            }
            PaletteKind::Path(f) => {
                let chosen = match self.rows.get(ix).map(|r| r.item) {
                    Some(Item::Project(i)) => Some(self.projects[i].clone()),
                    _ => None,
                };
                if let Some(path) = chosen {
                    cx.emit(PaletteEvent::PathChosen(f, path));
                }
                return;
            }
        }
        let Some(item) = self.rows.get(ix).map(|r| r.item) else { return };
        match item {
            Item::Command(i) => cx.emit(PaletteEvent::Run(self.commands[i].action.boxed_clone())),
            Item::File(_) | Item::RecentFile(_) => {
                let path = match item {
                    Item::File(i) => self.files[i].path.clone(),
                    Item::RecentFile(i) => self.recent_files[i].path.clone(),
                    _ => unreachable!(),
                };
                // Gone since the files were listed (renamed, deleted, another branch): not
                // opened as a new empty file; the list without it.
                // (On a server: asked there; the Mac's disk would never have it.)
                if let Item::File(i) = item
                    && !crate::project_fs::exists(&path)
                {
                    self.files.remove(i);
                    return self.update_rows(cx);
                }
                // "name:42" (or "name:42:7") opens it there.
                match split_place(&self.query).1 {
                    Some((line, column)) => cx.emit(PaletteEvent::OpenLocation(
                        path,
                        lsp_types::Position { line: line - 1, character: column.saturating_sub(1) },
                    )),
                    None => cx.emit(PaletteEvent::OpenFile(path)),
                }
            }
            Item::Line(line) => cx.emit(PaletteEvent::GoToLine(line)),
            // A notice: what it said, copied.
            Item::Location(i) if self.locations[i].kind == LocationKind::Notice => {
                let said = self.locations[i].text.split('\t').next().unwrap_or("").to_string();
                crate::system_clipboard::write(cx, gpui::ClipboardItem::new_string(said));
                cx.emit(PaletteEvent::Dismissed)
            }
            Item::Location(i) => {
                let location = &self.locations[i];
                cx.emit(PaletteEvent::OpenLocation(location.path.clone(), location.position))
            }
            Item::Quick(Quick::AllSettings) => {
                cx.emit(PaletteEvent::Run(Quick::AllSettings.action(cx.global::<Settings>())))
            }
            Item::Quick(quick) => cx.emit(PaletteEvent::Apply(quick.action(cx.global::<Settings>()))),
            Item::Branch(i) if self.branches[i].current => cx.emit(PaletteEvent::Dismissed),
            Item::Branch(i) => cx.emit(PaletteEvent::SwitchBranch(self.branches[i].clone())),
            Item::NewBranch => cx.emit(PaletteEvent::CreateBranch(crate::git::branch_name(&self.query))),
            Item::NewFile => {
                let name = self.inside_project(&split_place(&self.query).0);
                cx.emit(PaletteEvent::CreateFile(self.typed_path(&name)))
            }
            Item::SearchSettings => cx.emit(PaletteEvent::SearchSettings(self.query.clone())),
            Item::Feature(i) => cx.emit(PaletteEvent::Run((crate::features::ALL[i].action)())),
            Item::RunTask(i) => {
                let task = &self.tasks[i];
                cx.emit(PaletteEvent::RunCommand(task.command.clone(), Some(task.label.clone())))
            }
            Item::Project(i) => cx.emit(PaletteEvent::OpenProject(self.projects[i].clone())),
            Item::RunTyped => cx.emit(PaletteEvent::RunCommand(self.query.clone(), None)),
            // (Confirmed above, for the servers' list.)
            Item::Server(_) | Item::ServerTyped => {}
        }
    }

    pub(super) fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(PaletteEvent::Dismissed);
    }
}
