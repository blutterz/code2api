//! The module table, as a view over the project's own answer file.
//!
//! `.openidea/code2api.toml` stays the only source: an upload reads it, this table shows it and writes
//! back into it. A cell shows the words Apifox displays, with the id they stand for after them, and a
//! person types words — a directory path, a 模块 or 分支 name — which the table turns back into the id
//! by asking the same lists the upload asks. An answer left as a name is not lost: it is what a folder
//! the project has yet to build looks like, and the upload reads it that way too.

use openidea_plugin::views::{Body, Button, Table, TableSort, View, ViewEvent};

use crate::apifox::Decision;
use crate::mapping::{self, Cell, Mapping, Row, Stamp};

/// The view's id, as declared in `plugin.toml`.
pub const ID: &str = "targets";

/// One column of the table, in the order it shows them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Module,
    Project,
    ApifoxModule,
    Endpoint,
    Schema,
    Branch,
    Enabled,
}

impl Column {
    const ALL: [Column; 7] = [
        Column::Module,
        Column::Project,
        Column::ApifoxModule,
        Column::Endpoint,
        Column::Schema,
        Column::Branch,
        Column::Enabled,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Module => "代码模块",
            Self::Project => "Apifox 项目",
            Self::ApifoxModule => "Apifox 模块",
            Self::Endpoint => "接口目录",
            Self::Schema => "数据模型目录",
            Self::Branch => "分支",
            Self::Enabled => "启用",
        }
    }
}

/// What the plugin owes the project after an event: write the table back, open the file, hand back what
/// the last write replaced, or clear it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Nothing,
    /// Show the file again, without writing: a header click, a selected row, 重新读取, 显示名称.
    Redraw,
    Store,
    /// Ask this row's questions instead of typing its answers: the caller runs the guided edit, then
    /// stores what came back. `usize` is a row of the file, already past the table's order.
    Ask(usize),
    Open,
    Clear,
    /// Hand the file back the answers it held before the write that is being taken back.
    Undo,
}

/// What 撤销 can put back: the answers as the file held them before the last write, and whether that
/// write also wiped what this machine remembers for the repository's remote. Only the file comes back —
/// the rest has to be said out loud, or a person reads a restored table and thinks nothing was lost.
pub struct Undo {
    was: Mapping,
    memory: bool,
}

impl Undo {
    /// The answers to write back.
    pub fn back(&self) -> &Mapping {
        &self.was
    }

    /// How many rows come back, for the line that says so.
    pub fn rows(&self) -> usize {
        self.was.rows.len()
    }

    /// Whether to add that the remote memory went with the rows.
    pub fn wiped_memory(&self) -> bool {
        self.memory
    }
}

/// What the table remembers between renders: the order a header click asked for, whether the ids show
/// beside the words, the row under the cursor, and the line worth saying underneath.
#[derive(Default)]
pub struct State {
    sort: Option<TableSort>,
    bare: bool,
    picked: Option<usize>,
    said: Option<String>,
    /// What the last write put in the file, and the file as the host described it right after: the
    /// repaint it asks for can reach the file before the write does, and a cell that shows the older
    /// words right after an edit reads like the change was lost. The fingerprint is what keeps that copy
    /// honest — a paint that arrives after someone else moved the file (a hand edit, a 本地历史 restore,
    /// another window's upload) shows the file instead of a frame nobody asked for.
    shown: Option<(Mapping, Stamp)>,
    /// What the last write replaced, for the one click that takes it back.
    undo: Option<Undo>,
}

impl State {
    /// Keeps what a write just put in the file for the next render, with the file as the host described
    /// it a moment later, and what that write replaced for the one click that takes it back.
    ///
    /// `was` is `None` when the write is not a mistake to be taken back — 撤销's own write, which ends
    /// the one step instead of arming a second click to trade the file forth and back. A clearing write
    /// over a file that already held nothing is kept either: undo would then *create* a file where none
    /// was, which is a surprise rather than a rescue.
    pub fn wrote(&mut self, was: Option<Mapping>, map: Mapping, at: Stamp) {
        // Whatever the file no longer holds came out of it, and the memory of where it goes.
        let clearing = !map.filled();
        self.undo = match was {
            Some(was) if !(clearing && !was.filled()) => Some(Undo { was, memory: clearing }),
            _ => None,
        };
        self.shown = Some((map, at));
    }

    /// The rows to render: the file as it reads now, unless an edit just wrote past it *and* the file is
    /// still the one that write left. `now` is the file measured at this render.
    pub fn taking(&mut self, loaded: Mapping, now: Stamp) -> Mapping {
        let Some((map, at)) = self.shown.take() else { return loaded };
        match (at, now) {
            // Nothing to compare against: trust the write, which is what the copy was made for.
            (None, _) | (_, None) => map,
            (Some(then), Some(here)) if then == here => map,
            // The file moved on its own since: that is the answer the table owes.
            _ => loaded,
        }
    }

    /// Takes the snapshot out for the click that puts it back, so one mistake is undone once instead of
    /// traded back and forth.
    pub fn undone(&mut self) -> Option<Undo> {
        self.undo.take()
    }

    /// The rows in the order the table shows them, as indexes into `map.rows`: an event names a
    /// displayed row, and only the order turns that into a row of the file.
    fn order(&self, map: &Mapping) -> Vec<usize> {
        let mut at: Vec<usize> = (0..map.rows.len()).collect();
        let Some(sort) = self.sort else { return at };
        let Some(column) = Column::ALL.get(sort.column as usize) else { return at };
        at.sort_by_key(|at| shown(self, map, *at, *column));
        if sort.descending {
            at.reverse();
        }
        at
    }

    /// The line worth showing under the table: why an edit did not land, what one just did.
    pub fn say(&mut self, said: &str) {
        self.said = Some(said.to_string());
    }
}

/// A cell as the table shows it: the words Apifox displays, with the id they stand for after them — so
/// a person reads the name, and the number the file keeps sits where they would type. 只看名称 drops the
/// id, for a table that has nothing to check it against. The agent's table over the same file says it
/// the same way, so what a person reads in the IDE is what a model is told.
pub(crate) fn word(cell: &Cell, bare: bool) -> String {
    let named = cell.named.trim();
    let value = cell.value.trim();
    if named.is_empty() || named == value {
        return value.to_string();
    }
    match bare {
        true => named.to_string(),
        false => format!("{named} ({value})"),
    }
}

/// What an unanswered cell still means, said rather than left blank: these two are answers the file
/// keeps by not writing them, and a blank column reads as a question nobody has answered.
const DEFAULT_MODULE: &str = "默认模块";
const MAIN_BRANCH: &str = "主分支";

fn shown(state: &State, map: &Mapping, row: usize, column: Column) -> String {
    let row = &map.rows[row];
    match column {
        Column::Module => row.module.clone(),
        Column::Enabled => switch(row.enabled).to_string(),
        // A row naming no project uploads to the one the file names — the inheritance the upload reads,
        // so the column says the project it is actually going to instead of nothing.
        Column::Project => word(row.project.or_above(&map.project), state.bare),
        Column::ApifoxModule => match row.apifox_module.filled() {
            true => word(&row.apifox_module, state.bare),
            false => DEFAULT_MODULE.to_string(),
        },
        Column::Endpoint => word(&row.folder, state.bare),
        Column::Schema => word(&row.schema_folder, state.bare),
        Column::Branch => match row.branch.filled() {
            true => word(&row.branch, state.bare),
            false => MAIN_BRANCH.to_string(),
        },
    }
}

fn cell_of_mut(row: &mut Row, at: Column) -> Option<&mut Cell> {
    match at {
        Column::Module | Column::Enabled => None,
        Column::Project => Some(&mut row.project),
        Column::ApifoxModule => Some(&mut row.apifox_module),
        Column::Endpoint => Some(&mut row.folder),
        Column::Schema => Some(&mut row.schema_folder),
        Column::Branch => Some(&mut row.branch),
    }
}

/// 启用 as it is written, and read back: two words, plus the ones a keyboard reaches for.
fn switch(on: bool) -> &'static str {
    match on {
        true => "是",
        false => "否",
    }
}

fn read_switch(text: &str) -> Option<bool> {
    match text.trim().to_lowercase().as_str() {
        "是" | "on" | "true" | "1" | "开" | "启用" => Some(true),
        "否" | "off" | "false" | "0" | "关" | "停用" | "" => Some(false),
        _ => None,
    }
}

/// An answer as it is typed into a cell, taken apart: `名称 (ID)` keeps both halves, a bare number is
/// an id, and anything else is a name — answered against Apifox's list by [`crate::apifox::complete`],
/// and kept as written when that list has nothing to say about it.
fn read_answer(text: &str) -> (String, String) {
    let text = text.trim();
    if text.is_empty() {
        return (String::new(), String::new());
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return (text.to_string(), String::new());
    }
    let Some((name, rest)) = text.rsplit_once('(') else {
        return (text.to_string(), String::new());
    };
    let id = rest.strip_suffix(')').unwrap_or("").trim();
    match !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        true => (id.to_string(), name.trim().to_string()),
        false => (text.to_string(), String::new()),
    }
}

/// The table over the project's answers. All of it is shown, not paged: a project has a handful of
/// modules, and a row a person cannot see is a row they cannot check.
pub fn render(state: &State, map: &Mapping) -> View {
    let order = state.order(map);
    let table = Table {
        columns: Column::ALL.iter().map(|at| at.title().to_string()).collect(),
        total_rows: order.len() as u32,
        first_row: 0,
        rows: order.iter().map(|at| Column::ALL.iter().map(|c| shown(state, map, *at, *c)).collect()).collect(),
        editable: true,
    };
    let words = match state.bare {
        true => "显示 ID",
        false => "只看名称",
    };
    View::new(Body::sortable_table(&table, state.sort))
        .button(Button::new("add", "加一个模块").icon("plus"))
        .button(
            Button::new("edit", if state.picked.is_some() { "编辑这一行" } else { "选中一行再编辑" })
                .icon("edit")
                .enabled(state.picked.is_some()),
        )
        .button(Button::new("bare", words).icon("db-table"))
        .button(Button::new("refresh", "重新读取").icon("refresh"))
        .button(Button::new("open", "打开文件").icon("external-link"))
        .button(
            Button::new("undo", if state.undo.is_some() { "撤销上一次改动" } else { "没有可撤销的" })
                .icon("undo")
                .enabled(state.undo.is_some()),
        )
        .button(Button::new("clear", "清除全部重来").icon("trash"))
        .status(&status(state, map))
}

/// Shown instead of the table when the file cannot be read: the complaint with its line number, so a
/// typo is fixed in the file rather than typed over by a table of blanks.
pub fn broken(said: &str) -> View {
    View::new(Body::Message(format!(
        "{} 读不出来：\n{said}\n\n按行号改好那一行，或者删掉整个文件等于「清除全部重来」。",
        mapping::PATH
    )))
    .button(Button::new("open", "打开文件").icon("external-link"))
    .button(Button::new("refresh", "重新读取").icon("refresh"))
}

/// The line under the table: what the rows add up to, the whole-project answers they fall back on, and
/// the row under the cursor said with its ids.
fn status(state: &State, map: &Mapping) -> String {
    let rows = match map.rows.len() {
        0 => "还没有一行：上传时每个模块都会问你。".to_string(),
        1 => "1 个模块".to_string(),
        n => format!("{n} 个模块"),
    };
    let mut out = format!(
        "{rows} · {} · 接口 {} · 数据模型 {} · 位置改变时{}",
        project_words(map),
        mode(&map.overwrite),
        mode(&map.schema_overwrite),
        moved(&map.moved),
    );
    if let Some(at) = state.picked.filter(|at| map.rows.get(*at).is_some()) {
        out.push_str(&format!("｜第 {} 行：{}", at + 1, ids(map, at)));
    }
    if state.undo.is_some() {
        // Said where the eyes already are: someone who just lost a row reads the line under the table,
        // not a toolbar whose buttons are icons.
        out.push_str("｜点「撤销上一次改动」回退这一步");
    }
    if let Some(said) = &state.said {
        out.push_str(&format!("｜{said}"));
    }
    out
}

/// One row's answers as the file keeps them, for the line below the table. The project is said as the
/// upload reads it, since a row that names none is not going nowhere.
fn ids(map: &Mapping, at: usize) -> String {
    let row = &map.rows[at];
    [
        ("项目", row.project.or_above(&map.project)),
        ("模块", &row.apifox_module),
        ("接口", &row.folder),
        ("模型", &row.schema_folder),
        ("分支", &row.branch),
    ]
    .into_iter()
    .map(|(title, cell)| match cell.filled() {
        true => format!("{title} {}", cell.value.trim()),
        false => format!("{title} 未填"),
    })
    .collect::<Vec<_>>()
    .join(" · ")
}

fn project_words(map: &Mapping) -> String {
    match map.project.filled() {
        true => format!("项目「{}」", word(&map.project, false)),
        false => "项目未选：上传时问".to_string(),
    }
}

fn mode(id: &str) -> String {
    match Decision::from_id(id.trim()) {
        Some(decision) => decision.label().to_string(),
        None => "上传时问".to_string(),
    }
}

fn moved(said: &str) -> &'static str {
    match said.trim().to_uppercase().as_str() {
        "MOVE" => "移动到对应目录",
        "KEEP" => "不移动",
        _ => "上传时问",
    }
}

/// One thing a person did to the table. The returned [`Edit`] says what the caller owes the project;
/// an edit that is refused says why in the status line instead of writing.
pub fn edit(state: &mut State, map: &mut Mapping, event: ViewEvent) -> Edit {
    if let Some(sort) = event.sort() {
        state.sort = Some(sort);
        return Edit::Redraw;
    }
    if let Some(row) = event.table_select() {
        state.picked = state.order(map).get(row as usize).copied();
        return Edit::Redraw;
    }
    // Enter on a focused row, or a double-click on its number: the same guided edit the button runs,
    // so the mouse and the keyboard reach it the same way.
    if let Some(row) = event.table_activate() {
        let Some(at) = state.order(map).get(row as usize).copied() else { return Edit::Nothing };
        state.picked = Some(at);
        return Edit::Ask(at);
    }
    let order = state.order(map);
    let real = |shown: usize| order.get(shown).copied();
    match event {
        ViewEvent::Cell { row, column, value } => {
            let (Some(at), Some(column)) = (real(row as usize), Column::ALL.get(column as usize)) else {
                return Edit::Nothing;
            };
            write(state, map, at, *column, &value)
        }
        ViewEvent::InsertRow(before) => {
            let at = real(before as usize).unwrap_or(map.rows.len());
            map.rows.insert(at, Row { enabled: true, ..Default::default() });
            state.say("新行：填上代码模块名，没填的格子照常问");
            Edit::Store
        }
        ViewEvent::DeleteRows(rows) => {
            let mut gone: Vec<usize> = rows.iter().filter_map(|at| real(*at as usize)).collect();
            gone.sort_unstable();
            gone.dedup();
            for at in gone.iter().rev() {
                map.rows.remove(*at);
            }
            state.picked = None;
            state.say(&format!("删掉 {} 行", gone.len()));
            Edit::Store
        }
        ViewEvent::Button(id) => match id.as_str() {
            "add" => {
                map.rows.push(Row { enabled: true, ..Default::default() });
                state.say("新行在最后一行：填上代码模块名");
                Edit::Store
            }
            "bare" => {
                state.bare = !state.bare;
                Edit::Redraw
            }
            "edit" => match state.picked {
                Some(at) => Edit::Ask(at),
                None => {
                    state.say("先点一行选中它，再按「编辑这一行」");
                    Edit::Nothing
                }
            },
            "refresh" => Edit::Redraw,
            "open" => Edit::Open,
            "undo" => Edit::Undo,
            "clear" => Edit::Clear,
            _ => Edit::Nothing,
        },
        _ => Edit::Nothing,
    }
}

/// Writes one answer into one row, as it was typed: the words go in front and the id the caller looks
/// up follows them. The name that explained an older id goes with it, since it described that answer.
fn write(state: &mut State, map: &mut Mapping, at: usize, column: Column, value: &str) -> Edit {
    if column == Column::Module {
        let module = value.trim().to_string();
        if map.rows.iter().position(|other| other.module == module) != Some(at) {
            state.say(&format!("模块「{module}」已经有一行：改那一行就行"));
            return Edit::Nothing;
        }
        map.rows[at].module = module;
        return Edit::Store;
    }
    let row = &mut map.rows[at];
    match column {
        Column::Enabled => match read_switch(value) {
            Some(on) => row.enabled = on,
            None => {
                state.say(&format!("「{}」不是启用：写 是 或 否", value.trim()));
                return Edit::Nothing;
            }
        },
        which => match cell_of_mut(row, which) {
            Some(cell) => {
                let (id, named) = read_answer(value);
                cell.set(&id, &named);
            }
            None => return Edit::Nothing,
        },
    }
    Edit::Store
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Mapping {
        Mapping {
            project: Cell { value: "1024".into(), named: "宠物店ERP".into() },
            overwrite: "AUTO_MERGE".into(),
            rows: vec![
                Row {
                    enabled: true,
                    module: "mall-order".into(),
                    folder: Cell { value: "7001".into(), named: "后端/订单".into() },
                    ..Default::default()
                },
                Row {
                    enabled: true,
                    module: "common".into(),
                    schema_folder: Cell { value: "9009".into(), named: "公共模型".into() },
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    fn cell(row: u32, column: u32, value: &str) -> ViewEvent {
        ViewEvent::Cell { row, column, value: value.to_string() }
    }

    fn body(state: &State, map: &Mapping) -> String {
        let view = render(state, map);
        let Body::Other { data, .. } = &view.body else { panic!("{:?}", view.body) };
        data.clone()
    }

    #[test]
    fn a_cell_shows_the_words_and_the_id_they_stand_for() {
        let said = body(&State::default(), &table());
        assert!(said.contains(r#""editable":true"#), "{said}");
        assert!(said.contains("后端/订单 (7001)"), "{said}");
        assert!(
            status(&State::default(), &table()).contains("项目「宠物店ERP (1024)」"),
            "the whole-project answer is said under the table"
        );
    }

    #[test]
    fn seeing_only_words_is_one_click_away_and_does_not_write() {
        let mut state = State::default();
        let mut map = table();
        assert_eq!(edit(&mut state, &mut map, ViewEvent::Button("bare".into())), Edit::Redraw);
        assert!(body(&state, &map).contains("\"后端/订单\""));
        assert!(!body(&state, &map).contains("7001"));
        assert_eq!(map, table(), "a view change is not an answer");
    }

    #[test]
    fn an_edited_answer_lands_as_it_was_typed_and_the_old_name_goes_with_it() {
        let mut map = table();
        let mut state = State::default();
        assert_eq!(edit(&mut state, &mut map, cell(0, 3, "后端/库存")), Edit::Store);
        assert_eq!((map.rows[0].folder.value.as_str(), map.rows[0].folder.named.as_str()), ("后端/库存", ""));
    }

    #[test]
    fn a_word_and_an_id_typed_together_keep_both_halves() {
        assert_eq!(read_answer("后端/订单 (7001)"), ("7001".to_string(), "后端/订单".to_string()));
        assert_eq!(read_answer("7001"), ("7001".to_string(), String::new()));
        assert_eq!(read_answer("后端/订单"), ("后端/订单".to_string(), String::new()));
        assert_eq!(read_answer("订单 (a)"), ("订单 (a)".to_string(), String::new()));
        assert_eq!(read_answer(""), (String::new(), String::new()));
    }

    #[test]
    fn clearing_a_cell_hands_the_question_back_to_the_upload() {
        let mut map = table();
        let mut state = State::default();
        edit(&mut state, &mut map, cell(0, 3, ""));
        assert!(!map.rows[0].folder.filled());
    }

    #[test]
    fn an_answer_that_was_just_written_shows_once_before_the_file_is_read_again() {
        let mut map = table();
        let mut state = State::default();
        assert_eq!(edit(&mut state, &mut map, cell(0, 3, "后端/库存")), Edit::Store);
        state.wrote(Some(Mapping::default()), map.clone(), None);
        let stale = Mapping::default();
        let first = state.taking(stale.clone(), None);
        assert!(body(&state, &first).contains("后端/库存"), "the repaint after a write shows the answer");
        assert_eq!(state.taking(stale.clone(), None), Mapping::default(), "the render after that reads the file again");
    }

    /// The copy is only good while the file is the one the write left. Someone who edits the file by
    /// hand, or restores it from 本地历史, gets what they left there — not a frame from before the edit,
    /// which is what reads as 表格显示对不上.
    #[test]
    fn a_pending_answer_is_dropped_once_the_file_it_was_written_to_moves() {
        let mut map = table();
        let mut state = State::default();
        assert_eq!(edit(&mut state, &mut map, cell(0, 3, "后端/库存")), Edit::Store);
        state.wrote(Some(Mapping::default()), map.clone(), Some((900, Some(1))));

        let on_disk = Mapping::default();
        assert_eq!(state.taking(on_disk.clone(), Some((900, Some(1)))), map, "the same file: the answer shows");

        state.wrote(Some(Mapping::default()), map.clone(), Some((900, Some(1))));
        assert_eq!(
            state.taking(on_disk.clone(), Some((1240, Some(2)))),
            on_disk,
            "a file written over since: the file shows"
        );
    }

    #[test]
    fn a_sorted_table_still_edits_the_row_it_shows() {
        let mut map = table();
        let mut state = State::default();
        let ascending = ViewEvent::Other { kind: "sort".into(), data: r#"{"column":0,"descending":false}"#.into() };
        assert_eq!(edit(&mut state, &mut map, ascending), Edit::Redraw);
        assert_eq!(state.order(&map), vec![1, 0], "a-z, common sorts above mall-order");
        edit(&mut state, &mut map, cell(0, 6, "否"));
        assert!(!map.rows[1].enabled, "the displayed first row is the file's second");
        assert!(map.rows[0].enabled);
    }

    #[test]
    fn two_rows_answering_for_one_module_is_refused_rather_than_written() {
        let mut map = table();
        let mut state = State::default();
        assert_eq!(edit(&mut state, &mut map, cell(1, 0, "mall-order")), Edit::Nothing);
        assert_eq!(map.rows[1].module, "common");
        assert!(state.said.is_some());
    }

    #[test]
    fn a_new_row_and_a_deleted_one_land_in_the_file() {
        let mut map = table();
        let mut state = State::default();
        assert_eq!(edit(&mut state, &mut map, ViewEvent::Button("add".into())), Edit::Store);
        assert_eq!(map.rows.len(), 3);
        assert!(map.rows[2].enabled);
        assert_eq!(edit(&mut state, &mut map, ViewEvent::DeleteRows(vec![1])), Edit::Store);
        assert_eq!(map.rows.len(), 2);
        assert_eq!(map.rows[0].module, "mall-order");
    }

    /// The button waits until a write has something to give back, and one snapshot is one click: past
    /// that, going further back is the IDE's own 本地历史 rather than something this table remembers.
    #[test]
    fn the_last_write_is_undoable_until_it_is_taken_back() {
        let mut state = State::default();
        let map = table();
        let idle = render(&state, &map).toolbar.remove(5);
        assert_eq!((idle.id.as_str(), idle.label.as_str(), idle.enabled), ("undo", "没有可撤销的", false));

        state.wrote(Some(map.clone()), map.clone(), None);
        let ready = render(&state, &map).toolbar.remove(5);
        assert_eq!((ready.id.as_str(), ready.label.as_str(), ready.enabled), ("undo", "撤销上一次改动", true));
        assert!(
            status(&state, &map).contains("撤销上一次改动"),
            "said under the table as well, where the loss is being read: {}",
            status(&state, &map)
        );
        let mut whole = map.clone();
        assert_eq!(edit(&mut state, &mut whole, ViewEvent::Button("undo".into())), Edit::Undo);

        let back = state.undone().expect("what the write replaced");
        assert_eq!((back.rows(), back.wiped_memory()), (2, false), "a row edit takes nothing else down");
        assert_eq!(back.back(), &map);
        assert!(state.undone().is_none(), "and it comes back once, not back and forth");

        state.wrote(Some(map.clone()), Mapping::default(), None);
        assert!(state.undone().expect("清除全部重来").wiped_memory(), "which has to be said with its caveat");
        state.wrote(Some(Mapping::default()), Mapping::default(), None);
        assert!(state.undone().is_none(), "a file that held nothing has nothing to hand back");

        state.wrote(Some(map.clone()), map, None);
        state.wrote(None, Mapping::default(), None);
        assert!(state.undone().is_none(), "what 撤销 wrote is not a second step to take back");
    }

    #[test]
    fn the_status_line_says_the_whole_project_and_the_row_under_the_cursor() {
        let mut state = State::default();
        let map = table();
        let said = status(&state, &map);
        assert!(said.starts_with("2 个模块"), "{said}");
        assert!(said.contains("项目「宠物店ERP (1024)」"), "{said}");
        assert!(said.contains("接口 智能合并"), "{said}");
        assert!(said.contains("数据模型 上传时问"), "{said}");
        assert!(said.contains("位置改变时上传时问"), "{said}");
        let select = ViewEvent::Other { kind: "table-select".into(), data: r#"{"row":0}"#.into() };
        let mut map = table();
        assert_eq!(edit(&mut state, &mut map, select), Edit::Redraw);
        let said = status(&state, &map);
        assert!(said.contains("第 1 行：项目 1024 · 模块 未填 · 接口 7001 · 模型 未填 · 分支 未填"), "{said}");
    }

    /// A row that names no project goes to the one the file names, and two cells answer by staying
    /// empty. The table used to show four blanks where the upload was going somewhere; `tests/agent.rs`
    /// says the same words out of the same file, from the other side of the rule.
    #[test]
    fn an_inherited_or_implicit_answer_shows_as_the_answer_it_is() {
        let state = State::default();
        let map = table();
        let said = body(&state, &map);
        assert!(said.contains(r#""宠物店ERP (1024)""#), "{said}");
        assert!(said.contains(r#""默认模块""#) && said.contains(r#""主分支""#), "{said}");
        // 只看名称 drops the id and keeps the words, inheritance included.
        let bare = State { bare: true, ..Default::default() };
        assert!(body(&bare, &map).contains(r#""宠物店ERP""#), "{}", body(&bare, &map));
    }

    #[test]
    fn the_guided_edit_waits_for_a_row_to_be_picked() {
        let mut state = State::default();
        let mut map = table();
        let idle = render(&state, &map).toolbar.remove(1);
        assert_eq!((idle.id.as_str(), idle.label.as_str(), idle.enabled), ("edit", "选中一行再编辑", false));
        assert_eq!(edit(&mut state, &mut map, ViewEvent::Button("edit".into())), Edit::Nothing, "no row, no questions");

        let select = ViewEvent::Other { kind: "table-select".into(), data: r#"{"row":1}"#.into() };
        assert_eq!(edit(&mut state, &mut map, select), Edit::Redraw);
        let picked = render(&state, &map).toolbar.remove(1);
        assert_eq!((picked.id.as_str(), picked.label.as_str(), picked.enabled), ("edit", "编辑这一行", true));
        assert_eq!(edit(&mut state, &mut map, ViewEvent::Button("edit".into())), Edit::Ask(1));
        assert_eq!(map, table(), "an answer is written once the questions are answered, not before");
    }

    #[test]
    fn enter_on_a_row_is_the_same_guided_edit_as_the_button() {
        let mut state = State::default();
        let mut map = table();
        let activate =
            |row: u32| ViewEvent::Other { kind: "table-activate".into(), data: format!(r#"{{"row":{row}}}"#) };
        assert_eq!(edit(&mut state, &mut map, activate(1)), Edit::Ask(1));
        assert_eq!(state.picked, Some(1));
        // Under a sort, the row it asks about is the one the person is looking at.
        let ascending = ViewEvent::Other { kind: "sort".into(), data: r#"{"column":0,"descending":false}"#.into() };
        edit(&mut state, &mut map, ascending);
        assert_eq!(
            edit(&mut state, &mut map, activate(0)),
            Edit::Ask(1),
            "the shown first row is common, the file's second"
        );
    }
}
