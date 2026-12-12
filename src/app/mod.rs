use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime},
};

use anyhow::Result;
use ratatui_image::picker::Picker;

use crate::{
    database::controller::DatabaseController,
    editor::{OpenFile, SearchState},
    git::{ChangeArea, ExplorerChanges, FileStatus, LineMark, controller::GitController},
    terminal::{Terminals, tmux_prefix},
    update::{Notes, UpdateState, Updater, Welcome, deps, notes_since},
};

mod archive;
mod arrange;
mod blame;
mod code;
mod debugging;
mod diagram;
mod editing;
mod explorer;
mod finder;
mod input;
mod intellisense;
mod keys;
mod layout;
mod marks;
mod modal;
mod motion;
mod report;
mod requests;
mod session;
mod tasks;
mod tools;
mod tree;

pub use archive::{ArchiveDialog, ArchiveStep};
pub use code::{ActionMenu, EditPreview, RenameBox};
pub use debugging::{DebugConfirm, DebugInput, DebugInputKind, DebugTarget};
#[cfg(test)]
pub use editing::LICENSES;
pub use editing::{ReplacePlan, folders_line};
pub use explorer::{
    EntryAction, EntryMenu, FileEntry, FolderCount, Kind, NamePrompt, PropertiesDialog, grouped,
    human_size,
};
pub use finder::{FINDER_ROWS, Finder, FinderMode, FinderRow};
pub use intellisense::{Completion, PreviewRow, SHOWN_ITEMS, goal_names};
pub use keys::{Action, KeyEditor, Keymap};
use layout::{Divider, TabDrag, inner_size};
pub use layout::{
    DropZone, Focus, NotesFilter, Overlay, Panel, PanelDrag, Regions, Split, SplitDirection,
    TabBar, TerminalSelection, Tile, video_areas,
};
#[cfg(test)]
pub use modal::modal_for_tests;
pub(crate) use motion::AppMotion;
#[cfg(test)]
pub(crate) use motion::NOTICE_LIFE;
pub use report::{Field as ReportField, ReportDialog};
pub use tasks::{Dependencies, HelpTab, Setup};
pub use tools::{SettingsTab, ToolsTab, open_in_browser};
pub use tree::ExplorerAction;

/// How often the open files and the Explorer are compared with the disk.
const WATCH_INTERVAL: Duration = Duration::from_secs(1);
/// How soon after an edit the Git marks of the editor's margin are read again (F34).
const MARKS_INTERVAL: Duration = Duration::from_millis(250);

/// The Git marks of the lines of the open files (F34): by file, the edit count they were read
/// at and each row's mark.
pub type LineMarks =
    std::collections::HashMap<PathBuf, (u64, std::collections::HashMap<usize, LineMark>)>;

/// The bottom terminal opens up to three shells, each in a tab; the right one always has two
/// (F04, Q59).
pub const BOTTOM_TERMINALS: usize = 3;
pub const RIGHT_TERMINALS: usize = 2;

/// Pages of the first-start tutorial (`ui::overlays` writes them).
pub const TUTORIAL_STEPS: usize = 7;

/// Nerd Fonts glyphs by their `nerd_fonts` name. Copied instead of `NerdFonts::load()`, which
/// reads its table at runtime from the build machine's cargo registry and panics on every other
/// machine (ERRORS.md E10); a test keeps them equal to the crate's table.
const ICONS: [(&str, char); 6] = [
    ("custom-folder", '\u{e5ff}'),
    ("dev-git_branch", '\u{e725}'),
    ("custom-folder_open", '\u{e5fe}'),
    ("dev-terminal", '\u{e795}'),
    ("fa-columns", '\u{f0db}'),
    ("fa-bars", '\u{f0c9}'),
];

pub struct App {
    pub root: PathBuf,
    pub entries: Vec<FileEntry>,
    pub selected_entry: usize,
    pub explorer_scroll: usize,
    /// The columns the Explorer is scrolled sideways by (F01).
    pub explorer_scroll_x: usize,
    /// The file of the active tab the Explorer last revealed (F01).
    revealed: Option<PathBuf>,
    /// A folder's rows on their way in or out (`ROWS`).
    pub explorer_rows: Option<tree::RowsMotion>,
    /// What Ctrl+Z in the Explorer undoes (R14).
    file_undo: Option<tree::FileUndo>,
    /// The entries marked with Shift or Ctrl (F01).
    pub marked: std::collections::BTreeSet<PathBuf>,
    /// The text typed after `/` in the Explorer (F01).
    pub explorer_filter: Option<String>,
    /// Where a dragged entry moves after the question (F01).
    pub move_into: Option<PathBuf>,
    /// The row a drag in the Explorer started on.
    entry_drag: Option<usize>,
    /// The project's `.gitignore`, read with the tree: what it names is drawn dim (F01).
    pub gitignore: Option<ignore::gitignore::Gitignore>,
    /// `I` in the Explorer: whether ignored entries are drawn dim.
    pub dim_ignored: bool,
    /// Open a file by its name, or the command palette (F41).
    pub finder: Option<Finder>,
    /// The text of the Go to line box (TODO 2.2.2).
    pub go_to_line: Option<String>,
    /// A replace in the workspace waiting for Enter (TODO 2.1.3).
    pub replace_plan: Option<ReplacePlan>,
    /// A file with edits not saved that changed on disk, and its comparison (TODO 2.2.6).
    pub disk_prompt: Option<PathBuf>,
    pub disk_compare: Option<Vec<String>>,
    /// Two files side by side (`Alt+D`, TODO 5.2.6).
    pub comparison: Option<editing::Comparison>,
    /// The last click in the text: when, where and how many in a row (TODO 2.2.4).
    last_click: Option<(Instant, (u16, u16), u8)>,
    /// Open tabs whose files another program deleted, said once (TODO 2.2.5).
    deleted_tabs: std::collections::HashSet<PathBuf>,
    /// Code Intelligence of TODO 3.2.1: the rename box, the code actions, the signature at the
    /// cursor and edits waiting for Enter.
    pub rename: Option<RenameBox>,
    pub action_menu: Option<ActionMenu>,
    pub signature: Option<code::Signature>,
    pub edit_preview: Option<EditPreview>,
    /// A command chosen in the palette runs without the keys of a panel.
    from_palette: bool,
    /// The debugger's box, the options of each breakpoint and the launch waiting for Enter
    /// (TODO 3.2.2).
    pub debug_input: Option<DebugInput>,
    pub breakpoint_options: std::collections::HashMap<(PathBuf, usize), crate::debug::Breakpoint>,
    pub debug_confirm: Option<DebugConfirm>,
    pub open_files: Vec<OpenFile>,
    pub active_tab: Option<usize>,
    pub focus: Focus,
    pub show_explorer: bool,
    pub show_bottom_terminal: bool,
    pub show_right_terminal: bool,
    pub show_database: bool,
    pub database: DatabaseController,
    pub show_git: bool,
    pub git: GitController,
    /// How the window is shared (F39) and the length of each panel in either direction.
    pub tiles: Tile,
    /// One panel over the whole window (`Ctrl+M`) and the Layouts dialog (TODO 5.2.3).
    pub maximized: Option<Panel>,
    pub layout_menu: Option<arrange::LayoutMenu>,
    pub explorer_width: u16,
    pub explorer_height: u16,
    pub right_terminal_width: u16,
    pub right_terminal_height: u16,
    pub bottom_terminal_width: u16,
    pub bottom_terminal_height: u16,
    pub bottom_terminal: Terminals,
    pub right_terminal: Terminals,
    /// Text chosen with the mouse in a terminal, and whether the mouse still holds it (Q57).
    pub terminal_selection: Option<TerminalSelection>,
    terminal_dragging: bool,
    /// The key of each command (F29), where the changed ones are kept, and what Help does
    /// with them.
    pub keys: Keymap,
    keys_path: Option<PathBuf>,
    pub key_editor: KeyEditor,
    pub regions: Regions,
    pub status: String,
    pub should_quit: bool,
    pub overlay: Overlay,
    pub search: Option<SearchState>,
    /// The Explorer's right-click menu and the name it asks for (F01).
    pub entry_menu: Option<EntryMenu>,
    pub name_prompt: Option<NamePrompt>,
    /// The Properties dialog of an Explorer entry (F30).
    pub properties: Option<PropertiesDialog>,
    /// Extracting or compressing from the Explorer's menu (F50).
    pub archive: Option<ArchiveDialog>,
    /// «Report issue» from About (F53).
    pub report: Option<report::ReportDialog>,
    pub splash_visible: bool,
    pub motion: AppMotion,
    pub updater: Updater,
    /// The tutorial or what's new, shown once the splash is gone (F17, F18).
    pub welcome: Welcome,
    pub tutorial_step: usize,
    /// The notes What's new lists: every version since the one that ran before.
    pub notes: Vec<&'static Notes>,
    /// The notes dialog shows every version (About's Release notes) and which of its notes.
    pub all_notes: bool,
    pub notes_filter: NotesFilter,
    /// The first row of a dialog taller than the screen (Help, What's new).
    pub overlay_scroll: u16,
    /// Text copied in the editor, for `main` to hand to the terminal (OSC 52).
    pub clipboard: Option<String>,
    /// Breakpoints by file (rows from 0), the build running before a debug session and the
    /// session (F27).
    pub breakpoints: std::collections::HashMap<PathBuf, std::collections::BTreeSet<usize>>,
    debug_build: Option<Receiver<crate::debug::Built>>,
    pub debug: Option<crate::debug::Session>,
    /// The language servers (F26), the suggestions open under the cursor and when the edited
    /// text last went to the servers.
    pub lsp: crate::lsp::Lsp,
    /// Whether the code of this folder may run: language servers, the debugger and the
    /// commands of the project (F45). None until the user is asked, the first time one of
    /// them is needed; kept with the session of the folder.
    pub trust: Option<bool>,
    pub completion: Option<Completion>,
    /// Code Intelligence (F31): the hover waited for, asked or shown, the Peek box and the
    /// places left by going to a definition or a result, for Back.
    pub hover: Option<intellisense::Hover>,
    pub peek: Option<intellisense::Peek>,
    /// The word under the mouse while Ctrl is held: file, row, first and last column.
    pub link: Option<(usize, usize, usize, usize)>,
    pub back: Vec<(PathBuf, usize, usize)>,
    /// The answers beside the editor's menu (Q73) and the request a server is still to answer.
    pub menu_preview: Option<intellisense::MenuPreview>,
    waiting: Option<intellisense::Request>,
    /// A language server being installed (Q74), and how one is installed and watched here:
    /// `deps` outside the tests.
    pub server_watch: Option<intellisense::ServerWatch>,
    installs: fn(&str) -> Option<Vec<String>>,
    watcher: fn(&str) -> std::sync::mpsc::Receiver<()>,
    component_watcher: fn(
        &'static str,
        Vec<String>,
        crate::update::deps::Found,
    ) -> std::sync::mpsc::Receiver<crate::update::deps::Found>,
    /// Checks the tools of the Setup dialog, and whether this tmux can run the terminals; the
    /// tests answer themselves.
    setup_checker: fn(
        &[crate::update::deps::Component],
    ) -> std::sync::mpsc::Receiver<Vec<crate::update::deps::Found>>,
    tmux_usable: fn() -> bool,
    lsp_synced: Instant,
    /// F32: a command waiting for Enter, the projects of a monorepo to choose from, the one
    /// chosen, the commands already confirmed and whether a task may still be running.
    pub confirm: Option<tasks::Confirm>,
    pub project_choice: Option<tasks::ProjectChoice>,
    chosen_project: Option<PathBuf>,
    confirmed: std::collections::HashSet<String>,
    /// The last named task or test run, for `Alt+F8` (TODO 5.2.5): its title and line.
    last_task: Option<(String, String)>,
    task_running: bool,
    /// F33: Help's tab and the Dependencies tab.
    pub help_tab: tasks::HelpTab,
    pub dependencies: Option<tasks::Dependencies>,
    /// Help's Settings and Tools tabs (F52, F51).
    pub tabs: tools::HelpTabs,
    /// The last text copied here, for Ctrl+V when the system clipboard cannot be read.
    copied: Option<String>,
    /// The files and folders Copy or Cut (true) kept in the Explorer, for Paste.
    pub file_clipboard: Option<(Vec<PathBuf>, bool)>,
    /// When the open files and the folders on screen were last compared with the disk, and the
    /// modification times of those folders.
    watched: Instant,
    folders: Vec<Option<SystemTime>>,
    /// A large tree being read again on a thread (`follow_folders`).
    entries_reader: Option<Receiver<Vec<FileEntry>>>,
    /// What Git says changed in the project, for the Explorer's marks (F01), and the reading
    /// running in the background, one at a time.
    pub git_changes: ExplorerChanges,
    git_changes_reader: Option<Receiver<ExplorerChanges>>,
    /// The same for the lines of the open files, in the editor's margin (F34), and when it was
    /// last asked.
    pub line_marks: LineMarks,
    /// The blame of a file on screen, asked with `Alt+G` (TODO 4.1.6).
    pub blame: Option<(PathBuf, Vec<crate::git::Blame>)>,
    line_marks_reader: Option<Receiver<LineMarks>>,
    /// The repository's `.git` folder, when of a repository; the times of what a commit, a
    /// stage, a checkout or a fetch change; whether the Source Control is behind them (F35).
    git_dir: Option<PathBuf>,
    git_stamp: Vec<Option<SystemTime>>,
    git_moved: bool,
    line_marks_asked: Instant,
    /// A mouse drag that started in the editor text selects.
    selecting: bool,
    /// Where a drag over a 3D model was last: moving from there turns it.
    turning: Option<(u16, u16)>,
    /// The mouse holds a video's progress bar (F23).
    scrubbing: bool,
    /// The video tab fills the screen (`F`, F23).
    pub fullscreen: bool,
    /// Where each folder's state is kept, and this folder's as last written (F28).
    sessions: Option<PathBuf>,
    saved_session: Option<session::Session>,
    /// The last time the wheel turned a PDF page: one page per gesture, not per event.
    page_turned: Option<Instant>,
    pub split: Option<Split>,
    pub tab_bars: [TabBar; 2],
    tab_drag: Option<TabDrag>,
    splash_until: Instant,
    picker: Picker,
    drag: Option<Divider>,
    /// A panel held by its title (F39).
    pub panel_drag: Option<PanelDrag>,
    /// A button held in a terminal whose program asked for the mouse (F37).
    terminal_mouse: Option<(Focus, u8)>,
    /// The Setup dialog is waiting for the splash to end, and what it shows (F36).
    setup_due: bool,
    pub setup: Option<Setup>,
    /// Reading or editing (F48); the unit tests' app always edits unless a test turns it on.
    pub modal: modal::Modal,
    /// The diagram in the viewer (F49).
    pub diagram_view: Option<diagram::DiagramFocus>,
}

impl App {
    #[cfg(test)]
    pub fn new(root: PathBuf) -> Result<Self> {
        Self::with_picker(root, Picker::halfblocks(), false)
    }

    pub fn with_picker(root: PathBuf, picker: Picker, splash: bool) -> Result<Self> {
        let updater = Updater::new(crate::update::enabled());
        // Debug builds (tests, `cargo run`) never read or write the settings, like the updater.
        let settings = splash && !cfg!(debug_assertions) && !cfg!(test);
        // Without the tmux it needs, the terminals are the plain ones (F38).
        let tmux = settings && updater.tmux() && deps::tmux_usable();
        let sessions = |panel| tmux.then(|| tmux_prefix(&root, panel));
        let bottom_terminal = Terminals::new(&root, 1, sessions("bottom"));
        let right_terminal = Terminals::new(&root, RIGHT_TERMINALS, sessions("right"));
        let keys_path = keys::keys_path();
        let git = GitController::new(root.clone());
        let now = Instant::now();
        let welcome = if settings {
            updater.welcome()
        } else {
            Welcome::None
        };
        let setup_due = settings && {
            let tools = deps::own_tools(Self::all_components())
                .iter()
                .map(|component| component.program)
                .collect::<Vec<_>>();
            updater.setup_due(&tools, deps::on_path)
        };
        // A new installation or a new version says what it is missing; nothing is installed
        // without Enter (Q65).
        let missing = (welcome != Welcome::None)
            .then(Self::missing_message)
            .flatten();
        let lsp_root = root.clone();
        let mut app = Self {
            root,
            entries: Vec::new(),
            selected_entry: 0,
            explorer_scroll: 0,
            explorer_scroll_x: 0,
            revealed: None,
            explorer_rows: None,
            file_undo: None,
            marked: std::collections::BTreeSet::new(),
            explorer_filter: None,
            move_into: None,
            entry_drag: None,
            gitignore: None,
            dim_ignored: true,
            finder: None,
            go_to_line: None,
            replace_plan: None,
            disk_prompt: None,
            disk_compare: None,
            comparison: None,
            last_click: None,
            deleted_tabs: std::collections::HashSet::new(),
            rename: None,
            action_menu: None,
            signature: None,
            edit_preview: None,
            from_palette: false,
            debug_input: None,
            breakpoint_options: std::collections::HashMap::new(),
            debug_confirm: None,
            open_files: Vec::new(),
            active_tab: None,
            focus: Focus::Explorer,
            show_explorer: true,
            show_bottom_terminal: false,
            show_right_terminal: false,
            show_database: false,
            database: DatabaseController::new()?,
            show_git: false,
            git,
            tiles: Tile::default(),
            maximized: None,
            layout_menu: None,
            explorer_width: 30,
            explorer_height: 12,
            right_terminal_width: 42,
            right_terminal_height: 12,
            bottom_terminal_width: 42,
            bottom_terminal_height: 12,
            bottom_terminal,
            right_terminal,
            terminal_selection: None,
            terminal_dragging: false,
            keys: Keymap::load(keys_path.as_deref(), std::env::consts::OS),
            keys_path,
            key_editor: KeyEditor::default(),
            regions: Regions::default(),
            status: crate::settings::warning().unwrap_or("Ready").to_string(),
            should_quit: false,
            overlay: Overlay::None,
            search: None,
            entry_menu: None,
            name_prompt: None,
            properties: None,
            archive: None,
            report: None,
            splash_visible: splash,
            motion: AppMotion::new(now, splash),
            updater,
            welcome,
            tutorial_step: 0,
            notes: Vec::new(),
            all_notes: false,
            notes_filter: NotesFilter::All,
            overlay_scroll: 0,
            clipboard: None,
            confirm: None,
            project_choice: None,
            chosen_project: None,
            confirmed: std::collections::HashSet::new(),
            last_task: None,
            task_running: false,
            help_tab: tasks::HelpTab::default(),
            dependencies: None,
            tabs: tools::HelpTabs::default(),
            lsp: crate::lsp::Lsp::new(lsp_root, !cfg!(test)),
            // Debug builds keep no sessions: nothing to remember the answer in, so no question.
            trust: session::sessions_path().is_none().then_some(true),
            completion: None,
            hover: None,
            peek: None,
            link: None,
            back: Vec::new(),
            menu_preview: None,
            waiting: None,
            server_watch: None,
            installs: crate::update::deps::server_install,
            watcher: crate::update::deps::watch,
            component_watcher: crate::update::deps::watch_component,
            setup_checker: crate::update::deps::check,
            tmux_usable: crate::update::deps::tmux_usable,
            lsp_synced: now,
            breakpoints: Default::default(),
            debug_build: None,
            debug: None,
            copied: None,
            file_clipboard: None,
            watched: now,
            folders: Vec::new(),
            entries_reader: None,
            git_changes: ExplorerChanges::new(),
            git_changes_reader: None,
            line_marks: LineMarks::new(),
            blame: None,
            line_marks_reader: None,
            git_dir: None,
            git_stamp: Vec::new(),
            git_moved: false,
            line_marks_asked: now,
            selecting: false,
            turning: None,
            scrubbing: false,
            fullscreen: false,
            sessions: session::sessions_path(),
            saved_session: None,
            page_turned: None,
            split: None,
            tab_bars: [TabBar::default(); 2],
            tab_drag: None,
            splash_until: now + Duration::from_millis(1400),
            picker,
            drag: None,
            panel_drag: None,
            terminal_mouse: None,
            setup_due,
            setup: None,
            modal: modal::Modal::new(crate::settings::get().modal_editing && !cfg!(test)),
            diagram_view: None,
        };
        app.refresh_entries()?;
        app.restore_session()?;
        app.read_git_changes();
        if let Some(missing) = missing {
            app.status = missing;
        }
        Ok(app)
    }

    pub fn tick(&mut self) {
        self.tick_at(Instant::now());
    }

    pub fn tick_at(&mut self, now: Instant) {
        self.motion.tick(now);
        self.motion.sync_panels(
            self.show_explorer,
            self.show_bottom_terminal,
            self.show_right_terminal,
        );
        let tab = self.active_tab.and_then(|index| {
            self.open_files
                .get(index)
                .map(|file| (index, file.path.as_path()))
        });
        self.motion
            .sync_content(self.show_git, self.show_database, tab);
        // Menus open line by line, the focus is traced, a new message comes in (F08).
        let menu = self.entry_menu.is_some() || self.completion_view().is_some();
        self.motion.sync_menu(menu);
        self.motion.sync_focus(self.focus as u8);
        self.motion.sync_notice(&self.status);
        // The Explorer follows the active tab: its folders open and its row is selected.
        let active = tab.map(|(_, path)| path.to_path_buf());
        if active.is_some() && active != self.revealed {
            self.revealed.clone_from(&active);
            if let Some(path) = active {
                self.reveal(&path);
            }
        }
        if self.splash_visible && now >= self.splash_until && !self.motion.splash_closing() {
            self.motion.close_splash(now);
        }
        self.tick_terminal_clipboard();
        if self.splash_visible && self.motion.splash_closed() {
            self.splash_visible = false;
        }
        if self.overlay != Overlay::None && self.motion.overlay_closed() {
            self.overlay = Overlay::None;
        }
        if self.search.is_some() && self.motion.search_closed() {
            self.search = None;
        }
        if let Some(search) = &mut self.search {
            search.poll();
        }
        if let Some(finder) = &mut self.finder {
            finder.poll();
        }
        // Colours of long files arrive from their thread (TODO 2.1.10).
        for file in &mut self.open_files {
            file.tick_colours();
        }
        let due = self
            .open_files
            .iter()
            .enumerate()
            .filter(|(_, file)| file.autosave_due(now))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        for index in due {
            self.save_file(index);
        }
        // GIFs and videos move on, also in the pane that is not focused. Videos are half
        // blocks in every terminal, without its picture protocol (F23).
        for media in self
            .open_files
            .iter_mut()
            .filter_map(|file| file.media.as_mut())
        {
            media.tick(now);
        }
        if now.duration_since(self.watched) >= WATCH_INTERVAL {
            self.watched = now;
            self.watch_disk();
            self.save_session();
        }
        self.tick_properties();
        self.tick_archive();
        self.tick_entries();
        match self.git_changes_reader.as_ref().map(Receiver::try_recv) {
            Some(Ok(changes)) => {
                if changes != self.git_changes {
                    self.git_moved = true;
                }
                self.git_changes = changes;
                self.git_changes_reader = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.git_changes_reader = None,
            _ => {}
        }
        self.tick_line_marks(now);
        self.tick_dependencies();
        self.tick_lsp(now);
        self.tick_debug();
        self.database.tick_at(now);
        self.git.tick_at(now);
        self.panel_requests();
        self.sync_twins();
        self.tick_update();
    }

    /// Follows what other programs do to the project: open files read again (unless they have
    /// edits not saved yet, which stay, Q40) and the Explorer when a folder on screen changes.
    fn watch_disk(&mut self) {
        let mut prompt = None;
        for file in &mut self.open_files {
            // A file deleted by another program: its tab says so once, and keeps the text.
            if file.is_text() && !file.path.exists() {
                if self.deleted_tabs.insert(file.path.clone()) {
                    self.status = format!("{} was deleted: its text stays in the tab", file.name);
                }
                continue;
            }
            self.deleted_tabs.remove(&file.path);
            if !file.changed_on_disk() {
                continue;
            }
            self.status = if file.dirty {
                // The question waits for K, R or C; nothing is lost meanwhile (TODO 2.2.6).
                file.keep_edits();
                prompt = Some(file.path.clone());
                format!("{} changed on disk", file.name)
            } else {
                match file.reload() {
                    Ok(()) => format!("Reloaded {}", file.name),
                    Err(error) => error.to_string(),
                }
            };
        }
        if let Some(path) = prompt {
            self.ask_about_disk(path);
        }
        if self.folder_times() != self.folders
            && let Err(error) = self.follow_folders()
        {
            self.status = error.to_string();
        }
        // Edits and Git itself change the marks without touching the folders.
        self.read_git_changes();
        let stamp = self.git_stamp();
        if stamp != self.git_stamp {
            self.git_stamp = stamp;
            self.git_moved = true;
        }
        // The Source Control on screen follows commits and changes made elsewhere, never in
        // the middle of one of its own operations (F35).
        if self.git_moved && self.show_git && !self.git.operation {
            self.git_moved = false;
            self.git.follow();
        }
    }

    /// The times of the repository's `HEAD`, index, reflog and refs.
    fn git_stamp(&mut self) -> Vec<Option<SystemTime>> {
        if self.git_dir.is_none() {
            self.git_dir = self
                .root
                .ancestors()
                .map(|folder| folder.join(".git"))
                .find(|git| git.is_dir());
        }
        let Some(git) = &self.git_dir else {
            return Vec::new();
        };
        [
            "HEAD",
            "index",
            "logs/HEAD",
            "refs/heads",
            "packed-refs",
            "FETCH_HEAD",
        ]
        .iter()
        .map(|name| {
            std::fs::metadata(git.join(name))
                .and_then(|data| data.modified())
                .ok()
        })
        .collect()
    }

    /// Asks Git in the background what changed in the project (F01); a slow repository never
    /// holds the UI, and a reading still running is not doubled.
    fn read_git_changes(&mut self) {
        if self.git_changes_reader.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let root = self.root.clone();
        std::thread::spawn(move || sender.send(crate::git::explorer_changes(&root)));
        self.git_changes_reader = Some(receiver);
    }

    /// The Git marks of the open files' lines (F34): the reading that came, then another in
    /// the background after an edit (at most every `MARKS_INTERVAL`) and every
    /// `WATCH_INTERVAL` (a commit or a stage changes them too); one at a time.
    fn tick_line_marks(&mut self, now: Instant) {
        match self.line_marks_reader.as_ref().map(Receiver::try_recv) {
            Some(Ok(marks)) => {
                self.line_marks = marks;
                self.line_marks_reader = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.line_marks_reader = None,
            _ => {}
        }
        let since = now.saturating_duration_since(self.line_marks_asked);
        let edited = self.open_files.iter().any(|file| {
            file.is_text()
                && self
                    .line_marks
                    .get(&file.path)
                    .is_none_or(|(edits, _)| *edits != file.edits)
        });
        if self.line_marks_reader.is_some()
            || !(since >= WATCH_INTERVAL || edited && since >= MARKS_INTERVAL)
        {
            return;
        }
        self.line_marks_asked = now;
        // ponytail: every open file is compared again each second; only the ones on screen
        // if many big files make it slow.
        let files = self
            .open_files
            .iter()
            .filter(|file| file.is_text())
            .map(|file| (file.path.clone(), file.edits, file.text()))
            .collect::<Vec<_>>();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let marks = files
                .into_iter()
                .map(|(path, edits, text)| {
                    let marks = crate::git::line_marks(&path, &text);
                    (path, (edits, marks))
                })
                .collect();
            let _ = sender.send(marks);
        });
        self.line_marks_reader = Some(receiver);
    }

    /// Git's change of an Explorer entry: a file's own, or the strongest below a folder.
    pub fn git_change(&self, path: &std::path::Path) -> Option<(FileStatus, ChangeArea)> {
        let inside = path.strip_prefix(&self.root).ok()?;
        self.git_changes.get(inside).copied()
    }

    /// The modification times of the project folder and the folders open in the Explorer:
    /// they change when something in them is created, renamed or deleted.
    pub(super) fn folder_times(&self) -> Vec<Option<SystemTime>> {
        std::iter::once(&self.root)
            .chain(
                self.entries
                    .iter()
                    .filter(|entry| entry.expanded)
                    .map(|entry| &entry.path),
            )
            .map(|path| {
                std::fs::metadata(path)
                    .and_then(|data| data.modified())
                    .ok()
            })
            .collect()
    }

    /// Shows the update notice once nothing else is on screen; quits to install when the
    /// download is done (`main` installs and restarts).
    fn tick_update(&mut self) {
        self.updater.tick();
        if let UpdateState::Downloading {
            received,
            total: Some(total),
        } = self.updater.state
        {
            self.motion
                .sync_download((received as f64 / total.max(1) as f64) as f32);
        }
        let free = self.overlay == Overlay::None && !self.splash_visible && self.search.is_none();
        // First what makes SozoIDE better, then the tutorial or what's new (F36).
        if free && std::mem::take(&mut self.setup_due) {
            self.open_setup(deps::own_tools(Self::all_components()));
            return;
        }
        if free && self.welcome != Welcome::None {
            let overlay = match std::mem::replace(&mut self.welcome, Welcome::None) {
                Welcome::WhatsNew(seen) => {
                    self.notes = notes_since(&seen);
                    self.all_notes = false;
                    self.notes_filter = NotesFilter::All;
                    Overlay::WhatsNew
                }
                _ => Overlay::Tutorial,
            };
            self.tutorial_step = 0;
            self.open_overlay(overlay);
            return;
        }
        // A check asked for in About opens the notice in its place.
        let about = self.overlay == Overlay::About && !self.motion.overlay_closing();
        match self.updater.state {
            UpdateState::Available if free || about => {
                self.open_overlay(Overlay::Update);
            }
            UpdateState::Ready(_) => {
                self.flush_all_files();
                self.save_session();
                self.should_quit = true;
            }
            _ => {}
        }
    }

    /// Opens the repository in the browser, to contribute (About).
    pub fn open_repository(&mut self) {
        self.status = match opener(std::env::consts::OS, crate::branding::REPOSITORY)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(_) => format!("Opened {}", crate::branding::REPOSITORY),
            Err(error) => format!("Could not open the browser: {error}"),
        };
    }

    /// Copies `text` to the system clipboard: the tool of this system now and, from `main`,
    /// the terminal (OSC 52), which also reaches it over SSH.
    pub(super) fn copy(&mut self, text: String) {
        if !cfg!(test) {
            system_clipboard(text.clone());
        }
        self.status = format!("Copied {} characters", text.chars().count());
        self.copied = Some(text.clone());
        self.clipboard = Some(text);
    }

    /// Ctrl+R (F25): saves everything and types the command that runs `file` into the bottom
    /// terminal, which opens and takes the focus.
    pub(super) fn run_file(&mut self, file: PathBuf) {
        if !self.trusted(true) {
            return;
        }
        self.flush_all_files();
        let scratch = crate::storage::private_folder("run");
        let command = crate::run::command(
            &file,
            &self.root,
            std::env::consts::OS,
            crate::update::deps::on_path,
            &scratch,
        );
        match command {
            Ok(line) => {
                self.type_command(&line, format!("Running {}", file.display()), false);
            }
            Err(error) => self.status = error,
        }
    }

    /// The length `panel` takes along `direction` as it shows now: 0 while it is hidden, less
    /// while it comes or goes (F08).
    pub fn panel_length(&self, panel: Panel, direction: SplitDirection) -> u16 {
        let columns = direction == SplitDirection::Columns;
        let (length, shown) = match panel {
            Panel::Editor => return 1,
            Panel::Explorer => (
                if columns {
                    self.explorer_width
                } else {
                    self.explorer_height
                },
                self.motion.explorer(),
            ),
            Panel::RightTerminal => (
                if columns {
                    self.right_terminal_width
                } else {
                    self.right_terminal_height
                },
                self.motion.right_terminal(),
            ),
            Panel::BottomTerminal => (
                if columns {
                    self.bottom_terminal_width
                } else {
                    self.bottom_terminal_height
                },
                self.motion.bottom_terminal(),
            ),
        };
        crate::ui::scale_length(length, shown)
    }

    /// A divider moved: `value` cells for `panel` along `direction`.
    pub(super) fn set_panel_length(&mut self, panel: Panel, direction: SplitDirection, value: u16) {
        let columns = direction == SplitDirection::Columns;
        let value = if columns {
            value.clamp(18, 120)
        } else {
            value.clamp(4, 60)
        };
        match (panel, columns) {
            (Panel::Editor, _) => {}
            (Panel::Explorer, true) => self.explorer_width = value,
            (Panel::Explorer, false) => self.explorer_height = value,
            (Panel::RightTerminal, true) => self.right_terminal_width = value,
            (Panel::RightTerminal, false) => self.right_terminal_height = value,
            (Panel::BottomTerminal, true) => self.bottom_terminal_width = value,
            (Panel::BottomTerminal, false) => self.bottom_terminal_height = value,
        }
    }

    /// The text programs in the terminals put on the clipboard (OSC 52, F37).
    fn tick_terminal_clipboard(&mut self) {
        let copied = [&mut self.bottom_terminal, &mut self.right_terminal]
            .into_iter()
            .flat_map(Terminals::take_copied)
            .collect::<Vec<_>>();
        for text in copied {
            self.copy(text);
        }
    }

    /// The terminals of the panel `focus` names.
    pub fn terminals(&mut self, focus: Focus) -> &mut Terminals {
        if focus == Focus::RightTerminal {
            &mut self.right_terminal
        } else {
            &mut self.bottom_terminal
        }
    }

    /// Ctrl+V and Paste in the editor: the system clipboard, or the last text copied here.
    pub(super) fn paste_clipboard(&mut self) {
        let text = if cfg!(test) {
            None
        } else {
            system_clipboard_text()
        }
        .or_else(|| self.copied.clone());
        match text {
            Some(text) => self.editor_paste(&text),
            None => self.status = "The clipboard is empty".into(),
        }
    }

    /// The editor's right-click menu: Cut and Copy with a selection, Paste always (F02), then
    /// the questions to the language server about the symbol at the cursor (F31).
    pub(super) fn open_editor_menu(&mut self, position: (u16, u16)) {
        use crate::lsp::Goal;
        let Some(file) = self.active_tab.and_then(|index| self.open_files.get(index)) else {
            return;
        };
        let mut actions = Vec::new();
        if file.selection().is_some() {
            actions.extend([EntryAction::Cut, EntryAction::Copy]);
        }
        actions.push(EntryAction::Paste);
        actions.extend(
            [
                Goal::Definition,
                Goal::Peek,
                Goal::Declaration,
                Goal::TypeDefinition,
                Goal::Implementation,
                Goal::References,
            ]
            .map(EntryAction::Code),
        );
        self.entry_menu = Some(EntryMenu {
            target: file.path.clone(),
            actions,
            position,
            selected: 0,
            editor: true,
        });
        self.menu_preview = None;
    }

    /// Cut, Copy or Paste from the editor's menu.
    pub(super) fn editor_action(&mut self, action: EntryAction) {
        if matches!(action, EntryAction::Cut | EntryAction::Paste) && self.viewing() {
            return;
        }
        let Some(file) = self
            .active_tab
            .and_then(|index| self.open_files.get_mut(index))
        else {
            return;
        };
        let text = match action {
            EntryAction::Copy => file.selected_text(),
            EntryAction::Cut => {
                let text = file.selected_text();
                file.delete_selection();
                text
            }
            EntryAction::Paste => return self.paste_clipboard(),
            EntryAction::Code(goal) => return self.code_entry(goal),
            _ => None,
        };
        if let Some(text) = text {
            self.copy(text);
        }
    }

    pub fn icon(&self, name: &str) -> char {
        ICONS
            .iter()
            .find(|(icon, _)| *icon == name)
            .map_or(' ', |(_, glyph)| *glyph)
    }

    /// The video tab that fills the screen, if `F` asked for it and it is still on screen.
    pub fn fullscreen_video(&self) -> Option<usize> {
        self.active_tab
            .filter(|_| self.fullscreen && !self.show_git && !self.show_database)
            .filter(|_| self.overlay == Overlay::None && self.search.is_none())
            .filter(|index| {
                self.open_files
                    .get(*index)
                    .and_then(|file| file.media.as_ref())
                    .is_some_and(|media| media.video().is_some())
            })
    }

    /// A key or a button of a video: `F` fills the screen, the rest goes to the video.
    pub(super) fn control_video(&mut self, index: usize, control: crate::media::Control) {
        if control == crate::media::Control::Fullscreen {
            self.fullscreen = !self.fullscreen;
        } else if let Some(media) = self.open_files[index].media.as_mut() {
            media.control(control);
        }
    }

    pub fn open_file(&mut self, path: PathBuf) -> Result<()> {
        if let Some(index) = self.open_files.iter().position(|file| file.path == path) {
            if self.active_tab != Some(index) {
                self.flush_active_file();
                self.select_tab(index);
            }
            self.focus = Focus::Editor;
            return Ok(());
        }
        if crate::database::is_sqlite_file(&path) {
            return self.open_database_file(path);
        }
        // A text file this large is read whole into memory: say so and wait for Enter (R11).
        if crate::editor::is_huge_text(&path) {
            self.name_prompt = Some(NamePrompt {
                action: EntryAction::OpenLarge,
                target: path,
                name: String::new(),
                error: None,
            });
            return Ok(());
        }
        self.open_file_now(path)
    }

    /// Opens `path` in a new tab, whatever its size.
    pub(super) fn open_file_now(&mut self, path: PathBuf) -> Result<()> {
        let mut file = OpenFile::load(path, &mut self.picker)?;
        (file.pane, file.mode) = (self.active_pane(), self.modal.mode);
        let server = file.is_text() && crate::lsp::server_for(&file.path).is_some();
        if server
            && self.trusted(false)
            && let Some(message) = self.lsp.open(&file.path, &file.text(), file.edits)
        {
            self.status = message;
        }
        self.flush_active_file();
        self.status = if file.read_only {
            format!(
                "Opened {} read only: over 5 MB, too large to edit or colour",
                file.name
            )
        } else {
            format!("Opened {}", file.name)
        };
        self.open_files.push(file);
        self.active_tab = Some(self.open_files.len() - 1);
        self.focus = Focus::Editor;
        Ok(())
    }

    /// Whether the code of this folder may run. The first time it is needed the user is asked
    /// (and nothing runs until the answer); after a no, only what the user asks for by hand
    /// (`again`: Run, Build, Debug) asks once more.
    pub(super) fn trusted(&mut self, again: bool) -> bool {
        match self.trust {
            Some(true) => true,
            Some(false) if !again => false,
            _ => {
                if self.name_prompt.is_none() {
                    self.name_prompt = Some(NamePrompt {
                        action: EntryAction::Trust,
                        target: self.root.clone(),
                        name: String::new(),
                        error: None,
                    });
                }
                false
            }
        }
    }

    /// The answer to «Trust this folder?»: kept with its session; with a yes, the language
    /// servers of the open files start.
    pub(super) fn answer_trust(&mut self, trust: bool) {
        self.trust = Some(trust);
        self.save_session();
        if !trust {
            self.status =
                "Not trusted: no language servers, debugging or project commands here".into();
            return;
        }
        self.status = "Trusted: language servers and project commands are on".into();
        for index in 0..self.open_files.len() {
            let file = &self.open_files[index];
            if file.is_text()
                && let Some(message) = self.lsp.open(&file.path, &file.text(), file.edits)
            {
                self.status = message;
            }
        }
    }

    /// The pane with the focus: the one that shows the active tab.
    pub fn active_pane(&self) -> usize {
        self.active_tab
            .and_then(|index| self.open_files.get(index))
            .map_or(0, |file| file.pane)
    }

    /// The tabs of `pane`, in the order they were opened.
    pub fn pane_tabs(&self, pane: usize) -> Vec<usize> {
        (0..self.open_files.len())
            .filter(|index| self.open_files[*index].pane == pane)
            .collect()
    }

    /// The tab on screen in `pane`.
    pub fn shown_tab(&self, pane: usize) -> Option<usize> {
        if pane == self.active_pane() {
            self.active_tab
        } else {
            self.split.map(|split| split.other)
        }
    }

    /// Shows tab `index` in its pane and gives that pane the focus.
    pub fn select_tab(&mut self, index: usize) {
        let pane = |tab: usize| self.open_files.get(tab).map(|file| file.pane);
        if let Some(active) = self.active_tab
            && pane(active) != pane(index)
            && let Some(split) = &mut self.split
        {
            split.other = active;
        }
        self.active_tab = Some(index);
    }

    /// The zone a dragged tab would land in, for the preview.
    pub fn tab_drop_zone(&self) -> Option<DropZone> {
        self.tab_drag.and_then(|drag| drag.zone)
    }

    /// An edge splits the editor: the tab goes to a new pane on that side and the other tabs
    /// stay in the first one. Once split, a pane takes the tab.
    fn drop_tab(&mut self, drag: TabDrag, zone: DropZone) {
        let tab = drag.tab;
        if tab >= self.open_files.len() {
            return;
        }
        let direction = match zone {
            DropZone::Center => return self.select_tab(tab),
            DropZone::Pane(pane) => return self.move_tab(tab, pane, drag.previous),
            DropZone::Left | DropZone::Right => SplitDirection::Columns,
            DropZone::Top | DropZone::Bottom => SplitDirection::Rows,
        };
        if self.split.is_some() || self.open_files.len() < 2 {
            return;
        }
        let pane = usize::from(matches!(zone, DropZone::Right | DropZone::Bottom));
        for (index, file) in self.open_files.iter_mut().enumerate() {
            file.pane = if index == tab { pane } else { 1 - pane };
        }
        let other = drag
            .previous
            .filter(|previous| *previous != tab && *previous < self.open_files.len())
            .unwrap_or(usize::from(tab == 0));
        self.split = Some(Split { direction, other });
        self.active_tab = Some(tab);
        self.focus = Focus::Editor;
    }

    /// Moves `tab` to `pane`; the pane it leaves shows another of its tabs, or the editor
    /// goes back to one pane when it has none left.
    fn move_tab(&mut self, tab: usize, pane: usize, previous: Option<usize>) {
        let from = self.open_files[tab].pane;
        if from == pane {
            return;
        }
        self.open_files[tab].pane = pane;
        let left = self.pane_tabs(from);
        match (left.first(), &mut self.split) {
            (Some(first), Some(split)) => {
                split.other = previous.filter(|tab| left.contains(tab)).unwrap_or(*first);
            }
            _ => self.join_panes(),
        }
        self.active_tab = Some(tab);
        self.focus = Focus::Editor;
    }

    fn join_panes(&mut self) {
        self.split = None;
        for file in &mut self.open_files {
            file.pane = 0;
        }
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.open_files.len() {
            return;
        }
        self.save_file(index);
        self.lsp.close(&self.open_files[index].path);
        self.fullscreen = false;
        if self.completion.is_some() && self.active_tab == Some(index) {
            self.completion = None;
        }
        let pane = self.open_files[index].pane;
        let was_active = self.active_tab == Some(index);
        self.open_files.remove(index);
        let shift = |tab: usize| if tab > index { tab - 1 } else { tab };
        // The tab that takes the place of the closed one in its pane.
        let tabs = self.pane_tabs(pane);
        let neighbour = tabs
            .iter()
            .copied()
            .find(|tab| *tab >= index)
            .or(tabs.last().copied());
        if let Some(mut split) = self.split.take() {
            // A pane without tabs closes: the other one fills the editor.
            if tabs.is_empty() {
                self.join_panes();
                self.active_tab = if was_active {
                    Some(shift(split.other))
                } else {
                    self.active_tab.map(shift)
                };
                return;
            }
            split.other = if split.other == index {
                neighbour.unwrap_or(0)
            } else {
                shift(split.other)
            };
            self.split = Some(split);
        }
        self.active_tab = match self.active_tab {
            _ if self.open_files.is_empty() => None,
            Some(_) if was_active => neighbour,
            active => active.map(shift),
        };
    }

    pub fn editor_paste(&mut self, text: &str) {
        if self.focus != Focus::Editor
            || self
                .active_tab
                .and_then(|index| self.open_files.get(index))
                .is_none_or(|file| !file.is_text())
            || self.viewing()
        {
            return;
        }
        if let Some(active) = self.active_tab {
            self.open_files[active].insert_str(text);
        }
    }

    pub(super) fn flush_active_file(&mut self) {
        if let Some(active) = self.active_tab {
            self.save_file(active);
        }
    }

    pub(super) fn flush_all_files(&mut self) {
        for index in 0..self.open_files.len() {
            self.save_file(index);
        }
    }

    fn save_file(&mut self, index: usize) {
        let Some(file) = self.open_files.get_mut(index) else {
            return;
        };
        if !file.dirty {
            return;
        }
        let name = file.name.clone();
        self.status = match file.save() {
            Ok(()) => format!("Saved {name}"),
            Err(error) => error.to_string(),
        };
        self.format_after_save(index);
    }

    pub fn active_file(&self) -> Option<&OpenFile> {
        self.active_tab.and_then(|index| self.open_files.get(index))
    }

    pub fn resize_terminals(&mut self) {
        if self.show_bottom_terminal && self.motion.bottom_terminal_stable() {
            self.bottom_terminal
                .resize(inner_size(self.regions.bottom_terminal));
        }
        if self.show_right_terminal && self.motion.right_terminal_stable() {
            self.right_terminal
                .resize(inner_size(self.regions.right_terminal));
        }
    }
}

/// The terminal sequence that puts `text` on the clipboard (OSC 52).
pub fn clipboard_sequence(text: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in text.as_bytes().chunks(3) {
        let bits = chunk.iter().enumerate().fold(0u32, |bits, (index, byte)| {
            bits | u32::from(*byte) << (16 - 8 * index)
        });
        for index in 0..4 {
            encoded.push(if index <= chunk.len() {
                char::from(ALPHABET[(bits >> (18 - 6 * index) & 63) as usize])
            } else {
                '='
            });
        }
    }
    format!("\x1b]52;c;{encoded}\x07")
}

/// The text on the clipboard of this system, from its tool (Wayland, then X11, on Linux).
fn system_clipboard_text() -> Option<String> {
    let tools: &[&[&str]] = match std::env::consts::OS {
        "macos" => &[&["pbpaste"]],
        "windows" => &[&[
            "powershell",
            "-NoProfile",
            "-Command",
            "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-Clipboard -Raw",
        ]],
        _ => &[
            &["wl-paste", "--no-newline"],
            &["xclip", "-selection", "clipboard", "-o"],
            &["xsel", "--clipboard", "--output"],
        ],
    };
    tools.iter().find_map(|tool| {
        // A clipboard whose owner does not answer must not stop the keys.
        let output = crate::process::output(
            Command::new(tool[0]).args(&tool[1..]),
            Duration::from_secs(2),
        )
        .filter(|output| output.status.success())?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        // PowerShell ends what it prints with a line break of its own.
        let text = if cfg!(windows) {
            text.strip_suffix("\r\n").map(str::to_owned).unwrap_or(text)
        } else {
            text
        };
        (!text.is_empty()).then_some(text)
    })
}

/// Hands `text` to the clipboard tool of this system, trying the next one when a tool is
/// missing (Wayland, then X11, on Linux).
fn system_clipboard(text: String) {
    let tools: &[&[&str]] = match std::env::consts::OS {
        "macos" => &[&["pbcopy"]],
        "windows" => &[&["clip"]],
        _ => &[
            &["wl-copy"],
            &["xclip", "-selection", "clipboard"],
            &["xsel", "--clipboard", "--input"],
        ],
    };
    // `clip` reads UTF-16 when the text starts with its byte order mark.
    let bytes = if cfg!(windows) {
        [0xFF, 0xFE]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect()
    } else {
        text.into_bytes()
    };
    std::thread::spawn(move || {
        for tool in tools {
            let Ok(mut child) = Command::new(tool[0])
                .args(&tool[1..])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                continue;
            };
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(&bytes);
            }
            if child.wait().is_ok_and(|status| status.success()) {
                break;
            }
        }
    });
}

/// The command that opens a link in the default browser of `os`.
pub(super) fn opener(os: &str, url: &str) -> Command {
    let mut command = match os {
        "macos" => Command::new("open"),
        "windows" => {
            let mut command = Command::new("rundll32");
            command.arg("url.dll,FileProtocolHandler");
            command
        }
        _ => Command::new("xdg-open"),
    };
    command.arg(url);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_of_a_folder_runs_before_it_is_trusted() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("notes.txt"), "notes\n").unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let sessions = root.join("sessions.toml");
        let key = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        let asking = |app: &App| {
            app.name_prompt
                .as_ref()
                .is_some_and(|prompt| prompt.action == EntryAction::Trust)
        };
        let typed = |app: &App| {
            app.bottom_terminal.current().size();
            app.show_bottom_terminal
        };

        // The tests and debug builds keep no sessions and ask nothing.
        let mut app = App::new(root.to_path_buf()).unwrap();
        assert_eq!(app.trust, Some(true));

        // A folder never opened before: a file with no language server asks nothing.
        app.trust = None;
        app.sessions = Some(sessions.clone());
        app.open_file(root.join("notes.txt")).unwrap();
        assert!(!asking(&app));
        // A file of a language does, and its server is told nothing until the answer.
        app.open_file(root.join("main.rs")).unwrap();
        assert!(asking(&app));
        assert!(
            !app.lsp.behind(&root.join("main.rs"), 0),
            "no document sent"
        );
        // No: the file is read and edited, and the next one does not ask again.
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.trust, Some(false));
        assert!(app.status.starts_with("Not trusted"), "{}", app.status);
        app.close_tab(1);
        app.open_file(root.join("main.rs")).unwrap();
        assert!(!asking(&app));
        // Run, Build and Debug ask again instead of running, and run nothing.
        for run in [
            (|app: &mut App| app.run_file(app.root.join("main.rs"))) as fn(&mut App),
            |app: &mut App| app.run_task(crate::run::Task::Build),
            |app: &mut App| app.debug_start_or_continue(),
        ] {
            run(&mut app);
            assert!(asking(&app));
            assert!(!typed(&app) && app.confirm.is_none() && app.debug.is_none());
            key(&mut app, KeyCode::Esc);
        }
        // The answer is kept with the folder: opening it again does not ask.
        let mut again = App::new(root.to_path_buf()).unwrap();
        again.trust = None;
        again.sessions = Some(sessions.clone());
        again.restore_session().unwrap();
        assert_eq!(again.trust, Some(false));

        // Yes: Enter trusts, and the commands of the project run after their own dialog.
        app.run_task(crate::run::Task::Build);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.trust, Some(true));
        assert!(app.name_prompt.is_none());
        app.run_task(crate::run::Task::Build);
        assert!(
            app.confirm.is_some() || app.status.starts_with("Failed"),
            "{}",
            app.status
        );
        let mut again = App::new(root.to_path_buf()).unwrap();
        again.trust = None;
        again.sessions = Some(sessions);
        again.restore_session().unwrap();
        assert_eq!(again.trust, Some(true));
    }

    #[test]
    fn a_place_outside_the_project_opens_read_only() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("main.c"), "int main() {}\n").unwrap();
        let header = directory.path().join("stdio.h");
        std::fs::write(&header, "int printf();\n").unwrap();
        let mut app = App::new(root.clone()).unwrap();

        // Where a language server sends the editor: a header of the system.
        app.jump_to(header.clone(), 0, 4);
        let file = &mut app.open_files[0];
        assert!(file.read_only && file.cursor_column == 4);
        file.insert('x');
        assert!(!file.dirty);
        assert!(app.status.contains("outside the project"), "{}", app.status);
        assert_eq!(std::fs::read_to_string(&header).unwrap(), "int printf();\n");

        // A place of the project is edited as always.
        app.jump_to(root.join("main.c"), 0, 0);
        let file = &mut app.open_files[1];
        assert!(!file.read_only);
        file.insert('x');
        assert!(file.dirty);
    }

    #[test]
    fn a_huge_file_asks_before_it_opens_and_a_large_one_opens_read_only() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        let key = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));

        // Over 50 MB (a sparse file: only its size is read): nothing opens until Enter.
        let huge = directory.path().join("huge.log");
        std::fs::File::create(&huge)
            .unwrap()
            .set_len(50 * 1024 * 1024 + 1)
            .unwrap();
        app.open_file(huge.clone()).unwrap();
        let prompt = app.name_prompt.as_ref().unwrap();
        assert_eq!(
            (prompt.action, &prompt.target),
            (EntryAction::OpenLarge, &huge)
        );
        assert!(app.open_files.is_empty());
        // Nothing is typed into the question, and Esc leaves the file closed.
        key(&mut app, KeyCode::Char('x'));
        assert!(app.name_prompt.as_ref().unwrap().name.is_empty());
        key(&mut app, KeyCode::Esc);
        assert!(app.name_prompt.is_none() && app.open_files.is_empty());
        // Enter reads it; this one is all zeros, and the dialog says why it did not open.
        app.open_file(huge).unwrap();
        key(&mut app, KeyCode::Enter);
        let error = app.name_prompt.as_ref().unwrap().error.clone().unwrap();
        assert!(error.contains("binary file"), "{error}");
        key(&mut app, KeyCode::Esc);

        // Over 5 MB: opens at once, read only, and typing changes nothing.
        let large = directory.path().join("large.txt");
        std::fs::write(&large, "0123456789abcdef\n".repeat(320_000)).unwrap();
        app.open_file(large).unwrap();
        assert!(app.name_prompt.is_none());
        assert!(app.status.contains("read only"), "{}", app.status);
        key(&mut app, KeyCode::Char('x'));
        key(&mut app, KeyCode::Backspace);
        key(&mut app, KeyCode::Enter);
        app.editor_paste("pasted");
        let file = &app.open_files[0];
        assert!(file.read_only && !file.dirty);
        assert_eq!(file.lines.len(), 320_000);
    }

    #[test]
    fn the_open_source_control_follows_commits_and_changes_made_elsewhere() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .current_dir(root)
                .args([
                    "-c",
                    "user.name=Test User",
                    "-c",
                    "user.email=test@example.com",
                ])
                .args(args)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .unwrap()
                .status;
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "-q", "-m", "first"]);
        let mut app = App::new(root.to_path_buf()).unwrap();
        let settle = |app: &mut App| {
            let started = Instant::now();
            while app.git.operation || app.git.following() || app.git_changes_reader.is_some() {
                assert!(started.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(20));
                app.tick_at(Instant::now());
            }
        };
        let commits = |app: &App| app.git.panel.lock().unwrap().commits.len();
        app.show_git = true;
        app.git.open();
        settle(&mut app);
        app.watch_disk();
        settle(&mut app);
        assert_eq!(commits(&app), 1);
        // Nothing changed: nothing is read again.
        app.watch_disk();
        assert!(!app.git.operation && !app.git.following());
        // A commit made in a terminal reaches the panel by itself, read in the background
        // without an operation: the panel is never left saying it is busy (E50).
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        git(&["commit", "-q", "-am", "second"]);
        app.watch_disk();
        assert!(!app.git.operation);
        settle(&mut app);
        app.watch_disk();
        settle(&mut app);
        assert_eq!(commits(&app), 2);
        // Hidden, it waits; shown, it catches up.
        app.show_git = false;
        std::fs::write(root.join("a.txt"), "three\n").unwrap();
        git(&["commit", "-q", "-am", "third"]);
        app.watch_disk();
        settle(&mut app);
        assert!(!app.git.following() && commits(&app) == 2);
        app.show_git = true;
        app.watch_disk();
        settle(&mut app);
        assert_eq!(commits(&app), 3);
        // A file changed without a commit shows in Changes.
        std::fs::write(root.join("b.txt"), "new\n").unwrap();
        app.watch_disk();
        settle(&mut app);
        app.watch_disk();
        settle(&mut app);
        let panel = app.git.panel.lock().unwrap();
        assert!(
            panel
                .status
                .untracked
                .iter()
                .any(|change| change.path.ends_with("b.txt"))
        );
    }

    #[test]
    fn open_files_get_their_git_marks_in_the_background_after_edits_and_commits() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .current_dir(root)
                .args([
                    "-c",
                    "user.name=Test User",
                    "-c",
                    "user.email=test@example.com",
                ])
                .args(args)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .unwrap()
                .status;
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        let path = root.join("main.rs");
        std::fs::write(&path, "fn main() {\n    let a = 1;\n}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "Base"]);
        let mut app = App::new(root.to_path_buf()).unwrap();
        app.open_file(path.clone()).unwrap();
        // Waits for the reading of the file at its edit count, as the tick gets it.
        let marks = |app: &mut App, later: Duration| {
            let edits = app.open_files[0].edits;
            let started = Instant::now();
            app.tick_at(Instant::now() + later);
            loop {
                app.tick_at(Instant::now() + later);
                if let Some((read, marks)) = app.line_marks.get(&path)
                    && *read == edits
                    && app.line_marks_reader.is_none()
                {
                    let mut marks = marks
                        .iter()
                        .map(|(row, mark)| (*row, *mark))
                        .collect::<Vec<_>>();
                    marks.sort_by_key(|(row, _)| *row);
                    return marks;
                }
                assert!(started.elapsed() < Duration::from_secs(10), "no marks");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert_eq!(marks(&mut app, WATCH_INTERVAL), []);
        // Edits not saved yet are marked: line 2 changed, a line added after the last.
        let press = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        app.open_files[0].move_cursor_to(1, 12);
        press(&mut app, KeyCode::Char('2'));
        app.open_files[0].move_cursor_to(2, 1);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('x'));
        assert_eq!(app.open_files[0].lines[1], "    let a = 21;");
        assert_eq!(
            marks(&mut app, MARKS_INTERVAL),
            [(1, LineMark::Modified), (3, LineMark::Added)]
        );
        // Committed, they go at the next look (Git changes them without an edit).
        app.save_file(0);
        git(&["commit", "-q", "-am", "Edit"]);
        app.line_marks_asked = Instant::now();
        assert_eq!(marks(&mut app, WATCH_INTERVAL * 2), []);
    }

    #[test]
    fn opens_links_with_the_browser_of_each_system() {
        let program = |os| {
            let command = opener(os, "https://example.com");
            let arguments = command
                .get_args()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            (
                command.get_program().to_string_lossy().into_owned(),
                arguments,
            )
        };
        assert_eq!(program("macos").0, "open");
        assert_eq!(program("linux").0, "xdg-open");
        let (windows, arguments) = program("windows");
        assert_eq!(windows, "rundll32");
        assert_eq!(arguments.last().unwrap(), "https://example.com");
    }

    #[test]
    fn copied_text_reaches_the_terminal_in_base64() {
        assert_eq!(clipboard_sequence("hello"), "\x1b]52;c;aGVsbG8=\x07");
        assert_eq!(clipboard_sequence("é\n"), "\x1b]52;c;w6kK\x07");
        assert_eq!(clipboard_sequence(""), "\x1b]52;c;\x07");
    }

    #[test]
    fn dragging_a_tab_to_an_edge_splits_and_closing_joins() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(directory.path().join(name), name).unwrap();
        }
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            app.open_file(directory.path().join(name)).unwrap();
        }
        let drag = |tab, previous| TabDrag {
            tab,
            previous,
            zone: None,
        };
        // c.txt was on screen; a.txt goes to a pane of its own on the right.
        app.drop_tab(drag(0, Some(2)), DropZone::Right);
        let split = app.split.unwrap();
        assert_eq!(split.direction, SplitDirection::Columns);
        assert_eq!((app.active_tab, split.other), (Some(0), 2));
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![1, 2], vec![0]));

        // Choosing the tab of the other pane focuses that pane; the panes stay where they are.
        app.select_tab(2);
        assert_eq!((app.active_tab, app.split.unwrap().other), (Some(2), 0));
        assert_eq!(app.active_pane(), 0);
        // A file opened now goes to the pane with the focus.
        std::fs::write(directory.path().join("d.txt"), "d").unwrap();
        app.open_file(directory.path().join("d.txt")).unwrap();
        assert_eq!(app.pane_tabs(0), vec![1, 2, 3]);
        app.close_tab(3);

        // Closing a tab of a pane with more tabs keeps the split, with the indexes moved.
        app.close_tab(1);
        assert_eq!((app.active_tab, app.split.unwrap().other), (Some(1), 0));
        // Closing the last tab of a pane joins the editor again.
        app.close_tab(1);
        assert_eq!((app.active_tab, app.split), (Some(0), None));

        app.open_file(directory.path().join("b.txt")).unwrap();
        app.drop_tab(drag(1, Some(0)), DropZone::Bottom);
        assert_eq!(app.split.unwrap().direction, SplitDirection::Rows);
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![0], vec![1]));
        // Moving a tab to the other pane leaves its pane empty: one editor again.
        app.drop_tab(drag(1, Some(0)), DropZone::Pane(0));
        assert_eq!((app.active_tab, app.split), (Some(1), None));
        assert_eq!(app.pane_tabs(0), vec![0, 1]);
        assert_eq!(
            DropZone::at(ratatui::layout::Rect::new(10, 10, 100, 40), (12, 30)),
            DropZone::Left
        );
    }

    #[test]
    fn a_pane_keeps_the_tabs_it_does_not_give_away() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(directory.path().join(name), name).unwrap();
        }
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            app.open_file(directory.path().join(name)).unwrap();
        }
        let drag = |tab, previous| TabDrag {
            tab,
            previous,
            zone: None,
        };
        app.drop_tab(drag(2, Some(2)), DropZone::Left);
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![2], vec![0, 1]));
        // b.txt joins c.txt on the left; a.txt stays alone on the right.
        app.drop_tab(drag(1, Some(2)), DropZone::Pane(0));
        assert_eq!((app.pane_tabs(0), app.pane_tabs(1)), (vec![1, 2], vec![0]));
        assert_eq!((app.active_tab, app.split.unwrap().other), (Some(1), 0));
        assert_eq!(app.shown_tab(1), Some(0));
    }

    fn test_app() -> App {
        App::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn icons_match_the_nerd_fonts_table() {
        let fonts = nerd_fonts::NerdFonts {
            nf: nerd_fonts::NerdFonts::load(),
        };
        for (name, glyph) in ICONS {
            assert_eq!(fonts.get(name), Some(glyph), "{name}");
        }
        let app = test_app();
        assert_eq!(app.icon("dev-terminal"), '\u{e795}');
        assert_eq!(app.icon("custom-file"), ' ');
    }

    #[test]
    fn the_explorer_reads_what_git_changed_in_the_background() {
        let directory = tempfile::tempdir().unwrap();
        git2::Repository::init(directory.path()).unwrap();
        std::fs::write(directory.path().join("new.txt"), "new").unwrap();
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        let wait = |app: &mut App, path: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(mark) = app.git_change(&directory.path().join(path)) {
                    return mark;
                }
                assert!(Instant::now() < deadline, "no mark for {path}");
                app.tick();
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let untracked = (FileStatus::Added, ChangeArea::Untracked);
        assert_eq!(wait(&mut app, "new.txt"), untracked);
        // A file made later is in the next reading, a second on, with its folder.
        std::fs::create_dir(directory.path().join("docs")).unwrap();
        std::fs::write(directory.path().join("docs/more.md"), "more").unwrap();
        assert_eq!(wait(&mut app, "docs"), untracked);
        assert_eq!(wait(&mut app, "docs/more.md"), untracked);
    }

    #[test]
    fn opens_files_in_tabs_without_duplicates() {
        let mut app = test_app();
        let cargo = app.root.join("Cargo.toml");
        let main = app.root.join("src/main.rs");
        app.open_file(cargo.clone()).unwrap();
        app.open_file(main).unwrap();
        app.open_file(cargo).unwrap();
        assert_eq!(app.open_files.len(), 2);
        assert_eq!(app.active_tab, Some(0));
        app.close_tab(0);
        assert_eq!(app.open_files.len(), 1);
        assert_eq!(app.active_tab, Some(0));
    }

    #[test]
    fn expanding_nested_directories_keeps_parent_open() {
        let mut app = test_app();
        let src = app.root.join("src");
        app.selected_entry = app
            .entries
            .iter()
            .position(|entry| entry.path == src)
            .unwrap();
        app.activate_selected();
        assert!(
            app.entries
                .iter()
                .any(|entry| entry.path == app.root.join("src/main.rs"))
        );
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(
            !app.entries
                .iter()
                .find(|entry| entry.path == src)
                .unwrap()
                .expanded
        );
    }

    #[test]
    fn edits_text_and_autosaves_after_the_idle_delay() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "abc\n").unwrap();
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        app.open_file(path.clone()).unwrap();
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::End,
            crossterm::event::KeyModifiers::NONE,
        ));
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Backspace,
            crossterm::event::KeyModifiers::NONE,
        ));
        app.editor_paste("!\nnext");
        assert_eq!(app.active_file().unwrap().lines, ["ab!", "next"]);
        assert!(app.active_file().unwrap().dirty);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "abc\n");

        app.open_files[0].make_autosave_due();
        app.tick();

        // The newline at the end of the file stays (E47).
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "ab!\nnext\n");
        assert!(!app.active_file().unwrap().dirty);
    }

    #[test]
    fn saves_before_switching_tabs_changing_focus_and_closing() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        std::fs::write(&first, "first\n").unwrap();
        std::fs::write(&second, "second\n").unwrap();
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        app.open_file(first.clone()).unwrap();
        app.editor_paste("one ");
        app.open_file(second.clone()).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "one first\n");

        app.editor_paste("two ");
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('j'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "two second\n");

        app.focus = Focus::Editor;
        app.editor_paste("three ");
        app.close_tab(1);
        assert_eq!(
            std::fs::read_to_string(&second).unwrap(),
            "two three second\n"
        );
    }
}
