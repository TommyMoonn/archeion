//! Mock library content. Public-domain titles keep the samples realistic
//! without touching any real archive.

use std::sync::LazyLock;

use gpui::SharedString;

use super::leak;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Book {
    pub(super) title: &'static str,
    pub(super) author: &'static str,
}

const fn book(title: &'static str, author: &'static str) -> Book {
    Book { title, author }
}

pub(super) const BOOKS: [Book; 12] = [
    book("Moby-Dick", "Herman Melville"),
    book("Pride and Prejudice", "Jane Austen"),
    book("Frankenstein", "Mary Shelley"),
    book("Dracula", "Bram Stoker"),
    book("Middlemarch", "George Eliot"),
    book("The Odyssey", "Homer"),
    book("War and Peace", "Leo Tolstoy"),
    book("Jane Eyre", "Charlotte Brontë"),
    book("Great Expectations", "Charles Dickens"),
    book("Walden", "Henry David Thoreau"),
    book("Little Women", "Louisa May Alcott"),
    book("Wuthering Heights", "Emily Brontë"),
];

pub(super) const LANGUAGES: [&str; 30] = [
    "Arabic",
    "Bengali",
    "Catalan",
    "Chinese (Simplified)",
    "Chinese (Traditional)",
    "Czech",
    "Danish",
    "Dutch",
    "English",
    "Finnish",
    "French",
    "German",
    "Greek",
    "Hebrew",
    "Hindi",
    "Hungarian",
    "Indonesian",
    "Italian",
    "Japanese",
    "Korean",
    "Norwegian",
    "Polish",
    "Portuguese",
    "Romanian",
    "Russian",
    "Spanish",
    "Swedish",
    "Turkish",
    "Ukrainian",
    "Vietnamese",
];

/// Shown when the system font list cannot be read.
pub(super) const FALLBACK_FONTS: [&str; 16] = [
    "Arial",
    "Bahnschrift",
    "Cambria",
    "Candara",
    "Consolas",
    "Constantia",
    "Corbel",
    "Courier New",
    "Georgia",
    "Palatino Linotype",
    "Segoe UI",
    "Segoe UI Variable",
    "Sitka Text",
    "Tahoma",
    "Times New Roman",
    "Verdana",
];

/// A generated row of a long list.
pub(super) struct Row {
    pub(super) id: &'static str,
    pub(super) favorite: &'static str,
    pub(super) title: SharedString,
    pub(super) author: &'static str,
}

/// Sixty rows: enough to scroll several pages.
pub(super) fn long_rows() -> &'static [Row] {
    static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| {
        (0..60)
            .map(|index| {
                let book = BOOKS[index % BOOKS.len()];
                Row {
                    id: leak(format!("long-row-{index}")),
                    favorite: leak(format!("long-favorite-{index}")),
                    title: format!("{}, volume {}", book.title, index / BOOKS.len() + 1).into(),
                    author: book.author,
                }
            })
            .collect()
    });
    &ROWS
}
