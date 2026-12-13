// The words, themes and keys of the landing page (split from index.astro, TODO 6.4.6).

// The keys of the demo in the hero (src/scripts/demo.ts).
export const demoKeys = [
  { key: 'git', keys: ['Ctrl', 'G'], label: 'Source Control', toggle: true },
  { key: 'database', keys: ['Ctrl', 'D'], label: 'Database', toggle: true },
  { key: 'search', keys: ['Ctrl', 'P'], label: 'Search', toggle: true },
  { key: 'run', keys: ['Ctrl', 'R'], label: 'Run', toggle: true },
  { key: 'suggest', keys: ['Ctrl', 'Space'], label: 'Suggest', toggle: true },
  { key: 'menu', keys: ['Shift', 'F10'], label: 'Menu', toggle: true },
  { key: 'help', keys: ['F1'], label: 'Help', toggle: true },
  { key: 'tab', keys: ['Tab'], label: 'Next tab', toggle: false },
  { key: 'escape', keys: ['Esc'], label: 'Back', toggle: false },
];
export const panels = ['git-changes', 'git-graph', 'db-query', 'db-results', 'search', 'run', 'intellisense', 'menu'] as const;

// What SozoIDE is, in four claims a visitor can check in the demo (Docs/development/UX.md §2).
export const pillars = [
  { title: 'One window', text: 'Editor, two terminals, Git and a SQL client side by side. No app switching, no lost focus.' },
  { title: 'Native and light', text: 'One Rust binary. No Electron, no browser, nothing to sign up for. Works over SSH.' },
  { title: 'Your colors', text: 'No theme of its own: it draws with the 16 colors of your terminal, whatever they are.' },
  { title: 'Bring your AI', text: 'Claude Code, Codex or Gemini read your project over MCP. Every write waits for your Enter.' },
];

// The facts under the title: true of every release, nothing to measure again.
export const facts = ['Free and open source', 'Windows, macOS, Linux', '30+ languages', 'SQLite, PostgreSQL, MySQL', 'Written in Rust'];

// Real terminal themes: background, foreground and ANSI 0-15 (Docs/development/DESIGN.md §2.2).
export const themes = [
  { id: 'campbell', name: 'Campbell', from: 'Windows Terminal', bg: '#0C0C0C', fg: '#CCCCCC',
    ansi: ['#0C0C0C', '#C50F1F', '#13A10E', '#C19C00', '#0037DA', '#881798', '#3A96DD', '#CCCCCC',
      '#767676', '#E74856', '#16C60C', '#F9F1A5', '#3B78FF', '#B4009E', '#61D6D6', '#F2F2F2'] },
  { id: 'iterm2', name: 'iTerm2', from: 'macOS', bg: '#000000', fg: '#C7C7C7',
    ansi: ['#000000', '#C91B00', '#00C200', '#C7C400', '#0225C7', '#CA30C7', '#00C5C7', '#C7C7C7',
      '#686868', '#FF6E67', '#5FFA68', '#FFFC67', '#6871FF', '#FF77FF', '#60FDFF', '#FFFFFF'] },
  { id: 'ubuntu', name: 'Ubuntu', from: 'GNOME Terminal', bg: '#300A24', fg: '#FFFFFF',
    ansi: ['#2E3436', '#CC0000', '#4E9A06', '#C4A000', '#3465A4', '#75507B', '#06989A', '#D3D7CF',
      '#555753', '#EF2929', '#8AE234', '#FCE94F', '#729FCF', '#AD7FA8', '#34E2E2', '#EEEEEC'] },
  { id: 'gruvbox', name: 'Gruvbox', from: 'Dark', bg: '#282828', fg: '#EBDBB2',
    ansi: ['#282828', '#CC241D', '#98971A', '#D79921', '#458588', '#B16286', '#689D6A', '#A89984',
      '#928374', '#FB4934', '#B8BB26', '#FABD2F', '#83A598', '#D3869B', '#8EC07C', '#EBDBB2'] },
  { id: 'dracula', name: 'Dracula', from: 'Dark', bg: '#282A36', fg: '#F8F8F2',
    ansi: ['#21222C', '#FF5555', '#50FA7B', '#F1FA8C', '#BD93F9', '#FF79C6', '#8BE9FD', '#F8F8F2',
      '#6272A4', '#FF6E6E', '#69FF94', '#FFFFA5', '#D6ACFF', '#FF92DF', '#A4FFFF', '#FFFFFF'] },
  // A light one too (Q14, a): One Half Light, as Windows Terminal ships it (Solarized Light's
  // foreground does not reach the WCAG AA contrast on its background).
  { id: 'one-half-light', name: 'One Half', from: 'Light', bg: '#FAFAFA', fg: '#383A42', light: true,
    ansi: ['#383A42', '#E45649', '#50A14F', '#C18301', '#0184BC', '#A626A4', '#0997B3', '#FAFAFA',
      '#4F525D', '#DF6C75', '#98C379', '#E4C07A', '#61AFEF', '#C577DD', '#56B5C1', '#FFFFFF'] },
];

export const features = [
  { keys: [['Ctrl', 'B']], title: 'Explorer and editor',
    text: 'File tree with Git marks, tabs and split panes, autosave. Highlighting for 30+ languages; Markdown, Mermaid, images, PDF and video drawn right in the terminal.' },
  { keys: [['Ctrl', 'Space'], ['F12']], title: 'Code intelligence',
    text: 'Language servers suggest, underline problems and jump to definitions. F9 and F5 debug Rust, C, C++, Python and Go.' },
  { keys: [['Ctrl', 'J'], ['Ctrl', 'Shift', 'B']], title: 'Real terminals',
    text: 'Two terminals with tabs and splits. vim, htop and Claude Code get every key and the mouse.' },
  { keys: [['Ctrl', 'G']], title: 'Source Control',
    text: 'Stage, commit and browse a timeline of every branch. Diff by hunk or line, blame, stash, tags. Nothing is ever force-pushed.' },
  { keys: [['Ctrl', 'D']], title: 'Database',
    text: 'SQLite, PostgreSQL and MySQL. Draw the schema, tick columns to build the query, edit rows safely. Passwords stay in the system keyring.' },
  { keys: [['Ctrl', 'P'], ['Ctrl', 'Shift', 'P']], title: 'Search',
    text: 'Find as you type in the file or the whole folder, with regex and replace. Ctrl+O opens any file by a few letters.' },
  { keys: [['Ctrl', 'R'], ['F7']], title: 'Build and run',
    text: 'Finds your project (Cargo, Go, npm, CMake, Maven, Gradle and more) and runs it in the bottom terminal, after showing the command.' },
  { keys: [['Drag']], title: 'Your own layout',
    text: 'Drag any panel anywhere, like a tiling window manager. Each folder remembers its layout.' },
  { keys: [['Alt', 'A']], title: 'AI agents over MCP',
    text: 'Run your AI CLI in a terminal with sozo --mcp: it reads the project, and its writes and runs wait for your Enter.' },
  { keys: [['F1']], title: 'Help, keys and tools',
    text: 'Every command in one place. Change any shortcut and install language tools in one step.' },
];

// The tour under the keys: real captures (site/scripts/capture.sh); each opens in a popout or in
// the demo of the hero.
export const tour = [
  { name: 'editor', title: 'Editor and terminals', text: 'Code on top, a shell below.' },
  { name: 'intellisense', title: 'IntelliSense', text: 'Suggestions and problems as you type.' },
  { name: 'menu', title: 'Answers beside the menu', text: 'Definitions and references, one right-click away.' },
  { name: 'run', title: 'Run with Ctrl+R', text: 'Save and run in the bottom terminal.' },
  { name: 'git-changes', title: 'Source Control', text: 'Stage and commit with your branch in view.' },
  { name: 'git-graph', title: 'Commit timeline', text: 'Every branch in its own color.' },
  { name: 'db-query', title: 'Schema diagram', text: 'Tick columns and the SQL writes itself.' },
  { name: 'db-results', title: 'Query results', text: 'Ctrl+Enter runs it; rows scroll both ways.' },
  { name: 'search', title: 'Find as you type', text: 'Every match marked and counted.' },
] as const;

// The colours of every theme as CSS variables, for every page.
export const themeCss = [
  ...themes.map((theme, index) => {
    const { id, bg, fg, ansi } = theme;
    const selector = index === 0 ? `:root, :root[data-theme="${id}"]` : `:root[data-theme="${id}"]`;
    // A light theme is light for the browser too, and takes the blue as its accent.
    // Its white (c7) is its background: the muted text takes its dark grey (c8) instead.
    const light = 'light' in theme ? ' color-scheme: light; --accent: var(--c4); --muted: var(--c8);' : '';
    return `${selector} { --bg: ${bg}; --fg: ${fg}; ${ansi.map((color, slot) => `--c${slot}: ${color};`).join(' ')}${light} }`;
  }),
  ...themes[0].ansi.map((_, slot) => `.f${slot} { --cell: var(--c${slot}); color: var(--cell); }`),
].join('\n');

// Only the site's own scripts, styles, pictures and fonts (TODO 6.4.1); `vercel.json` sends the
// same policy as a header, with `frame-ancestors`, which a <meta> cannot carry.
export const csp = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'none'; upgrade-insecure-requests";
