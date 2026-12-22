//! The import, as a table: one row per batch, the counters the answer carried.
//!
//! A run uploads to several Apifox targets at once, and its summary is one balloon that leaves no way
//! back. The counters arrive structured and are thrown away by [`crate::apifox::Outcome::line`]; this
//! table keeps them instead, so which batch updated three interfaces and which model failed to import
//! can be read after the balloon is gone. Nothing is stored: the rows are the last upload's, and the
//! next one replaces them.

use openidea_plugin::views::{Body, Table, TableSort, View, ViewEvent};

use crate::apifox::Outcome;

/// The view's id, as declared in `plugin.toml`.
pub const ID: &str = "results";

/// One batch's answer, named the way the upload named it.
pub struct Entry {
    pub label: String,
    pub outcome: Outcome,
}

/// What the table remembers between renders: the order a header click asked for, and the rows.
#[derive(Default)]
pub struct State {
    sort: Option<TableSort>,
    rows: Vec<Entry>,
}

impl State {
    /// Takes the rows of the upload that just finished: the table shows one run, not a history.
    pub fn keep(&mut self, rows: Vec<Entry>) {
        self.rows = rows;
    }

    /// The rows in the order the table shows them, as indexes into `self.rows`.
    fn order(&self) -> Vec<usize> {
        let mut at: Vec<usize> = (0..self.rows.len()).collect();
        let Some(sort) = self.sort else { return at };
        let Some(column) = Column::ALL.get(sort.column as usize) else { return at };
        at.sort_by_key(|at| rank(&self.rows[*at], *column));
        if sort.descending {
            at.reverse();
        }
        at
    }

    /// The line under the table: the batches added up, in the words the balloon uses, so the two agree.
    fn status(&self) -> String {
        let mut all = Outcome::default();
        for entry in &self.rows {
            all.merge(&entry.outcome);
        }
        match self.rows.len() {
            0 | 1 => all.line(),
            n => format!("{n} 批 · {}", all.line()),
        }
    }
}

/// One column of the table, in the order it shows them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Batch,
    Created,
    Updated,
    Ignored,
    Failed,
    Models,
    Folders,
    Errors,
}

impl Column {
    const ALL: [Column; 8] = [
        Column::Batch,
        Column::Created,
        Column::Updated,
        Column::Ignored,
        Column::Failed,
        Column::Models,
        Column::Folders,
        Column::Errors,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Batch => "批次",
            Self::Created => "接口 新增",
            Self::Updated => "接口 更新",
            Self::Ignored => "接口 跳过",
            Self::Failed => "接口 失败",
            Self::Models => "数据模型 新增/更新/跳过/失败",
            Self::Folders => "目录",
            Self::Errors => "错误",
        }
    }

    /// Whether the column holds a number, which is what makes a header click order it by size.
    fn counted(self) -> bool {
        matches!(self, Self::Created | Self::Updated | Self::Ignored | Self::Failed)
    }
}

/// A cell as the table shows it. The four model counters share one cell: they answer one question —
/// whether the types travelled — and four more columns would push the two that matter off the panel.
fn cell(entry: &Entry, column: Column) -> String {
    let o = &entry.outcome;
    match column {
        Column::Batch => entry.label.clone(),
        Column::Created => o.created.to_string(),
        Column::Updated => o.updated.to_string(),
        Column::Ignored => o.ignored.to_string(),
        Column::Failed => o.failed.to_string(),
        Column::Models => format!("{}/{}/{}/{}", o.models_created, o.models_updated, o.models_ignored, o.models_failed),
        Column::Folders => {
            let made = o.folders_created + o.model_folders_created;
            let lost = o.folders_failed + o.model_folders_failed;
            match (made, lost) {
                (0, 0) => String::new(),
                (made, 0) => made.to_string(),
                (0, lost) => format!("失败 {lost}"),
                (made, lost) => format!("{made}（失败 {lost}）"),
            }
        }
        Column::Errors => match o.errors.first() {
            None => String::new(),
            Some(first) if o.errors.len() == 1 => first.clone(),
            Some(first) => format!("{first}（+{}）", o.errors.len() - 1),
        },
    }
}

/// What a header click orders by: the number itself where there is one, so 9 outranks 10.
fn rank(entry: &Entry, column: Column) -> (u64, String) {
    let o = &entry.outcome;
    let number = match column {
        Column::Created => o.created,
        Column::Updated => o.updated,
        Column::Ignored => o.ignored,
        Column::Failed => o.failed,
        _ => 0,
    };
    match column.counted() {
        true => (number as u64, String::new()),
        false => (0, cell(entry, column)),
    }
}

/// The table over the last upload. A batch that failed to send at all is a row too — the upload
/// reports one with its reason, since the person reading it wants to know which one did not answer.
pub fn render(state: &State) -> View {
    if state.rows.is_empty() {
        return View::new(Body::Message("还没上传过。跑一次上传，这里每批一行。".to_string()));
    }
    let order = state.order();
    let table = Table {
        columns: Column::ALL.iter().map(|at| at.title().to_string()).collect(),
        total_rows: order.len() as u32,
        first_row: 0,
        rows: order.iter().map(|at| Column::ALL.iter().map(|c| cell(&state.rows[*at], *c)).collect()).collect(),
        editable: false,
    };
    View::new(Body::sortable_table(&table, state.sort)).status(&state.status())
}

/// One thing a person did to the table. Only the order is theirs to change: the rows are what Apifox
/// answered. Answers whether the view has to be drawn again.
pub fn edit(state: &mut State, event: ViewEvent) -> bool {
    match event.sort() {
        Some(sort) => {
            state.sort = Some(sort);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(created: u32, updated: u32, models_failed: u32, errors: &[&str]) -> Outcome {
        Outcome {
            created,
            updated,
            models_failed,
            errors: errors.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    fn rows() -> Vec<Entry> {
        vec![
            Entry { label: "mall-order → 后端/订单".into(), outcome: outcome(3, 1, 0, &[]) },
            Entry {
                label: "common → 公共模型".into(),
                outcome: outcome(0, 0, 2, &["模型 X 导入失败", "模型 Y 导入失败"]),
            },
        ]
    }

    fn body(state: &State) -> String {
        let view = render(state);
        let Body::Other { data, .. } = &view.body else { panic!("{:?}", view.body) };
        data.clone()
    }

    #[test]
    fn a_run_shows_one_row_per_batch_and_adds_them_underneath() {
        let state = State { sort: None, rows: rows() };
        let said = body(&state);
        assert!(said.contains("mall-order → 后端/订单"), "{said}");
        assert!(said.contains("\"3\""), "{said}");
        assert!(said.contains("0/0/0/2"), "the models of the second batch: {said}");
        assert!(said.contains("模型 X 导入失败（+1）"), "the count says how many more: {said}");
        assert!(state.status().starts_with("2 批 · 接口 新增 3、更新 1"), "{}", state.status());
    }

    #[test]
    fn before_the_first_upload_the_table_says_so() {
        let state = State::default();
        let view = render(&state);
        let Body::Message(said) = &view.body else { panic!("{:?}", view.body) };
        assert_eq!(said, "还没上传过。跑一次上传，这里每批一行。");
    }

    #[test]
    fn a_header_click_orders_the_numbers_as_numbers() {
        let mut state = State { sort: None, rows: rows() };
        let click = |column: u32, descending: bool| ViewEvent::Other {
            kind: "sort".into(),
            data: format!(r#"{{"column":{column},"descending":{descending}}}"#),
        };
        assert!(edit(&mut state, click(1, false)), "a sort is worth a redraw");
        let order = state.order();
        assert_eq!(order, vec![1, 0], "the batch that filed nothing leads an ascending 新增");
        edit(&mut state, click(1, true));
        assert_eq!(state.order(), vec![0, 1]);
        assert!(!edit(&mut state, ViewEvent::Button("refresh".into())), "nothing else moves the table");
    }

    #[test]
    fn a_batch_that_made_no_directories_leaves_the_cell_empty() {
        let entry = Entry {
            label: "x".into(),
            outcome: Outcome { folders_created: 2, folders_failed: 1, ..Default::default() },
        };
        assert_eq!(cell(&entry, Column::Folders), "2（失败 1）");
        assert_eq!(cell(&Entry { label: "x".into(), outcome: Outcome::default() }, Column::Folders), "");
        assert_eq!(cell(&entry, Column::Errors), "");
    }
}
