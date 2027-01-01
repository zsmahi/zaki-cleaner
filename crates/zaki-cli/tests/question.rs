//! La question est entière et vidée vers le terminal avant que la réponse soit lue :
//! `zaki` n'écrit rien pendant la saisie, et ne peut donc pas en effacer une lettre.

use std::cell::RefCell;
use std::io::{self, BufRead, Read, Write};

use zaki_cli::{clean, purge};
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{TWO, bench};

/// Ce qui est écrit, et ce qui en est déjà vidé.
#[derive(Default)]
struct Screen {
    written: Vec<u8>,
    flushed: usize,
}

struct Output<'a>(&'a RefCell<Screen>);

impl Write for Output<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().written.extend(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        let mut screen = self.0.borrow_mut();
        screen.flushed = screen.written.len();
        Ok(())
    }
}

/// À chaque lecture, la question doit être le dernier texte écrit, et vidé.
struct Answer<'a>(&'a RefCell<Screen>, &'a str, &'a [u8]);

impl Read for Answer<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.fill_buf()?.read(buffer)?;
        self.consume(read);
        Ok(read)
    }
}

impl BufRead for Answer<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let screen = self.0.borrow();
        assert_eq!(screen.flushed, screen.written.len(), "question non vidée");
        let shown = String::from_utf8_lossy(&screen.written);
        assert!(shown.ends_with(self.1), "{shown}");
        Ok(self.2)
    }
    fn consume(&mut self, read: usize) {
        self.2 = &self.2[read..];
    }
}

#[test]
fn question_is_flushed_before_the_answer_is_read() {
    let bench = bench(&TWO);
    let env = &bench.env;

    let screen = RefCell::default();
    let question = "Tapez « oui » pour mettre ces fichiers en quarantaine : ";
    let mut answer = Answer(&screen, question, b"non\n");
    let output = &mut Output(&screen);
    let code = clean::run(
        zaki_application::Lang::Fr,
        &[],
        env,
        &StdFileSystem,
        &FsQuarantine,
        &mut answer,
        output,
    );
    assert_eq!(code, 4);
    assert!(answer.2.is_empty(), "la réponse a été lue");

    assert_eq!(bench.answer("oui\n").0, 0);
    let screen = RefCell::default();
    let question = "Tapez « purger » pour détruire ces fichiers : ";
    let mut answer = Answer(&screen, question, b"non\n");
    let output = &mut Output(&screen);
    let code = purge::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        env,
        &FsQuarantine,
        &mut answer,
        output,
    );
    assert_eq!(code, 4);
    assert!(answer.2.is_empty(), "la réponse a été lue");
}

/// Le contrôle lui-même : une question écrite mais non vidée est bien refusée.
#[test]
#[should_panic(expected = "question non vidée")]
fn unflushed_question_is_caught() {
    let screen = RefCell::default();
    Output(&screen).write_all(b"Question : ").unwrap();
    let _ = Answer(&screen, "Question : ", b"non\n").fill_buf();
}
