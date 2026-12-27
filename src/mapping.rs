//! The project's own answers: `.openidea/code2api.toml`.
//!
//! Which Apifox project an upload goes to, which folder each code module lands in, how what already
//! exists is treated — an upload asks these once. They live here rather than in a store the settings
//! page cannot show: a file in the project, openable, editable, deletable, and the same rows the
//! settings table used to hold. A value is an id or the name Apifox shows beside it; the comment
//! after a written id is the name it was read as, so the file still says what it means.
//!
//! `parse` takes the subset a person writes by hand: `key = "value"` and `key = 123456` at the top
//! level and inside `[[module]]` blocks, `#` comments, `true`/`false` for 启用. Anything it does not
//! know is refused with the line it was found on — dropping a row someone typed, and then overwriting
//! the file with the answers re-asked from scratch, would quietly undo their work.

use openidea_plugin::{Error, host};

/// Where the file sits, project-relative. `.openidea/` is the IDE's own directory and the IDE
/// ignores it, so an answer file never shows up as a change in the project.
pub const PATH: &str = ".openidea/code2api.toml";

/// One answer, and the name it was written or read as: the comment that keeps an id readable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    /// The value as the file has it — an id, or a name to look up. Empty is unanswered.
    pub value: String,
    /// What Apifox calls it, when an id was answered from one of its lists.
    pub named: String,
}

impl Cell {
    pub fn filled(&self) -> bool {
        !self.value.is_empty()
    }

    /// This answer, or the one written above it: the file's answer for everything sits over every row,
    /// and a row's answer over the module it names. Read it the same way in the table and in the
    /// agent's list, or a person and a model are shown different files.
    pub fn or_above<'a>(&'a self, fallback: &'a Self) -> &'a Self {
        match self.filled() {
            true => self,
            false => fallback,
        }
    }

    pub fn set(&mut self, value: &str, named: &str) {
        self.value = value.to_string();
        self.named = named.to_string();
    }
}

/// One `[[module]]` block: where the interfaces of one code module go. Every cell is optional; an
/// unanswered one is taken from the answers above it or asked at upload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Switched off: the module follows the rows above it instead of this one.
    pub enabled: bool,
    /// The code module (`mall-order`, `common/common-all`) or a controller's `@module` name. Empty:
    /// the row speaks for every module no other row names.
    pub module: String,
    pub project: Cell,
    pub apifox_module: Cell,
    pub folder: Cell,
    pub schema_folder: Cell,
    pub branch: Cell,
}

impl Row {
    const KEYS: [&str; 7] = ["enabled", "module", "project", "apifox-module", "folder", "schema-folder", "branch"];

    fn cell(&mut self, key: &str) -> Option<&mut Cell> {
        match key {
            "project" => Some(&mut self.project),
            "apifox-module" => Some(&mut self.apifox_module),
            "folder" => Some(&mut self.folder),
            "schema-folder" => Some(&mut self.schema_folder),
            "branch" => Some(&mut self.branch),
            _ => None,
        }
    }
}

/// What the project uploads where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mapping {
    /// The Apifox project an upload goes to unless a row names another one.
    pub project: Cell,
    /// 匹配到相同接口时 / 匹配到相同数据模型时: the import API's own mode ids, empty asks.
    pub overwrite: String,
    pub schema_overwrite: String,
    /// 接口位置改变时: `KEEP`, `MOVE`, empty asks.
    pub moved: String,
    pub rows: Vec<Row>,
}

const TOP_KEYS: [&str; 4] = ["project", "overwrite", "schema-overwrite", "moved"];

/// What [`Mapping::stamp`] answers: `(bytes, mtime)`, `None` for a file the host cannot measure.
pub type Stamp = Option<(u64, Option<u64>)>;

impl Mapping {
    /// Whether the project has the file yet. A project that never uploaded reads as an empty mapping,
    /// so a caller that wants to create it needs to know which of the two it is looking at.
    pub fn written(scope: &str) -> bool {
        host::project_of(scope).is_some_and(|project| project.exists(PATH).unwrap_or(false))
    }

    /// What the file looks like on disk right now — `(bytes, mtime)`, either of which a hand edit, a
    /// 本地历史 restore, or another window's upload moves. `None` when there is no file to measure, or the
    /// host will not say: a caller that cannot compare has to fall back on trusting its own last write.
    pub fn stamp(scope: &str) -> Stamp {
        let stat = host::project_of(scope)?.stat(PATH).ok()?;
        Some((stat.size, stat.modified))
    }

    /// The project's own answers. A project that never uploaded has no file and nothing to say; a
    /// file that cannot be read stops the upload rather than re-asking over someone's edits.
    ///
    /// Read off the disk, not through the editor: the host lets an unsaved buffer win over the file, so
    /// a `.openidea/code2api.toml` left open in an editor keeps handing back the text as of whenever it
    /// was opened. The table and the next upload would then read answers the plugin wrote past, with the
    /// file on disk saying something else. Save the file and 重新读取 to show an edit; a hand edit that
    /// is not saved is not an answer yet, and the write refuses the file outright until it is.
    pub fn load(scope: &str) -> Result<Self, Error> {
        let Some(project) = host::project_of(scope) else {
            return Ok(Self::default());
        };
        if !project.exists(PATH).unwrap_or(false) {
            return Ok(Self::default());
        }
        let bytes = project.read_bytes(PATH).map_err(|error| Error::Failed(format!("读 {PATH} 失败：{error}")))?;
        let text = String::from_utf8(bytes).map_err(|_| Error::Invalid(format!("{PATH} 不是 UTF-8 文本")))?;
        // A byte-order mark is what an editor leaves when it saves the file as "UTF-8 with BOM"; the
        // host's own text read strips it, this one has to.
        Self::parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
            .map_err(|said| Error::Invalid(format!("{PATH} 看不懂：{said}")))
    }

    /// Writes them back. Needs `project.write`; a refusal is the caller's to report, since the upload
    /// it belongs to can still go ahead with the answers given. An editor holding unsaved changes for
    /// the file is refused rather than written over, and the host says so in its own words — which are
    /// worth more translated, since this is the one refusal the person reading the table can undo.
    pub fn store(&self, scope: &str) -> Result<(), Error> {
        let project = host::project_of(scope).ok_or("没有打开的工程：答案没处写")?;
        project.write_file(PATH, &self.text()).map_err(|error| {
            let said = error.to_string();
            if said.contains("unsaved") || said.contains("editor") {
                return Error::Invalid("文件开在编辑器里且有未保存的改动：先保存它，或关掉那个标签页，再点一次".into());
            }
            error
        })
    }

    /// Whether the file answers anything at all: without an answer it is the blank manual it starts
    /// as, and 清除全部重来 has nothing left to take away.
    pub fn filled(&self) -> bool {
        self.project.filled()
            || !self.overwrite.is_empty()
            || !self.schema_overwrite.is_empty()
            || !self.moved.is_empty()
            || !self.rows.is_empty()
    }

    /// The most specific enabled row covering a module: `common` stands for `common/common-all` until a
    /// row names that one. This is the row that decides where the module is *sent* — its project, and the
    /// directories a run starts from.
    pub fn row_for(&self, module: &str) -> Option<&Row> {
        self.rows
            .iter()
            .filter(|row| row.enabled && Self::covers(&row.module, module))
            .max_by_key(|row| row.module.chars().count())
    }

    /// The row naming a module itself, not one covering it from above. Whether an upload has anything to
    /// ask is decided by this row alone: a parent's row points the subtree at a project and a starting
    /// directory, and the questions for the module below it still go out. Read it the same in the run,
    /// in what a headless upload reports as owed, and in the table and the agent's list, or a module is
    /// shown a destination that the next upload asks about anyway.
    pub fn own_row(&self, module: &str) -> Option<&Row> {
        self.rows.iter().find(|row| row.enabled && row.module == module)
    }

    /// Whether a module has placed itself.
    pub fn placed(&self, module: &str) -> bool {
        self.own_row(module).is_some()
    }

    /// Whether a row speaks for a module: its own name, or a module above it in the tree. An empty
    /// name is the fallback row.
    pub fn covers(module: &str, of: &str) -> bool {
        module.is_empty() || module == of || of.starts_with(&format!("{module}/"))
    }

    /// The row that carries a module's own answers: an exact match, or a new one at the end. The
    /// covering row of a parent module is not it — an answer for one module must not answer for its
    /// siblings.
    pub fn row_mut(&mut self, module: &str) -> &mut Row {
        if let Some(at) = self.rows.iter().position(|row| row.module == module) {
            return &mut self.rows[at];
        }
        self.rows.push(Row { enabled: true, module: module.to_string(), ..Default::default() });
        self.rows.last_mut().expect("just pushed")
    }

    /// The file as it is written out: the short manual, then what this project answered.
    pub fn text(&self) -> String {
        let mut out = String::from(HEADER);
        let mut named = |key: &str, cell: &Cell| {
            if cell.filled() {
                out.push_str(&entry(key, &cell.value, &cell.named));
            }
        };
        named("project", &self.project);
        for (key, value) in
            [("overwrite", &self.overwrite), ("schema-overwrite", &self.schema_overwrite), ("moved", &self.moved)]
        {
            if !value.is_empty() {
                out.push_str(&entry(key, value, ""));
            }
        }
        for row in &self.rows {
            out.push_str("\n[[module]]\n");
            out.push_str(&entry("module", &row.module, ""));
            out.push_str(&entry("enabled", &row.enabled.to_string(), ""));
            let mut named = |key: &str, cell: &Cell| {
                if cell.filled() {
                    out.push_str(&entry(key, &cell.value, &cell.named));
                }
            };
            named("project", &row.project);
            named("apifox-module", &row.apifox_module);
            named("folder", &row.folder);
            named("schema-folder", &row.schema_folder);
            named("branch", &row.branch);
        }
        out
    }

    /// Reads the file back. Every complaint names its line: the person who made the typo is reading it.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let mut map = Self::default();
        let mut rows: Vec<Row> = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = number(index + 1);
            let head = raw.trim_start();
            let Some((key, value, comment)) = field(raw) else {
                if head.starts_with("[[module]]") {
                    rows.push(Row { enabled: true, ..Default::default() });
                } else if head.starts_with('[') {
                    return Err(line("这个插件只写 [[module]] 块，别的表不管用"));
                }
                continue;
            };
            let key = key.to_lowercase().replace('_', "-");
            let cell = Cell { value: read_value(&key, &value, &line)?, named: comment };
            let row = rows.last_mut();
            match (row, key.as_str()) {
                (None, "project") => map.project = cell,
                (None, "overwrite") => map.overwrite = cell.value,
                (None, "schema-overwrite") => map.schema_overwrite = cell.value,
                (None, "moved") => map.moved = cell.value,
                (None, other) => {
                    return Err(line(&format!("上面没有「{other}」这一项：只认 {} 的", TOP_KEYS.join("、"))));
                }
                (Some(row), "enabled") => row.enabled = cell.value == "true",
                (Some(row), "module") => row.module = cell.value,
                (Some(row), other) => {
                    let Some(target) = row.cell(other) else {
                        return Err(line(&format!(
                            "[[module]] 里没有「{other}」这一项：只认 {} 的",
                            Row::KEYS.join("、")
                        )));
                    };
                    *target = cell;
                }
            }
        }
        map.rows = rows;
        Ok(map)
    }
}

/// A line's complaint, with the line number a person can jump to.
fn number(at: usize) -> impl Fn(&str) -> String {
    move |said| format!("第 {at} 行：{said}")
}

/// A written line: `key = "value"`, the name it was read as lined up after it.
fn entry(key: &str, value: &str, named: &str) -> String {
    let shown = match value {
        "true" | "false" => value.to_string(),
        digits if digits.chars().all(|c| c.is_ascii_digit()) && !digits.is_empty() => format!("\"{digits}\""),
        other => format!("\"{}\"", other.replace('\\', "\\\\").replace('"', "\\\"")),
    };
    let line = format!("{key} = {shown}");
    match named.trim() {
        "" => format!("{line}\n"),
        named => format!("{line:<34}# {named}\n"),
    }
}

/// A line's key, its value as written, and the comment behind it — quotes respected, so a folder
/// named `a#b` stays one value. `None` is a line that assigns nothing: blank, a comment, a block.
fn field(line: &str) -> Option<(String, String, String)> {
    let chars: Vec<char> = line.chars().collect();
    let mut quote: Option<char> = None;
    let mut equals = None;
    let mut comment = None;
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        match quote {
            // A backslash inside a double-quoted value takes the character after it along.
            Some('"') if c == '\\' => at += 1,
            Some(mark) if c == mark => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' => {
                comment = Some(at);
                break;
            }
            None if c == '=' && equals.is_none() => equals = Some(at),
            None => {}
        }
        at += 1;
    }
    let equals = equals?;
    let key = chars[..equals].iter().collect::<String>().trim().to_string();
    if key.is_empty() || key.chars().any(char::is_whitespace) {
        return None;
    }
    let until = comment.unwrap_or(chars.len());
    let value = chars[equals + 1..until].iter().collect::<String>().trim().to_string();
    let comment = comment.map(|at| chars[at + 1..].iter().collect::<String>().trim().to_string());
    Some((key, value, comment.unwrap_or_default()))
}

/// The value a key was given: quoted text, a bare id, or `true`/`false`. An unquoted path is almost
/// always a missing pair of quotes, and saying so beats reading `后端/订单` as a word.
fn read_value(key: &str, raw: &str, line: &dyn Fn(&str) -> String) -> Result<String, String> {
    if raw.is_empty() {
        return Err(line(&format!("「{key}」后面没有值")));
    }
    let mark = raw.chars().next().expect("a value");
    if !matches!(mark, '"' | '\'') {
        let known = matches!(raw, "true" | "false") || raw.chars().all(|c| c.is_ascii_digit());
        return match known {
            true => Ok(raw.to_string()),
            false => Err(line(&format!("「{key}」的值 {raw} 要用引号括起来：{key} = \"{raw}\""))),
        };
    }
    let Some(body) = raw.strip_prefix(mark).and_then(|rest| rest.strip_suffix(mark)) else {
        return Err(line(&format!("「{key}」的引号没有配对")));
    };
    if mark == '\'' {
        return Ok(body.to_string());
    }
    // A double-quoted value answers \n, \t and an escaped quote or backslash; anything else after a
    // backslash is kept as written, since a Windows path is the common case.
    let mut out = String::new();
    let mut body = body.chars();
    while let Some(c) = body.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match body.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    Ok(out)
}

/// What a file the plugin writes begins with: enough of a manual that the answers can be fixed
/// without opening the IDE's docs.
const HEADER: &str = concat!(
    "# code2api：这个工程的接口传到 Apifox 的哪里。上传时问过一遍就写在这里。\n",
    "# 可以直接改，下次上传就按改后的走；删掉这个文件，这台机器若记得本仓库上次的去处（按 Git 远端认，\n",
    "# 另一个克隆答过也算），会先沿用那份答案——彻底重来用设置页或工具菜单里的「清除全部重来」。\n",
    "# project 那格新写一个 ID 只代表想去那儿，不代表这台机器上有人同意过。AI 从外面调的上传只发确认过的\n",
    "# 落点：先在 IDE 里手动传一次，或用「code2api: 选择上传到哪个 Apifox 项目」认下那个项目。\n",
    "# 每格写 ID 或写 Apifox 里显示的名字都行（名字下次上传去它的列表里对出 ID）；留空 = 上传时问你。\n",
    "#\n",
    "# 全工程共用：\n",
    "#   project          Apifox 项目 ID（网页版 项目设置 里能看到）\n",
    "#   overwrite        匹配到相同接口时     AUTO_MERGE 智能合并 / OVERWRITE_EXISTING 覆盖所有字段 /\n",
    "#                                         KEEP_EXISTING 不导入 / CREATE_NEW 保留两者\n",
    "#   schema-overwrite 匹配到相同数据模型时（同上四种）\n",
    "#   moved            接口位置改变时       KEEP 不移动 / MOVE 移动到对应目录\n",
    "#\n",
    "# 按代码模块各来一份（写在下面的 [[module]] 块里，行管着它下面的子模块）：\n",
    "#   module           模块名（如 mall-order、common/common-all）或控制器 Javadoc 里 @module 的名字\n",
    "#   enabled          关掉这一行，这个模块回到上传时问你\n",
    "#   project          这一行传到另一个 Apifox 项目时写在这里（ID 或名字）；留空跟着上面那格。\n",
    "#                    写了之后，这一行的目录和分支都去那个项目的列表里对\n",
    "#   apifox-module、folder（接口目录）、schema-folder（数据模型目录）、branch\n",
    "\n",
);

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Mapping {
        Mapping::parse(text).unwrap_or_else(|said| panic!("{said}"))
    }

    #[test]
    fn reads_the_answers_a_upload_writes() {
        let map = Mapping {
            project: Cell { value: "1024".into(), named: "宠物店ERP".into() },
            overwrite: "AUTO_MERGE".into(),
            moved: "MOVE".into(),
            rows: vec![Row {
                module: "mall-order".into(),
                folder: Cell { value: "6492412".into(), named: "后端/订单".into() },
                branch: Cell { value: "开发分支".into(), ..Default::default() },
                ..Default::default()
            }],
            ..Default::default()
        };
        let back = parsed(&map.text());
        assert_eq!(map, back);
    }

    #[test]
    fn reads_a_file_written_by_hand() {
        let map = parsed(
            "# 手写的\nproject = 2048   # 演示项目\noverwrite = \"KEEP_EXISTING\"\n\n[[module]]\n\
             module = 'common'\nfolder = \"后端/公共\"\nenabled = false\n",
        );
        assert_eq!(map.project.value, "2048");
        assert_eq!(map.project.named, "演示项目");
        assert_eq!(map.overwrite, "KEEP_EXISTING");
        assert_eq!(map.rows.len(), 1);
        assert_eq!(map.rows[0].module, "common");
        assert!(!map.rows[0].enabled);
        assert_eq!(map.rows[0].folder.value, "后端/公共");
    }

    #[test]
    fn the_row_that_answers_a_module_is_the_most_specific_one() {
        let map =
            parsed("[[module]]\nmodule = \"\"\nfolder = \"根\"\n[[module]]\nmodule = \"common\"\nfolder = \"公共\"\n");
        assert_eq!(map.row_for("common/common-all").unwrap().folder.value, "公共");
        assert_eq!(map.row_for("mall-order").unwrap().folder.value, "根");
        assert!(map.row_for("x").unwrap().module.is_empty());
    }

    #[test]
    fn a_switched_off_row_answers_for_nobody() {
        let map = parsed("[[module]]\nmodule = \"mall-order\"\nenabled = false\nfolder = \"订单\"\n");
        assert!(map.row_for("mall-order").is_none());
    }

    #[test]
    fn an_unknown_key_names_its_line() {
        let said = Mapping::parse("project = 1\n[[module]]\nmodule = \"a\"\nshedule = \"b\"\n").unwrap_err();
        assert_eq!(
            said,
            "第 4 行：[[module]] 里没有「shedule」这一项：只认 enabled、module、project、apifox-module、folder、schema-folder、branch 的"
        );
    }

    #[test]
    fn a_path_left_unquoted_says_so() {
        let said = Mapping::parse("folder = 后端/订单\n").unwrap_err();
        assert!(said.contains("要用引号括起来"), "{said}");
    }

    #[test]
    fn a_hash_inside_quotes_is_part_of_the_name() {
        let map = parsed("project = \"a#b\"  # 注释\n");
        assert_eq!(map.project.value, "a#b");
        assert_eq!(map.project.named, "注释");
    }

    #[test]
    fn a_covering_row_points_a_module_somewhere_without_placing_it() {
        let map = parsed("[[module]]\nmodule = \"common\"\nproject = \"2048\"\nfolder = \"公共\"\n");
        // The project is the parent's to give, and the directory is the module's to choose: `row_for`
        // finds the row that decides where a batch is sent, `own_row` the one that says nobody needs
        // to be asked.
        assert_eq!(map.row_for("common/common-all").unwrap().project.value, "2048");
        assert!(map.own_row("common/common-all").is_none());
        assert!(!map.placed("common/common-all"));
        assert!(map.placed("common"));
    }

    #[test]
    fn an_answer_lands_on_its_own_row_not_a_parent() {
        let mut map = parsed("[[module]]\nmodule = \"common\"\nfolder = \"公共\"\n");
        map.row_mut("common/common-all").folder.set("公共/全部", "common-all");
        assert_eq!(map.rows.len(), 2);
        assert_eq!(map.rows[0].folder.value, "公共");
        assert_eq!(map.rows[1].module, "common/common-all");
        assert_eq!(map.row_for("common/common-all").unwrap().folder.value, "公共/全部");
    }
}
