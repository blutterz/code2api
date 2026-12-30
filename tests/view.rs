//! The table as the IDE drives it: a click arrives, the answer file is rewritten, and 撤销 hands back
//! what the last write replaced. Read off the file rather than off what the view says it did — a person
//! who loses rows wants to know the answers are still there.

use code2api::Code2Api;
use code2api::mapping::PATH;
use code2api::view;
use openidea_plugin::views::{Body, ViewEvent, Views};
use openidea_plugin::{Plugin, host, mock::MockHost};

const SCOPE: &str = "/home/dev/shop";
const GRANTED: &[&str] = &["project.read", "project.write", "storage", "secrets", "vcs.read", "net:api.apifox.com"];

/// Where a first manual upload leaves the file: the whole-project answers, and two modules with their
/// directories already pinned to ids, so nothing here needs Apifox's lists to be answered.
const ANSWERED: &str = "project = \"1024\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\n\
                        moved = \"KEEP\"\n\n[[module]]\nmodule = \"core\"\nfolder = \"7001\"\n\
                        schema-folder = \"501\"\n\n[[module]]\nmodule = \"api\"\nproject = \"2048\"\n\
                        folder = \"7002\"\nschema-folder = \"501\"\n";

fn table() -> MockHost {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    let token = code2api::apifox::server_secret_name("https://api.apifox.com").unwrap();
    mock.set_secret(&token, "tok-1");
    mock.add_file(PATH, ANSWERED);
    mock
}

/// The file as it now stands in the project — what the next upload reads.
fn written() -> String {
    host::project_of(SCOPE).expect("the project is open").read_file(PATH).expect("the file is there")
}

fn click(plugin: &mut Code2Api, mock: &MockHost, event: ViewEvent) {
    plugin.handle(view::ID, event, &mock.invocation()).expect("the table takes the click");
}

fn said(plugin: &mut Code2Api, mock: &MockHost) -> String {
    plugin.render(view::ID, None, &mock.invocation()).expect("the table renders").status.unwrap_or_default()
}

/// The rows as the panel would show them when someone finally looks at it. The mock records a refresh
/// instead of rendering, which is exactly the case a hidden panel is.
fn shown(plugin: &mut Code2Api, mock: &MockHost) -> String {
    let view = plugin.render(view::ID, None, &mock.invocation()).expect("the table renders");
    let Body::Other { data, .. } = &view.body else { panic!("the table renders as a table: {:?}", view.body) };
    data.clone()
}

/// The click that costs the most: 清除全部重来 empties the file, and one more click puts every row back
/// with the ids it held. The line says the machine's own memory does not come along, because it does not.
#[test]
fn a_cleared_table_gives_its_rows_back_to_the_undo_button() {
    let mock = table();
    let mut plugin = Code2Api::default();

    click(&mut plugin, &mock, ViewEvent::Button("clear".into()));
    let blank = written();
    assert!(!blank.contains("\nmodule = "), "清除全部重来 really emptied the file: {blank}");
    assert!(said(&mut plugin, &mock).contains("已清空"), "and said so");

    click(&mut plugin, &mock, ViewEvent::Button("undo".into()));
    let back = written();
    assert!(
        back.contains("module = \"core\"")
            && back.contains("module = \"api\"")
            && back.contains("folder = \"7001\"")
            && back.contains("project = \"2048\""),
        "both rows come back with the answers they held: {back}"
    );
    let line = said(&mut plugin, &mock);
    assert!(line.contains("已撤销：2 行"), "{line}");
    assert!(line.contains("按 Git 远端记住的那份回不来"), "the one thing undo cannot bring back is named: {line}");

    // One snapshot, taken once: a second click says so instead of trading the file back and forth.
    click(&mut plugin, &mock, ViewEvent::Button("undo".into()));
    assert_eq!(written(), back);
    assert!(said(&mut plugin, &mock).contains("没有可撤销的改动"));
}

/// A row deleted from the table is the likelier mistake, and the same button. The old content is still
/// what the file held, so the answers the other rows carry are untouched.
#[test]
fn a_deleted_row_comes_back_whole() {
    let mock = table();
    let mut plugin = Code2Api::default();

    click(&mut plugin, &mock, ViewEvent::DeleteRows(vec![1]));
    let cut = written();
    assert!(cut.contains("module = \"core\"") && !cut.contains("module = \"api\""), "{cut}");
    assert!(said(&mut plugin, &mock).contains("撤销上一次改动"), "the line under the table points at the button");

    click(&mut plugin, &mock, ViewEvent::Button("undo".into()));
    let back = written();
    assert!(back.contains("module = \"core\"") && back.contains("module = \"api\""), "{back}");
    assert!(back.contains("folder = \"7002\""), "the deleted row returns with its own directory: {back}");
    assert_eq!(back.matches("\n[[module]]").count(), 2, "the header's own mention is not a row");
}

/// The table's own repaint is the one thing that cannot be trusted to arrive: a panel on another tab
/// keeps what the last write handed it until someone looks. Clearing must not be shown as the rows the
/// file no longer holds.
#[test]
fn a_clear_after_a_render_that_never_came_shows_the_emptied_file() {
    let mock = table();
    let mut plugin = Code2Api::default();

    // A write while nobody was watching the panel: its copy of the rows waits for a render that does
    // not come, and then the clear happens underneath it.
    click(&mut plugin, &mock, ViewEvent::DeleteRows(vec![1]));
    click(&mut plugin, &mock, ViewEvent::Button("clear".into()));
    assert!(!written().contains("\nmodule = "), "the file really went empty");

    let seen = shown(&mut plugin, &mock);
    assert!(
        !seen.contains("core") && !seen.contains("api"),
        "the table shows the file, not what an earlier write left pending: {seen}"
    );
}
/// The same clear reached from the settings page or the command palette instead of the table: whichever
/// door it came in, the rows have a way back.
#[test]
fn clearing_from_the_settings_page_leaves_the_same_way_back() {
    let mock = table();
    let mut plugin = Code2Api::default();
    plugin.run_command("forget", &mock.invocation(), None).expect("the command runs");
    assert!(!written().contains("\nmodule = "), "and it really cleared the file");
    assert!(
        mock.refreshed_views().iter().any(|one| one == view::ID),
        "a table left showing the rows the command dropped is a table nobody trusts: {:?}",
        mock.refreshed_views()
    );

    click(&mut plugin, &mock, ViewEvent::Button("undo".into()));
    assert!(written().contains("module = \"core\""), "the table's 撤销 is the way back from there too");
}

/// A write hands the next render its own rows because the repaint can arrive before the file does. That
/// is only honest while the file is the one that write left: a hand edit, a 本地历史 restore, or another
/// window's upload has to win, or the table goes on showing answers nobody wrote.
#[test]
fn a_pending_answer_gives_way_to_a_file_someone_else_moved() {
    let mock = table();
    let mut plugin = Code2Api::default();

    // The edit lands and the panel is never redrawn, so its copy of the rows is still owed to a render.
    click(&mut plugin, &mock, ViewEvent::DeleteRows(vec![1]));
    assert!(!written().contains("module = \"api\""), "the write itself went through");

    // Underneath it, the file is put back the way it read — by hand, or from 本地历史.
    mock.add_file(PATH, ANSWERED);

    let seen = shown(&mut plugin, &mock);
    assert!(seen.contains("api"), "the table shows what the file holds now, not the frame an older write left: {seen}");
}

/// The answers come off the disk, so the file has to be understood as an editor saves it — with a
/// byte-order mark and CRLF endings, neither of which the host's own text read used to hand over. A file
/// read as garbage is a table read as empty, which is what 文件没问题，表格对不上 looks like from here.
#[test]
fn a_file_saved_with_a_bom_and_windows_endings_still_shows_its_rows() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    mock.add_file(PATH, &format!("\u{feff}{}", ANSWERED.replace('\n', "\r\n")));

    let seen = shown(&mut Code2Api::default(), &mock);
    assert!(seen.contains("core") && seen.contains("api"), "both rows of the file show: {seen}");
}

/// The case that reads as 表格对不上: the answer file is open in an editor, and the host lets that
/// buffer answer a read instead of the file. The table then shows the text as of whenever the file was
/// opened, over writes that landed on disk — and a file whose editor holds unsaved changes cannot be
/// written at all, so the click says that instead of painting an answer nobody wrote.
#[test]
fn an_open_editor_on_the_answer_file_does_not_speak_for_the_file() {
    let mock = table();
    let stale = ANSWERED.replace("7001", "6001");
    mock.open_editor(&format!("{SCOPE}/{PATH}"), "text", &stale, &[]);

    let mut plugin = Code2Api::default();
    click(&mut plugin, &mock, ViewEvent::DeleteRows(vec![1]));

    let line = said(&mut plugin, &mock);
    assert!(line.contains("编辑器"), "the refusal is said as the thing to do, not a host sentence: {line}");
    let seen = shown(&mut plugin, &mock);
    assert!(
        seen.contains("core") && seen.contains("api") && seen.contains("7001") && !seen.contains("6001"),
        "and the table keeps showing the file rather than the buffer open over it: {seen}"
    );
}
