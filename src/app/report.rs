//! «Report issue» from About (F53, Q112): the title, the text in several lines and the box to
//! attach the diagnosis; then the preview of exactly what leaves and where (`gh` or the
//! browser); Enter sends, Esc goes back. Nothing leaves before that Enter.

use std::sync::mpsc::{self, Receiver};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::App;
use crate::update::report::{self, Ready, Report, Way};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Text,
    Attach,
}

pub struct ReportDialog {
    pub report: Report,
    pub field: Field,
    /// What leaves, once Enter on the box asked for it.
    pub preview: Option<Ready>,
    pub error: Option<String>,
    /// Whether `gh` has a session: asked on a thread when the dialog opens.
    pub gh: Option<bool>,
    gh_reader: Option<Receiver<bool>>,
    pub sending: Option<Receiver<Result<String, String>>>,
}

/// The longest text the dialog takes.
const MOST: usize = 60_000;

impl App {
    /// `R` (or the button) in About.
    pub(super) fn open_report(&mut self) {
        let (sender, reader) = mpsc::channel();
        if cfg!(test) {
            let _ = sender.send(false);
        } else {
            std::thread::spawn(move || {
                let _ = sender.send(report::gh_ready());
            });
        }
        self.report = Some(ReportDialog {
            report: Report::default(),
            field: Field::Title,
            preview: None,
            error: None,
            gh: None,
            gh_reader: Some(reader),
            sending: None,
        });
    }

    pub(super) fn handle_report_key(&mut self, key: KeyEvent) {
        let Some(dialog) = &mut self.report else {
            return;
        };
        if dialog.sending.is_some() {
            return;
        }
        if let Some(ready) = &dialog.preview {
            match key.code {
                KeyCode::Esc => dialog.preview = None,
                KeyCode::Enter => {
                    let ready = ready.clone();
                    let (sender, reader) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = sender.send(deliver(&ready));
                    });
                    dialog.sending = Some(reader);
                }
                _ => {}
            }
            return;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, dialog.field) {
            (KeyCode::Esc, _) => self.report = None,
            (KeyCode::Tab, field) => {
                dialog.field = match field {
                    Field::Title => Field::Text,
                    Field::Text => Field::Attach,
                    Field::Attach => Field::Title,
                }
            }
            (KeyCode::BackTab, field) => {
                dialog.field = match field {
                    Field::Title => Field::Attach,
                    Field::Text => Field::Title,
                    Field::Attach => Field::Text,
                }
            }
            (KeyCode::Enter, Field::Title) => dialog.field = Field::Text,
            (KeyCode::Enter, Field::Text) if dialog.report.text.len() < MOST => {
                dialog.report.text.push('\n');
            }
            (KeyCode::Char(' '), Field::Attach) => {
                dialog.report.diagnostics = !dialog.report.diagnostics;
            }
            (KeyCode::Enter, Field::Attach) => {
                let gh = dialog.gh.unwrap_or(false);
                match report::prepare(&dialog.report, &crate::cli::diagnosis(), gh) {
                    Ok(ready) => {
                        dialog.preview = Some(ready);
                        dialog.error = None;
                    }
                    Err(why) => {
                        dialog.error = Some(why);
                        dialog.field = Field::Title;
                    }
                }
            }
            (KeyCode::Backspace, Field::Title) => {
                dialog.report.title.pop();
            }
            (KeyCode::Backspace, Field::Text) => {
                dialog.report.text.pop();
            }
            (KeyCode::Char(character), Field::Title)
                if !control && !character.is_control() && dialog.report.title.len() < 256 =>
            {
                dialog.report.title.push(character);
            }
            (KeyCode::Char(character), Field::Text)
                if !control && !character.is_control() && dialog.report.text.len() < MOST =>
            {
                dialog.report.text.push(character);
            }
            _ => {}
        }
    }

    /// Pasted text goes into the field being written (control characters out, but lines).
    pub fn report_paste(&mut self, text: &str) {
        if let Some(dialog) = &mut self.report
            && dialog.preview.is_none()
        {
            let lines = dialog.field == Field::Text;
            let target = if lines {
                &mut dialog.report.text
            } else {
                &mut dialog.report.title
            };
            target.extend(
                text.chars()
                    .filter(|c| !c.is_control() || (lines && *c == '\n'))
                    .take(MOST.saturating_sub(target.len())),
            );
        }
    }

    /// In the tick: whether `gh` has a session, and the end of the sending.
    pub(super) fn tick_report(&mut self) {
        let Some(dialog) = &mut self.report else {
            return;
        };
        if let Some(Ok(gh)) = dialog.gh_reader.as_ref().map(Receiver::try_recv) {
            dialog.gh = Some(gh);
            dialog.gh_reader = None;
        }
        if let Some(result) = dialog
            .sending
            .as_ref()
            .and_then(|reader| reader.try_recv().ok())
        {
            self.status = match result {
                Ok(said) => said,
                Err(why) => why,
            };
            self.report = None;
        }
    }
}

/// Sends `ready` its way; the tests never start `gh` nor a browser.
fn deliver(ready: &Ready) -> Result<String, String> {
    if cfg!(test) {
        return Ok(format!("Would send: {}", ready.address));
    }
    match ready.way {
        Way::Gh => report::send_by_gh(ready).map(|address| format!("Issue sent: {address}")),
        Way::Browser => super::open_in_browser(&ready.address)
            .map(|()| "The GitHub page is open in your browser: send it there".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;

    fn key(app: &mut App, code: KeyCode) {
        app.handle_report_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn typed(app: &mut App, text: &str) {
        for character in text.chars() {
            key(app, KeyCode::Char(character));
        }
    }

    #[test]
    fn about_r_writes_an_issue_previews_it_and_sends_only_after_enter() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        app.open_overlay(super::super::Overlay::About);
        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        assert!(app.report.is_some(), "R in About");
        app.tick_report();
        assert_eq!(app.report.as_ref().unwrap().gh, Some(false));
        // No title: the box says so and nothing is shown to send.
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Enter);
        let dialog = app.report.as_ref().unwrap();
        assert!(dialog.preview.is_none() && dialog.error.as_deref() == Some("Write a title first"));
        assert_eq!(dialog.field, Field::Title);
        typed(&mut app, "Crash & #1");
        key(&mut app, KeyCode::Enter);
        typed(&mut app, "line one");
        key(&mut app, KeyCode::Enter);
        app.report_paste("line two\u{1b}[31m");
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Enter);
        let ready = app
            .report
            .as_ref()
            .unwrap()
            .preview
            .clone()
            .expect("the preview");
        assert_eq!(ready.title, "Crash & #1");
        assert!(
            ready.body.starts_with("line one\nline two[31m"),
            "{}",
            ready.body
        );
        assert!(
            ready.body.contains("sozo --diagnose"),
            "attached when ticked"
        );
        assert_eq!(ready.way, Way::Browser);
        // Esc goes back to writing; Enter on the preview sends, and only then.
        key(&mut app, KeyCode::Esc);
        assert!(app.report.as_ref().unwrap().preview.is_none());
        assert!(app.report.as_ref().unwrap().sending.is_none());
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Enter);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.report.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
            app.tick_report();
        }
        assert!(
            app.status
                .starts_with("Would send: https://github.com/vritik246800/SozoIDE/issues/new?title=Crash%20%26%20%231"),
            "{}",
            app.status
        );
        // Esc while writing: nothing is kept.
        app.open_report();
        key(&mut app, KeyCode::Esc);
        assert!(app.report.is_none());
    }
}
