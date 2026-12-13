//! The window from the outside (F39, F40, F02, F22): panels moved with the mouse, links in
//! Markdown, colours and models, in a real PTY.

mod common;

#[cfg(unix)]
use common::COLUMNS;
use common::{Home, Sozo};

/// SozoIDE with both terminals open.
#[cfg(unix)]
fn with_all_panels(home: &Home) -> Sozo {
    let sozo = home.start();
    sozo.past_splash();
    sozo.send(b"\n");
    sozo.wait_for("Bottom terminal");
    // Back to the editor, whose keys open the right terminal.
    sozo.send(b"\x1b[17~");
    let key: &[u8] = if cfg!(target_os = "windows") {
        b"\x02"
    } else {
        b"\x1b\x02"
    };
    sozo.send(key);
    sozo.wait_for("Right terminal");
    sozo.send(b"\x1b[17~");
    sozo.wait_still();
    sozo
}

/// The Explorer's title: the name of the project folder (TODO 7.3.4); the path in the header
/// has a `/` before it.
#[cfg(unix)]
const EXPLORER: &str = " project ";

#[cfg(unix)]
#[test]
fn the_explorer_moves_to_a_side_of_a_terminal_and_the_editor_takes_its_room() {
    let home = Home::new();
    let sozo = with_all_panels(&home);
    let (row, column) = sozo.find(EXPLORER);
    assert!(column < 5);
    let right = sozo.find("Right terminal");
    sozo.drag((row, column), (right.0 + 2, right.1 + 8));
    sozo.wait_settled("the Explorer on the right", |_| {
        sozo.locate(EXPLORER)
            .is_some_and(|(_, column)| column > COLUMNS / 2)
    });
    let moved = sozo.find(EXPLORER);
    let terminal = sozo.find("Right terminal");
    assert!(terminal.0 > moved.0, "above the terminal");
    assert!(terminal.1.abs_diff(moved.1) < 4);
    sozo.quit();
}

#[cfg(unix)]
#[test]
fn a_panel_dropped_on_the_edge_takes_it_and_one_on_a_centre_swaps() {
    let home = Home::new();
    let sozo = with_all_panels(&home);
    // The bottom terminal over the whole top of the window.
    let bottom = sozo.find("Bottom terminal");
    sozo.drag(bottom, (1, COLUMNS / 2));
    sozo.wait_settled("the terminal on top", |_| {
        sozo.locate("Bottom terminal")
            .is_some_and(|(row, _)| row <= 2)
    });
    let top = sozo.find("Bottom terminal");
    assert!(top.1 < 5, "from the first column: {top:?}");
    // The right terminal with the Explorer, by the centre of the Explorer, once the outline of
    // the panel that moved has glided away (`GLIDE`).
    sozo.wait_for(EXPLORER);
    let explorer = sozo.find_still(EXPLORER);
    let right = sozo.find("Right terminal");
    sozo.drag(right, (explorer.0 + 15, explorer.1 + 12));
    sozo.wait_settled("the two swapped", |_| {
        sozo.locate("Right terminal")
            .is_some_and(|(_, column)| column < 8)
    });
    assert!(sozo.find(EXPLORER).1 > COLUMNS / 2);
    sozo.quit();
}

#[cfg(unix)]
#[test]
fn the_editor_moves_by_the_free_part_of_its_tab_bar() {
    let home = Home::new();
    let sozo = with_all_panels(&home);
    let right = sozo.find("Right terminal");
    let explorer = sozo.find(EXPLORER);
    // No tabs yet: the first row of the editor, after the Explorer.
    let from = (explorer.0, explorer.1 + 40);
    sozo.drag(from, (right.0 + 12, right.1 + 8));
    // Swapped with the right terminal: the terminal sits where the editor was.
    sozo.wait_settled("the terminal on the left", |_| {
        sozo.locate("Right terminal")
            .is_some_and(|(_, column)| column < COLUMNS / 2)
    });
    sozo.quit();
}

#[cfg(unix)]
#[test]
fn a_corner_moves_a_panel_with_a_preview_and_a_border_resizes_it_after() {
    let home = Home::new();
    let sozo = with_all_panels(&home);
    let right = sozo.find("Right terminal");
    let bottom = sozo.find("Bottom terminal");
    // Its bottom left corner: the window ends one row under the status bar's row.
    let corner = (common::ROWS - 2, bottom.1 - 4);
    sozo.send(format!("\x1b[<0;{};{}M", corner.1 + 1, corner.0 + 1));
    sozo.send(format!("\x1b[<32;{};{}M", right.1 + 8, right.0 + 3));
    sozo.wait_for("Bottom terminal here");
    assert_eq!(
        sozo.find("Bottom terminal [").0,
        bottom.0,
        "not moved before letting go"
    );
    sozo.send(format!("\x1b[<0;{};{}m", right.1 + 8, right.0 + 3));
    sozo.wait_settled("the terminal above the right one", |_| {
        sozo.locate("Bottom terminal")
            .is_some_and(|(row, column)| row < right.0 + 3 && column > COLUMNS / 2)
    });

    // Now it is there, its bottom border makes it taller.
    let moved = sozo.find("Bottom terminal");
    let under = sozo.find("Right terminal");
    let border = (under.0 - 2, moved.1 + 6);
    sozo.drag(border, (border.0 + 4, border.1));
    sozo.wait_settled("a taller terminal", |_| {
        sozo.locate("Right terminal")
            .is_some_and(|(row, _)| row == under.0 + 3)
    });
    // And its left border makes it wider, for the column it shares.
    let border = (moved.0 + 3, moved.1 - 4);
    sozo.drag(border, (border.0, border.1 - 7));
    sozo.wait_settled("a wider terminal", |_| {
        sozo.locate("Bottom terminal")
            .is_some_and(|(_, column)| column + 6 == moved.1)
    });
    sozo.quit();
}

#[cfg(unix)]
#[test]
fn a_click_on_a_title_moves_nothing_and_a_divider_resizes_on_its_side() {
    let home = Home::new();
    let sozo = with_all_panels(&home);
    let right = sozo.find("Right terminal");
    sozo.click(right);
    assert_eq!(sozo.find("Right terminal"), right);
    // The divider on the left of the right terminal, ten columns to the left.
    let divider = (right.0 + 5, right.1 - 5);
    sozo.drag(divider, (divider.0, divider.1 - 10));
    sozo.wait_settled("a wider terminal", |_| {
        sozo.locate("Right terminal")
            .is_some_and(|(_, column)| column + 10 == right.1)
    });
    sozo.quit();
}

#[test]
fn links_show_their_text_and_open_their_documents_once() {
    let home = Home::new();
    home.write(
        "index.md",
        "# Top\n\nSee [[guide|the guide]] and [[other]] here\n\nlast line\n",
    );
    home.write("guide.md", "GUIDE_BODY\n");
    home.write("other.md", "OTHER_BODY\n");
    let sozo = home.start();
    sozo.past_splash();
    sozo.click(sozo.find("index.md"));
    // The cursor is on the first row, so the row with the links shows only their text.
    sozo.wait_for("See the guide and other here");
    assert!(!sozo.screen().contains("[["));
    let link = sozo.find("the guide");
    sozo.send(format!("\x1b[<35;{};{}M", link.1 + 2, link.0 + 1));
    sozo.click((link.0, link.1 + 1));
    sozo.wait_for("GUIDE_BODY");

    // Back on the first document, the link goes to the tab that is open.
    let tab = sozo.find("index.md");
    let tabs = sozo
        .rows()
        .iter()
        .filter(|row| row.contains("guide.md"))
        .count();
    sozo.click((tab.0, tab.1));
    sozo.wait_for("See the guide");
    let tab_row = sozo.rows()[usize::from(tab.0)].clone();
    let link = sozo.find("the guide");
    sozo.click((link.0, link.1 + 1));
    sozo.wait_for("GUIDE_BODY");
    let row = &sozo.rows()[usize::from(tab.0)];
    assert_eq!(
        row.matches("guide.md").count(),
        tab_row.matches("guide.md").count()
    );
    assert_eq!(
        sozo.rows()
            .iter()
            .filter(|row| row.contains("guide.md"))
            .count(),
        tabs
    );
    sozo.quit();
}

#[test]
fn a_link_without_a_document_says_so() {
    let home = Home::new();
    home.write("index.md", "# Top\n\nSee [[nothing here]] now\n");
    let sozo = home.start();
    sozo.past_splash();
    sozo.click(sozo.find("index.md"));
    sozo.wait_for("nothing here");
    let link = sozo.find("nothing here");
    sozo.click((link.0, link.1 + 1));
    sozo.wait_for("No document for [[nothing here]]");
    sozo.quit();
}

fn coloured(sozo: &Sozo, text: &str) -> bool {
    let (row, column) = sozo.find(text);
    sozo.colour(row, column) != vt100::Color::Default
}

#[test]
fn astro_and_eclipse_files_are_coloured() {
    let home = Home::new();
    home.write(
        "page.astro",
        "---\nconst title = \"Sozo\";\n---\n<h1 class=\"big\">{title}</h1>\n",
    );
    home.write(
        ".classpath",
        "<classpath>\n  <entry kind=\"src\"/>\n</classpath>\n",
    );
    let sozo = home.start();
    sozo.past_splash();
    sozo.click(sozo.find("page.astro"));
    // The file comes in line by line.
    sozo.wait_for("</h1>");
    assert!(coloured(&sozo, "const"), "the script");
    assert!(coloured(&sozo, "h1"), "the template");
    sozo.wait_for("Astro");
    sozo.click(sozo.find(".classpath"));
    sozo.wait_for("</classpath>");
    assert!(coloured(&sozo, "entry"));
    sozo.quit();
}

/// A `.glb` with a triangle, and `extra` members in its JSON.
fn glb(extra: &str) -> Vec<u8> {
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],"buffers":[{{"byteLength":36}}],"bufferViews":[{{"buffer":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-1,-1,0],"max":[1,1,0]}}]{extra}}}"#
    );
    let mut json = json.into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let binary = [-1.0_f32, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    let total = 12 + 8 + json.len() + 8 + binary.len();
    let mut file = b"glTF".to_vec();
    file.extend(2_u32.to_le_bytes());
    file.extend((total as u32).to_le_bytes());
    file.extend((json.len() as u32).to_le_bytes());
    file.extend(b"JSON");
    file.extend(json);
    file.extend((binary.len() as u32).to_le_bytes());
    file.extend(b"BIN\0");
    file.extend(binary);
    file
}

#[test]
fn models_open_also_with_an_extension_and_a_texture_nobody_knows() {
    let home = Home::new();
    home.write("plain.glb", glb(""));
    home.write(
        "exported.glb",
        glb(r#","extensionsUsed":["MSFT_texture_dds"],"extensionsRequired":["MSFT_texture_dds"],"images":[{"mimeType":"image/vnd-ms.dds","uri":"data:image/vnd-ms.dds;base64,AAAA"}],"textures":[{"source":0}]"#),
    );
    home.write("broken.glb", b"glTF is not this");
    let sozo = home.start();
    sozo.past_splash();
    sozo.click(sozo.find("exported.glb"));
    sozo.wait_for("turn");
    sozo.click(sozo.find("plain.glb"));
    sozo.wait_settled("the second tab", |screen| {
        screen.matches("plain.glb").count() >= 2
    });
    // A file that is no model says so, and the app stays.
    sozo.click(sozo.find("broken.glb"));
    sozo.wait_for("Could not open");
    sozo.quit();
}

/// A right press and its release on `cell` (row, column).
#[cfg(unix)]
fn right_click(sozo: &Sozo, cell: (u16, u16)) {
    sozo.send(format!("\x1b[<2;{};{}M", cell.1 + 1, cell.0 + 1));
    sozo.send(format!("\x1b[<2;{};{}m", cell.1 + 1, cell.0 + 1));
}

/// The user's flow (TODO 3.2.1): Cut from the right-click menu, a right click on another
/// folder, Paste — the file lands in the folder of that right click.
#[cfg(unix)]
#[test]
fn cut_from_the_menu_pastes_where_the_next_right_click_is() {
    let home = Home::new();
    for folder in ["alpha", "beta", "gamma"] {
        std::fs::create_dir(home.project().join(folder)).unwrap();
    }
    home.write("alpha/moved.txt", "MOVED_MARK\n");
    home.write("beta/stay.txt", "");
    home.write("gamma/stay.txt", "");
    let sozo = home.start();
    sozo.past_splash();
    sozo.click(sozo.find_still("alpha"));
    sozo.wait_for("moved.txt");
    sozo.wait_still();
    right_click(&sozo, sozo.find("moved.txt"));
    sozo.wait_for("Cut");
    sozo.click(sozo.find_still("Cut"));
    sozo.wait_for("Paste moves it");
    right_click(&sozo, sozo.find("gamma"));
    sozo.wait_for("Paste");
    sozo.click(sozo.find_still("Paste"));
    let moved = home.project().join("gamma/moved.txt");
    common::wait_for_file(&moved, |bytes| bytes == b"MOVED_MARK\n");
    assert!(!home.project().join("alpha/moved.txt").exists());
    assert!(!home.project().join("beta/moved.txt").exists());
    sozo.quit();
}
