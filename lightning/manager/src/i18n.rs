//! Module: lightning.manager.i18n
//! Purpose: Persist four interface languages and translate text when a page is built.
//! Created: 2026-10-08
//! Architecture: A language change rebuilds the window's content; guests are not affected.
//! Only the manager's own text is translated, never machine names or typed values.
use crate::paths;
use std::{cell::Cell, collections::HashMap, path::PathBuf, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Pt,
    En,
    El,
    Es,
}

impl Language {
    pub const ALL: [Self; 4] = [Self::En, Self::Pt, Self::Es, Self::El];

    pub fn code(self) -> &'static str {
        match self {
            Self::Pt => "pt",
            Self::En => "en",
            Self::El => "el",
            Self::Es => "es",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Pt => "Português (Brasil)",
            Self::En => "English",
            Self::El => "Ελληνικά",
            Self::Es => "Español",
        }
    }

    /// Every flag is drawn from SVG so it stays sharp at any display scale.
    pub fn flag(self) -> &'static str {
        match self {
            Self::Pt => include_str!("../assets/logos/pt.svg"),
            Self::En => include_str!("../assets/logos/en.svg"),
            Self::El => include_str!("../assets/logos/el.svg"),
            Self::Es => include_str!("../assets/logos/es.svg"),
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.code() == value)
    }
}

pub type Catalog = HashMap<String, [String; 3]>;

pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/translations.json"))
            .expect("Valid translation catalog")
    })
}

thread_local! {
    static CURRENT: Cell<Language> = const {Cell::new(Language::En)};
}

fn path() -> PathBuf {
    paths::configuration().join("qemu-lightning/language")
}

pub fn load() {
    let saved = std::fs::read_to_string(path())
        .ok()
        .and_then(|v| Language::parse(v.trim()));
    let system = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key).ok().and_then(|value| {
                value
                    .split(':')
                    .find_map(|v| Language::parse(v.split(['_', '.', '@']).next().unwrap_or("")))
            })
        });
    CURRENT.with(|v| v.set(saved.or(system).unwrap_or(Language::En)));
}

pub fn current() -> Language {
    CURRENT.with(Cell::get)
}

/// Translate one known string; anything not in the catalog is returned unchanged.
pub fn tr(text: &str) -> &str {
    let index = match current() {
        Language::En => return text,
        Language::Pt => 0,
        Language::El => 1,
        Language::Es => 2,
    };
    catalog()
        .get(text)
        .map_or(text, |values| values[index].as_str())
}

pub fn choose(language: Language) -> std::io::Result<()> {
    let path = path();
    CURRENT.with(|v| v.set(language));
    std::fs::create_dir_all(path.parent().expect("Config parent"))?;
    std::fs::write(path, language.code())
}
