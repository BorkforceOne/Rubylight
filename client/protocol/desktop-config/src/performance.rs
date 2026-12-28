//! Debug overlay rows. Keep the report's exact words alongside the screen text.
//! The labels come straight from the catalogue. A translated value takes the
//! allocation previously used for the English label, only on the visible HUD.

use std::borrow::Cow;
use std::fmt::Display;

use crate::strings::{Lang, current, en, fill, tr};

#[derive(Clone, Debug)]
pub struct Reading {
    key: Cow<'static, str>,
    value: String,
    label: Option<(Lang, &'static str)>,
    translation: Option<String>,
}

impl Reading {
    pub fn report(&self) -> (&str, &str) {
        (&self.key, &self.value)
    }

    pub fn shown(&self) -> (&str, &str) {
        (
            self.label.map_or(self.key.as_ref(), |(_, label)| label),
            self.translation.as_deref().unwrap_or(&self.value),
        )
    }
}

/// Built at measurement time. Drawing and copying need no substitutions.
pub struct Readings {
    pub rows: Vec<Reading>,
    pub translate: bool,
}

impl Readings {
    pub fn new(mut rows: Vec<Reading>, visible: bool) -> Self {
        rows.clear();
        Self {
            rows,
            translate: visible && current() != Lang::En,
        }
    }

    /// Hidden samples carry only the English report. After a language
    /// change, wait for a sample prepared in the new language.
    pub fn panel(rows: &[Reading]) -> Option<(&str, &[Reading])> {
        let (heading, lines) = rows.split_first()?;
        if heading.label.map_or(Lang::En, |(lang, _)| lang) != current() {
            return None;
        }
        Some((heading.shown().1, lines))
    }

    pub fn plain(&mut self, key: &'static str, value: String) {
        self.push(key, value, None);
    }

    pub fn push(&mut self, key: &'static str, value: String, translation: Option<String>) {
        self.push_as(key, key, value, translation);
    }

    fn push_as(
        &mut self,
        key: &'static str,
        label: &'static str,
        value: String,
        translation: Option<String>,
    ) {
        self.rows.push(Reading {
            key: Cow::Borrowed(key),
            value,
            label: self.translate.then(|| {
                let lang = current();
                (lang, crate::strings::translate(lang, label))
            }),
            translation,
        });
    }

    pub fn gpu(&mut self, key: String, name: &str) {
        let unnamed = en("Unnamed GPU");
        self.rows.push(Reading {
            key: Cow::Owned(key),
            value: if name.is_empty() { unnamed } else { name }.to_owned(),
            label: None,
            translation: (self.translate && name.is_empty()).then(|| tr(unnamed).to_owned()),
        });
    }

    pub fn phrase(&mut self, key: &'static str, template: &'static str, args: &[&dyn Display]) {
        self.phrase_as(key, key, template, args);
    }

    /// The English report can use a short key that has another meaning in menus.
    pub fn phrase_as(
        &mut self,
        key: &'static str,
        label: &'static str,
        template: &'static str,
        args: &[&dyn Display],
    ) {
        let translation = self.translate.then(|| fill(tr(template), args));
        self.push_as(key, label, fill(template, args), translation);
    }

    pub fn frames(&mut self, received: f64, decoded: f64, shown: f64) {
        self.phrase(
            en("Frames"),
            en("{0} in, {1} decoded, {2} shown"),
            &[
                &format_args!("{received:.0}"),
                &format_args!("{decoded:.0}"),
                &format_args!("{shown:.0}"),
            ],
        );
    }

    pub fn host_to_network(&mut self, sent: f64, encode: f64) {
        self.phrase(
            en("Host to network"),
            en("{0} ms present to send, {1} ms encode"),
            &[&format_args!("{sent:.1}"), &format_args!("{encode:.1}")],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::with_lang;

    #[test]
    fn debug_withholds_a_sample_after_the_language_changes() {
        let rows = with_lang(Lang::De, || {
            let mut debug = Readings::new(Vec::new(), true);
            debug.plain("Stream", "AV1".to_owned());
            debug.frames(90.0, 89.0, 88.0);
            assert!(Readings::panel(&debug.rows).is_some());
            debug.rows
        });
        for lang in [Lang::Fr, Lang::En] {
            with_lang(lang, || {
                assert!(Readings::panel(&rows).is_none(), "{lang:?}")
            });
        }
    }

    #[test]
    fn debug_translates_at_the_tick_and_never_changes_report_or_hidden_text() {
        for lang in Lang::all() {
            with_lang(lang, || {
                let mut lines = Readings::new(Vec::new(), true);
                lines.frames(120.0, 119.0, 118.0);
                lines.host_to_network(9.5, 2.4);
                lines.plain("Decoder", "D3D11VA AV1".to_owned());
                assert_eq!(
                    lines.rows[0].report(),
                    ("Frames", "120 in, 119 decoded, 118 shown")
                );
                assert_eq!(
                    lines.rows[1].report(),
                    ("Host to network", "9.5 ms present to send, 2.4 ms encode")
                );
                assert_eq!(lines.rows[2].shown().1, "D3D11VA AV1");
                assert!(lines.rows[2].translation.is_none());
                for row in &lines.rows[..2] {
                    assert_eq!(
                        row.shown().0 == row.report().0,
                        lang == Lang::En,
                        "{lang:?}"
                    );
                    assert_eq!(
                        row.shown().1 == row.report().1,
                        lang == Lang::En,
                        "{lang:?}"
                    );
                }
                let (title, body) = Readings::panel(&lines.rows).unwrap();
                assert_eq!(title, lines.rows[0].shown().1);
                assert_eq!(body.len(), 2);
                let storage = lines.rows.as_ptr();
                let mut hidden = Readings::new(lines.rows, false);
                hidden.frames(120.0, 119.0, 118.0);
                assert_eq!(storage, hidden.rows.as_ptr());
                assert_eq!(Readings::panel(&hidden.rows).is_some(), lang == Lang::En);
                assert!(hidden.rows[0].translation.is_none());
                assert_eq!(hidden.rows[0].shown(), hidden.rows[0].report());
            });
        }
    }
}
